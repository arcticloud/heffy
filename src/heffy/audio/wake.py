"""Wake word: the assistant's name, heard on this computer.

While wake listening is on (`wake.start`), the app streams the microphone.
Until the name is heard, that audio goes to `WakeDetector` and stays on this
computer: no early transcription, no cloud service, nothing written to disk.
The detector keeps at most `RING_S` of it in memory, only so the first words
said right after the name are not lost; everything older is overwritten as it
arrives. A sound that only comes close to the name is shown to the speech
model that runs on this computer, too, when there is one (`near_miss`,
`says_name`), and is forgotten at once if that was not the name.

Engine: sherpa-onnx keyword spotting (Apache-2.0), two small streaming
transducers run by its own ONNX Runtime on one CPU thread:

  en  k2-fsa zipformer KWS zh-en 3M (Apache-2.0). English phones (ARPAbet):
      the name is spelled from the CMU-style dictionary shipped with the
      model, or by letter rules for a made-up name.
  ru  Vosk small streaming zipformer for Russian (Apache-2.0). Russian
      SentencePiece pieces: a Latin name is transliterated ("Heffy" is
      "хеффи"), a Cyrillic one is used as it is.

Keywords are text, so a new name needs no training and no restart: the next
stream listens for it. An energy gate keeps both models idle while the room
is quiet, which is where idle CPU stays near zero.

Measured with scripts/wake_bench.py (no microphone: open TTS voices, each
phrase inside a continuous stream with room noise between phrases). Russian
accent = Silero v4_ru (5 voices) and SAPI Irina, 108 clips per condition;
"mild" = -35 dBFS, fan at 20 dB SNR, music at 15 dB, 16 and 44.1 kHz capture.
At "normal":
  RU accent  clean 102/108, mild 474/540, fan 10 / music 5 dB 136/216,
             8 kHz capture 69/108
  English    clean 50/72 (Piper and SAPI voices)
  false      0 in 2.6 h of Russian and English speech (155 voice-bench
             clips, LibriSpeech, Golos far-field and crowd, Podlodka);
             7 of 252 near-misses ("Jeffy", "Heavy", "Hefty", "Hey there")
  CPU        0.10 % of one core in a quiet room, 16 % while people talk
             (10 % without the probe streams)
"low": 94/108 clean, 446/540 mild; "high": 102/108, 475/540, English 54/72;
both with the same near-misses. Before (boost 2.5, no hard-e or pinyin
spellings) "normal" heard 73/108 clean and 387/540 mild with 11
near-misses: the boost crowded the right path out of the 4-path beam.
Piper's Russian voices say [k] for [x] ("ку би" for "Хобби") and are heard 9/72 at best.

Models are fetched once with `heffy wake-model install` (Settings > Voice
does the same), pinned and checked against the SHA-256 below, into the same
folder as the speech models (local_speech.models_root()).
"""

from __future__ import annotations

import hashlib
import importlib.metadata
import os
import re
import struct
import tarfile
import tempfile
import threading
import unicodedata
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from dataclasses import dataclass, field
from functools import partial
from pathlib import Path
from typing import Callable, Iterable

import httpx

from .. import net
from ..home import mkdir_private
from ..spelling import distance
from .local_speech import CHUNK, LocalSpeechError, download_problem, models_root, python_supported

RATE = 24000  # what the clients stream (media kind 2)
RING_S = 1.5  # the most audio kept before the name is heard
PREFIX_S = 0.5  # of that ring, what a request starts with (words said right after the name)
GATE_MIN_DB = -52.0  # quieter than this never wakes the models
GATE_MARGIN_DB = 7.0  # above the room's noise floor
FLOOR_S = 4.0  # the floor is learned from this much of the latest audio
FLOOR_PERCENTILE = 0.1  # its quiet end: pauses between words count, speech does not
GATE_PREROLL_S = 0.5  # fed to the models when the gate opens
GATE_HANGOVER_S = 1.2  # how long the gate stays open after the last loud chunk
GATE_RESET_S = 3.0  # closed this long: the next opening starts fresh streams
DECODE_S = 0.1  # feed the models in 100 ms pieces
# The probe streams listen for more than the name: with a higher boost, and also for a name whose breathy first letter is
# swallowed ("Effi", the way French, Italian, Spanish and Portuguese speakers say "Heffy"). That is too much to wake up
# for ("эфир" is close, too), so they only propose a sound for a second look. Measured on 561 clips of 44 synthetic voices
# in 16 languages: the detector alone heard 376 names, with a second look it is 511. In 54 minutes of Russian, English and
# French speech the probes stopped 13 times, and each time the second look said no.
NEAR_TUNING = {"en": (0.02, 2.0), "ru": (0.03, 2.0)}
NEAR_BACK_S = 1.0  # a second look starts this long before the match: the whole name is in it
NEAR_LOOKS_S = (0.25, 0.8)  # and ends this long after it; the later one hears more of what follows
HOLD_S = 5.0  # the most audio kept meanwhile (else RING_S): what follows the name is said already
# S24 (GLM W3): two letters ("ok", "да") and the everyday words below come up
# in ordinary speech and video all the time, so a name made only of them would
# wake Heffy all the time. The app (contracts.rs) and the panel (app.js) carry
# the same minimum and the same list; tests/test_wake.py keeps them equal.
MIN_LETTERS, MAX_LETTERS = 3, 20
COMMON_WORDS = frozenset(
    # English
    "hey hello hiya yes yeah yep yup nope okay alright sure fine good great cool right well "
    "stop wait cancel please thanks sorry what why who how where when the and you your "
    "this that then there here now just like really maybe not but for all one two "
    # Russian
    "нет вот так это как что где кто там тут уже еще ещё привет пока окей ага угу стоп алло "
    "слушай спасибо пожалуйста давай ладно хорошо понятно короче блин мне меня тебя его она "
    "они надо можно нужно сейчас потом тоже просто очень здесь извини".split()
)
EVERYDAY = "That word comes up in everyday speech, so Heffy would wake all the time. Pick a name people rarely say."
SENSITIVITIES = ("low", "normal", "high")
# (threshold, boosting score) per model and sensitivity; tuned on the bench
# (the numbers above). Higher threshold: harder to trigger.
TUNING = {
    "en": {"low": (0.25, 1.0), "normal": (0.12, 1.0), "high": (0.06, 1.0)},
    "ru": {"low": (0.25, 1.0), "normal": (0.15, 1.0), "high": (0.08, 1.0)},
}

NO_RUNTIME = (
    "Wake word listening needs sherpa-onnx, which is not part of this brain. The Heffy installer for "
    'Windows includes it; for a source install with Python 3.12 or 3.13 run: pip install -e ".[local-stt]"'
)


class WakeError(LocalSpeechError):
    """The wake word cannot listen. The message is for the user."""


@dataclass(frozen=True)
class WakeModel:
    folder: str
    files: dict[str, tuple[str, int, str]]  # saved name: (name at the source, bytes, sha256)
    encoder: str
    decoder: str
    joiner: str
    # Where the files come from: a Hugging Face repo pinned to a revision, or
    # a release archive pinned by its own SHA-256 (the files inside are then
    # checked one by one too).
    repo: str = ""
    revision: str = ""
    archive: tuple[str, int, str] | None = None  # (url, bytes, sha256)
    extra: tuple[str, ...] = field(default=())  # files kept that are not model graphs


