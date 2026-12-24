"""Speech-to-text on this computer: a small catalog of open models, run by
ONNX Runtime on the CPU through onnx-asr.

Specs: `parakeet:v3`, `gigaam:v4` (Russian), `canary:180m-flash`, `whisper:small`,
`whisper:turbo`.
A model is fetched once with `heffy speech-model install <spec>`, pinned to
one revision and checked against the hashes below. After that nothing leaves
the machine to transcribe.

Needs the `local-stt` extra (onnx-asr, onnxruntime, numpy). Heffy.dmg's
and the Windows MSI's brains ship with it (hashed in scripts/brain-lock.txt and
scripts/brain-lock-windows.txt) and install.sh adds it on Python 3.12 or 3.13. Nothing installs Python packages at runtime: only
the model files are downloaded, each checked against its SHA-256.
"""

from __future__ import annotations

import asyncio
import hashlib
import importlib.metadata
import os
import shutil
import sys
import tempfile
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Iterable

import httpx

from .. import net
from ..brand import sentence, words
from ..home import mkdir_private

RATE = 16_000
THREADS = 4  # more is slower for Parakeet on the machines measured
CHUNK = 1 << 20


def runtime_messages(platform: str | None = None) -> tuple[str, str]:
    """(UNSUPPORTED, NO_RUNTIME) in the words of `platform` (default: this one)."""
    w = words(platform)
    version = f"{sys.version_info[0]}.{sys.version_info[1]}"
    if (platform or sys.platform) == "win32":
        return (
            f"On-device speech needs Python 3.12 or 3.13; Heffy runs on {version} here. "
            f"{sentence(w.installer)} includes it; "
            'for a source install use Python 3.13 and run in the source folder: pip install -e ".[local-stt]"',
            f"On-device speech is not part of this brain (the local-stt extra). {sentence(w.installer)} "
            "includes it; for a source install with Python 3.12 or 3.13, run in the source folder: "
            'pip install -e ".[local-stt]"',
        )
    return (
        f"On-device speech needs Python 3.12 or 3.13; Heffy runs on {version} here. "
        "Install Python 3.13, delete the .venv folder in the source folder, then run: make app",
        f"On-device speech is not part of this brain (the local-stt extra). {w.installer} includes it; "
        "for a source install with Python 3.12 or 3.13, run in the source folder: make app",
    )


UNSUPPORTED, NO_RUNTIME = runtime_messages()
# Windows: ONNX Runtime links the Microsoft C++ runtime (msvcp140.dll,
# msvcp140_1.dll), which the embeddable Python does not ship.
VC_RUNTIME = (
    "On-device speech needs the Microsoft Visual C++ Redistributable (x64), which is missing here. "
    "Install it from https://aka.ms/vs/17/release/vc_redist.x64.exe, then restart Heffy."
)


class LocalSpeechError(RuntimeError):
    """The local model cannot run. The message is for the user.

    `detail`: the whole reason, for brain.log, when the message is the short
    line push to talk shows (the app's overlay fits 40 characters)."""

    def __init__(self, message: str, detail: str | None = None):
        super().__init__(message)
        self.detail = detail or message


@dataclass(frozen=True)
class LocalModel:
    folder: str
    repo: str
    revision: str
    files: dict[str, tuple[str, int, str]]  # saved name: (name in the repo, bytes, sha256)
    kind: str  # onnx-asr's model type
    variant: str  # the file name suffix onnx-asr looks for
    languages: tuple[str, ...] = ()  # must be told the language, one of these; () detects it
    # Complete sets of files an earlier catalogue pinned for the same model.
    # A folder that holds one counts as installed, so an update that moves a
    # pin never makes someone download the model again.
    legacy: tuple[dict[str, tuple[str, int, str]], ...] = ()

    def revisions(self) -> tuple[str, ...]:
        """Where the files are fetched from, in order: the pinned commit, then
        the repository's main branch. Every file is checked against its
        SHA-256 whatever it came from, so main only helps when the publisher
        rewrote history and the same files moved to a new commit."""
        return (self.revision, "main")


