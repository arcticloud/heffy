"""Instant voice commands: from the end of speech to the first action, with
on-device speech-to-text.

    PYTHONUTF8=1 HEFFY_MODELS_DIR=<models> python scripts/bench_instant_voice.py \
        --wav tests/fixtures/voice-bench/scroll.wav --runs 20

Push to talk over the brain's real wire, in this process: the real Hub,
Session, speech-to-text (an on-device model, `--stt`, default parakeet:v3,
installed beforehand with `heffy speech-model install`), instant command
grammar and safety gate. The client is simulated in a headless loop: one
blank frame, no window, no input posted anywhere. The model is a fake that is
never called for an instant command (a wrong transcript that reaches it is
counted as a failure).

Each run streams a generated recording (a WAV of synthetic speech) in real
time, 40 ms chunks at the wire's 24 kHz, then quiet room noise, and lets go
of the talk keys `--release-ms` after the last voiced 20 ms of the
recording, as people do. Clocks, all on the client, from the end of speech:

  release   the talk keys went up (input.audio.end)
  action    the brain sent the first command that acts (`computer.commands`:
            what the client would post at once; dry-run mode, so nothing is
            posted on this computer)
  done      the task reached `done`

`--early both` (default) runs every WAV with early transcription on and off
(audio/early.py), so the table shows what it saves.
"""

from __future__ import annotations

import argparse
import array
import asyncio
import json
import os
import random
import statistics
import struct
import sys
import time
import uuid
import wave
from io import BytesIO
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RATE = 24000  # the wire's PCM rate
CHUNK_S = 0.04
HEADER = struct.Struct(">BdI")


def load_wav(path: Path) -> bytes:
    """Mono PCM16 at RATE (linear resampling: fine for speech-to-text)."""
    with wave.open(str(path), "rb") as w:
        if w.getsampwidth() != 2:
            raise SystemExit(f"{path}: 16-bit PCM only")
        rate, ch = w.getframerate(), w.getnchannels()
        data = array.array("h", w.readframes(w.getnframes()))
    if ch > 1:
        data = array.array("h", data[::ch])
    if rate == RATE:
        return data.tobytes()
    n = int(len(data) * RATE / rate)
    out = array.array("h", [0] * n)
    for i in range(n):
        x = i * rate / RATE
        j = int(x)
        a = data[min(j, len(data) - 1)]
        b = data[min(j + 1, len(data) - 1)]
        out[i] = int(a + (b - a) * (x - j))
    return out.tobytes()


def last_voiced_s(pcm: bytes, threshold_db: float = -40.0) -> float:
    """End of the last 20 ms frame louder than `threshold_db` dBFS."""
    import math

    samples = array.array("h", pcm)
    step = RATE // 50
    end = 0.0
    for i in range(0, len(samples), step):
        frame = samples[i : i + step]
        if not frame:
            break
        rms = math.sqrt(sum(s * s for s in frame) / len(frame)) or 1e-9
        if 20 * math.log10(rms / 32768) > threshold_db:
            end = (i + len(frame)) / RATE
    return end


def noise(n_samples: int, rng: random.Random, level: int = 30) -> bytes:
    return array.array("h", (rng.randint(-level, level) for _ in range(n_samples))).tobytes()


def blank_jpeg() -> bytes:
    from PIL import Image

    buf = BytesIO()
    Image.new("RGB", (640, 400), "white").save(buf, "JPEG")
    return buf.getvalue()


