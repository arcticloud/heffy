"""Measure the spoken word to the action with the real speech models.

    python scripts/bench_talk.py --fast
    python scripts/bench_talk.py --fast --json > result.json

The real brain Session runs in this process against a fake Windows client.
The microphone audio is synthesised by Windows SAPI voices into cached WAV
files and streamed in real time in 20 ms chunks (media kind 2, 24 kHz mono
PCM16): the real wake detector and the real parakeet:v3 speech model hear it.
No microphone, no real input, no network, no API key. Commands to the client
are printed, never executed on this PC.

Scenarios: one wake request, a name then two follow-ups after silence, two
commands in one phrase (Russian and English), chatter that must do nothing,
and a stop word. On an older brain without `talk.state` the follow-up
scenario and every later command of a chain are reported as "not supported".
"""

from __future__ import annotations

import argparse
import array
import asyncio
import hashlib
import json
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import wave
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable

RATE = 24000
CHUNK_S = 0.02  # 20 ms chunks, like the app's microphone stream
CHUNK_SAMPLES = int(RATE * CHUNK_S)
CHUNK_BYTES = CHUNK_SAMPLES * 2
HEADER = struct.Struct(">BdI")  # kind (2 = mic audio), client ts, seq
SILENCE_DBFS = -40.0
WAKE_WORD = "Heffy"
VOICE_RU = "Microsoft Irina"
VOICE_EN = "Microsoft Mark"  # any en-US voice; this one the real model hears best
TALK_IDLE_S = 30
REPLY_DELAY_S = 0.02
CLIENT_CAPABILITIES = ["wake", "wake.talk", "open", "open.launch", "open.launch.direct"]
EXPECTED_KEYS = ("open_edge", "open_pinterest", "new_tab")
SAPI_PS1 = """param([Parameter(Mandatory=$true)][string]$Jobs)
Add-Type -AssemblyName System.Speech
$items = Get-Content -LiteralPath $Jobs -Raw -Encoding UTF8 | ConvertFrom-Json
$fmt = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(24000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
foreach ($it in $items) {
    $s = New-Object System.Speech.Synthesis.SpeechSynthesizer
    $s.SelectVoice([string]$it.voice)
    if ($null -ne $it.rate) { $s.Rate = [int]$it.rate }
    $s.SetOutputToWaveFile([string]$it.path, $fmt)
    $s.Speak([string]$it.text)
    $s.Dispose()
}
"""


@dataclass(frozen=True)
class Phrase:
    text: str
    voice: str
    rate: int = 0
    gap_s: float = 0.0  # extra silence fed after this phrase before the next one
    gap_fast_s: float | None = None  # --fast replaces the gap with this
    wake: bool = False  # starts a wake request (contains the name)


@dataclass(frozen=True)
class ExpectedCommand:
    key: str  # one of EXPECTED_KEYS
    said_index: int  # index of the phrase whose speech end is the clock origin
    label: str
    via: str = "name"  # "name" | "talk" | "chain"


@dataclass(frozen=True)
class Scenario:
    sid: str
    title: str
    kind: str  # "commands" | "nothing" | "stop"
    phrases: tuple[Phrase, ...]
    expected: tuple[ExpectedCommand, ...] = ()
    idle_s: int = TALK_IDLE_S

    @property
    def needs_talk(self) -> bool:
        return any(e.via != "name" for e in self.expected)


