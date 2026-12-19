"""Wake word bench without a microphone (audio/wake.py).

    python scripts/wake_bench.py build <dir>      # synthesise and fetch the clips
    python scripts/wake_bench.py run <dir> <out.json> [--sens normal] [--jobs 8]

Everything is written under <dir> (keep it outside the repository and out of
the installer). Positives are synthesised with open Piper voices (and the
Windows SAPI voices when present), English and Russian, male and female, at
three speeds, then degraded the way a room and a capture path do it: quiet
(-35 dBFS), fan noise and music at several signal-to-noise ratios, 8 to 48 kHz
capture resampled to 24 kHz, the first 100 ms cut. Negatives: the Russian
speech benchmark clips of the voice work (or any folder of WAV files),
English read speech, and near-misses ("heavy", "happy", "кофе", "эфир").

Each condition is one continuous 24 kHz stream fed to one WakeDetector in
40 ms chunks, exactly like the app sends it: clips with room noise between
them, so the level gate, its floor and its stream resets run as they do live.
A detection counts for the clip it falls in (or within a second after it);
anything else is a false wake.

Needs the `local-stt` extra, piper-tts and scipy (bench only), and the wake
models (HEFFY_MODELS_DIR may point at a scratch folder).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import wave
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np

RATE = 24000
CHUNK = 960  # samples, 40 ms: what the app sends

# Open Piper voices (MIT code, voices under their own open licences), pinned.
PIPER = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/"
VOICES = {
    # name: (path in the repo, sha256 of the .onnx, language, sex)
    "ru_RU-irina-medium": (
        "ru/ru_RU/irina/medium/",
        "8ff38212d23da300bbe3705c645e6e5b9475f0bfde01558eb17813e22acaaaaa",
        "ru",
        "f",
    ),
    "ru_RU-denis-medium": (
        "ru/ru_RU/denis/medium/",
        "15fab56e11a097858ee115545d0f697fc2a316c41a291a5362349fb870411b0a",
        "ru",
        "m",
    ),
    "ru_RU-dmitri-medium": (
        "ru/ru_RU/dmitri/medium/",
        "f073356ebc4bd0f80c5af58df2953a5988bd5bdab1eb38635ce960b071fbefcb",
        "ru",
        "m",
    ),
    "ru_RU-ruslan-medium": (
        "ru/ru_RU/ruslan/medium/",
        "72a5f88e0b20928064eb45d88e1daa21f8af62d18613580d32cbb4aed48dcf7f",
        "ru",
        "m",
    ),
    "en_US-lessac-medium": (
        "en/en_US/lessac/medium/",
        "5efe09e69902187827af646e1a6e9d269dee769f9877d17b16b1b46eeaaf019f",
        "en",
        "f",
    ),
    "en_US-amy-medium": (
        "en/en_US/amy/medium/",
        "b3a6e47b57b8c7fbe6a0ce2518161a50f59a9cdd8a50835c02cb02bdd6206c18",
        "en",
        "f",
    ),
    "en_US-hfc_female-medium": (
        "en/en_US/hfc_female/medium/",
        "914c473788fc1fa8b63ace1cdcdb44588f4ae523d3ab37df1536616835a140b7",
        "en",
        "f",
    ),
    "en_GB-jenny_dioco-medium": (
        "en/en_GB/jenny_dioco/medium/",
        "469c630d209e139dd392a66bf4abde4ab86390a0269c1e47b4e5d7ce81526b01",
        "en",
        "f",
    ),
    "en_US-joe-medium": (
        "en/en_US/joe/medium/",
        "58afce0321b8d9c46d7cdf9c16500cc55a793b4220212dba6b70fb788b3baf06",
        "en",
        "m",
    ),
    "en_GB-alan-medium": (
        "en/en_GB/alan/medium/",
        "0a309668932205e762801f1efc2736cd4b0120329622adf62be09e56339d3330",
        "en",
        "m",
    ),
}
# Test-only English read speech (LibriSpeech dummy split, CC BY 4.0), pinned.
LIBRI = (
    "https://huggingface.co/datasets/hf-internal-testing/librispeech_asr_dummy/resolve/"
    "5be91486e11a2d616f4ec5db8d3fd248585ac07a/clean/validation-00000-of-00001.parquet"
)

# A Russian speaker says the name roughly «хэфи» / «хеффи» / «хэффи».
LIBRI_SHA = "4e69a06fa5edc90921e5e7e39a7084881f8b3ed9c805c574f4f39c6fde27c603"

RU_POS = ["Хэффи.", "Хэфи.", "Хеффи.", "Хэффи, открой блокнот.", "Хэфи, какая сегодня погода?", "Хеффи, включи музыку."]
EN_POS = ["Heffy.", "Heffy, open Notepad.", "Hey Heffy, what time is it?"]
SPEEDS = (0.8, 1.0, 1.25)  # Piper length scale: fast, normal, slow
SAPI_RATES = (2, 0, -2)
RU_NEAR = [
    "Кофе.",
    "Эфир.",
    "Хэппи.",
    "Хиппи.",
    "Кефир.",
    "Хеви-метал.",
    "Чашка кофе, пожалуйста.",
    "Мы в прямом эфире.",
    "Хэппи бёздей!",
    "Хочу кефир.",
    "Хвост.",
    "Эффект.",
    "Хобби.",
    "Шеф.",
]
EN_NEAR = [
    "Heavy.",
    "Happy.",
    "Hey.",
    "Hefty.",
    "Jeffy.",
    "Taffy.",
    "Heavy metal is loud.",
    "Happy birthday!",
    "Hey there.",
    "A hefty fee.",
    "Coffee, please.",
    "Hi Fi.",
    "Hello, Effie.",
    "Have fun.",
]
CONDITIONS = {
    # name: (speech dBFS, noise kind, SNR dB, capture rate, cut ms)
    "clean": (-26, "room", None, 48000, 0),
    "quiet": (-35, "room", None, 48000, 0),
    "fan20": (-26, "fan", 20, 48000, 0),
    "fan10": (-26, "fan", 10, 48000, 0),
    "fan5": (-26, "fan", 5, 48000, 0),
    "music15": (-26, "music", 15, 48000, 0),
    "music5": (-26, "music", 5, 48000, 0),
    "cap8k": (-26, "room", None, 8000, 0),
    "cap16k": (-26, "room", None, 16000, 0),
    "cap44k": (-26, "room", None, 44100, 0),
    "cut100": (-26, "room", None, 48000, 100),
    "quiet_fan20_cut100": (-35, "fan", 20, 16000, 100),
}
MILD = ("clean", "quiet", "fan20", "music15", "cap8k", "cap16k", "cap44k", "cut100")


# ---------------------------------------------------------------- build


def _sha(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def _fetch(url: str, path: Path, sha: str | None = None) -> None:
    import httpx

    if path.is_file() and (sha is None or _sha(path) == sha):
        return
    with httpx.Client(follow_redirects=True, timeout=180) as c:
        r = c.get(url)
        r.raise_for_status()
        path.write_bytes(r.content)
    if sha and _sha(path) != sha:
        path.unlink()
        raise SystemExit(f"{path.name}: not the pinned file")


def build(root: Path) -> None:
    from piper import PiperVoice, SynthesisConfig

    vdir, cdir = root / "voices", root / "clips"
    vdir.mkdir(parents=True, exist_ok=True)
    cdir.mkdir(parents=True, exist_ok=True)
    items = []
    for name, (sub, sha, lang, sex) in VOICES.items():
        _fetch(PIPER + sub + name + ".onnx", vdir / f"{name}.onnx", sha)
        _fetch(PIPER + sub + name + ".onnx.json", vdir / f"{name}.onnx.json")
        voice = PiperVoice.load(str(vdir / f"{name}.onnx"))
        for kind, texts in (
            ("pos", RU_POS if lang == "ru" else EN_POS),
            ("near", RU_NEAR if lang == "ru" else EN_NEAR),
        ):
            for ti, text in enumerate(texts):
                for speed in SPEEDS if kind == "pos" else (1.0,):
                    out = cdir / f"{kind}-{name}-{ti}-{speed}.wav"
                    if not out.is_file():
                        with wave.open(str(out), "wb") as w:
                            voice.synthesize_wav(text, w, syn_config=SynthesisConfig(length_scale=speed))
                    items.append(
                        {"file": out.name, "kind": kind, "lang": lang, "voice": name, "sex": sex, "text": text}
                    )
    items += _sapi(cdir)
    items += _silero(root, cdir)
    (root / "clips.json").write_text(json.dumps(items, ensure_ascii=False, indent=1), encoding="utf-8")
    _fetch(LIBRI, root / "librispeech_dummy.parquet", LIBRI_SHA)
    print(len(items), "clips")


# Silero v4 Russian (five speakers, CC BY-NC-SA 4.0: test audio only, never
# shipped), pinned. Needs torch (bench only). "+" marks the stressed vowel:
# Russian speakers stress the first syllable of the name.
SILERO = (
    "https://models.silero.ai/models/tts/ru/v4_ru.pt",
    "896ab96347d5bd781ab97959d4fd6885620e5aab52405d3445626eb7c1414b00",
)
SILERO_SPEAKERS = {"aidar": "m", "eugene": "m", "baya": "f", "kseniya": "f", "xenia": "f"}
SILERO_RATES = ("fast", "medium", "slow")


def _stressed(text: str) -> str:
    return (
        text.replace("Хэффи", "Х+эффи").replace("Хэфи", "Х+эфи").replace("Хеффи", "Х+еффи").replace("Хэппи", "Х+эппи")
    )


def _silero(root: Path, cdir: Path) -> list[dict]:
    try:
        import torch
    except ImportError:
        print("Silero voices skipped: no torch")
        return []
    path = root / "voices" / "silero_v4_ru.pt"
    _fetch(SILERO[0], path, SILERO[1])
    model = torch.package.PackageImporter(str(path)).load_pickle("tts_models", "model")
    items = []
    for speaker, sex in SILERO_SPEAKERS.items():
        for kind, texts in (("pos", RU_POS), ("near", RU_NEAR)):
            for ti, text in enumerate(texts):
                for rate in SILERO_RATES if kind == "pos" else ("medium",):
                    out = cdir / f"{kind}-silero_{speaker}-{ti}-{rate}.wav"
                    if not out.is_file():
                        ssml = f'<speak><prosody rate="{rate}">{_stressed(text)}</prosody></speak>'
                        a = model.apply_tts(ssml_text=ssml, speaker=speaker, sample_rate=24000)
                        x = (np.clip(a.numpy(), -1, 1) * 32767).astype(np.int16)
                        with wave.open(str(out), "wb") as w:
                            w.setnchannels(1)
                            w.setsampwidth(2)
                            w.setframerate(24000)
                            w.writeframes(x.tobytes())
                    items.append(
                        {
                            "file": out.name,
                            "kind": kind,
                            "lang": "ru",
                            "voice": "silero_" + speaker,
                            "sex": sex,
                            "text": text,
                        }
                    )
    return items


SAPI_PS = r"""
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Speech
$jobs = Get-Content -Raw -Encoding utf8 $args[0] | ConvertFrom-Json
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
$fmt = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(22050, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
foreach ($j in $jobs) {
  $s.SelectVoice($j.voice); $s.Rate = $j.rate
  $s.SetOutputToWaveFile($j.out, $fmt); $s.Speak($j.text); $s.SetOutputToNull()
}
"""


def _sapi(cdir: Path) -> list[dict]:
    """Windows' own voices, written to files (nothing is played)."""
    if sys.platform != "win32":
        return []
    want = {
        "Microsoft Irina Desktop": ("ru", "f"),
        "Microsoft David Desktop": ("en", "m"),
        "Microsoft Zira Desktop": ("en", "f"),
    }
    jobs, items = [], []
    for voice, (lang, sex) in want.items():
        tag = voice.split()[1].lower()
        for kind, texts in (
            ("pos", RU_POS if lang == "ru" else EN_POS),
            ("near", RU_NEAR if lang == "ru" else EN_NEAR),
        ):
            for ti, text in enumerate(texts):
                for rate in SAPI_RATES if kind == "pos" else (0,):
                    out = cdir / f"{kind}-sapi_{tag}-{ti}-{rate}.wav"
                    if not out.is_file():
                        jobs.append({"voice": voice, "rate": rate, "out": str(out), "text": text})
                    items.append(
                        {"file": out.name, "kind": kind, "lang": lang, "voice": "sapi_" + tag, "sex": sex, "text": text}
                    )
    if jobs:
        jf, ps = cdir.parent / "sapi_jobs.json", cdir.parent / "sapi.ps1"
        jf.write_text(json.dumps(jobs, ensure_ascii=False), encoding="utf-8")
        ps.write_text(SAPI_PS, encoding="utf-8")
        r = subprocess.run(
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(ps), str(jf)],
            capture_output=True,
            text=True,
        )
        if r.returncode:
            print("SAPI voices skipped:", (r.stderr or "")[-300:])
            return [i for i in items if (cdir / i["file"]).is_file()]
    return items