async def one_run(port: int, pcm: bytes, speech_end_s: float, args, rng: random.Random) -> dict:
    from websockets.asyncio.client import connect

    t0 = time.monotonic()
    marks: dict[str, float] = {}
    final: dict = {}
    lines: list[str] = []

    async with connect(f"ws://127.0.0.1:{port}/v1/session", max_size=8 << 20) as ws:

        async def event(kind, **data):
            await ws.send(
                json.dumps(dict(type=kind, id=uuid.uuid4().hex, session="", ts=time.monotonic() - t0, data=data))
            )

        async def speak():
            await asyncio.sleep(0.3)
            step = int(RATE * CHUNK_S) * 2
            release_s = speech_end_s + args.release_ms / 1000
            start = time.monotonic()
            marks["speech_end"] = start + speech_end_s
            i = 0
            while i * CHUNK_S < release_s:
                await asyncio.sleep(max(0.0, start + i * CHUNK_S - time.monotonic()))
                chunk = pcm[i * step : (i + 1) * step] or noise(step // 2, rng)
                await ws.send(HEADER.pack(2, time.monotonic() - t0, i + 1) + chunk)
                i += 1
            marks["release"] = time.monotonic()
            await event("input.audio.end")

        await event(
            "session.create",
            client="bench-instant-voice",
            displays=[dict(id=1, width_pt=640, height_pt=400, scale=1, origin=[0, 0])],
            modes=["dry-run"],
            mode="dry-run",
        )
        talker = None
        try:
            async with asyncio.timeout(args.timeout):
                async for raw in ws:
                    if isinstance(raw, bytes):
                        continue
                    msg = json.loads(raw)
                    kind, data = msg["type"], msg["data"]
                    if kind == "session.created":
                        await ws.send(HEADER.pack(1, time.monotonic() - t0, 1) + blank_jpeg())
                        await event("media.frame.meta", seq=1, display=1)
                        talker = asyncio.create_task(speak())
                    elif kind == "computer.commands" and "release" in marks:
                        marks.setdefault("action", time.monotonic())
                        for c in data["cmds"]:
                            lines.append(c["line"])
                            await event(
                                "computer.command.results",
                                results=[dict(cmd_id=c["cmd_id"], ok=True, at=time.monotonic() - t0)],
                            )
                    elif kind == "task.updated" and data.get("state") in ("done", "stopped") and "release" in marks:
                        final.update(data)
                        marks["done"] = time.monotonic()
                        break
                    elif kind == "error" and "release" in marks:
                        final.update(state="error", note=data.get("message"))
                        break
        except TimeoutError:
            final.setdefault("state", "timeout")
        finally:
            if talker:
                talker.cancel()

    def since(key):
        return None if key not in marks else round((marks[key] - marks["speech_end"]) * 1000)

    return {
        "ok": final.get("state") == "done"
        and final.get("local") == "command"
        and any(ln.startswith("scroll") for ln in lines),
        "heard": final.get("title"),
        "local": final.get("local"),
        "release_ms": since("release"),
        "action_ms": since("action"),
        "done_ms": since("done"),
        "lines": lines,
    }


async def run_all(args) -> dict:
    from heffy.audio import local_speech
    from heffy.config import Config
    from heffy.server import Hub
    from websockets.asyncio.server import serve

    for k in [k for k in os.environ if k.endswith("_API_KEY")]:
        del os.environ[k]  # nothing in this process can call a model
    if not local_speech.installed(args.stt):
        raise SystemExit(f"{args.stt} is not installed: heffy speech-model install {args.stt}")
    local_speech.preload(args.stt)  # the app's brain loads it at start, not on the first request
    rng = random.Random(args.seed)
    modes = ["on", "off"] if args.early == "both" else [args.early]
    out: dict = {}
    for wav in args.wav:
        pcm = load_wav(Path(wav))
        end_s = last_voiced_s(pcm)
        for early in modes:
            cfg = Config(provider="fake:demo", decider="fake", stt=args.stt, stt_early=early, runs_dir=args.scratch)
            hub = Hub(cfg)
            async with serve(hub.websocket, "127.0.0.1", args.port, max_size=8 << 20, origins=[None]):
                runs = []
                for _ in range(args.warmup):
                    await one_run(args.port, pcm, end_s, args, rng)
                for i in range(args.runs):
                    r = await one_run(args.port, pcm, end_s, args, rng)
                    runs.append(r)
                    print(
                        json.dumps({"wav": Path(wav).name, "early": early, "run": i + 1, **r}, ensure_ascii=False),
                        flush=True,
                    )
            out[f"{Path(wav).name} early={early}"] = runs
    return out


def summary(out: dict) -> str:
    rows = [
        "| recording, early transcription | ok | release | first action: median (min-max) | done: median |",
        "|---|---|---|---|---|",
    ]
    for name, runs in out.items():
        act = [r["action_ms"] for r in runs if r["ok"] and r["action_ms"] is not None]
        done = [r["done_ms"] for r in runs if r["ok"] and r["done_ms"] is not None]
        rel = [r["release_ms"] for r in runs if r["release_ms"] is not None]
        ok = sum(r["ok"] for r in runs)
        span = f"{statistics.median(act):.0f} ms ({min(act)}-{max(act)})" if act else "-"
        rows.append(
            f"| {name} | {ok}/{len(runs)} | {statistics.median(rel):.0f} ms | {span} | "
            f"{statistics.median(done):.0f} ms |"
            if done
            else f"| {name} | {ok}/{len(runs)} | - | {span} | - |"
        )
    return "\n".join(rows)


def machine() -> str:
    """CPU, OS, Python and the speech runtime, for the run file."""
    import platform
    from importlib import metadata

    cpu = platform.processor() or platform.machine()
    if sys.platform == "win32":
        try:
            import winreg

            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as k:
                cpu = winreg.QueryValueEx(k, "ProcessorNameString")[0].strip()
        except OSError:
            pass
    parts = [
        cpu,
        f"{platform.system()} {platform.release()} {platform.version()}",
        f"Python {platform.python_version()}",
    ]
    for dist in ("onnxruntime", "onnx-asr"):
        try:
            parts.append(f"{dist} {metadata.version(dist)}")
        except metadata.PackageNotFoundError:
            pass
    return ", ".join(parts)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--wav", nargs="+", default=[str(ROOT / "tests" / "fixtures" / "voice-bench" / "scroll.wav")])
    ap.add_argument("--runs", type=int, default=20)
    ap.add_argument("--warmup", type=int, default=1, help="runs before each series, not counted")
    ap.add_argument("--stt", default="parakeet:v3")
    ap.add_argument("--early", choices=["both", "on", "off"], default="both")
    ap.add_argument("--release-ms", type=float, default=300, help="talk keys up this long after the end of speech")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--port", type=int, default=8797)
    ap.add_argument("--timeout", type=float, default=30)
    ap.add_argument("--scratch", default=str(ROOT / ".scratch" / "instant-voice"))
    ap.add_argument("--json", help="also write every run here (the format of benchmarks/, see scripts/bench_report.py)")
    args = ap.parse_args()
    out = asyncio.run(run_all(args))
    if args.json:
        saved = {
            "kind": "instant-voice",
            "wav": [Path(w).as_posix() for w in args.wav],
            "runs": args.runs,
            "warmup": args.warmup,
            "stt": args.stt,
            "early": args.early,
            "release_ms": args.release_ms,
            "seed": args.seed,
        }
        run = {"args": saved, "machine": machine(), "date": time.strftime("%Y-%m-%d"), "results": out}
        Path(args.json).write_text(json.dumps(run, ensure_ascii=False, indent=1), encoding="utf-8")
    print(summary(out))
    return 0 if all(r["ok"] for runs in out.values() for r in runs) else 1


if __name__ == "__main__":
    sys.exit(main())