SCENARIOS: tuple[Scenario, ...] = (
    Scenario(
        "1",
        "name + open Edge",
        "commands",
        (Phrase("Хеффи, открой Microsoft Edge.", VOICE_RU, rate=1, wake=True),),
        (ExpectedCommand("open_edge", 0, "open Edge"),),
    ),
    Scenario(
        "2",
        "name, then two follow-ups",
        "commands",
        (
            Phrase("Хеффи.", VOICE_RU, gap_s=15.0, gap_fast_s=3.0, wake=True),
            Phrase("открой Pinterest.", VOICE_RU, gap_s=20.0, gap_fast_s=3.0),
            Phrase("новая вкладка.", VOICE_RU),
        ),
        (
            ExpectedCommand("open_pinterest", 1, "open Pinterest", via="talk"),
            ExpectedCommand("new_tab", 2, "new tab", via="talk"),
        ),
    ),
    Scenario(
        "3",
        "two commands in one phrase (RU)",
        "commands",
        (Phrase("Хеффи. Открой. Microsoft Edge. И. Pinterest.", VOICE_RU, rate=2, wake=True),),
        (
            ExpectedCommand("open_edge", 0, "open Edge"),
            ExpectedCommand("open_pinterest", 0, "open Pinterest", via="chain"),
        ),
    ),
    Scenario(
        "4",
        "two commands in one phrase (EN)",
        "commands",
        (Phrase("Heffy, open Edge and Pinterest.", VOICE_EN, wake=True),),
        (
            ExpectedCommand("open_edge", 0, "open Edge"),
            ExpectedCommand("open_pinterest", 0, "open Pinterest", via="chain"),
        ),
    ),
    Scenario(
        "5",
        "chatter must do nothing",
        "nothing",
        (
            Phrase("Прокрути страницу вниз и найди адрес магазина.", VOICE_RU, gap_s=0.4),
            Phrase("The weather forecast calls for showers and a chance of thunder.", VOICE_EN),
        ),
    ),
    Scenario(
        "6",
        "stop word",
        "stop",
        (Phrase("Хеффи, стоп.", VOICE_RU, wake=True),),
    ),
)
SCENARIO_BY_ID = {s.sid: s for s in SCENARIOS}


# ------------------------------------------------------------------ pure helpers