# ---------------------------------------------------------------- audio


def _read(path: Path) -> tuple[np.ndarray, int]:
    with wave.open(str(path), "rb") as w:
        x = np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768
        if w.getnchannels() > 1:
            x = x.reshape(-1, w.getnchannels())[:, 0]
        return x, w.getframerate()


def _resample(x: np.ndarray, src: int, dst: int) -> np.ndarray:
    from math import gcd

    from scipy.signal import resample_poly

    if src == dst:
        return x
    g = gcd(src, dst)
    return resample_poly(x, dst // g, src // g).astype(np.float32)


def _rms_db(x: np.ndarray) -> float:
    # Speech level over its active part, like a level meter would read it.
    frames = x[: len(x) // 480 * 480].reshape(-1, 480)
    e = np.sqrt(np.mean(frames**2, axis=1) + 1e-12)
    active = e[e > e.max() * 0.1] if len(e) else e
    return 20 * np.log10(float(np.sqrt(np.mean(active**2))) + 1e-12)


def _noise(kind: str, n: int, rng: np.random.Generator) -> np.ndarray:
    t = np.arange(n) / RATE
    if kind == "fan":
        # Broadband, low-heavy (brown-ish) noise with the blade tone and its hum.
        w = rng.standard_normal(n)
        spec = np.fft.rfft(w)
        f = np.fft.rfftfreq(n, 1 / RATE)
        spec /= np.maximum(f, 40) ** 0.8
        x = np.fft.irfft(spec, n)
        x += 0.15 * x.std() * (np.sin(2 * np.pi * 117 * t) + 0.5 * np.sin(2 * np.pi * 234 * t))
    elif kind == "music":
        # Chords of harmonic tones, a bass line and a noisy beat: speech-band energy that is not speech.
        x = np.zeros(n)
        beat = int(0.5 * RATE)
        notes = [220.0, 261.6, 329.6, 392.0, 293.7, 349.2, 440.0, 196.0]
        for i, s in enumerate(range(0, n, beat)):
            e = min(n, s + beat)
            tt = t[s:e] - t[s]
            env = np.exp(-3 * tt)
            for k, base in enumerate((notes[i % 8], notes[(i + 2) % 8], notes[(i + 4) % 8] / 2)):
                for h in (1, 2, 3):
                    x[s:e] += env * np.sin(2 * np.pi * base * h * tt + k) / h
            x[s : s + 1200] += rng.standard_normal(min(1200, e - s)) * 0.6 * np.exp(-np.arange(min(1200, e - s)) / 300)
    else:  # a quiet room: faint broadband noise
        x = rng.standard_normal(n)
    return (x / (x.std() + 1e-12)).astype(np.float32)


def _place(clip: np.ndarray, db: float) -> np.ndarray:
    return clip * (10 ** ((db - _rms_db(clip)) / 20))


def stream(clips: list[np.ndarray], cond: str, seed: int, gap_s: float = 3.5):
    """One continuous 24 kHz stream: room noise, a clip, noise, a clip...
    Returns the stream and each clip's (start, end) in seconds."""
    speech_db, kind, snr, cap, cut = CONDITIONS[cond]
    rng = np.random.default_rng(seed)
    parts, spans, pos = [], [], 0
    lead = int(3.0 * RATE)
    parts.append(np.zeros(lead, np.float32))
    pos = lead
    for c in clips:
        c = _place(c, speech_db)
        if cut:
            c = c[int(cut / 1000 * RATE) :]
        parts.append(c)
        spans.append((pos / RATE, (pos + len(c)) / RATE))
        pos += len(c)
        g = int(gap_s * RATE)
        parts.append(np.zeros(g, np.float32))
        pos += g
    x = np.concatenate(parts)
    noise_db = speech_db - snr if snr is not None else -66.0
    x = x + _noise(kind, len(x), rng) * (10 ** (noise_db / 20))
    # The capture path: the device rate, then Windows' (or the app's) conversion to 24 kHz.
    if cap != 48000:
        x = _resample(_resample(x, RATE, cap), cap, RATE)
    x = np.clip(x, -1, 1)
    return (x * 32767).astype(np.int16), spans


# ---------------------------------------------------------------- run


def _feed(pcm: np.ndarray, sens: str, word: str) -> tuple[list[tuple[float, str]], dict]:
    from heffy.audio import wake

    if os.environ.get("WAKE_BENCH_LINES"):
        # Experiments: the keyword lines (and thresholds) come from a file
        # {"en": [[tokens, boost, threshold], ...], "ru": [...]} instead of spell().
        spec = json.loads(Path(os.environ["WAKE_BENCH_LINES"]).read_text(encoding="utf-8"))
        wake.keywords = lambda spelling, sensitivity, scale=1.0: {
            k: "/".join(f"{t} :{b} #{round(th * scale, 4)} @W" for t, b, th in v) for k, v in spec.items() if v
        }
    for k, v in json.loads(os.environ.get("WAKE_BENCH_SET", "{}")).items():
        setattr(wake, k, v)  # experiments: gate constants
    probe = os.environ.get("WAKE_BENCH_PROBE", "1") == "1"
    try:
        det = wake.WakeDetector(word, sens, probe=probe)
    except TypeError:  # an older detector (the "before" runs) has no probe streams
        det = wake.WakeDetector(word, sens)
    hits = []
    raw = pcm.tobytes()
    for i in range(0, len(raw), CHUNK * 2):
        d = det.feed(raw[i : i + CHUNK * 2])
        if d is not None:
            hits.append((round(d.at, 2), d.model))
    stats = getattr(det, "stats", None)
    return hits, (stats() if callable(stats) else {})


def _job(args) -> dict:
    name, cond, files, root, sens, word, seed = args
    clips = [_resample(x, sr, RATE) for x, sr in (_read(Path(root) / "clips" / f) for f in files)]
    pcm, spans = stream(clips, cond, seed)
    hits, stats = _feed(pcm, sens, word)
    heard = [None] * len(spans)
    stray = []
    for at, model in hits:
        for i, (a, b) in enumerate(spans):
            if a <= at <= b + 1.0:
                heard[i] = heard[i] or model
                break
        else:
            stray.append(at)
    return {
        "name": name,
        "cond": cond,
        "files": files,
        "heard": heard,
        "stray": stray,
        "seconds": len(pcm) / RATE,
        "speech_s": sum(b - a for a, b in spans),
        "stats": stats,
    }


def _decode_any(b: bytes) -> tuple[np.ndarray, int]:
    import soundfile as sf  # bench only

    import io

    x, sr = sf.read(io.BytesIO(b), dtype="float32")
    if x.ndim > 1:
        x = x[:, 0]
    return x, sr


def load_negatives(
    root: Path, ru_dir: Path | None, extra_parquets: list[Path], max_extra_s: float
) -> list[tuple[str, np.ndarray]]:
    import pyarrow.parquet as pq

    out: list[tuple[str, np.ndarray]] = []
    if ru_dir and ru_dir.is_dir():
        for p in sorted(ru_dir.glob("*.wav")):
            x, sr = _read(p)
            out.append(("ru155", _resample(x, sr, RATE)))
    lib = root / "librispeech_dummy.parquet"
    if lib.is_file():
        for row in pq.read_table(lib).to_pylist():
            x, sr = _decode_any(row["audio"]["bytes"])
            out.append(("en_libri", _resample(x, sr, RATE)))
    for pqf in extra_parquets:
        total = 0.0
        for row in pq.read_table(pqf, columns=["audio"]).to_pylist():
            x, sr = _decode_any(row["audio"]["bytes"])
            out.append((pqf.stem, _resample(x, sr, RATE)))
            total += len(x) / sr
            if total >= max_extra_s:
                break
    return out


def _neg_job(args) -> dict:
    tag, arrays, sens, word, seed = args
    # Real speech recordings carry their own room: just a quiet floor between them.
    gap = np.zeros(int(0.6 * RATE), np.float32)
    parts = []
    for x in arrays:
        parts += [x * (10 ** ((-26 - _rms_db(x)) / 20)), gap]
    x = np.concatenate(parts)
    rng = np.random.default_rng(seed)
    x = np.clip(x + rng.standard_normal(len(x)).astype(np.float32) * 10 ** (-66 / 20), -1, 1)
    pcm = (x * 32767).astype(np.int16)
    hits, stats = _feed(pcm, sens, word)
    return {"tag": tag, "seconds": len(pcm) / RATE, "false": len(hits), "at": hits, "stats": stats}


def run(
    root: Path,
    out: Path,
    sens: str,
    jobs: int,
    word: str,
    ru_dir: Path | None,
    extra: list[Path],
    extra_s: float,
    conds: list[str],
) -> None:
    items = json.loads((root / "clips.json").read_text(encoding="utf-8"))
    tasks = []
    seed = 0
    for cond in conds:
        for kind in ("pos", "near"):
            if kind == "near" and cond != "clean":
                continue
            for lang in ("ru", "en"):
                files = [i["file"] for i in items if i["kind"] == kind and i["lang"] == lang]
                # Several streams per condition: they run in parallel.
                for k in range(0, len(files), 30):
                    seed += 1
                    tasks.append((f"{kind}-{lang}", cond, files[k : k + 30], str(root), sens, word, seed))
    negs = load_negatives(root, ru_dir, extra, extra_s)
    neg_tasks = []
    by_tag: dict[str, list[np.ndarray]] = {}
    for tag, x in negs:
        by_tag.setdefault(tag, []).append(x)
    for tag, arrays in by_tag.items():
        for k in range(0, len(arrays), 40):
            seed += 1
            neg_tasks.append((tag, arrays[k : k + 40], sens, word, seed))
    with ProcessPoolExecutor(jobs) as ex:
        pos = list(ex.map(_job, tasks))
        neg = list(ex.map(_neg_job, neg_tasks))
    out.write_text(
        json.dumps({"sens": sens, "word": word, "pos": pos, "neg": neg}, ensure_ascii=False), encoding="utf-8"
    )
    summary(out)


def summary(path: Path) -> dict:
    r = json.loads(path.read_text(encoding="utf-8"))
    table: dict[tuple[str, str], list[int]] = {}
    for p in r["pos"]:
        key = (p["name"], p["cond"])
        t = table.setdefault(key, [0, 0, 0])
        t[0] += sum(1 for h in p["heard"] if h)
        t[1] += len(p["heard"])
        t[2] += len(p["stray"])
    lines = [f"sensitivity {r['sens']}"]
    for (name, cond), (h, n, s) in sorted(table.items()):
        lines.append(f"  {name:8} {cond:20} {h:3}/{n:<3}" + (f"  stray {s}" if s else ""))
    negs: dict[str, list[float]] = {}
    for n in r["neg"]:
        t = negs.setdefault(n["tag"], [0.0, 0])
        t[0] += n["seconds"]
        t[1] += n["false"]
    for tag, (sec, f) in negs.items():
        lines.append(f"  neg {tag:22} {f:3} false in {sec / 60:6.1f} min = {f / (sec / 3600):5.2f}/h")
    print("\n".join(lines))
    return {"table": table, "negs": negs}


def main() -> None:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build")
    b.add_argument("dir", type=Path)
    r = sub.add_parser("run")
    r.add_argument("dir", type=Path)
    r.add_argument("out", type=Path)
    r.add_argument("--sens", default="normal")
    r.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) - 2))
    r.add_argument("--word", default="Heffy")
    r.add_argument("--ru-negatives", type=Path, default=None, help="folder of Russian speech WAVs (the 155 clips)")
    r.add_argument("--extra-negatives", type=Path, nargs="*", default=[], help="parquet files of speech (audio column)")
    r.add_argument("--extra-seconds", type=float, default=1800.0)
    r.add_argument("--conds", nargs="*", default=list(CONDITIONS))
    s = sub.add_parser("summary")
    s.add_argument("out", type=Path)
    a = ap.parse_args()
    if a.cmd == "build":
        build(a.dir)
    elif a.cmd == "run":
        run(a.dir, a.out, a.sens, a.jobs, a.word, a.ru_negatives, a.extra_negatives, a.extra_seconds, a.conds)
    else:
        summary(a.out)


if __name__ == "__main__":
    main()