EN_ARCHIVE_DIR = "sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20/"
MODELS = {
    "en": WakeModel(
        "wake-kws-zipformer-zh-en-3m",
        {
            "encoder.int8.onnx": (
                EN_ARCHIVE_DIR + "encoder-epoch-13-avg-2-chunk-16-left-64.int8.onnx",
                4599656,
                "408bbd740838c42d5bf6d1c5b80b3c88b616c7860b92d980328b5b068c76ae48",
            ),
            "decoder.onnx": (
                EN_ARCHIVE_DIR + "decoder-epoch-13-avg-2-chunk-16-left-64.onnx",
                759829,
                "63a22dd60f40fff082ac3e09afa507f6787da36df76ded2fbe145fa233e22c21",
            ),
            "joiner.int8.onnx": (
                EN_ARCHIVE_DIR + "joiner-epoch-13-avg-2-chunk-16-left-64.int8.onnx",
                86629,
                "190d4067b4cc20b72a42a1916e69d92052000fb7051a427ebb1bc72a69207dc1",
            ),
            "tokens.txt": (
                EN_ARCHIVE_DIR + "tokens.txt",
                1928,
                "2d3f32311f9b692b964da3c90e830258d3e78e013cb0c992dbfb15cd5a1a71b0",
            ),
            "en.phone": (
                EN_ARCHIVE_DIR + "en.phone",
                3330061,
                "f7000ec3a90544c0c7c16090d8951779c2b322e14dad5006290f498567d439ea",
            ),
        },
        "encoder.int8.onnx",
        "decoder.onnx",
        "joiner.int8.onnx",
        archive=(
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/"
            "sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20.tar.bz2",
            32885699,
            "68447f4fbc67e70eee3a93961f36e81e98f47aef73ce7e7ca00885c6cd3616a6",
        ),
        extra=("en.phone",),
    ),
    "ru": WakeModel(
        "wake-zipformer-small-ru",
        {
            "encoder.int8.onnx": (
                "encoder.int8.onnx",
                26214060,
                "e0db705e94ec35d803b1df4f40cda23d064e1142977c80ab288430b109777a9d",
            ),
            "decoder.onnx": (
                "decoder.onnx",
                2093080,
                "89b3088a9e20e1ef7f2e85ce1a3478afe6a9c4ac57369cabcc4beb8e95328ea0",
            ),
            "joiner.int8.onnx": (
                "joiner.int8.onnx",
                259417,
                "b55784b071ab7512eab4c7c44e4f5478284ef33c83562cc6a249b972515a31e5",
            ),
            "tokens.txt": ("tokens.txt", 6388, "93bbbc0bae6b78c0bbb743d4aa9fded3bb5ff3aac5f0200e3a769a5a05e0fdf6"),
            "bpe.model": ("bpe.model", 246184, "c7a756aeb3550417d6b2ed3efde9a7aa3eea54787d4eac011e9cce6090c9c64a"),
        },
        "encoder.int8.onnx",
        "decoder.onnx",
        "joiner.int8.onnx",
        repo="csukuangfj/sherpa-onnx-streaming-zipformer-small-ru-vosk-int8-2025-08-16",
        revision="31fa603e4f31279c6e1f7600fed13dc4312663ab",
        extra=("bpe.model",),
    ),
}
DOWNLOAD_BYTES = sum(m.archive[1] if m.archive else sum(s for _, s, _ in m.files.values()) for m in MODELS.values())


# ---------------------------------------------------------------- the files


def model_dir(key: str) -> Path:
    return models_root() / MODELS[key].folder


def runtime_available() -> bool:
    """sherpa-onnx is installed (the `local-stt` extra). pip and uv write
    INSTALLER after a package's files, so an interrupted install does not count."""
    try:
        return all(importlib.metadata.distribution(d).read_text("INSTALLER") for d in ("sherpa-onnx", "numpy"))
    except importlib.metadata.PackageNotFoundError:
        return False


def installed(key: str | None = None) -> bool:
    """Sizes only, for a quick status: the hashes are checked when the files
    are written and again when a detector starts (verify)."""
    keys = [key] if key else list(MODELS)
    return all(
        (model_dir(k) / n).is_file() and (model_dir(k) / n).stat().st_size == size
        for k in keys
        for n, (_, size, _) in MODELS[k].files.items()
    )


def intact(key: str) -> bool:
    """Every file of model `key` is on disk with its pinned SHA-256."""
    for name, (_, size, sha) in MODELS[key].files.items():
        path = model_dir(key) / name
        try:
            if path.stat().st_size != size:
                return False
            digest = hashlib.sha256()
            with open(path, "rb") as f:
                for chunk in iter(partial(f.read, 1 << 20), b""):
                    digest.update(chunk)
        except OSError:
            return False
        if digest.hexdigest() != sha:
            return False
    return True


DAMAGED = (
    "The wake word model on this PC is not the one Heffy downloaded (changed or damaged), so it counts as not "
    "downloaded. Download it again in Settings > Voice."
)


def verify(keys: Iterable[str] | None = None) -> None:
    """Recheck the pins on each detector start, including retries after
    partial initialization. The dictionary can be reopened even when the
    corresponding native spotter is already in memory."""
    for key in keys or MODELS:
        if not intact(key):
            raise WakeError(DAMAGED)


def problem() -> str | None:
    """Why the wake word cannot listen now and what to do about it, or None."""
    if not python_supported() or not runtime_available():
        return NO_RUNTIME
    if not installed():
        return (
            f"The wake word model ({DOWNLOAD_BYTES / 1e6:.0f} MB) is not downloaded. Download it in Settings > Voice."
        )
    return None


def _save(chunks: Iterable[bytes], target: Path, size: int, sha: str, progress: Callable[[int], None]) -> bool:
    """Write `target` only when the bytes are exactly `size` long and hash to `sha`."""
    digest, got = hashlib.sha256(), 0
    fd, temp_path = tempfile.mkstemp(prefix=f"{target.name}.", suffix=".part", dir=target.parent)
    part = Path(temp_path)
    try:
        with os.fdopen(fd, "wb") as f:
            for chunk in chunks:
                got += len(chunk)
                if got > size:
                    return False
                f.write(chunk)
                digest.update(chunk)
                progress(len(chunk))
        if got != size or digest.hexdigest() != sha:
            return False
        part.replace(target)
        return True
    finally:
        part.unlink(missing_ok=True)


def install(progress: Callable[[float], None] = lambda _: None, *, http: httpx.Client | None = None) -> None:
    """Download both models. A file appears under its name only after its
    hash matched, so a stopped download never looks installed."""
    total, done = DOWNLOAD_BYTES, 0

    def step(n: int) -> None:
        nonlocal done
        done += n
        progress(min(1.0, done / total))

    # Like every provider connection (S7a): no proxy or roots from the
    # environment, certifi only, no key log.
    client = http or net.sync_client("https://huggingface.co", follow_redirects=True, timeout=httpx.Timeout(30.0))
    try:
        for key, m in MODELS.items():
            folder = model_dir(key)
            try:
                mkdir_private(folder, mode=0o777)
            except OSError as exc:
                raise WakeError(f"Cannot create the wake word folder: {exc.strerror or exc}") from exc
            if intact(key):  # S23: a file with the wrong bytes is fetched again
                step(m.archive[1] if m.archive else sum(s for _, s, _ in m.files.values()))
                continue
            try:
                if m.archive:
                    _install_archive(m, folder, client, step)
                else:
                    for name, (remote, size, sha) in m.files.items():
                        url = f"https://huggingface.co/{m.repo}/resolve/{m.revision}/{remote}"
                        with client.stream("GET", url) as resp:
                            resp.raise_for_status()
                            if not _save(resp.iter_bytes(CHUNK), folder / name, size, sha, step):
                                raise WakeError(f"The downloaded file {name} is not the expected one. Try again.")
            except httpx.HTTPError as exc:
                raise WakeError(download_problem(exc, "the name detector")) from exc
            except OSError as exc:
                raise WakeError(f"Cannot save the wake word model: {exc.strerror or exc}") from exc
    finally:
        if http is None:
            client.close()