def speech_end_s(pcm: bytes, rate: int = RATE, threshold_db: float = SILENCE_DBFS) -> float:
    """End of the last 20 ms chunk louder than threshold_db: the phrase's speech end."""
    step = max(2, rate // 50 * 2)
    end = 0.0
    for i in range(0, len(pcm), step):
        chunk = pcm[i : i + step]
        if len(chunk) & 1:
            chunk = chunk[:-1]
        if not chunk:
            continue
        samples = array.array("h")
        samples.frombytes(chunk)
        rms = math.sqrt(sum(x * x for x in samples) / len(samples))
        db = 20.0 * math.log10(rms / 32768.0) if rms > 0 else -120.0
        if db > threshold_db:
            end = min(len(pcm), i + step) / 2.0 / rate
    return end


def pct(xs: list[float], q: float) -> float | None:
    """Linear-interpolated percentile, None when there are no values."""
    xs = sorted(x for x in xs if x is not None)
    if not xs:
        return None
    k = (len(xs) - 1) * q
    lo = int(k)
    hi = min(lo + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def normalize_line(line: str) -> str:
    return " ".join(line.strip().lower().split())


def line_matches(key: str, line: str) -> bool:
    """Whether a command line sent to the client does what `key` expects."""
    low = normalize_line(line)
    if key == "open_edge":
        return low.startswith("open ") and any(t in low for t in ("edge", "эдж", "идж"))
    if key == "open_pinterest":
        return low.startswith("open ") and any(t in low for t in ("pinterest", "пинтерест", "пинтерес", "пинтерист"))
    if key == "new_tab":
        compact = low.replace(" ", "")
        return (
            low.startswith(("press ", "key ")) and any(m in low for m in ("control", "ctrl")) and "+t" in compact
        ) or low in (
            "new tab",
            "press new tab",
        )
    return False


def phrase_key(phrase: Phrase) -> str:
    raw = f"{phrase.voice}\0{phrase.rate}\0{phrase.text}".encode("utf-8")
    return hashlib.sha256(raw).hexdigest()[:20]


def phrase_gap(phrase: Phrase, fast: bool) -> float:
    if fast and phrase.gap_fast_s is not None:
        return phrase.gap_fast_s
    return phrase.gap_s


def write_utf8_bom(path: Path, text: str) -> Path:
    path.write_bytes(text.encode("utf-8-sig"))
    return path


def read_wav_pcm(path: Path) -> tuple[bytes, int]:
    with wave.open(str(path), "rb") as w:
        if w.getnchannels() != 1 or w.getsampwidth() != 2:
            raise ValueError(f"{path.name}: expected mono 16-bit PCM")
        rate = w.getframerate()
        return w.readframes(w.getnframes()), rate


def stop_heard(client: Any) -> bool:
    """Old and new brains report a heard stop word in their own way."""
    if any(e.get("type") == "error" and e["data"].get("code") == "wake_stop" for e in client.events):
        return True
    for _, data in client.talk_states:
        if data.get("open") is False and data.get("reason") == "stop":
            return True
    return False


def grade_scenario(
    scenario: Scenario,
    observed: list[dict],
    speech_ends: dict[int, float],
    talk_supported: bool,
    confirm_requests: int,
    wake_detections: int,
    stopped: bool,
) -> dict:
    """Pure verdict for one scenario: command rows, timing, success."""
    rows: list[dict] = []
    used: set[int] = set()
    for exp in scenario.expected:
        row = {
            "said": scenario.phrases[exp.said_index].text,
            "expected": exp.label,
            "line": None,
            "ms": None,
            "success": False,
            "status": "missing",
        }
        if exp.via != "name" and not talk_supported:
            row["status"] = "not supported"
            rows.append(row)
            continue
        found = next(
            (i for i, c in enumerate(observed) if i not in used and line_matches(exp.key, c["line"])),
            None,
        )
        if found is None:
            rows.append(row)
            continue
        used.add(found)
        cmd = observed[found]
        end = speech_ends.get(exp.said_index)
        row["line"] = cmd["line"]
        row["ms"] = None if end is None else round((cmd["t"] - end) * 1000.0)
        row["success"] = True
        row["status"] = "ok"
        rows.append(row)
    extra = [c for i, c in enumerate(observed) if i not in used]
    checks: list[dict] = []
    if scenario.kind == "commands":
        ok = all(r["success"] for r in rows) and not extra and confirm_requests == 0
    elif scenario.kind == "nothing":
        ok = not observed and wake_detections == 0 and confirm_requests == 0
        checks.append(
            {
                "name": "nothing happened",
                "success": ok,
                "note": f"wake.detected={wake_detections} commands={len(observed)} confirm={confirm_requests}",
            }
        )
    else:  # stop
        ok = not observed and confirm_requests == 0 and stopped
        checks.append(
            {
                "name": "stop heard",
                "success": bool(stopped),
                "note": "wake_stop" if stopped else "no stop signal",
            }
        )
        checks.append(
            {
                "name": "no command",
                "success": not observed and confirm_requests == 0,
                "note": f"commands={len(observed)} confirm={confirm_requests}",
            }
        )
    return {
        "id": scenario.sid,
        "title": scenario.title,
        "kind": scenario.kind,
        "ok": bool(ok),
        "talk_supported": talk_supported,
        "commands": rows,
        "checks": checks,
        "extra_commands": [{"line": c["line"], "t": c["t"]} for c in extra],
        "confirm_requests": confirm_requests,
        "wake_detections": wake_detections,
        "observed_lines": [c["line"] for c in observed],
    }


def measured_times(results: list[dict]) -> list[float]:
    return [r["ms"] for res in results for r in res["commands"] if r.get("ms") is not None]


def result_table(report: dict) -> str:
    lines = [
        "| scenario | said | expected | ms | success | sent line / note |",
        "|---|---|---|---:|---|---|",
    ]
    for res in report["scenarios"]:
        if res["commands"]:
            for row in res["commands"]:
                ms = "-" if row["ms"] is None else f"{row['ms']:+.0f}"
                note = row["line"] or row["status"]
                ok = "yes" if row["success"] else "no"
                lines.append(f"| {res['id']} | {row['said']} | {row['expected']} | {ms} | {ok} | {note} |")
        else:
            for check in res["checks"]:
                ok = "yes" if check["success"] else "no"
                said = res["scenarios_said"] if "scenarios_said" in res else res["title"]
                lines.append(f"| {res['id']} | {said} | {check['name']} | - | {ok} | {check['note']} |")
        if res.get("error"):
            lines.append(f"| {res['id']} | {res['title']} | error | - | no | {res['error']} |")
    lines.append("")
    if report.get("warmup_ms") is not None:
        warm = f"warm-up: {report['warmup_ms']:.0f} ms"
        if "stt_warmup_ms" in report:
            warm += (
                f" (parakeet:v3 {report['stt_warmup_ms']:.0f} ms,"
                f" wake detector {report.get('wake_warmup_ms', 0):.0f} ms)"
            )
        lines.append(warm)
    p50 = "-" if report.get("p50_ms") is None else f"{report['p50_ms']:.0f}"
    p95 = "-" if report.get("p95_ms") is None else f"{report['p95_ms']:.0f}"
    lines.append(f"p50: {p50} ms, p95: {p95} ms")
    lines.append(f"confirm.request: {report.get('confirm_requests', 0)}")
    if not report.get("name_measured", True):
        lines.append("name not measured (--wake-event)")
    return "\n".join(lines)


# ------------------------------------------------------------------ SAPI speech


def ensure_wavs(phrases: list[Phrase], cache_dir: Path) -> dict[str, tuple[Path, bytes, int, float]]:
    """Synthesise missing phrases once into cache_dir; return key -> (path, pcm, rate, speech_end)."""
    cache_dir.mkdir(parents=True, exist_ok=True)
    unique: dict[str, Phrase] = {}
    for p in phrases:
        unique.setdefault(phrase_key(p), p)
    paths = {key: cache_dir / f"{key}.wav" for key in unique}
    jobs = []
    for key, phrase in unique.items():
        path = paths[key]
        ok = False
        if path.is_file():
            try:
                pcm, rate = read_wav_pcm(path)
                ok = bool(pcm) and rate == RATE
            except Exception:
                ok = False
        if not ok:
            jobs.append({"voice": phrase.voice, "rate": phrase.rate, "text": phrase.text, "path": str(path)})
    if jobs:
        ps1 = write_utf8_bom(cache_dir / "say.ps1", SAPI_PS1)
        job_file = cache_dir / "jobs.json"
        job_file.write_text(json.dumps(jobs, ensure_ascii=False, indent=1), encoding="utf-8")
        proc = subprocess.run(
            ["pwsh", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(ps1), "-Jobs", str(job_file)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=120,
        )
        if proc.returncode != 0:
            detail = (proc.stderr or proc.stdout or "").strip()[:300]
            raise RuntimeError(f"SAPI voices failed (pwsh exit {proc.returncode}): {detail}")
    out = {}
    for key, path in paths.items():
        if not path.is_file():
            raise RuntimeError(f"SAPI did not write {path.name}")
        pcm, rate = read_wav_pcm(path)
        if rate != RATE:
            raise RuntimeError(f"{path.name}: expected 24000 Hz, got {rate}")
        out[key] = (path, pcm, rate, speech_end_s(pcm, rate))
    return out


# ------------------------------------------------------------------ fake client and feed


class BrainLink:
    """One ordered queue of client -> brain messages, like the websocket."""

    def __init__(self, session: Any):
        self.session = session
        self.queue: asyncio.Queue = asyncio.Queue()
        self.task = asyncio.create_task(self._pump())

    async def _pump(self) -> None:
        while True:
            msg, done = await self.queue.get()
            try:
                await self.session.receive(msg)
            except Exception as exc:  # keep the pump alive for the final close
                self.session.last_error = f"{type(exc).__name__}: {exc}"
            finally:
                done.set()

    async def submit(self, msg: Any) -> None:
        done = asyncio.Event()
        await self.queue.put((msg, done))
        await done.wait()

    async def close(self) -> None:
        self.task.cancel()
        try:
            await self.task
        except asyncio.CancelledError:
            pass


class FakeClient:
    """A fake Windows client: replies to commands, reports silence, sends frames."""

    def __init__(self) -> None:
        self.session: Any = None
        self.link: BrainLink | None = None
        self.events: list[dict] = []
        self.commands: list[dict] = []
        self.confirm_requests: list[dict] = []
        self.talk_states: list[tuple[float, dict]] = []
        self.wake_detections: list[tuple[float, dict]] = []
        self.wake_endeds: list[tuple[float, dict]] = []
        self.errors: list[tuple[float, dict]] = []
        self.tasks: set[asyncio.Task] = set()
        self.frame_seq = 0
        self.t0 = time.perf_counter()
        self._jpeg = self._make_jpeg()

    @staticmethod
    def _make_jpeg() -> bytes:
        from io import BytesIO

        from PIL import Image

        buf = BytesIO()
        Image.new("RGB", (64, 64), (236, 236, 236)).save(buf, "JPEG", quality=60)
        return buf.getvalue()

    def _spawn(self, coro) -> None:
        task = asyncio.create_task(coro)
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)

    async def send(self, raw: Any) -> None:
        if isinstance(raw, (bytes, bytearray)):
            return
        msg = json.loads(raw)
        kind, data = msg["type"], msg["data"]
        now = time.perf_counter()
        self.events.append({"type": kind, "data": data, "t": now})
        if kind == "wake.detected":
            self.wake_detections.append((now, data))
        elif kind == "wake.ended":
            self.wake_endeds.append((now, data))
            self._spawn(self._on_wake_ended())
        elif kind == "talk.state":
            self.talk_states.append((now, data))
        elif kind == "confirm.request":
            self.confirm_requests.append({"t": now, **data})
            self._spawn(self._answer_confirm(data))
        elif kind == "computer.commands":
            for cmd in data.get("cmds", []):
                entry = {"cmd_id": cmd.get("cmd_id"), "line": cmd.get("line", ""), "t": now}
                self.commands.append(entry)
                self._spawn(self._answer_command(entry))
        elif kind == "error":
            self.errors.append((now, data))

    async def _on_wake_ended(self) -> None:
        assert self.link is not None
        await self.link.submit(json.dumps({"type": "wake.sound", "data": {"sound": "silent"}}))
        await self.send_frame()

    async def _answer_confirm(self, data: dict) -> None:
        assert self.link is not None
        await asyncio.sleep(REPLY_DELAY_S)
        await self.link.submit(
            json.dumps(
                {
                    "type": "confirm.reply",
                    "data": {"confirm_id": data.get("confirm_id"), "approved": False},
                }
            )
        )

    async def _answer_command(self, entry: dict) -> None:
        assert self.link is not None
        await asyncio.sleep(REPLY_DELAY_S)
        result = {
            "cmd_id": entry["cmd_id"],
            "ok": True,
            "at": time.perf_counter() - self.t0,
        }
        await self.link.submit(json.dumps({"type": "computer.command.results", "data": {"results": [result]}}))
        line = normalize_line(entry["line"])
        if line.startswith("open "):
            front = self._frontmost_after_open(line)
            await self.link.submit(
                json.dumps(
                    {
                        "type": "client.state",
                        "data": {"held": [], "frontmost_app": front},
                    }
                )
            )

    @staticmethod
    def _frontmost_after_open(line: str) -> str:
        if any(t in line for t in ("pinterest", "пинтерест", "пинтерес", "http://", "https://")):
            return "msedge.exe"
        if any(t in line for t in ("edge", "эдж", "идж")):
            return "Microsoft Edge"
        return line.removeprefix("open ").strip('"') or "Microsoft Edge"

    async def send_frame(self) -> None:
        assert self.link is not None and self.session is not None
        self.frame_seq += 1
        ts = self.session.clock.now()
        await self.link.submit(HEADER.pack(1, ts, self.frame_seq) + self._jpeg)
        await self.link.submit(
            json.dumps(
                {
                    "type": "media.frame.meta",
                    "data": {"seq": self.frame_seq, "display": 0, "captured": ts},
                }
            )
        )

    async def close_tasks(self) -> None:
        for task in list(self.tasks):
            task.cancel()
        for task in list(self.tasks):
            try:
                await task
            except (asyncio.CancelledError, Exception):
                pass
        self.tasks.clear()


class RealtimeFeeder:
    """Streams PCM to the brain in 20 ms chunks at real-time pace."""

    def __init__(self, link: BrainLink):
        self.link = link
        self.seq = 0
        self.t0 = time.perf_counter()
        self.next_at: float | None = None

    async def _send_chunk(self, chunk: bytes) -> float:
        now = time.perf_counter()
        if self.next_at is None or now > self.next_at + 0.5:
            self.next_at = now
        wait = self.next_at - now
        if wait > 0:
            await asyncio.sleep(wait)
        self.next_at += CHUNK_S
        at = time.perf_counter()
        self.seq += 1
        await self.link.submit(HEADER.pack(2, at - self.t0, self.seq) + chunk)
        return at

    async def play_phrase(self, pcm: bytes, end_s: float) -> float:
        """Feed one phrase; return the perf_counter time its last voiced chunk ended."""
        chunks = [pcm[i : i + CHUNK_BYTES] for i in range(0, len(pcm), CHUNK_BYTES)]
        if not chunks:
            return time.perf_counter()
        if len(chunks[-1]) < CHUNK_BYTES:
            chunks[-1] = chunks[-1] + b"\x00" * (CHUNK_BYTES - len(chunks[-1]))
        last_idx = max(0, min(len(chunks) - 1, int(math.ceil(end_s / CHUNK_S)) - 1))
        times: list[float] = []
        for chunk in chunks:
            times.append(await self._send_chunk(chunk))
        if end_s <= 0:
            return times[0]
        offset = end_s - last_idx * CHUNK_S
        return times[last_idx] + max(0.0, min(CHUNK_S, offset))

    async def silence_chunk(self) -> None:
        await self._send_chunk(b"\x00" * CHUNK_BYTES)

    async def silence_for(self, seconds: float, until: Callable[[], bool] | None = None) -> bool:
        if seconds <= 0 and until is None:
            return True
        start = time.perf_counter()
        while True:
            if until is not None and until():
                return True
            elapsed = time.perf_counter() - start
            if elapsed >= seconds:
                return until is not None and until()
            await self.silence_chunk()


# ------------------------------------------------------------------ run one scenario


class NeverDetector:
    """--wake-event only: the detector never fires; the script injects the wake."""

    local = True

    def __init__(self, word: str, sensitivity: str):
        from types import SimpleNamespace

        self.spelling = SimpleNamespace(shown_en="HEH-fee", shown_ru="хеффи")
        self.fed: list[bytes] = []

    def feed(self, pcm: bytes):
        self.fed.append(pcm)
        return None

    def reset(self) -> None:
        pass


def make_config(work: Path):
    from heffy.config import Config

    return Config(
        provider="fake:scripted",
        decider="fake",
        stt="parakeet:v3",
        stt_early="auto",
        confirmations=True,
        data_dir=str(work),
        runs_dir=str(work / "runs"),
        log_sessions=False,
        app_notes=False,
    )


async def run_scenario(
    scenario: Scenario,
    wavs: dict[str, tuple[Path, bytes, int, float]],
    args: argparse.Namespace,
    work: Path,
) -> dict:
    from heffy.audio import wake
    from heffy.server.session import Session

    cfg = make_config(work)
    client = FakeClient()
    client.t0 = time.perf_counter()
    session = Session(cfg, ws=client)
    client.session = session
    if args.wake_event:
        session.wake_factory = lambda word, sensitivity: NeverDetector(word, sensitivity)
    link = BrainLink(session)
    client.link = link
    feeder = RealtimeFeeder(link)
    speech_ends: dict[int, float] = {}
    error: str | None = None
    try:
        await session.create(
            {
                "client": "bench-talk",
                "modes": ["dry-run", "background", "drive"],
                "mode": "background",
                "displays": [],
                "platform": "windows",
                "capabilities": list(CLIENT_CAPABILITIES),
            }
        )
        await client.send_frame()
        await link.submit(
            json.dumps(
                {
                    "type": "wake.start",
                    "data": {"words": [WAKE_WORD], "talk_idle_s": scenario.idle_s},
                }
            )
        )
        await wait_until(
            lambda: any(e["type"] == "wake.state" and e["data"].get("on") is True for e in client.events),
            15.0,
            "wake.state on",
        )
        if any(e["type"] == "wake.state" and e["data"].get("on") is False for e in client.events):
            errs = [e["data"] for e in client.events if e["type"] == "wake.state" and e["data"].get("on") is False]
            raise RuntimeError(f"wake detector off: {errs}")

        for i, phrase in enumerate(scenario.phrases):
            pcm = wavs[phrase_key(phrase)][1]
            end_s = wavs[phrase_key(phrase)][3]
            if args.wake_event and phrase.wake:
                hit = wake.Detection(WAKE_WORD, "bench", 0.0, b"")
                session.wake_heard(hit)
            speech_end = await feeder.play_phrase(pcm, end_s)
            speech_ends[i] = speech_end
            gap = phrase_gap(phrase, args.fast)
            is_last = i == len(scenario.phrases) - 1

            if scenario.kind == "nothing":
                await feeder.silence_for(gap if not is_last else 0.3)
                continue
            if scenario.kind == "stop":
                await feeder.silence_for(args.timeout, until=lambda: stop_heard(client))
                continue

            if scenario.needs_talk and not client.talk_states and client.wake_detections:
                await feeder.silence_for(1.0, until=lambda: bool(client.talk_states))
            talk_supported = bool(client.talk_states)
            has_name_here = any(e.via == "name" and e.said_index == i for e in scenario.expected)
            if scenario.needs_talk and not talk_supported and not has_name_here:
                break  # older brain: follow-ups and later chain commands are not supported

            def pending(phrase_index: int = i, talk: bool = talk_supported) -> list[ExpectedCommand]:
                out = []
                for exp in scenario.expected:
                    if exp.said_index != phrase_index:
                        continue
                    if exp.via != "name" and not talk:
                        continue
                    if not any(line_matches(exp.key, c["line"]) for c in client.commands):
                        out.append(exp)
                return out

            if pending() or gap > 0 or not is_last:
                max_s = max(gap, args.timeout) if pending() else (gap if gap > 0 else 0.05)
                await _wait_settled(feeder, gap, pending, max_s)
            else:
                await feeder.silence_for(0.05)
    except Exception as exc:
        error = f"{type(exc).__name__}: {exc}"
    finally:
        try:
            await session.close()
        except Exception:
            pass
        await client.close_tasks()
        await link.close()

    observed = [{"line": c["line"], "t": c["t"]} for c in client.commands]
    talk_supported = bool(client.talk_states)
    result = grade_scenario(
        scenario,
        observed,
        speech_ends,
        talk_supported,
        len(client.confirm_requests),
        len(client.wake_detections),
        stop_heard(client),
    )
    result["scenarios_said"] = " / ".join(p.text for p in scenario.phrases)
    if error:
        result["ok"] = False
        result["error"] = error
    result["talk_states"] = [d for _, d in client.talk_states]
    result["wake_endeds"] = [d for _, d in client.wake_endeds]
    result["errors"] = [d for _, d in client.errors]
    return result


async def _wait_settled(feeder: RealtimeFeeder, gap: float, pending: Callable[[], list], max_s: float) -> None:
    """Feed silence until `gap` passed and nothing is pending, or max_s elapsed."""
    start = time.perf_counter()
    while True:
        elapsed = time.perf_counter() - start
        if elapsed >= gap and not pending():
            return
        if elapsed >= max_s:
            return
        await feeder.silence_chunk()


async def wait_until(predicate: Callable[[], bool], timeout: float, what: str) -> None:
    deadline = time.perf_counter() + timeout
    while time.perf_counter() < deadline:
        if predicate():
            return
        await asyncio.sleep(0.02)
    raise TimeoutError(f"timed out waiting for {what}")


# ------------------------------------------------------------------ main


async def run_all(scenarios: list[Scenario], args: argparse.Namespace) -> dict:
    import heffy
    from heffy import home
    from heffy.audio import wake
    from heffy.audio.stt import make_stt
    from heffy.safety import acting

    seen_home = home.home_dir()
    work = Path(tempfile.mkdtemp(prefix="heffy-bench-talk-"))
    # Never write into the real ~/.heffy: locks, settings, history and logs stay in the temp folder.
    acting.lock_path = lambda: work / "acting.lock"
    acting.legacy_lock_path = lambda: None
    home.migrate_legacy = lambda home=None: []
    models = Path(args.models).expanduser() if args.models else seen_home / "models"
    if not models.is_dir():
        raise RuntimeError(f"models folder not found: {models}")
    os.environ["HEFFY_MODELS_DIR"] = str(models)
    for key in [k for k in os.environ if k.endswith("_API_KEY")]:
        os.environ.pop(key, None)
    script_file = work / "fake-script.txt"
    script_file.write_text('done "ok"\n', encoding="utf-8")
    os.environ["HEFFY_FAKE_SCRIPT_FILE"] = str(script_file)
    os.environ["HEFFY_FAKE_TTFT_MS"] = "0"
    os.environ["HEFFY_FAKE_CHUNK_MS"] = "0"
    os.environ["HEFFY_FAKE_DECIDE_MS"] = "0"
    os.environ["HEFFY_FAKE_ANSWERS"] = json.dumps({"step_done": 0.0, "risk": 0.0, "needs_replan": 0.0})

    all_phrases = [p for s in scenarios for p in s.phrases]
    cache = Path(args.cache) if args.cache else Path(tempfile.gettempdir()) / "heffy-bench-talk-wavs"
    wavs = ensure_wavs(all_phrases, cache)

    cfg = make_config(work)
    warmup_t0 = time.perf_counter()
    stt = make_stt("parakeet:v3", cfg)
    first_pcm = wavs[phrase_key(all_phrases[0])][1]
    await stt.transcribe(first_pcm, RATE)
    stt_ms = (time.perf_counter() - warmup_t0) * 1000.0
    wake_ms = 0.0
    if not args.wake_event:
        t = time.perf_counter()
        wake.WakeDetector(WAKE_WORD, "normal")
        wake_ms = (time.perf_counter() - t) * 1000.0
    warmup_ms = (time.perf_counter() - warmup_t0) * 1000.0

    results = []
    try:
        for sc in scenarios:
            result = await run_scenario(sc, wavs, args, work)
            results.append(result)
            if not args.json:
                status = "ok" if result["ok"] else "FAIL"
                print(f"scenario {sc.sid}: {status}", flush=True)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    times = measured_times(results)
    report = {
        "brain": str(Path(heffy.__file__).parent),
        "fast": bool(args.fast),
        "name_measured": not bool(args.wake_event),
        "warmup_ms": round(warmup_ms, 1),
        "stt_warmup_ms": round(stt_ms, 1),
        "wake_warmup_ms": round(wake_ms, 1),
        "scenarios": results,
        "p50_ms": None if not times else round(pct(times, 0.5), 1),
        "p95_ms": None if not times else round(pct(times, 0.95), 1),
        "confirm_requests": sum(r["confirm_requests"] for r in results),
        "ok": all(r["ok"] for r in results),
    }
    return report


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--fast", action="store_true", help="shorten the silences of scenario 2 to 3 s")
    ap.add_argument("--json", action="store_true", help="print the report as JSON")
    ap.add_argument("--timeout", type=float, default=8.0, help="seconds to wait for a command after a phrase ends")
    ap.add_argument("--cache", default="", help="folder for the SAPI WAV cache")
    ap.add_argument("--models", default="", help="models folder (read-only), default ~/.heffy/models")
    ap.add_argument(
        "--wake-event", action="store_true", help="skip the detector and inject the wake; name not measured"
    )
    ap.add_argument("--scenario", choices=["all", *SCENARIO_BY_ID], default="all", help="run one scenario or all")
    args = ap.parse_args(argv)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    scenarios = list(SCENARIOS) if args.scenario == "all" else [SCENARIO_BY_ID[args.scenario]]
    try:
        report = asyncio.run(run_all(scenarios, args))
    except Exception as exc:
        print(f"bench_talk: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(result_table(report))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