# Parakeet v3 and Canary were first pinned to commits their publisher later
# rewrote (December 2026); the commits are gone. The files below are what
# those pins installed.
_PARAKEET_V3_LEGACY_CONFIG = ("config.json", 131, "7bca5613d27a6afbd685bc7fed04a216e75370c5e62db1d14dbd97bbdc8b29cd")
_CANARY_LEGACY = {
    "config.json": ("config.json", 193, "9aaa81c1b2c812b338e9ad4fbe008ce5e8f0dea54adcf7730b5409af0e494734"),
    "vocab.txt": ("vocab.txt", 53555, "2dae6fc7815f9640645e0c765522b278ee0cef49b482d91f6913e334628d3e77"),
    "decoder-model.mix.onnx": (
        "decoder-model.int8.onnx",
        85218444,
        "e606b2a5560c1d6f2438c81bca47788ba2a23fa084d2175bb3671d164dc80a2a",
    ),
    "encoder-model.mix.onnx": (
        "encoder-model.onnx",
        497039619,
        "412ba7a5e2c8c4b925ac3a3d7c2447e631c4d19c7908311a0709c3db36eb051f",
    ),
}

MODELS = {
    "parakeet:v3": LocalModel(
        "parakeet-tdt-0.6b-v3-int8",
        "istupakov/parakeet-tdt-0.6b-v3-onnx",
        "a332dd0b85e0d8c8486ef1b833aea3e89213d725",  # tag onnx-asr-v0.13
        {
            "config.json": ("config.json", 97, "666903c76b9798caf2c210afd4f6cd60b08a8dbf9800ec8d7a3bc0d2148ac466"),
            "vocab.txt": ("vocab.txt", 93939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
            "decoder_joint-model.int8.onnx": (
                "decoder_joint-model.int8.onnx",
                18202004,
                "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70",
            ),
            "encoder-model.int8.onnx": (
                "encoder-model.int8.onnx",
                652183999,
                "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09",
            ),
        },
        "nemo-conformer-tdt",
        "int8",
        legacy=(
            {
                "config.json": _PARAKEET_V3_LEGACY_CONFIG,
                "vocab.txt": ("vocab.txt", 93939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
                "decoder_joint-model.int8.onnx": (
                    "decoder_joint-model.int8.onnx",
                    18202004,
                    "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70",
                ),
                "encoder-model.int8.onnx": (
                    "encoder-model.int8.onnx",
                    652183999,
                    "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09",
                ),
            },
        ),
    ),
    # The int8 encoder invents text on CPUs without VNNI (Intel Macs), so this
    # pairs the full-precision encoder with the int8 decoder.
    "canary:180m-flash": LocalModel(
        "canary-180m-flash-mix",
        "istupakov/canary-180m-flash-onnx",
        "070e2c8c86e10a1b67c7748ec08ea24965c96fbe",  # tag onnx-asr-v0.13
        {
            "config.json": ("config.json", 68, "f90ace8e35326dcd47c7330b230644fa0835083ed1e89e2f59aa08ba10d74f54"),
            "vocab.txt": ("vocab.txt", 53555, "2dae6fc7815f9640645e0c765522b278ee0cef49b482d91f6913e334628d3e77"),
            "decoder-model.mix.onnx": (
                "decoder-model.int8.onnx",
                79520211,
                "9dd9c447872088c912e916d73751f9621a54085d5bc46788454fe904db51a914",
            ),
            "encoder-model.mix.onnx": (
                "encoder-model.onnx",
                463329819,
                "1a57228c46785214daaccb251f07415f39eeb104675442c9db25c219b3318d28",
            ),
        },
        "nemo-conformer-aed",
        "mix",
        ("en", "de", "es", "fr"),
        legacy=(_CANARY_LEGACY,),
    ),
    "whisper:small": LocalModel(
        "whisper-small-quantized",
        "onnx-community/whisper-small",
        "36050c46d777d46dc4b5f43f6d90574fc38f8732",
        {
            "config.json": ("config.json", 2227, "457854d452f17661e197d74aee12b8e74fb75ba30ebfaa7426d0d61ea1e08a18"),
            "vocab.json": ("vocab.json", 1036584, "50d6a919f0a0601d56a04eb583c780d18553aa388254ba3158eb6a00f13e2c1a"),
            "added_tokens.json": (
                "added_tokens.json",
                34604,
                "9715fd2243b6f06a5858b5e32950d2853f73dd5bc201aafcf76f5082a2d8acd1",
            ),
            "encoder_model_quantized.onnx": (
                "onnx/encoder_model_quantized.onnx",
                92326160,
                "a43a83f3c5361cd591cfa7c36f14b43cf7cb22f47a415cc14a8d557be800fa92",
            ),
            "decoder_model_merged_quantized.onnx": (
                "onnx/decoder_model_merged_quantized.onnx",
                156750845,
                "ec07c3cbb64172c39791e26ee870a65ac22b458c36722bfe2776b3dbf741e0c9",
            ),
        },
        "whisper",
        "quantized",
    ),
    "whisper:turbo": LocalModel(
        "whisper-large-v3-turbo-quantized",
        "onnx-community/whisper-large-v3-turbo",
        "360ebcde2559d60bb474678be3c1de9ef347d01a",
        {
            "config.json": ("config.json", 1332, "35cd83669f75bc2867f3b3a4461850392d5e308cd6ea951c3700539883c28df1"),
            "vocab.json": ("vocab.json", 1036558, "e2aa043ef015641d363d8288e7c241c85e36a5c761fb303598e0710233344387"),
            "added_tokens.json": (
                "added_tokens.json",
                34648,
                "3c51f66c4c21f9e126970078f11ae77a78c74aee8df606ee9daba86e467108e0",
            ),
            "encoder_model_quantized.onnx": (
                "onnx/encoder_model_quantized.onnx",
                644822195,
                "d2f853dc3254fdc0079f55dd4433ea716ac98ec5574d3b475f288f2a77cebba9",
            ),
            "decoder_model_merged_quantized.onnx": (
                "onnx/decoder_model_merged_quantized.onnx",
                439936716,
                "61481bd3be3a445d5a4b9070e8f8b2c6cc4fbbbbdc9f0e7ed048a132b8b84e0d",
            ),
        },
        "whisper",
        "quantized",
    ),
    # GigaAM v4 (SaluteDevices, MIT), trained for Russian, English words
    # inside Russian speech included. The e2e RNN-T head writes punctuation
    # and capitals. The most accurate for Russian of the models measured
    # (TASK-VOICE report): about half Parakeet v3's word errors there, and
    # faster. Pinned to the export tagged for onnx-asr 0.13, the runtime in
    # the brain's lock.
    "gigaam:v4": LocalModel(
        "gigaam-v4-e2e-rnnt-int8",
        "istupakov/gigaam-v4-onnx",
        "70b2e510c7d756ef5c4d6b98a74a9a8c53775ccf",  # tag onnx-asr-v0.13
        {
            "config.json": ("config.json", 136, "b59c9ed104261ee91ae634e545cded67dd351c9cb80613b54d1fcdd7965eb1a3"),
            "v4_rnnt_e2e_vocab.txt": (
                "v4_rnnt_e2e_vocab.txt",
                9982,
                "4af4f59269ff664ea6a55838b12fa0cb5e07bd5e019202b4d38b3fbc9275e923",
            ),
            "v4_rnnt_encoder.int8.onnx": (
                "v4_rnnt_encoder.int8.onnx",
                246558713,
                "3abfdcb3eb0d5577b217c3e5ccb7ce7a758aa3d44e8f4b5e3ebe27d03d39c157",
            ),
            "v4_rnnt_e2e_decoder.int8.onnx": (
                "v4_rnnt_e2e_decoder.int8.onnx",
                2156586,
                "2a99ad1b0628ed070c1abacfa96625580b9bdc53c698191a4946855e3c42bd5a",
            ),
            "v4_rnnt_e2e_joint.int8.onnx": (
                "v4_rnnt_e2e_joint.int8.onnx",
                695687,
                "e1071b3d31206d9afcc4e9f9e13fea4f8e2fe3f32aaecce1195d1a886849372b",
            ),
        },
        "gigaam-v4-e2e-rnnt",
        "int8",
    ),
}
DEFAULT = "parakeet:v3"


def is_local(spec: str) -> bool:
    return spec in MODELS


def models_root() -> Path:
    root = os.environ.get("HEFFY_MODELS_DIR")
    if root:
        return Path(root).expanduser()
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/Heffy/models"
    from ..home import home_dir, legacy_dir

    root = home_dir() / "models"  # ~/.heffy/models on Windows
    old = legacy_dir()
    if not root.exists() and old is not None and (old / "models").is_dir():
        # An older build's models, until the app's brain moves them (home.migrate_legacy).
        return old / "models"
    return root


def model_dir(spec: str) -> Path:
    return models_root() / MODELS[spec].folder


def other_copies() -> list[Path]:
    """Model folders of another app that may hold the same files (Handy)."""
    return [Path.home() / "Library/Application Support/com.pais.handy/models"] if sys.platform == "darwin" else []


def python_supported() -> bool:
    """The versions the extra's pins have wheels for (pyproject.toml)."""
    return (3, 12) <= sys.version_info[:2] < (3, 14)


def runtime_available() -> bool:
    """Whether the `local-stt` extra is installed. pip and uv write INSTALLER
    after a package's files, so an interrupted install does not count."""
    try:
        return all(
            importlib.metadata.distribution(d).read_text("INSTALLER") for d in ("onnx-asr", "onnxruntime", "numpy")
        )
    except importlib.metadata.PackageNotFoundError:
        return False


def problem(spec: str) -> str | None:
    """Why this model cannot run now and what to do about it, or None."""
    fix = "Download it in Settings > Voice."
    if not python_supported():
        return UNSUPPORTED
    if not runtime_available():
        return NO_RUNTIME
    if not installed(spec):
        return f"The speech model {spec} is not downloaded. {fix}"
    return None


def _complete(folder: Path, files: dict[str, tuple[str, int, str]]) -> bool:
    return all((folder / n).is_file() and (folder / n).stat().st_size == size for n, (_, size, _) in files.items())


def downloaded(exclude: str = "") -> str | None:
    """A speech model on this computer that can run now, other than `exclude`:
    push to talk's fallback when the configured speech-to-text cannot work."""
    for spec in MODELS:
        if spec != exclude and problem(spec) is None:
            return spec
    return None


def installed(spec: str) -> bool:
    """Sizes only: the hashes were checked when the files were written. A
    complete set an earlier catalogue pinned counts too (LocalModel.legacy)."""
    folder = model_dir(spec)
    m = MODELS[spec]
    return any(_complete(folder, files) for files in (m.files, *m.legacy))


def download_problem(exc: httpx.HTTPError, name: str) -> str:
    """What went wrong with a download, in words the app shows as they are."""
    try:
        host = exc.request.url.host or "huggingface.co"
    except RuntimeError:  # an error raised before any request
        host = "huggingface.co"
    if isinstance(exc, httpx.HTTPStatusError):
        code = exc.response.status_code
        return (
            f"The download server answered HTTP {code} for {name}, so nothing was installed. "
            "Try again later; if it keeps failing, the file has moved and Heffy needs an update."
        )
    if isinstance(exc, (httpx.ConnectError, httpx.ConnectTimeout)):
        return f"No connection to the download server ({host}). Check your internet connection and try again."
    if isinstance(exc, httpx.TimeoutException):
        return "The download stopped answering. Check your internet connection and try again."
    return f"The download failed ({type(exc).__name__}). Check your internet connection and try again."


def install(
    spec: str,
    progress: Callable[[float], None] = lambda _: None,
    *,
    copies: Iterable[Path] | None = None,
    http: httpx.Client | None = None,
) -> Path:
    """Copy or download the model. A file appears under its name only after
    its hash matched, so a stopped download never looks installed."""
    model = MODELS[spec]
    folder = model_dir(spec)
    try:
        mkdir_private(folder, mode=0o777)
    except OSError as exc:
        raise LocalSpeechError(f"Cannot create the speech model folder: {exc.strerror or exc}") from exc
    if any(_complete(folder, files) and _verified(folder, files) for files in model.legacy):
        progress(1.0)
        return folder
    total = sum(size for _, size, _ in model.files.values())
    done = 0
    client = http or net.sync_client("https://huggingface.co", follow_redirects=True, timeout=httpx.Timeout(30.0))
    try:
        for name, (remote, size, sha) in model.files.items():
            target = folder / name

            # The helper runs within this iteration with these file values.
            def save(chunks: Iterable[bytes], target=target, size=size, sha=sha, done=done) -> bool:
                digest, got = hashlib.sha256(), 0
                fd, temp_path = tempfile.mkstemp(prefix=f"{target.name}.", suffix=".part", dir=folder)
                part = Path(temp_path)
                try:
                    with os.fdopen(fd, "wb") as f:
                        for chunk in chunks:
                            got += len(chunk)
                            if got > size:
                                return False
                            f.write(chunk)
                            digest.update(chunk)
                            progress(min(1.0, (done + got) / total))
                    if digest.hexdigest() != sha:
                        return False
                    part.replace(target)
                    return True
                finally:
                    part.unlink(missing_ok=True)

            def read(path: Path) -> Iterable[bytes]:
                with path.open("rb") as f:
                    while chunk := f.read(CHUNK):
                        yield chunk

            sources = [target, *(d / model.folder / remote for d in (other_copies() if copies is None else copies))]
            ok = any(p.is_file() and p.stat().st_size == size and save(read(p)) for p in sources)
            failure: httpx.HTTPError | None = None
            mismatch = False
            for revision in () if ok else model.revisions():
                try:
                    with client.stream(
                        "GET", f"https://huggingface.co/{model.repo}/resolve/{revision}/{remote}"
                    ) as resp:
                        resp.raise_for_status()
                        ok = save(resp.iter_bytes(CHUNK))
                except httpx.HTTPStatusError as exc:
                    # Gone from the pinned commit: the next revision may hold the same file.
                    failure = exc
                    if exc.response.status_code in (404, 410):
                        continue
                    break
                except httpx.HTTPError as exc:
                    failure = exc
                    break
                if ok:
                    break
                mismatch = True
            if not ok and (mismatch or failure is None):
                raise LocalSpeechError(f"The downloaded file {name} is not the expected one. Try again.")
            if not ok and failure is not None:
                raise LocalSpeechError(download_problem(failure, name)) from failure
            done += size
    except OSError as exc:
        raise LocalSpeechError(f"Cannot save the speech model: {exc.strerror or exc}") from exc
    finally:
        if http is None:
            client.close()
    return folder


def _verified(folder: Path, files: dict[str, tuple[str, int, str]]) -> bool:
    """Every file in `folder` hashes as listed."""
    for name, (_, _, sha) in files.items():
        digest = hashlib.sha256()
        with (folder / name).open("rb") as f:
            while chunk := f.read(CHUNK):
                digest.update(chunk)
        if digest.hexdigest() != sha:
            return False
    return True


def remove(spec: str) -> None:
    """Delete the model's files. A loaded copy of it is let go first, so it
    stops transcribing (and on Windows holds no file open)."""
    global _model
    folder = model_dir(spec)
    with _lock:
        if _model is not None and _model.spec == spec:
            _model = None
    try:
        shutil.rmtree(folder)
    except OSError as exc:
        if isinstance(exc, FileNotFoundError) and not folder.exists():
            return
        raise LocalSpeechError(f"Cannot remove the speech model: {exc.strerror or exc}") from exc


def language(supported: tuple[str, ...]) -> str:
    """The user's first preferred language the model knows, else its first."""
    wanted = [os.environ.get("HEFFY_SPEECH_LANGUAGE", "")]
    if sys.platform == "darwin":
        try:
            from Foundation import NSLocale

            wanted += list(NSLocale.preferredLanguages())
        except ImportError:
            pass
    if sys.platform == "win32":
        wanted += _windows_languages()
    wanted.append(os.environ.get("LANG", ""))
    for tag in wanted:
        code = tag.replace("_", "-").split("-")[0].lower()
        if code in supported:
            return code
    return supported[0]


def _windows_languages() -> list[str]:
    """The user's Windows display languages, preferred first (en-US, de-DE)."""
    try:
        import ctypes
        from ctypes import wintypes

        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        count, size = wintypes.ULONG(), wintypes.ULONG(0)
        names = 8  # MUI_LANGUAGE_NAME: "en-US", not a language id
        if not kernel32.GetUserPreferredUILanguages(names, ctypes.byref(count), None, ctypes.byref(size)):
            return []
        buf = ctypes.create_unicode_buffer(size.value)
        if not kernel32.GetUserPreferredUILanguages(names, ctypes.byref(count), buf, ctypes.byref(size)):
            return []
        return [x for x in buf[: size.value].split("\0") if x]
    except (OSError, AttributeError):
        return []


def _import_runtime():
    """onnx_asr and onnxruntime. On Windows a missing C++ runtime makes the
    import fail with a DLL error: say which download fixes it."""
    try:
        import onnx_asr
        import onnxruntime as ort
    except ImportError as exc:
        if sys.platform == "win32" and "DLL" in str(exc):
            raise LocalSpeechError("Speech needs the VC++ runtime. See log.", f"{VC_RUNTIME} ({exc})") from exc
        raise
    return onnx_asr, ort


class Model:
    def __init__(self, spec: str):
        import numpy as np

        onnx_asr, ort = _import_runtime()

        m = MODELS[spec]
        opts = ort.SessionOptions()
        opts.intra_op_num_threads = min(THREADS, os.cpu_count() or 1)
        opts.log_severity_level = 3
        self.np, self.spec = np, spec
        self.options = {"language": language(m.languages)} if m.languages else {}
        self.asr = onnx_asr.load_model(
            m.kind, str(model_dir(spec)), quantization=m.variant, sess_options=opts, providers=["CPUExecutionProvider"]
        )

    def transcribe(self, pcm: bytes, rate: int, language_hint: str = "") -> str:
        np = self.np
        wave = np.frombuffer(pcm[: len(pcm) // 2 * 2], np.int16).astype(np.float32) / 32768
        if rate != RATE and len(wave):
            at = np.arange(int(len(wave) * RATE / rate)) * rate / RATE
            wave = np.interp(at, np.arange(len(wave)), wave).astype(np.float32)
        if len(wave) < RATE // 10:
            return ""
        # The loaded model is shared. Override its default only for this utterance.
        options = {"language": language_hint} if language_hint in MODELS[self.spec].languages else self.options
        text = str(self.asr.recognize(wave, sample_rate=RATE, **options))
        return " ".join(text.replace("<unk>", "").split())  # a mark it cannot write, such as «: no part of the words


_model: Model | None = None
_lock = threading.Lock()  # one load, and one utterance at a time


def _run(spec: str, pcm: bytes | None, rate: int = RATE, language_hint: str = "") -> str:
    global _model
    with _lock:
        if _model is None or _model.spec != spec:
            if why := problem(spec):
                raise LocalSpeechError(why)
            _model = None  # free the other one first
            _model = Model(spec)
        return _model.transcribe(pcm, rate, language_hint) if pcm is not None else ""


def ready(spec: str) -> bool:
    """True when this model is loaded, so a transcript takes a fraction of a second."""
    model = _model
    return model is not None and model.spec == spec


def preload(spec: str, after: Callable[[], None] | None = None) -> None:
    """Load the model in the background, so the first request does not wait. `after` returns when its turn has come;
    a request that comes sooner loads it at once."""

    def load() -> None:
        if after is not None:
            after()
        _run(spec, None)

    if problem(spec) is None:
        threading.Thread(target=load, name="speech-model", daemon=True).start()


class LocalTranscription:
    def __init__(self, spec: str, language_hint: str = ""):
        self.name = spec
        self.language_hint = language_hint
        self.last_ms = 0.0

    async def warm(self) -> None:
        """Load the model now (seconds), so the first request does not wait."""
        await asyncio.to_thread(_run, self.name, None)

    async def transcribe(self, pcm: bytes, rate: int) -> str:
        t0 = time.perf_counter()
        text = await asyncio.to_thread(_run, self.name, pcm, rate, self.language_hint)
        self.last_ms = (time.perf_counter() - t0) * 1000
        return text