def _install_archive(m: WakeModel, folder: Path, client: httpx.Client, step: Callable[[int], None]) -> None:
    url, size, sha = m.archive  # type: ignore[misc]
    fd, temp_path = tempfile.mkstemp(prefix="archive.", suffix=".part", dir=folder)
    os.close(fd)
    part = Path(temp_path)
    try:
        part.unlink()
        with client.stream("GET", url) as resp:
            resp.raise_for_status()
            if not _save(resp.iter_bytes(CHUNK), part, size, sha, step):
                raise WakeError("The downloaded wake word archive is not the expected one. Try again.")
        wanted = {remote: (name, fsize, fsha) for name, (remote, fsize, fsha) in m.files.items()}
        with tarfile.open(part, "r:bz2") as tar:
            for member in tar:
                if member.name not in wanted or not member.isfile():
                    continue  # only the listed files, never a path the archive picks
                name, fsize, fsha = wanted.pop(member.name)
                src = tar.extractfile(member)
                if src is None or not _save(
                    iter(partial(src.read, CHUNK), b""), folder / name, fsize, fsha, lambda _: None
                ):
                    raise WakeError(f"The wake word file {name} is not the expected one. Try again.")
        if wanted:
            raise WakeError("The wake word archive is missing files. Try again.")
    finally:
        part.unlink(missing_ok=True)


def remove() -> None:
    import shutil

    with _spotter_locks["en"], _spotter_locks["ru"]:
        _spotters.clear()
    for key in MODELS:
        try:
            shutil.rmtree(model_dir(key))
        except FileNotFoundError:
            pass
        except OSError as exc:
            raise WakeError(f"Cannot remove the wake word model: {exc.strerror or exc}") from exc


# ---------------------------------------------------------------- the name

# S24: a name the models can hear has a vowel (the same rule in the app).
_VOWEL = re.compile(r"[AEIOUYaeiouyАЕЁИОУЫЭЮЯаеёиоуыэюя]")
NO_VOWEL = "The name needs a vowel, or Heffy cannot hear it."
_LATIN = re.compile(r"^[A-Za-z]+(?:[ -][A-Za-z]+)*$")
_CYRILLIC = re.compile(r"^[А-Яа-яЁё]+(?:[ -][А-Яа-яЁё]+)*$")


def check_word(word) -> str:
    """The name, tidied; ValueError with a line for the user when it cannot be one."""
    if not isinstance(word, str):
        raise ValueError("The name must be text.")
    w = " ".join(unicodedata.normalize("NFC", word).split())
    letters = sum(ch.isalpha() for ch in w)
    if not MIN_LETTERS <= letters <= MAX_LETTERS:
        raise ValueError(f"The name needs {MIN_LETTERS} to {MAX_LETTERS} letters.")
    if not (_LATIN.match(w) or _CYRILLIC.match(w)):
        raise ValueError("Use only Latin or only Cyrillic letters, with a space or hyphen between words.")
    if not _VOWEL.search(w):
        # S24: "Ъъ" or "Hmm" give the models nothing to listen for.
        raise ValueError(NO_VOWEL)
    if all(part.lower() in COMMON_WORDS for part in re.split(r"[ -]", w)):
        raise ValueError(EVERYDAY)
    return w


_VOWELS = "AEIOUY"
# Latin letters to ARPAbet, longest match first; stress digits are added later.
_EN_GROUPS = [
    ("TCH", "CH"), ("SCH", "SH"), ("EIGH", "EY"), ("IGH", "AY"),
    ("PH", "F"), ("SH", "SH"), ("CH", "CH"), ("TH", "TH"), ("CK", "K"), ("QU", "K W"), ("WH", "W"),
    ("NG", "NG"), ("KH", "HH"), ("ZH", "ZH"), ("EE", "IY"), ("EA", "IY"), ("OO", "UW"), ("OU", "AW"),
    ("OW", "OW"), ("AI", "EY"), ("AY", "EY"), ("EI", "EY"), ("OA", "OW"), ("OI", "OY"), ("OY", "OY"),
    ("AU", "AO"), ("AW", "AO"), ("EW", "UW"), ("UE", "UW"), ("AR", "AA R"), ("ER", "ER"), ("IR", "ER"),
    ("UR", "ER"), ("OR", "AO R"),
]  # fmt: skip
_EN_ONE = {
    "A": "AE", "B": "B", "D": "D", "E": "EH", "F": "F", "G": "G", "I": "IH", "J": "JH", "K": "K", "L": "L",
    "M": "M", "N": "N", "O": "AA", "P": "P", "Q": "K", "R": "R", "S": "S", "T": "T", "U": "AH", "V": "V",
    "W": "W", "X": "K S", "Z": "Z",
}  # fmt: skip
_LONG = {"A": "EY", "E": "IY", "I": "AY", "O": "OW", "U": "UW", "Y": "AY"}
_ARPA_VOWELS = {"AA", "AE", "AH", "AO", "AW", "AY", "EH", "ER", "EY", "IH", "IY", "OW", "OY", "UH", "UW"}

# Cyrillic to ARPAbet for the English model.
_RU_EN = {
    "а": "AA", "б": "B", "в": "V", "г": "G", "д": "D", "е": "EH", "ё": "Y AO", "ж": "ZH", "з": "Z", "и": "IY",
    "й": "Y", "к": "K", "л": "L", "м": "M", "н": "N", "о": "AO", "п": "P", "р": "R", "с": "S", "т": "T",
    "у": "UW", "ф": "F", "х": "HH", "ц": "T S", "ч": "CH", "ш": "SH", "щ": "SH", "ъ": "", "ы": "IH", "ь": "",
    "э": "EH", "ю": "Y UW", "я": "Y AA",
}  # fmt: skip
# Latin to Cyrillic for the Russian model, longest match first.
_LAT_RU = [
    ("SHCH", "щ"), ("SCH", "ш"), ("TCH", "ч"), ("SH", "ш"), ("CH", "ч"), ("ZH", "ж"), ("KH", "х"), ("TH", "т"),
    ("PH", "ф"), ("TS", "ц"), ("CK", "к"), ("QU", "кв"), ("YA", "я"), ("YU", "ю"), ("YO", "йо"), ("EE", "и"),
    ("EA", "и"), ("OO", "у"), ("AY", "ей"), ("EY", "ей"), ("AI", "ей"), ("OY", "ой"), ("OI", "ой"),
    ("A", "а"), ("B", "б"), ("C", "к"), ("D", "д"), ("E", "е"), ("F", "ф"), ("G", "г"), ("H", "х"), ("I", "и"),
    ("J", "дж"), ("K", "к"), ("L", "л"), ("M", "м"), ("N", "н"), ("O", "о"), ("P", "п"), ("Q", "к"), ("R", "р"),
    ("S", "с"), ("T", "т"), ("U", "у"), ("V", "в"), ("W", "у"), ("X", "кс"), ("Y", "и"), ("Z", "з"),
]  # fmt: skip


def _en_letters(word: str) -> list[str]:
    """Letter rules for a word the dictionary does not have ("HEFFY")."""
    w = word.upper()
    out: list[str] = []
    i = 0
    while i < len(w):
        ch = w[i]
        rest = w[i + 1 :]
        # A double consonant is one sound ("FF" in Heffy).
        if ch not in _VOWELS and rest[:1] == ch:
            i += 1
            continue
        # Magic e: vowel, one consonant, final E ("Kate", "Mike").
        if ch in "AEIOU" and len(rest) == 2 and rest[0] not in _VOWELS and rest[1] == "E":
            out += [_LONG[ch], *_EN_ONE.get(rest[0], rest[0]).split()]
            break
        if ch == "E" and not rest and len(w) > 2 and out:
            break  # final silent e
        for g, p in _EN_GROUPS:
            if w.startswith(g, i):
                out += p.split()
                i += len(g)
                break
        else:
            if ch == "C":
                out.append("S" if rest[:1] in ("E", "I", "Y") else "K")
            elif ch == "H":
                if rest[:1] in _VOWELS:
                    out.append("HH")  # a silent h before a consonant or at the end
            elif ch == "Y":
                out += ["Y"] if i == 0 and rest[:1] in "AEIOU" else (["IY"] if not rest else ["IH"])
            elif ch == "O" and not rest:
                out.append("OW")
            else:
                out += _EN_ONE[ch].split()
            i += 1
    return out


def _stress(phones: list[str], final_stress: int = 0) -> str:
    out, first = [], True
    for p in phones:
        if p in _ARPA_VOWELS:
            s = 1 if first else 0
            first = False
            out.append(f"{p}{s}")
        else:
            out.append(p)
    if final_stress and out and out[-1][:-1] in _ARPA_VOWELS and len([p for p in out if p[-1:].isdigit()]) > 1:
        out[-1] = out[-1][:-1] + str(final_stress)
    return " ".join(out)


# ARPAbet phones with an optional stress digit, one space apart (S23): what a
# dictionary line must be before it reaches the keyword string.
_PHONES = re.compile(r"^[A-Z]+[0-2]?( [A-Z]+[0-2]?)*$")
# A keyword line never holds sherpa-onnx's own separators.
_TOKENS = re.compile(r"^[^:#@/\r\n]+$")


def _lexicon(word: str) -> str | None:
    path = model_dir("en") / "en.phone"
    key = word.upper() + " "
    try:
        with open(path, encoding="utf-8") as f:
            for line in f:
                if line.startswith(key):
                    phones = line[len(key) :].strip()
                    return phones if _PHONES.match(phones) else None
    except OSError:
        return None
    return None


def _ru_from_latin(word: str) -> str:
    w, out, i = word.upper(), [], 0
    while i < len(w):
        for g, r in _LAT_RU:
            if w.startswith(g, i):
                # "e" opening a word is "э" ("Emma" is "эмма"); final "y" is "и".
                out.append("э" if g == "E" and i == 0 else r)
                i += len(g)
                break
        else:
            i += 1
    return "".join(out)


_RU_CONSONANTS = "бвгджзйклмнпрстфхцчшщ"


def _collapse(s: str) -> str:
    return re.sub(r"(.)\1", r"\1", s)


@dataclass(frozen=True)
class Spelling:
    """How the detector listens for the name: keyword tokens per model, and
    the two readable forms the app shows ("HEH-fee", "хеффи")."""

    word: str
    en: tuple[str, ...]
    ru: tuple[str, ...]
    shown_en: str
    shown_ru: str
    zh: tuple[str, ...] = ()  # for the en model too: Mandarin syllables (see _pinyin)


def spell(word: str) -> Spelling:
    w = check_word(word)
    parts = re.split(r"[ -]", w)
    cyrillic = bool(_CYRILLIC.match(w))
    # English phones: per word, dictionary first, then letter rules.
    en_words: list[list[str]] = []
    for p in parts:
        if cyrillic:
            ph = [x for c in p.lower() for x in _RU_EN[c].split()]
            en_words.append([_stress(_merge(ph))])
            continue
        lex = _lexicon(p)
        rules = _en_letters(p)
        forms = [lex] if lex else []
        forms += [_stress(rules), _stress(rules, final_stress=1)]
        en_words.append(list(dict.fromkeys(f for f in forms if f)))
    en = [" ".join(c) for c in _combos(en_words)][:6]
    # Russian: as written, or transliterated; with single consonants and an
    # unstressed е said as и ("хиффи"), the way Russian speakers reduce it.
    # A Latin e after a consonant is said by a Russian speaker as a hard э
    # ("Heffy" is «хэфи», «хэффи»), and the Russian model writes it so: those
    # spellings too (measured on Russian voices, scripts/wake_bench.py).
    ru_text = " ".join(p.lower() if cyrillic else _ru_from_latin(p) for p in parts)
    ru_forms = [ru_text, _collapse(ru_text)]
    if not cyrillic:
        hard = re.sub(f"(?<=[{_RU_CONSONANTS}])е", "э", ru_text)
        ru_forms += [hard, _collapse(hard)]
    if "е" in ru_text:
        ru_forms += [ru_text.replace("е", "и", 1), _collapse(ru_text.replace("е", "и", 1))]
    ru_forms = list(dict.fromkeys(ru_forms))
    shown_en = "-".join(_readable(c[0]) for c in en_words) if en_words else ""
    zh = [] if len(parts) > 1 else _pinyin(en_words[0][0])
    return Spelling(w, tuple(dict.fromkeys(en)), tuple(ru_forms), shown_en, ru_text, tuple(zh))


# The en model (zh-en) hears a name said with a velar х, the way a Russian
# speaker says "Heffy" («хэфи»), as Mandarin syllables: "h ēi f ēi", "h ēi x ī".
# So a one-word Latin name made of consonant-vowel syllables is also listened
# for as the nearest Mandarin syllables (first tone). Mandarin has no "fi":
# F before IY is "fei" or "xi". Measured on Russian voices (scripts/wake_bench.py).
_ZH_INITIAL = {
    "HH": "h", "F": "f", "K": "k", "G": "g", "P": "p", "B": "b", "T": "t", "D": "d", "M": "m", "N": "n",
    "L": "l", "S": "s", "SH": "sh", "CH": "ch", "Z": "z", "R": "r", "W": "w", "Y": "y",
}  # fmt: skip
_ZH_FINAL = {
    "EH": ("ēi",), "EY": ("ēi",), "IY": ("ī",), "IH": ("ī",), "AA": ("ā",), "AH": ("ā",), "AE": ("āi",),
    "AY": ("āi",), "AO": ("ō",), "OW": ("ōu",), "UW": ("ū",), "UH": ("ū",), "ER": ("ēr",),
}  # fmt: skip
_ZH_SYLLABLE = {
    ("F", "IY"): ("f ēi", "x ī"),
    ("F", "IH"): ("f ēi", "x ī"),
    ("S", "IY"): ("x ī",),
    ("SH", "IY"): ("x ī",),
}
_ZH_TOKENS = frozenset(_ZH_INITIAL.values()) | {f for v in _ZH_FINAL.values() for f in v} | {"x"}


def _pinyin(phones: str) -> list[str]:
    ph = [p.rstrip("012") for p in phones.split()]
    if not ph or len(ph) % 2 or len(ph) > 8:
        return []
    sylls: list[list[str]] = []
    for c, v in zip(ph[::2], ph[1::2]):
        if (c, v) in _ZH_SYLLABLE:
            sylls.append(list(_ZH_SYLLABLE[c, v]))
        elif c in _ZH_INITIAL and v in _ZH_FINAL:
            sylls.append([f"{_ZH_INITIAL[c]} {f}" for f in _ZH_FINAL[v]])
        else:
            return []
    return [" ".join(x) for x in _combos(sylls)][:3]


def _merge(phones: list[str]) -> list[str]:
    out: list[str] = []
    for p in phones:
        if not out or out[-1] != p:
            out.append(p)
    return out


def _combos(lists: list[list[str]]) -> list[list[str]]:
    acc: list[list[str]] = [[]]
    for options in lists:
        acc = [a + [o] for a in acc for o in options][:8]
    return acc


_READ = {
    "AA": "ah", "AE": "a", "AH": "uh", "AO": "aw", "AW": "ow", "AY": "eye", "EH": "eh", "ER": "er", "EY": "ay",
    "IH": "ih", "IY": "ee", "OW": "oh", "OY": "oy", "UH": "u", "UW": "oo", "HH": "h", "JH": "j", "CH": "ch",
    "SH": "sh", "ZH": "zh", "TH": "th", "DH": "th", "NG": "ng", "Y": "y",
}  # fmt: skip


def _readable(phones: str) -> str:
    """ARPAbet to a spelling people read: "HH EH1 F IY0" is "HEH-fee"
    (consonants go with the vowel after them, the stressed syllable in capitals)."""
    sylls: list[str] = []
    onset = last = ""
    for p in phones.split():
        base, stress = (p[:-1], p[-1]) if p[-1:].isdigit() else (p, "")
        txt = _READ.get(base, base.lower())
        if stress:
            if sylls and len(onset) > 1 and base in _ARPA_VOWELS:
                cut = len(onset) - len(_READ.get(last, last.lower()))
                tail = onset[:cut]
                sylls[-1] += tail.upper() if sylls[-1].isupper() else tail
                onset = onset[cut:]
            syl = onset + txt
            sylls.append(syl.upper() if stress == "1" else syl)
            onset = ""
        else:
            onset += txt
            last = base
    if onset:
        if sylls:
            sylls[-1] += onset.upper() if sylls[-1].isupper() else onset
        else:
            sylls.append(onset)
    return "-".join(sylls)


# ---------------------------------------------------------------- SentencePiece


def _varint(b: bytes, i: int) -> tuple[int, int]:
    shift = r = 0
    while True:
        c = b[i]
        i += 1
        r |= (c & 0x7F) << shift
        if c < 0x80:
            return r, i
        shift += 7


def _fields(b: bytes):
    i = 0
    while i < len(b):
        key, i = _varint(b, i)
        f, wt = key >> 3, key & 7
        if wt == 0:
            v, i = _varint(b, i)
        elif wt == 1:
            v, i = b[i : i + 8], i + 8
        elif wt == 2:
            n, i = _varint(b, i)
            v, i = b[i : i + n], i + n
        elif wt == 5:
            v, i = b[i : i + 4], i + 4
        else:
            raise ValueError("not a SentencePiece model")
        yield f, wt, v


def load_pieces(path: Path) -> dict[str, float]:
    """The normal pieces of a SentencePiece model and their scores (its
    protobuf read by hand: no sentencepiece package needed for a few words)."""
    pieces: dict[str, float] = {}
    for f, wt, v in _fields(path.read_bytes()):
        if f == 1 and wt == 2:
            piece, score, kind = None, 0.0, 1
            for ff, _, vv in _fields(v):
                if ff == 1:
                    piece = bytes(vv).decode("utf-8")
                elif ff == 2:
                    score = struct.unpack("<f", vv)[0]
                elif ff == 3:
                    kind = vv
            if piece is not None and kind == 1:
                pieces[piece] = score
    return pieces


def segment(text: str, pieces: dict[str, float], n: int = 2) -> list[str]:
    """The `n` best ways to write `text` in pieces (unigram scores), as
    space-separated token strings; [] when it cannot be written at all."""
    out = []
    for word_options in [_nbest(w, pieces, n) for w in text.split()]:
        if not word_options:
            return []
        out = [f"{a} {b}".strip() for a in (out or [""]) for b in word_options][: n * 2]
    return out


def _nbest(word: str, pieces: dict[str, float], n: int, maxlen: int = 12) -> list[str]:
    s = "▁" + word
    best: list[list[tuple[float, list[str]]]] = [[] for _ in range(len(s) + 1)]
    best[0] = [(0.0, [])]
    for j in range(1, len(s) + 1):
        cands = []
        for i in range(max(0, j - maxlen), j):
            p = s[i:j]
            if p in pieces:
                cands += [(sc + pieces[p], seg + [p]) for sc, seg in best[i]]
        cands.sort(key=lambda c: -c[0])
        best[j] = cands[:n]
    return [" ".join(seg) for _, seg in best[len(s)]]


# ---------------------------------------------------------------- listening

_spotters: dict[str, object] = {}
_spotter_locks = {key: threading.Lock() for key in MODELS}
_asked, _settled = threading.Event(), threading.Event()


@contextmanager
def making():
    """Around making a detector: what waits for the first one (`first_detector`) goes on after it, made or not."""
    _asked.set()
    try:
        yield
    finally:
        _settled.set()


def first_detector(ask_s: float = 8.0, load_s: float = 60.0) -> None:
    """Wait for the first detector to be ready, `ask_s` at most when nobody asks for one. The big speech model loads
    after it: side by side, a busy computer needs half a minute before Heffy hears its name."""
    if _asked.wait(ask_s):
        _settled.wait(load_s)


def _spotter(key: str):
    """One loaded model per process; streams are per detector."""
    with _spotter_locks[key]:
        if key not in _spotters:
            import sherpa_onnx

            m, folder = MODELS[key], model_dir(key)
            # sherpa-onnx ends the process on a missing file instead of raising:
            # check every path here first.
            for name in (m.encoder, m.decoder, m.joiner, "tokens.txt"):
                if not (folder / name).is_file():
                    raise WakeError("The wake word model is not downloaded. See Settings > Voice.")
            # All keywords come from the validated stream. The native
            # constructor also requires an empty file, opened by path.
            with tempfile.TemporaryDirectory(prefix="wake-") as scratch:
                keywords = Path(scratch) / "keywords.txt"
                keywords.touch(exist_ok=False)
                _spotters[key] = sherpa_onnx.KeywordSpotter(
                    tokens=str(folder / "tokens.txt"),
                    encoder=str(folder / m.encoder),
                    decoder=str(folder / m.decoder),
                    joiner=str(folder / m.joiner),
                    keywords_file=str(keywords),
                    num_threads=1,
                    # Russian connected speech can drop the second syllable; 4 paths missed those hits.
                    max_active_paths=8 if key == "ru" else 4,
                    num_trailing_blanks=1,
                    provider="cpu",
                )
        return _spotters[key]


_pieces: dict[str, dict[str, float]] = {}


def _swallowed(forms: Iterable[str]) -> list[str]:
    """The forms of a name without the breathy first letter: "хефи" is "ефи" and "эфи", "HH EH1 F IY0" is "EH1 F IY0"."""
    out = []
    for f in forms:
        if f.startswith(("HH ", "h ")):
            out.append(f.split(" ", 1)[1])
        elif f.startswith("х") and f[1:2] in tuple("аеиоуыэюя"):
            out += [f[1:]] + (["э" + f[2:]] if f[1] == "е" else [])
    return list(dict.fromkeys(out))


def keywords(spelling: Spelling, sensitivity: str, near: bool = False) -> dict[str, str]:
    """The keyword line each model listens for (sherpa-onnx's format).
    `near` is for the probe streams (NEAR_TUNING)."""
    out = {}
    en, ru, zh = list(spelling.en), list(spelling.ru), list(spelling.zh)
    if near:
        en, ru, zh = en + _swallowed(en), ru + _swallowed(ru), zh + _swallowed(zh)
    for key, forms in (("en", en), ("ru", ru)):
        thr, boost = NEAR_TUNING[key] if near else TUNING[key][sensitivity]
        if key == "ru":
            if "ru" not in _pieces:
                _pieces["ru"] = load_pieces(model_dir("ru") / "bpe.model")
            # A bare "▁" piece is a worse spelling of the same word: skip it.
            token_lines = [t for f in forms for t in segment(f, _pieces["ru"], 3) if not t.startswith("▁ ")]
        else:
            token_lines = [t for t in forms if _PHONES.match(t)]
            token_lines += [t for t in zh if set(t.split()) <= _ZH_TOKENS]
        token_lines = list(dict.fromkeys(t for t in token_lines if _TOKENS.match(t)))
        if token_lines:
            out[key] = "/".join(f"{t} :{boost} #{thr} @W" for t in token_lines)
    return out


@dataclass
class Detection:
    word: str
    model: str  # which model heard it: en, ru, or "speech" after a second look
    at: float  # seconds of audio the detector had been fed
    prefix: bytes  # the audio right after the name (at most PREFIX_S), PCM16 24 kHz; after a second look the name, too
    since: bytes = b""  # after a second look: what was said while it took place


# What the detector can say about how it hears, for the log and for "Test
# the name": levels, the gate, and per model whether anything came close to
# the name, in three steps. Never audio, never words.
UNDER, NEAR, HEARD = 0, 1, 2
CLOSENESS = {UNDER: "not close", NEAR: "close", HEARD: "heard"}


@dataclass
class Hearing:
    """What the detector heard over a stretch of audio (no audio, no words)."""

    seconds: float = 0.0  # audio fed
    open_s: float = 0.0  # of which the gate was open
    peak_db: float = -120.0  # the loudest 40 ms chunk
    floor_db: float = -120.0  # the room's level as the gate sees it now
    gate_db: float = GATE_MIN_DB  # what opens the gate now
    best: dict[str, int] = field(default_factory=dict)  # per model: UNDER, NEAR or HEARD

    def line(self, thresholds: dict[str, float]) -> str:
        models = ", ".join(
            f"{k} {CLOSENESS[self.best.get(k, UNDER)]} (threshold {thr:g})" for k, thr in sorted(thresholds.items())
        )
        return (
            f"level peak {self.peak_db:.0f} dBFS, floor {self.floor_db:.0f}, gate at {self.gate_db:.0f}, "
            f"open {self.open_s:.1f} of {self.seconds:.1f} s; best match: {models}"
        )


class WakeDetector:
    """Listens for one name in PCM16 24 kHz mono. Everything runs in this
    process; nothing is sent, transcribed or written. `local` says so to the
    session, which refuses a detector that is not.

    With `probe`, each model also runs a second stream that listens for more
    (NEAR_TUNING). It never wakes anything by itself: it tells the
    diagnostics that a match came close (NEAR), and `near_miss` gives that
    sound out for a second look."""

    local = True

    def __init__(
        self, word: str, sensitivity: str = "normal", models: Iterable[str] = ("en", "ru"), probe: bool = True
    ):
        if sensitivity not in SENSITIVITIES:
            raise ValueError("sensitivity must be low, normal or high")
        import numpy as np

        self.np = np
        models = tuple(models)
        verify()  # spelling and segmentation use both languages even for a single spotter
        self.spelling = spell(word)
        self.word = self.spelling.word
        self.sensitivity = sensitivity
        lines = keywords(self.spelling, sensitivity)
        wanted = [k for k in models if k in lines]
        if not wanted:
            raise WakeError("This name cannot be heard by the wake word model. Try another name.")
        with ThreadPoolExecutor(len(wanted)) as pool:  # side by side: on a busy computer each takes seconds
            self.models = {
                k: (spotter, lines[k]) for k, spotter in zip(wanted, pool.map(_spotter, wanted), strict=True)
            }
        self.thresholds = {k: TUNING[k][sensitivity][0] for k in self.models}
        probes = keywords(self.spelling, sensitivity, near=True) if probe else {}
        self.probes = {k: probes[k] for k in self.models if k in probes}
        self.streams: dict[str, object] = {}
        self.probe_streams: dict[str, object] = {}
        self._fresh_streams()  # ValueError on a line a model cannot encode
        self.ring = bytearray()  # the newest audio, at most RING_S
        self.pending = bytearray()  # fed to the models in DECODE_S pieces
        self.samples = 0
        self.fed = 0  # samples up to which the models have had the audio
        self.levels: list[float] = []  # the last FLOOR_S of chunk levels, for the floor
        self.floor = -120.0
        self.open_until = -1.0
        self.closed_since = 0.0
        self.paused = False
        self.near: int | None = None  # the sample a match came close at, until `settle`
        self.later: int | None = None  # another one came while somebody looked
        self.looks = 0  # how often that sound was looked at
        self.looking = False  # somebody looks at it now
        self.heard = Hearing()

    @property
    def ring_limit(self) -> int:
        return int((RING_S if self.near is None else HOLD_S) * RATE) * 2

    def _fresh_streams(self) -> None:
        for k, (spotter, line) in self.models.items():
            self.streams[k] = spotter.create_stream(line)
            if k in self.probes:
                self.probe_streams[k] = spotter.create_stream(self.probes[k])

    def reset(self) -> None:
        """Forget everything heard so far (after a request, a pause)."""
        self.ring.clear()
        self.pending.clear()
        self.open_until = -1.0
        self.fed = self.samples
        self._forget_near()
        self._fresh_streams()

    def _forget_near(self) -> None:
        self.near, self.later, self.looks, self.looking = None, None, 0, False

    def near_miss(self) -> bytes | None:
        """The sound of a match that came close without reaching the threshold, when a look at it is due (None: it is
        not). The speech model of this computer can tell whether it was the name; its answer goes to `settle`. With low
        sensitivity the person asked for fewer wake-ups: no second look."""
        if self.near is None or self.looking or self.samples - self.near < NEAR_LOOKS_S[self.looks] * RATE:
            return None
        if self.sensitivity == "low":
            self._forget_near()
            return None
        self.looking = True
        return self._since(self.near - int(NEAR_BACK_S * RATE))

    def settle(self, said: bool) -> Detection | None:
        """The answer to the last `near_miss`. The name was said: a detection like any other, with everything heard
        since it. It was not: one more look is due when more was said, then the sound is forgotten."""
        near, looking, self.looking = self.near, self.looking, False
        if near is None or not looking:
            return None  # the detector started over meanwhile
        if not said:
            self.looks += 1
            if self.later is not None:
                self.near, self.later, self.looks = self.later, None, 0
            elif self.looks == len(NEAR_LOOKS_S):
                self._forget_near()
            return None
        since = self._since(near)
        prefix = self._since(near - int(NEAR_BACK_S * RATE))[: -len(since) or None]
        self.reset()
        return Detection(self.word, "speech", near / RATE, prefix, since)

    def _since(self, sample: int) -> bytes:
        """The kept audio from this sample on."""
        return bytes(self.ring[max(0, len(self.ring) - (self.samples - sample) * 2) :])

    def gate_db(self) -> float:
        return max(GATE_MIN_DB, self.floor + GATE_MARGIN_DB)

    def take_hearing(self) -> Hearing:
        """What was heard since the last call (for the log, for a test)."""
        h, self.heard = self.heard, Hearing()
        h.floor_db, h.gate_db = self.floor, self.gate_db()
        return h

    def _level(self, db: float, n: int) -> None:
        # The room's floor: a low percentile of the last FLOOR_S of chunk
        # levels, open or closed, so a steady noise above GATE_MIN_DB does
        # not hold the gate open for good and a quiet room is learned at once.
        self.levels.append(db)
        keep = max(1, int(FLOOR_S * RATE / max(1, n)))
        del self.levels[: max(0, len(self.levels) - keep)]
        ordered = sorted(self.levels)
        self.floor = ordered[int(len(ordered) * FLOOR_PERCENTILE)]

    def feed(self, pcm: bytes) -> Detection | None:
        np = self.np
        pcm = pcm[: len(pcm) // 2 * 2]
        if not pcm:
            return None
        n = len(pcm) // 2
        if self.near is not None and self.samples - self.near > (HOLD_S - NEAR_BACK_S) * RATE:
            self._forget_near()  # nobody looked in time
        self.ring += pcm
        del self.ring[: max(0, len(self.ring) - self.ring_limit)]
        self.samples += n
        t = self.samples / RATE
        x = np.frombuffer(pcm, np.int16).astype(np.float32)
        rms = float(np.sqrt(np.mean(x * x))) / 32768 if len(x) else 0.0
        db = 20 * np.log10(rms) if rms > 0 else -120.0
        loud = db > self.gate_db()
        self._level(db, n)
        self.heard.seconds += n / RATE
        self.heard.peak_db = max(self.heard.peak_db, db)
        was_open = t - n / RATE < self.open_until
        if loud:
            if not was_open:
                if t - self.closed_since > GATE_RESET_S:
                    self._fresh_streams()
                    self.fed = 0
                # The pre-roll: up to GATE_PREROLL_S before this chunk (it
                # holds the first, quiet sounds of a word), never audio the
                # models already had.
                start = max(self.fed, self.samples - int(GATE_PREROLL_S * RATE), self.samples - len(self.ring) // 2)
                self.pending = bytearray(self.ring[len(self.ring) - (self.samples - start) * 2 :])
            else:
                self.pending += pcm
            self.open_until = t + GATE_HANGOVER_S
        elif was_open:
            self.pending += pcm
            if t >= self.open_until:
                self.closed_since = t
        else:
            return None
        self.heard.open_s += n / RATE
        step = int(DECODE_S * RATE) * 2
        while len(self.pending) >= step or (self.pending and t >= self.open_until):
            piece, self.pending = bytes(self.pending[:step]), self.pending[step:]
            hit = self._decode(piece)
            if hit is not None:
                self.heard.best[hit] = HEARD
                prefix = bytes(self.ring[-int(PREFIX_S * RATE) * 2 :])
                self.reset()
                return Detection(self.word, hit, t, prefix)
        self.fed = self.samples
        return None

    def _decode(self, piece: bytes) -> str | None:
        np = self.np
        wave = np.frombuffer(piece, np.int16).astype(np.float32) / 32768
        for k, s in self.probe_streams.items():
            spotter = self.models[k][0]
            s.accept_waveform(RATE, wave)
            while spotter.is_ready(s):
                spotter.decode_stream(s)
                if spotter.get_result(s):
                    spotter.reset_stream(s)
                    self.heard.best[k] = max(self.heard.best.get(k, UNDER), NEAR)
                    if self.looking:
                        self.later = self.samples
                    elif self.near is None or self.looks:
                        self.near, self.looks = self.samples, 0
        for k, (spotter, _) in self.models.items():
            s = self.streams[k]
            s.accept_waveform(RATE, wave)
            while spotter.is_ready(s):
                spotter.decode_stream(s)
                if spotter.get_result(s):
                    spotter.reset_stream(s)
                    return k
        return None


# ---------------------------------------------------------------- the request

_LEAD_NAME = r"^(?:(?:hey|hi|ok|okay|эй|ну|окей)[\s,]+)?{name}[\s,.!?:;\"'()\-]*"


def _plain(text: str) -> str:
    """Unicode punctuation folded to plain forms (curly quotes, ellipsis,
    dashes; NFKC width forms) so classifiers see what the speaker meant."""
    s = unicodedata.normalize("NFKC", text or "")
    return s.translate(
        {
            0x2018: "'",
            0x2019: "'",
            0x201A: "'",
            0x201B: "'",
            0x201C: '"',
            0x201D: '"',
            0x201E: '"',
            0x201F: '"',
            0x2013: "-",
            0x2014: "-",
            0x2212: "-",
            0x2026: "...",
            0x00A0: " ",
        }
    )


def _bare(word: str) -> str:
    """A word without punctuation or symbols around/inside it, folded."""
    s = _plain(word).casefold()
    return "".join(ch for ch in s if unicodedata.category(ch)[0] not in "PS")


def _name_forms(word: str) -> set[str]:
    word = _plain(word).strip()
    forms = {word.lower(), _ru_from_latin(word).lower() if _LATIN.match(word) else word.lower()}
    return forms | {_collapse(f) for f in forms}


def strip_name(text: str, word: str) -> str:
    """The request without the name it may start with ("Heffy, open mail" is
    "open mail"). Speech-to-text may spell a made-up name its own way, so a
    leading word that sounds like the name in letters (Heffy, Hefi, Хеффи) is
    dropped too, and a transcript of only name spellings becomes empty."""
    forms = _name_forms(word)
    names = "|".join(sorted((re.escape(f) for f in forms), key=len, reverse=True))
    lead = re.compile(_LEAD_NAME.format(name=f"(?:{names})"), re.IGNORECASE)
    plain = _plain(text).strip()
    out = plain
    for _ in range(3):
        before = out
        out = lead.sub("", out, count=1).strip()
        if out == before:
            break
    parts = out.split()
    heard_name = out != plain
    while parts and (_sounds_like(_bare(parts[0]), forms) or (not heard_name and _misheard(parts[0], forms))):
        parts.pop(0)
        heard_name = True
    if heard_name:
        return " ".join(parts).lstrip(" ,.!?:;\"'-")
    return out


# What a speech model makes of "Heffy" when the h was swallowed or taken for a hiss, and the word was cut short: "F.",
# "Ef", "Et FI", "Shefi". Only for a name whose one other consonant is an f: an f between front vowels hardly is a word
# of its own, while the same with an n or an m is ("no", "не", "me").
_F_NAME = re.compile("х?[иыйеэё]*ф[иыйеэё]*|[шщчсжгкф][иыйеэё]+ф[ий]+")
_NOT_THE_NAME = frozenset(("if", "efe"))  # "If he ...", and a Turkish first name
_CALLS = frozenset(("hey", "hi", "ok", "okay", "эй", "ну", "окей"))
# "Hey, open Pinterest": the detector heard an f near the name, and there is none in the words, so it was the name's.
# In "Hey, Phil" and "Hey, have you seen it" the next word has it.
_F_WORD = re.compile("..?.?(?:f|ph|v|ф)|f|ph|v|ф")


def says_name(text: str, word: str, over: bool = False) -> bool:
    """True when a transcript of a sound that came close to the name says that it was the name, in one of the spellings
    a speech model gives a made-up word ("Hefey", "Хэфи", "Effie", "Et FI" for Heffy). Stricter than `strip_name`, which
    already knows that the name was said: a word that is only near it ("hefty", "Jeffy", "эфир") does not count.
    `over`: nothing more was said for a while. Then a real word for the name ("Heavy.") counts, too, alone."""
    return _name_end(_plain(text).split(), word, over) is not None


def after_name(text: str, word: str) -> str:
    """The request without the name it starts with, for a recording that `says_name` said yes to: the name is in it, in
    any of those spellings."""
    parts = _plain(text).split()
    end = _name_end(parts[:4], word)
    return text if end is None else " ".join(parts[end:])


def _name_end(parts: list[str], word: str, over: bool = False) -> int | None:
    """How many of these words it takes to the end of the name; None: it is not in them."""
    whole = {_sounds(f) for f in _name_forms(word)}
    names = whole | {n[1:] for n in whole if n.startswith("х") and len(n) >= 4}
    bare = [_bare(p) for p in parts]
    n = len(_plain(word).split())
    for i in range(len(parts) - n + 1):
        said = "".join(bare[i : i + n])
        if said and said not in _NOT_THE_NAME and _sounds(said) in names:
            return i + n
    if not any(w.startswith("х") and w.strip("хе") == "ф" for w in whole):
        return None
    at = 1 if len(parts) > 1 and bare[0] in _CALLS else 0
    said, end = "", None
    for i in range(at, min(at + 2, len(parts))):
        said += "e" if i == at and bare[i] == "et" else bare[i]  # French: "et" is said like the e of "Effi"
        sound = _collapse(_ru_from_latin(said) if said.isascii() else said)
        if said.isalpha() and said not in _NOT_THE_NAME and _F_NAME.fullmatch(sound):
            end = i + 1
            if len(said) > 2:
                break
        if parts[i][-1] in ",.!?:;":
            break
    if end is None and len(parts) > 1 and parts[0][-1] in ",.!?:;" and name_piece(bare[0], word):
        end = None if _F_WORD.match(bare[1]) else 1
    if end is None and over and len(parts) == 1:
        sound = _sounds(bare[0]).removeprefix("х").translate(_LIP_SOUNDS)
        end = 1 if name_piece(bare[0], word) or sound in {w.translate(_LIP_SOUNDS) for w in names} else None
    return end


def _sounds_like(a: str, forms: set[str]) -> bool:
    a = _collapse(_ru_from_latin(a) if a.isascii() else a)
    return any(distance(a, _collapse(f)) <= max(1, len(f) // 4) for f in forms)


_FRONT_VOWELS = str.maketrans("аяэиыйё", "еееееее")
_LIP_SOUNDS = str.maketrans("впх", "ффф")
_HISSING = "шщчсжхгк"  # what a breathy first letter is taken for


def _sounds(s: str) -> str:
    return _collapse(_collapse(_ru_from_latin(s) if s.isascii() else s).translate(_FRONT_VOWELS))


def name_piece(token: str, word: str) -> bool:
    """A word that may be the first sounds of the name alone ("He", "Hy", "Хэ" for Heffy): a speech model writes that
    when the recording began inside the name. It may be an ordinary word too, so what follows has to decide."""
    said = _sounds(_bare(token))
    return len(said) >= 2 and any(_sounds(f).startswith(said) for f in _name_forms(word))


def _misheard(token: str, forms: set[str]) -> bool:
    """A speech model's real word for a made-up name ("Ифи", "Эфи", "Happy," for Heffy): the same sounds without
    the breathy first letter and with any front vowels. Only a word that a comma or a stop sets apart counts when
    it also mixes up f, v and p ("Heavy, open Edge", not "heavy metal"), has a hissing letter for the breathy one
    ("Шифи, ...", "Jeffy, ..."), or is just the piece of the name the recording began in ("Хэ, ...")."""
    word = _bare(token)
    apart = _plain(token)[-1:] in tuple(",.!?:;")
    said, whole = _sounds(word), {_sounds(f) for f in forms}
    names = {n.removeprefix("х") for n in whole}
    if len(plain := said.removeprefix("х")) >= 3 and plain in names:
        return True
    if not apart or len(said) < 2:
        return False
    if any(n.startswith(said) for n in whole | names):
        return True
    lips = {n.translate(_LIP_SOUNDS) for n in names}
    if len(plain) >= 3 and plain.translate(_LIP_SOUNDS) in lips:
        return True
    breathy = {n[1:].translate(_LIP_SOUNDS) for n in whole if n.startswith("х")}
    said = said.removeprefix("д") if said.startswith("дж") else said  # "Jeffy, ..."
    return len(said) >= 4 and said[0] in _HISSING and said[1:].translate(_LIP_SOUNDS) in breathy


# B4: words that on their own are not a request after the name ("Okay.").
# The list lives in a UTF-8 data file, never in code.
FILLERS_PATH = Path(__file__).with_name("fillers.txt")
_fillers: frozenset[str] | None = None


def filler_words() -> frozenset[str]:
    """The filler words of fillers.txt, lower case; an unreadable or missing
    file means none (then no transcript counts as filler only)."""
    global _fillers
    if _fillers is None:
        try:
            _fillers = frozenset(
                w
                for line in FILLERS_PATH.read_text(encoding="utf-8").splitlines()
                if (w := line.split("#", 1)[0].strip().casefold())
            )
        except OSError:
            _fillers = frozenset()
    return _fillers


def is_filler(text: str) -> bool:
    """True when everything the transcript says is filler words ("Okay.",
    "Okay…", "ну, так") and nothing else: not a request yet. Empty is not
    filler. A real word ("open notepad") is not. Unicode punctuation and
    curly quotes are folded first (STT writes \u201cOkay.\u201d or Okay\u2026)."""
    plain = _plain(text)
    words = [_bare(t) for t in plain.split()]
    words = [w for w in words if w]
    return bool(words) and all(w in filler_words() for w in words)


def is_request(text: str, word: str) -> bool:
    """True when what was heard after the name is a request: not empty, not
    the name alone (stripped away), not only filler words."""
    stripped = strip_name(text, word) if text else ""
    return bool(stripped) and not is_filler(stripped)
