"""A vision model Heffy runs itself on this PC ("Keep it on this PC").

llama.cpp's own Windows build of `llama-server` (Vulkan, falls back to the
CPU) serves an open vision model. Both come from their publishers' official
hosts, pinned by SHA-256 like the speech catalogue (audio/local_speech.py):
the runner from llama.cpp's GitHub release, the model from the publisher's
repository on Hugging Face. Downloads resume where they stopped; a file gets
its real name only after its hash matched.

In an installed Heffy the runner is not downloaded at all: the installer puts
it in Program Files\\Heffy\\brain\\runner (packaging/stage-runner.py, the
same pinned files), where only administrators can change it, so no program
of this user can add a library to it between the check and the start. Only
a brain that runs from a source checkout downloads the runner, into the
models folder.

Every file the runner loads is pinned here too, and checked again at every
start: the brain opens the program, its libraries and the model so that no
one can change, move or delete them, hashes them through those handles and
keeps them open while the runner lives. It refuses a file it did not unpack,
a folder that is a link, and a folder or file that anyone but this user and
the system may change (_win32.only_trusted_can_write, as for the brain's own
Python). The runner works in its own folder: llama.cpp loads its backends
from the program's folder and the working one.

The runner listens on 127.0.0.1 only, on a free port, with a fresh secret
in its environment (never on its command line). The brain puts it in its own
kill-on-close job, so it ends with the brain even without the app. Before a
request goes out, the brain checks that the other end of the connection
belongs to the very process it started (the Windows TCP table), so another
program that takes the port never sees a screenshot. Nothing here connects
anywhere else: the runner runs with --offline.

Measured December 2026 on an i5-12400F and an RTX 3060: see
REPORT-ALT-OFFLINE.md and `heffy offline bench`.
"""

from __future__ import annotations

import asyncio
import atexit
import base64
import ctypes
import hashlib
import io
import os
import re
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import zipfile
from collections import deque
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Mapping
from urllib.parse import urlsplit

import httpx

from . import net

CHUNK = 1 << 20
CREATE_NO_WINDOW = 0x08000000
CREATE_SUSPENDED = 0x00000004
START_TIMEOUT_S = 300.0  # a cold start reads 1.9 GB from disk
WINDOWS_ONLY = "Heffy runs its own model on Windows only. On this computer, connect Ollama or LM Studio instead."


class LocalVisionError(RuntimeError):
    """Something the person should read, as it is."""


@dataclass(frozen=True)
class Pinned:
    name: str  # saved file name
    url: str
    size: int
    sha256: str


@dataclass(frozen=True)
class Runner:
    folder: str
    archive: Pinned
    # What is unpacked from the archive and checked at every start:
    # name -> (size, SHA-256). Nothing else of the archive is unpacked.
    files: Mapping[str, tuple[int, str]]
    program: str = "llama-server.exe"


@dataclass(frozen=True)
class VisionModel:
    title: str
    folder: str
    model: Pinned
    mmproj: Pinned
    # Image tokens: Qwen3-VL points better with at least 1024 (llama.cpp's own
    # warning), 0 keeps llama.cpp's default.
    min_image_tokens: int = 0

    @property
    def files(self) -> tuple[Pinned, Pinned]:
        return (self.model, self.mmproj)


# llama.cpp b13368 is the build of release v1.2.0 (commit 7b923e6, 16 Dec
# 2026). The Vulkan zip runs on NVIDIA, AMD and Intel graphics and falls back
# to the CPU when there is no Vulkan driver (its CPU backends are inside).
RUNNER = Runner(
    "llama-b13368-vulkan-x64",
    Pinned(
        "llama-b13368-bin-win-vulkan-x64.zip",
        "https://github.com/ggml-org/llama.cpp/releases/download/b13368/llama-b13368-bin-win-vulkan-x64.zip",
        30696248,
        "77549767d85ad0fa04d8c5823394baad7b24ee032e2f444b065c65d51e125a07",
    ),
    # llama-server and everything it loads (its imports, read from the PE
    # headers, and ggml's backends). Not ggml-rpc.dll, the network backend,
    # nor the other programs of the archive.
    {
        "ggml-base.dll": (889344, "71ece3f497486a5cd3c08893039b0ae44a8eae3833c157b7ef55e475ba3892c1"),
        "ggml-cpu-alderlake.dll": (1544192, "3bcf7f7d7f01101e189cbb5758fc33ac9e0f3241d6f9134c1ee792b47077cf90"),
        "ggml-cpu-cannonlake.dll": (1781760, "f9fb5c4033e0655cf11586cba2d3d0100592260e96fcb7351b20ac14fa837537"),
        "ggml-cpu-cascadelake.dll": (1751552, "cbf18d2dd1f2a394c1351ae9ecaeb2b0ccf62592c7120d94b697acd9104b5c64"),
        "ggml-cpu-cooperlake.dll": (1760256, "f8e5d7440010aa6ebe6d0d0fcee4e3c0b53d6c395ce1c6c25227fff769a893fd"),
        "ggml-cpu-haswell.dll": (1551872, "f172cffa8600ade4d46d8c0ea403c5f3159b48d589202cfb058a6befd2355c77"),
        "ggml-cpu-icelake.dll": (1760256, "cdad66b5ed5ad8ad16e63f5a77eda192029dac2b1e9808e0810aba174531aadb"),
        "ggml-cpu-ivybridge.dll": (1418240, "2192762a2ddf644c67635d2916422be1488a19d84e6de20bc9b142e59d3aeb90"),
        "ggml-cpu-piledriver.dll": (1413120, "10c72c810179201b4a6f801a37593f724580f833cde7be6c827bd50df1edb479"),
        "ggml-cpu-sandybridge.dll": (1390080, "7fd77da17d81509ede9978177f95d8590e3157bb9d2fb00ae7f71b38a3614ec0"),
        "ggml-cpu-sapphirerapids.dll": (2038784, "0c736ece3cd7d1c9b53d41a0caa2d8beee5d6ab927582585e3439f1a5caa6c3c"),
        "ggml-cpu-skylakex.dll": (1773056, "d71160cdb034b017c238b352cbbbbe6750d7a9358245183e608ff55df2c843e5"),
        "ggml-cpu-sse42.dll": (1012736, "4b80a936290ef3a493569c122ae7b0751cb56fd721640c9d70592a9f83a771d8"),
        "ggml-cpu-x64.dll": (1000448, "d23cd00a3fe8eed14f99b91a73187f2d1e900d0ddfb8673780159d14e223d416"),
        "ggml-cpu-zen4.dll": (1769472, "e72f464e72aa0f2ceb876bbc33efab741e7de67a62c02fb94160cac5653f5eaf"),
        "ggml-vulkan.dll": (7783936, "9eed4cc83f20c1d04f8085b8a2fb0aa6f33ab3eec24de43b8a4f1efbacbdc3fd"),
        "ggml.dll": (78848, "7e929a23a5c800668d81862aad853286cf23c828651bf8adfef38567c85fd3d7"),
        "libomp.dll": (856064, "1e4222f195d84e7355109d778e751dfe3c085e42c947f7fe3d7853181329dd40"),
        "llama-common.dll": (8876032, "953a9c36db72f4edc162a728ef9cb9b02da7d85bbb0d1b0eaeb031a552361ebb"),
        "llama-server-impl.dll": (10365440, "31923b72b5b436294df62dc2804ece4bbffc30228166bc0cad6b9e3f63b6703c"),
        "llama-server.exe": (10240, "489ac235aecb3e3778bc2d42dec27d9eb06079cffbd9471a3d20dc97dd68fae2"),
        "llama.dll": (4456960, "626c7a7d36af55e49eafafa7027006d3acce3514330be559d9c49376d7251d8e"),
        "mtmd.dll": (3492352, "987ae9aba8773228d4c0043a60f0ffff833693fc9e2c0fd6268f4f2058119ca2"),
    },
)

_QWEN3_VL_2B = "https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/52d6c8ffea26cc873ac5ad116f8631268d7eb503/"
MODELS: dict[str, VisionModel] = {
    # Qwen's own GGUF build (Apache-2.0). Picked by the measurements in
    # REPORT-ALT-OFFLINE.md: the best hits per second of the models measured.
    "qwen3-vl-2b": VisionModel(
        "Qwen3-VL 2B",
        "qwen3-vl-2b-instruct-q4km",
        Pinned(
            "Qwen3VL-2B-Instruct-Q4_K_M.gguf",
            _QWEN3_VL_2B + "Qwen3VL-2B-Instruct-Q4_K_M.gguf",
            1107409952,
            "089d75c52f4b7ffc56ba998ffc50aae89fcafc755f9e7208aacca281dca6c2ae",
        ),
        Pinned(
            "mmproj-Qwen3VL-2B-Instruct-F16.gguf",
            _QWEN3_VL_2B + "mmproj-Qwen3VL-2B-Instruct-F16.gguf",
            819394848,
            "c3d5afbef5287953acd57b4043d2269456e5761a4eaccb3b71b062996970aea5",
        ),
    ),
}
DEFAULT = "qwen3-vl-2b"
VENDOR = "local"  # provider spec "local:qwen3-vl-2b"

# Where a download may go, redirects included: the publishers' hosts and
# their CDNs (GitHub release assets, Hugging Face's xet/LFS storage).
DOWNLOAD_HOSTS = (
    "github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
    "huggingface.co",
)
DOWNLOAD_DOMAINS = (".hf.co", ".huggingface.co")


def supported() -> bool:
    return sys.platform == "win32"


def models_root() -> Path:
    from .audio.local_speech import models_root as root

    return root()


BUNDLED = "runner"  # <install>\\brain\\runner, next to <install>\\brain\\python
NO_RUNNER = (
    "This copy of Heffy came without the program that runs the model on this PC. "
    "Install the latest Heffy from its site, then try again."
)


def installed_brain() -> bool:
    """This brain is the one the installer put in Program Files:
    <install>\\brain\\python\\python.exe. No variable of the environment
    changes the answer."""
    exe = Path(sys.executable)
    return exe.parent.name.lower() == "python" and exe.parent.parent.name.lower() == "brain"


def bundled_runner() -> Path | None:
    """The runner the installer put next to this brain's Python, if any."""
    if not installed_brain():
        return None
    d = Path(sys.executable).parent.parent / BUNDLED
    return d if d.is_dir() else None


def runner_dir() -> Path:
    return bundled_runner() or models_root() / RUNNER.folder


def model_dir(spec: str) -> Path:
    return models_root() / MODELS[spec].folder


def spec_model(spec: str) -> str:
    """ "local:qwen3-vl-2b" or "qwen3-vl-2b" -> "qwen3-vl-2b", else ValueError."""
    name = spec.split(":", 1)[1] if spec.startswith(VENDOR + ":") else spec
    if name not in MODELS:
        raise ValueError(f"unknown local model {name!r}; known: {', '.join(MODELS)}")
    return name


# --- what is on disk ---------------------------------------------------------


def runner_installed() -> bool:
    """Every pinned file is there with its size (hashes: `hold`, at every start)."""
    d = runner_dir()
    try:
        return all((d / name).stat().st_size == size for name, (size, _) in RUNNER.files.items())
    except OSError:
        return False


def _runner_whole() -> bool:
    """The runner folder holds exactly the pinned files, hashes included."""
    d = runner_dir()
    try:
        if sorted(p.name for p in d.iterdir()) != sorted(RUNNER.files):
            return False
        return all(_sha256(d / name) == sha for name, (_, sha) in RUNNER.files.items())
    except OSError:
        return False


def model_installed(spec: str) -> bool:
    d = model_dir(spec)
    return all((d / f.name).is_file() and (d / f.name).stat().st_size == f.size for f in MODELS[spec].files)


def installed(spec: str = DEFAULT) -> bool:
    return supported() and runner_installed() and model_installed(spec)


def _part(target: Path) -> Path:
    return target.with_name(target.name + ".part")


def _have(target: Path, size: int, sha: str | None = None) -> int:
    """Bytes of `target` already here, finished or partial. With `sha`, a
    finished file counts only when it is the pinned one."""
    for p in (target, _part(target)):
        try:
            n = p.stat().st_size
        except OSError:
            continue
        if p == target and n == size:
            if sha is not None and _sha256(p) != sha:
                continue  # the right size, another file: `fetch` will replace it
            return size
        if p != target:
            return min(n, size)
    return 0


def to_download(spec: str = DEFAULT, *, verify: bool = False) -> tuple[int, int]:
    """(bytes still to fetch, total bytes) of the runner and the model. The
    runner of the installer is not downloaded, so it is not in the sum.
    `verify`: hash what is here (seconds for the model) instead of trusting
    its size: a file of the right size that is not the pinned one is still
    to be fetched."""
    bundled = bundled_runner() is not None
    total = (0 if bundled else RUNNER.archive.size) + sum(f.size for f in MODELS[spec].files)
    if bundled:
        have = 0
    elif _runner_whole() if verify else runner_installed():
        have = RUNNER.archive.size
    else:
        have = _have(models_root() / RUNNER.archive.name, RUNNER.archive.size)
    d = model_dir(spec)
    have += sum(_have(d / f.name, f.size, f.sha256 if verify else None) for f in MODELS[spec].files)
    return total - have, total


def whole(spec: str = DEFAULT) -> bool:
    """Everything is here and is the pinned file, hashes included."""
    return supported() and _runner_whole() and to_download(spec, verify=True)[0] == 0


DAMAGED_RUNNER = "The program that came with Heffy for the model on this PC is damaged. Reinstall Heffy."
_NO_ASCII = (
    "Heffy cannot give the model to its program: the name of the folder the models would go in has letters "
    "the program cannot read, and this drive keeps no short names for it. Pick another model in Settings."
)


def ascii_problem(spec: str = DEFAULT) -> str | None:
    """Why the runner of the installer could not be given the model's path
    (a profile with non-Latin letters on a drive with no short names), asked
    before anything is downloaded."""
    if bundled_runner() is None or not supported():
        return None
    p = Path(os.path.abspath(model_dir(spec)))
    while not p.exists() and p != p.parent:
        p = p.parent
    try:
        _ascii_path(p)
    except LocalVisionError as exc:
        return str(exc)
    return None


def plan_problem(spec: str = DEFAULT) -> str | None:
    """What `offline plan` reports at once: this PC (or this copy of Heffy)
    cannot run the model, however much is downloaded."""
    if not supported():
        return WINDOWS_ONLY
    if installed_brain():
        if bundled_runner() is None:
            return NO_RUNNER
        if not _runner_whole():
            return DAMAGED_RUNNER
        return ascii_problem(spec)
    return None


def problem(spec: str = DEFAULT) -> str | None:
    if not supported():
        return WINDOWS_ONLY
    if installed_brain() and bundled_runner() is None:
        return NO_RUNNER
    if not installed(spec):
        return f"The model {MODELS[spec].title} is not on this PC yet. Download it in Settings > Models."
    return None


# --- writing only to plain files of our own ---------------------------------

_FILE_ATTRIBUTE_REPARSE_POINT = 0x400  # also used by `hold`


def _plain_problem(path: Path) -> str | None:
    """Why `path` (if it exists) is not a plain file of its own: a link of
    any kind, or one more name of a file that lives elsewhere."""
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return None
    except OSError as exc:
        return exc.strerror or str(exc)
    if getattr(st, "st_file_attributes", 0) & _FILE_ATTRIBUTE_REPARSE_POINT or os.path.islink(path):
        return "a link to another place"
    if st.st_nlink > 1:
        return "another name of a file kept elsewhere"
    return None


def _drop_link(path: Path) -> None:
    """A link left where Heffy is about to write (a `.part` file that points
    at another file) is removed itself, never followed: unlinking removes
    the name only, the file it pointed at is not touched."""
    if _plain_problem(path) is None:
        return
    try:
        path.unlink()
    except OSError:
        try:
            path.rmdir()  # a folder junction
        except OSError as exc:
            raise LocalVisionError(
                f"Cannot save the local model: {path} is a link and cannot be removed ({exc.strerror or exc})."
            ) from exc


def _open_plain(path: Path, mode: str):
    """Open `path` for writing ("wb": from the start, "ab": appending), and
    only if what got opened is a plain file of its own. The check is made on
    the open handle, so what is checked is what is written: a link planted
    in between is refused, not followed, and nothing is truncated before."""
    if sys.platform != "win32":
        return open(path, mode)
    import msvcrt
    from ctypes import wintypes

    k = _kernel32()

    class Info(ctypes.Structure):
        _fields_ = [("attrs", wintypes.DWORD), ("created", wintypes.FILETIME), ("accessed", wintypes.FILETIME),
                    ("written", wintypes.FILETIME), ("volume", wintypes.DWORD), ("size_high", wintypes.DWORD),
                    ("size_low", wintypes.DWORD), ("links", wintypes.DWORD), ("index_high", wintypes.DWORD),
                    ("index_low", wintypes.DWORD)]  # fmt: skip

    k.GetFileInformationByHandle.argtypes = [wintypes.HANDLE, ctypes.POINTER(Info)]
    k.CloseHandle.argtypes = [wintypes.HANDLE]
    generic_read, generic_write, share_read, open_always = 0x80000000, 0x40000000, 0x1, 4
    normal, open_reparse = 0x80, 0x00200000
    h = k.CreateFileW(
        str(path), generic_read | generic_write, share_read, None, open_always, normal | open_reparse, None
    )
    if not h or h == ctypes.c_void_p(-1).value:
        err = ctypes.get_last_error()
        raise OSError(err, ctypes.FormatError(err).strip(), str(path))
    info = Info()
    if (
        not k.GetFileInformationByHandle(h, ctypes.byref(info))
        or info.attrs & _FILE_ATTRIBUTE_REPARSE_POINT
        or info.links > 1
    ):
        k.CloseHandle(h)
        raise LocalVisionError(
            f"Heffy does not write to {path}: it is a link to another file. Delete it and try again."
        )
    fd = msvcrt.open_osfhandle(h, os.O_BINARY | (os.O_APPEND if "a" in mode else 0))
    f = os.fdopen(fd, mode)
    if "w" in mode:
        f.truncate(0)
    return f


def _no_links_above(d: Path) -> None:
    """Before anything is made, written or removed in or under `d`: no folder
    of the path from the drive down is a link (a junction put in place of
    `.heffy` would send all of it elsewhere), and the drive is a local one.
    What does not exist yet cannot be a link."""
    for p in _chain(d):
        try:
            attrs = os.lstat(p).st_file_attributes
        except FileNotFoundError:
            continue
        except OSError as exc:
            raise LocalVisionError(
                f"Heffy cannot check {p} ({exc.strerror or exc}), so it does not save the model there."
            ) from exc
        if attrs & _FILE_ATTRIBUTE_REPARSE_POINT:
            raise LocalVisionError(f"{p} is a link to another place, so Heffy does not touch the model there.")
    if sys.platform == "win32" and _kernel32().GetDriveTypeW(Path(os.path.abspath(d)).anchor) == 4:  # DRIVE_REMOTE
        raise LocalVisionError(
            f"{Path(os.path.abspath(d)).anchor} is a network drive, so Heffy does not save the model there."
        )


def _guard_dir(d: Path) -> None:
    """Before anything is written in `d`: it and what is above it are not
    links and only this user and the system can change it (the check `hold`
    makes at every start)."""
    _no_links_above(d)
    if not _trusted(d):
        raise LocalVisionError(
            f"The folder {d} lets other programs or users change it, so Heffy does not save the model there."
        )


# --- downloads ---------------------------------------------------------------


def allowed_download(url: httpx.URL | str) -> bool:
    u = httpx.URL(str(url))
    host = (u.host or "").lower()
    return u.scheme == "https" and (host in DOWNLOAD_HOSTS or host.endswith(DOWNLOAD_DOMAINS))


def download_client(transport: httpx.BaseTransport | None = None) -> httpx.Client:
    """net.py's client (no proxy or roots from the environment, certifi), and
    every request, each redirect included, only to the publishers' hosts.
    `transport`: tests only."""

    def check(request: httpx.Request) -> None:
        if not allowed_download(request.url):
            raise httpx.UnsupportedProtocol(f"Heffy does not download from {request.url.host or request.url}")

    return net.sync_client(
        "https://huggingface.co",
        follow_redirects=True,
        timeout=httpx.Timeout(30.0),
        event_hooks={"request": [check]},
        **({"transport": transport} if transport is not None else {}),
    )


def download_problem(exc: httpx.HTTPError, name: str) -> str:
    from .audio.local_speech import download_problem as words

    return words(exc, name)


def fetch(
    client: httpx.Client,
    item: Pinned,
    target: Path,
    progress: Callable[[int], None] = lambda _: None,
) -> None:
    """Download `item` to `target`, continuing a `.part` file a stopped
    download left. progress(bytes of this file so far)."""
    if target.is_file() and target.stat().st_size == item.size:
        # Hashed again: a file of the right size may still be another one.
        if _sha256(target) == item.sha256:
            progress(item.size)
            return
        target.unlink()
    part = _part(target)
    target.parent.mkdir(parents=True, exist_ok=True)
    for attempt in (0, 1):  # a second, clean attempt if the partial file was bad
        _drop_link(part)
        digest = hashlib.sha256()
        # One handle from the hash of what is there to the last byte, shared
        # for reading only: nobody can change the bytes already hashed.
        with _open_plain(part, "a+b") as f:
            f.seek(0, 2)
            have = f.tell()
            if have > item.size:
                f.truncate(0)
                have = 0
            if have:
                f.seek(0)
                while chunk := f.read(CHUNK):
                    digest.update(chunk)
                f.seek(0, 2)
            progress(have)
            headers = {"range": f"bytes={have}-"} if 0 < have < item.size else {}
            if have < item.size:
                with client.stream("GET", item.url, headers=headers) as resp:
                    if resp.status_code == 416 and have:
                        f.truncate(0)
                        continue
                    resp.raise_for_status()
                    if have and resp.status_code != 206:
                        # The server sent the whole file: start over.
                        f.truncate(0)
                        digest, have = hashlib.sha256(), 0
                    elif have:
                        start = re.match(r"bytes (\d+)-", resp.headers.get("content-range", ""))
                        if not start or int(start.group(1)) != have:
                            resp.close()
                            f.truncate(0)
                            continue
                    for chunk in resp.iter_bytes(CHUNK):
                        have += len(chunk)
                        if have > item.size:
                            break
                        f.write(chunk)
                        digest.update(chunk)
                        progress(have)
        if have == item.size and digest.hexdigest() == item.sha256:
            part.replace(target)
            return
        part.unlink(missing_ok=True)
        if attempt:
            break
    raise LocalVisionError(f"The downloaded file {item.name} is not the expected one, so it was deleted. Try again.")


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(CHUNK):
            digest.update(chunk)
    return digest.hexdigest()


def _extract(zip_path: Path, folder: Path) -> None:
    """The runner's pinned files, flat, into `folder` (made in one rename).
    `zip_path` was hashed by `fetch` in the same install; each file it gives
    is hashed against its own pin as well."""
    tmp = Path(tempfile.mkdtemp(prefix=folder.name + ".", suffix=".tmp", dir=folder.parent))
    try:
        with zipfile.ZipFile(zip_path) as z:
            for info in z.infolist():
                if info.is_dir():
                    continue
                name = info.filename
                # The release zip is flat: a folder, drive or ".." in a name is not it.
                if not name or name in (".", "..") or any(c in name for c in "/\\:") or name != Path(name).name:
                    raise LocalVisionError("The runner archive has an unexpected file name.")
                if name not in RUNNER.files:
                    continue
                size, sha = RUNNER.files[name]
                digest = hashlib.sha256()
                with z.open(info) as src, (tmp / name).open("wb") as dst:
                    while chunk := src.read(CHUNK):
                        digest.update(chunk)
                        dst.write(chunk)
                if info.file_size != size or digest.hexdigest() != sha:
                    raise LocalVisionError(f"The runner file {name} is not the expected one.")
        missing = [n for n in RUNNER.files if not (tmp / n).is_file()]
        if missing:
            raise LocalVisionError(f"The runner archive has no {missing[0]}.")
        if folder.exists():
            shutil.rmtree(folder)
        tmp.replace(folder)
    finally:
        if tmp.exists():
            shutil.rmtree(tmp, ignore_errors=True)


def install(
    spec: str = DEFAULT,
    progress: Callable[[int, int], None] = lambda done, total: None,
    *,
    client: httpx.Client | None = None,
) -> None:
    """Runner and model, resumable. progress(bytes done, bytes in all)."""
    if not supported():
        raise LocalVisionError(WINDOWS_ONLY)
    m = MODELS[spec]
    total = (0 if bundled_runner() is not None else RUNNER.archive.size) + sum(f.size for f in m.files)
    if installed_brain() and bundled_runner() is None:
        raise LocalVisionError(NO_RUNNER)
    if why := ascii_problem(spec):
        raise LocalVisionError(why)
    http = client or download_client()
    root = models_root()
    try:
        _no_links_above(root)  # before even one folder is made
        root.mkdir(parents=True, exist_ok=True)
        _guard_dir(root)
        if bundled_runner() is None:
            _no_links_above(runner_dir())
            if os.path.lexists(runner_dir()):  # also a link that leads nowhere
                _guard_dir(runner_dir())
        # A paused install can be killed while it unpacks: its folder stays.
        for left in root.glob(RUNNER.folder + ".*.tmp"):
            shutil.rmtree(left, ignore_errors=True)
        base = 0
        if bundled_runner() is not None:
            if not _runner_whole():
                raise LocalVisionError(DAMAGED_RUNNER)
        elif installed_brain():
            raise LocalVisionError(NO_RUNNER)
        elif _runner_whole():
            progress(RUNNER.archive.size, total)
        else:
            z = root / RUNNER.archive.name
            fetch(http, RUNNER.archive, z, lambda n: progress(n, total))
            _extract(z, runner_dir())
            z.unlink(missing_ok=True)
        base = 0 if bundled_runner() is not None else RUNNER.archive.size
        d = model_dir(spec)
        _no_links_above(d)
        d.mkdir(parents=True, exist_ok=True)
        _guard_dir(d)
        for f in m.files:
            fetch(http, f, d / f.name, lambda n, b=base: progress(b + n, total))
            base += f.size
    except httpx.HTTPError as exc:
        raise LocalVisionError(download_problem(exc, "the local model")) from exc
    except OSError as exc:
        raise LocalVisionError(f"Cannot save the local model: {exc.strerror or exc}") from exc
    finally:
        if client is None:
            http.close()


def remove(spec: str = DEFAULT) -> None:
    """The runner (stopped first) and the model, with any partial files."""
    stop()
    root = models_root()
    # The installer's runner is not ours to remove.
    targets = (model_dir(spec),) if bundled_runner() else (runner_dir(), model_dir(spec))
    for p in (root, *targets):
        _no_links_above(p)
    for p in targets:
        try:
            shutil.rmtree(p)
        except FileNotFoundError:
            pass
        except OSError as exc:
            raise LocalVisionError(f"Cannot remove the local model: {exc.strerror or exc}") from exc
    _part(root / RUNNER.archive.name).unlink(missing_ok=True)
    (root / RUNNER.archive.name).unlink(missing_ok=True)


# --- which process is on the other end ---------------------------------------


class _MIB_TCPROW_OWNER_PID(ctypes.Structure):
    _fields_ = [
        ("state", ctypes.c_uint32),
        ("local_addr", ctypes.c_uint32),
        ("local_port", ctypes.c_uint32),
        ("remote_addr", ctypes.c_uint32),
        ("remote_port", ctypes.c_uint32),
        ("pid", ctypes.c_uint32),
    ]


def _tcp_rows() -> list[tuple[int, int, int, int, int]]:
    """(local addr, local port, remote addr, remote port, pid) of every IPv4
    TCP socket (GetExtendedTcpTable, TCP_TABLE_OWNER_PID_ALL)."""
    iphlpapi = ctypes.WinDLL("iphlpapi")
    size = ctypes.c_uint32(0)
    af_inet, owner_pid_all = 2, 5
    iphlpapi.GetExtendedTcpTable(None, ctypes.byref(size), False, af_inet, owner_pid_all, 0)
    for _ in range(5):
        buf = ctypes.create_string_buffer(size.value + 4096)
        size = ctypes.c_uint32(len(buf))
        rc = iphlpapi.GetExtendedTcpTable(buf, ctypes.byref(size), False, af_inet, owner_pid_all, 0)
        if rc == 0:
            break
        if rc != 122:  # ERROR_INSUFFICIENT_BUFFER: the table grew, try again
            raise OSError(rc, "GetExtendedTcpTable failed")
    else:
        raise OSError(122, "GetExtendedTcpTable kept growing")
    count = ctypes.c_uint32.from_buffer(buf).value
    rows = (_MIB_TCPROW_OWNER_PID * count).from_buffer(buf, 4)

    def port(p: int) -> int:
        return socket.ntohs(p & 0xFFFF)

    return [(r.local_addr, port(r.local_port), r.remote_addr, port(r.remote_port), r.pid) for r in rows]


_LOOPBACK = int.from_bytes(socket.inet_aton("127.0.0.1"), "little")


def peer_pid(client_port: int, server_port: int) -> int | None:
    """The process holding the server end of our loopback connection from
    `client_port` to 127.0.0.1:`server_port`, or None."""
    for laddr, lport, raddr, rport, pid in _tcp_rows():
        if laddr == _LOOPBACK and lport == server_port and raddr == _LOOPBACK and rport == client_port:
            return pid
    return None


class NotOurs(httpx.ConnectError):
    pass


def owned_transport(pid: Callable[[], int | None], *, check: Callable[[int, int], int | None] = peer_pid):
    """An httpx transport that connects to 127.0.0.1 only and drops the
    connection before anything is sent unless its other end belongs to the
    process `pid()` names (the runner the brain started)."""
    import httpcore

    class Backend(httpcore.AsyncNetworkBackend):
        def __init__(self) -> None:
            self.inner = httpcore.AnyIOBackend()

        async def connect_tcp(self, host, port, timeout=None, local_address=None, socket_options=None):
            if host not in ("127.0.0.1", b"127.0.0.1"):
                raise NotOurs("the local model is reached on 127.0.0.1 only")
            stream = await self.inner.connect_tcp(host, port, timeout, local_address, socket_options)
            sock = stream.get_extra_info("socket")
            want = pid()
            try:
                mine = sock.getsockname()[1]
                ok = want is not None and await asyncio.to_thread(check, mine, port) == want
            except OSError:
                ok = False
            if not ok:
                await stream.aclose()
                raise NotOurs("another program answered on the local model's port, so nothing was sent")
            return stream

        async def connect_unix_socket(self, *a, **k):  # pragma: no cover - never used
            raise NotOurs("no unix sockets")

        async def sleep(self, seconds: float) -> None:
            await self.inner.sleep(seconds)

    transport = httpx.AsyncHTTPTransport(trust_env=False)
    transport._pool = httpcore.AsyncConnectionPool(network_backend=Backend(), http1=True, http2=False)
    return transport


# --- the files, checked and held at every start ------------------------------

_BROKEN = "The model on this PC was changed after it was downloaded ({}). Remove it in Settings > Models and download it again."


def _trusted_default(path: Path) -> bool:
    from ._win32 import only_trusted_can_write

    return only_trusted_can_write(str(path))


# Can anyone but this user and the system change `path`? Tests replace it.
_trusted: Callable[[Path], bool] = _trusted_default


class Held:
    """Handles on the runner's and the model's files and folders, open so
    that nobody can write, move or delete them, until `close`."""

    def __init__(self) -> None:
        self.fds: list[int] = []
        self.handles: list[int] = []
        self.runner = runner_dir()

    def close(self) -> None:
        import ctypes

        fds, self.fds = self.fds, []
        handles, self.handles = self.handles, []
        for fd in fds:
            try:
                os.close(fd)
            except OSError:
                pass
        for h in handles:
            ctypes.windll.kernel32.CloseHandle(ctypes.c_void_p(h))

    def added(self) -> str | None:
        """A file in the runner folder that is not one of its pins (checked
        once more after the start: a folder handle does not stop new files)."""
        try:
            extra = sorted(set(p.name for p in self.runner.iterdir()) - set(RUNNER.files))
        except OSError as exc:
            return str(exc)
        return extra[0] if extra else None


def _kernel32():
    from ctypes import wintypes

    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.CreateFileW.restype = wintypes.HANDLE
    k.CreateFileW.argtypes = [
        wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE,
    ]  # fmt: skip
    k.GetFileAttributesW.restype = wintypes.DWORD
    k.GetFileAttributesW.argtypes = [wintypes.LPCWSTR]
    k.GetDriveTypeW.restype = wintypes.UINT
    k.GetDriveTypeW.argtypes = [wintypes.LPCWSTR]
    return k


def _open_shut(k, path: Path, folder: bool) -> int:
    """Open `path` for reading, shared for reading only (no one may write,
    rename or delete it while open), the link itself if it is one."""
    generic_read, list_dir, share_read, open_existing = 0x80000000, 0x1, 0x1, 3
    backup, open_reparse = 0x02000000, 0x00200000
    access = list_dir if folder else generic_read
    flags = open_reparse | (backup if folder else 0)
    h = k.CreateFileW(str(path), access, share_read, None, open_existing, flags, None)
    if not h or h == ctypes.c_void_p(-1).value:
        err = ctypes.get_last_error()
        if err in (2, 3):  # not found
            raise LocalVisionError(_BROKEN.format(f"{path.name} is missing"))
        raise LocalVisionError(
            f"Heffy cannot open {path} to check it ({ctypes.FormatError(err).strip()}). Close the program that uses it and try again."
        )
    return h


def _chain(path: Path) -> list[Path]:
    """Every folder from the drive's root down to `path`, as plain
    absolute local-drive paths: a network or device path is refused, so
    there is no place on the way that another computer owns."""
    full = Path(os.path.abspath(path))
    drive = full.drive
    if len(drive) != 2 or drive[1] != ":" or not drive[0].isalpha() or not full.is_absolute():
        raise LocalVisionError(f"{full} is not a path on a local drive, so Heffy does not run the model from there.")
    return [*reversed(full.parents), full] if full != Path(full.anchor) else [full]


def hold(spec: str = DEFAULT, *, trusted: Callable[[Path], bool] | None = None) -> Held:
    """Check every file the runner will load and keep it shut until the
    returned `Held` is closed: no link on any folder of the path from the
    drive down (each of them is held too, so it cannot be swapped for a link
    after the check), only this user and the system may change the models
    folders and files, nothing added to the runner folder, every hash its
    pin. Raises LocalVisionError with what to do."""
    if not supported():
        raise LocalVisionError(WINDOWS_ONLY)
    import msvcrt

    check = trusted or _trusted
    k = _kernel32()
    held = Held()
    m = MODELS[spec_model(spec)]
    files = [(runner_dir() / name, size, sha) for name, (size, sha) in RUNNER.files.items()]
    files += [(model_dir(spec_model(spec)) / f.name, f.size, f.sha256) for f in m.files]
    try:
        root = Path(os.path.abspath(models_root()))
        guarded = {root, Path(os.path.abspath(runner_dir())), Path(os.path.abspath(model_dir(spec_model(spec))))}
        folders = _chain(root)
        for d in (runner_dir(), model_dir(spec_model(spec))):
            folders += [p for p in _chain(d) if p not in folders]
        for anchor in dict.fromkeys(p.anchor for p in folders):  # every drive the files sit on
            if k.GetDriveTypeW(anchor) == 4:  # DRIVE_REMOTE
                raise LocalVisionError(f"{anchor} is a network drive, so Heffy does not run the model from there.")
        for d in folders:
            held.handles.append(_open_shut(k, d, folder=True))
            if k.GetFileAttributesW(str(d)) & _FILE_ATTRIBUTE_REPARSE_POINT:
                raise LocalVisionError(f"{d} is a link to another place, so Heffy does not run the model from there.")
            if d in guarded and not check(d):
                raise LocalVisionError(
                    f"The folder {d} lets other programs or users change it, so Heffy does not run the model from there."
                )
        if extra := held.added():
            raise LocalVisionError(_BROKEN.format(f"{extra} was added"))
        for path, size, sha in files:
            h = _open_shut(k, path, folder=False)
            fd = msvcrt.open_osfhandle(h, os.O_RDONLY | os.O_BINARY)
            held.fds.append(fd)
            if k.GetFileAttributesW(str(path)) & _FILE_ATTRIBUTE_REPARSE_POINT:
                raise LocalVisionError(
                    f"{path} is a link to another place, so Heffy does not run the model from there."
                )
            if not check(path):
                raise LocalVisionError(
                    f"The file {path} lets other programs or users change it, so Heffy does not run the model from there."
                )
            digest, n = hashlib.sha256(), 0
            while chunk := os.read(fd, CHUNK):
                digest.update(chunk)
                n += len(chunk)
            if n != size or digest.hexdigest() != sha:
                raise LocalVisionError(_BROKEN.format(f"{path.name} is not the file that was downloaded"))
    except BaseException:
        held.close()
        raise
    return held


_job: int | None = None
_job_lock = threading.Lock()


def _into_job(proc: subprocess.Popen) -> None:
    """Put the runner in the brain's own kill-on-close job: when the brain
    ends, however it ends, Windows ends the runner too."""
    if sys.platform != "win32":
        return
    from ctypes import wintypes

    global _job

    class Basic(ctypes.Structure):
        _fields_ = [("user_time", ctypes.c_int64), ("job_time", ctypes.c_int64), ("flags", wintypes.DWORD),
                    ("min_ws", ctypes.c_size_t), ("max_ws", ctypes.c_size_t), ("processes", wintypes.DWORD),
                    ("affinity", ctypes.c_size_t), ("priority", wintypes.DWORD), ("scheduling", wintypes.DWORD)]  # fmt: skip

    class Extended(ctypes.Structure):
        _fields_ = [("basic", Basic), ("io", ctypes.c_uint64 * 6), ("process_memory", ctypes.c_size_t),
                    ("job_memory", ctypes.c_size_t), ("peak_process", ctypes.c_size_t), ("peak_job", ctypes.c_size_t)]  # fmt: skip

    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.CreateJobObjectW.restype = wintypes.HANDLE
    k.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
    k.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
    k.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    with _job_lock:
        if _job is None:
            job = k.CreateJobObjectW(None, None)
            info = Extended()
            info.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if not job or not k.SetInformationJobObject(job, 9, ctypes.byref(info), ctypes.sizeof(info)):
                raise LocalVisionError("Heffy could not tie the local model to itself, so it did not start it.")
            _job = job  # never closed: it closes when the brain ends
    if not k.AssignProcessToJobObject(_job, int(proc._handle)):  # type: ignore[attr-defined]
        raise LocalVisionError("Heffy could not tie the local model to itself, so it did not start it.")


def _resume(proc: subprocess.Popen) -> None:
    """Let a runner created suspended start running (all its threads)."""
    if sys.platform != "win32":
        return
    from ctypes import wintypes

    nt = ctypes.WinDLL("ntdll")
    nt.NtResumeProcess.argtypes = [wintypes.HANDLE]
    nt.NtResumeProcess.restype = ctypes.c_long
    if nt.NtResumeProcess(int(proc._handle)) != 0:  # type: ignore[attr-defined]
        raise LocalVisionError("Heffy could not start the local model.")


# --- the runner process ------------------------------------------------------


def _free_port() -> int:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]
    finally:
        s.close()


def _child_env(key: str) -> dict[str, str]:
    """Only what Windows needs to run a program, and the secret. Nothing
    from the brain's environment: llama.cpp reads LLAMA_ARG_* variables, and
    one of them could move it off 127.0.0.1 or turn downloads on."""
    keep = ("SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "TEMP", "TMP", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE")
    env = {k: v for k, v in os.environ.items() if k.upper() in keep}
    root = env.get("SYSTEMROOT") or os.environ.get("SystemRoot", r"C:\Windows")
    env["PATH"] = os.pathsep.join([str(Path(root) / "System32"), root])
    env["LLAMA_API_KEY"] = key
    return env


def _ascii_path(path: Path) -> str:
    """`path` for a program that reads paths in the Windows code page: as it
    is when it is ASCII, else its short (8.3) name."""
    text = str(Path(os.path.abspath(path)))
    if text.isascii():
        return text
    buf = ctypes.create_unicode_buffer(1024)
    k = ctypes.WinDLL("kernel32", use_last_error=True) if sys.platform == "win32" else None
    n = k.GetShortPathNameW(text, buf, len(buf)) if k else 0
    if not n or n >= len(buf) or not buf.value.isascii():
        raise LocalVisionError(_NO_ASCII)
    return buf.value


class Server:
    """One llama-server the brain started. `command` replaces the real
    program in tests (a fake server that is still our own child)."""

    def __init__(
        self, spec: str = DEFAULT, *, gpu: bool = True, command: list[str] | None = None, cwd: Path | None = None
    ):
        self.spec = spec_model(spec)
        self.gpu = gpu
        self._command = command
        self._cwd = cwd
        self.proc: subprocess.Popen | None = None
        self.port = 0
        self.key = ""
        self.output: deque[str] = deque(maxlen=40)
        self.load_ms = 0.0
        self._client: httpx.AsyncClient | None = None
        self._client_loop: asyncio.AbstractEventLoop | None = None
        self._held: Held | None = None
        self._closed = False  # stop() was called: never start again
        # Spawning and stopping never overlap: a stop waits until the process
        # that is being created is in its job, and a spawn that comes after
        # a stop does not happen. Held only for the spawn, never for a wait.
        self._life = threading.Lock()

    @property
    def url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def running(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    def pid(self) -> int | None:
        return self.proc.pid if self.running() else None

    def cwd(self) -> Path:
        return self._cwd or runner_dir()

    def args(self) -> list[str]:
        m = MODELS[self.spec]
        if self._command is not None:
            return [*self._command, "--port", str(self.port)]
        if bundled_runner() is None:
            # Relative ASCII paths from the runner's folder (in the models
            # folder): the program cannot open a path outside the Windows
            # code page (a Cyrillic user name).
            model, mmproj = f"..\\{m.folder}\\{m.model.name}", f"..\\{m.folder}\\{m.mmproj.name}"
        else:
            # The runner is in Program Files, away from the models: whole
            # paths, in their short ASCII form when the name has other letters.
            model = _ascii_path(model_dir(self.spec) / m.model.name)
            mmproj = _ascii_path(model_dir(self.spec) / m.mmproj.name)
        a = [
            str(runner_dir() / RUNNER.program),
            "--host", "127.0.0.1", "--port", str(self.port),
            "--model", model, "--mmproj", mmproj,
            # Two slots of 8192 tokens: the pointing question runs while
            # the plan is still being written, not after it.
            "--ctx-size", "16384", "--parallel", "2",
            "--offline", "--no-webui", "--no-webui-mcp-proxy", "--jinja", "--no-slots",
        ]  # fmt: skip
        if m.min_image_tokens:
            a += ["--image-min-tokens", str(m.min_image_tokens)]
        a += ["-ngl", "99"] if self.gpu else ["-ngl", "0", "--device", "none", "--no-mmproj-offload"]
        return a

    def start(self, timeout: float = START_TIMEOUT_S) -> None:
        """Check and hold its files, start it and wait until it answers. Up
        to three ports, in case another program takes the free one first."""
        if self.running():
            return
        try:
            self._start(timeout)
        except BaseException:
            self._kill()
            self._release()
            raise

    def _start(self, timeout: float) -> None:
        stopped = "The local model was stopped while it started."
        if self._command is None:
            if why := problem(self.spec):
                raise LocalVisionError(why)
            if self._held is None:
                held = hold(self.spec)
                with self._life:
                    if self._closed:
                        held.close()
                        raise LocalVisionError(stopped)
                    self._held = held
        last = ""
        for _ in range(3):
            self.port = _free_port()
            self.key = secrets.token_urlsafe(24)
            t0 = time.perf_counter()
            self.output.clear()
            with self._life:
                if self._closed:
                    raise LocalVisionError(stopped)
                if self._command is None and self._held is None:
                    raise LocalVisionError("The local model's files are not held, so it was not started.")
                proc = self.proc = self._spawn()
            # `proc`, not self.proc: a stop() may have cleared it by now.
            threading.Thread(target=self._read, args=(proc,), name="local-model-output", daemon=True).start()
            state = self._wait(timeout)
            if state == "up":
                if self._held is not None and (extra := self._held.added()):
                    raise LocalVisionError(_BROKEN.format(f"{extra} was added"))
                self.load_ms = (time.perf_counter() - t0) * 1000
                return
            last = "\n".join(self.output)
            self._kill()
            if state == "foreign":
                continue  # another program listens there: a new port
            if state == "gone" and ("bind" in last.lower() or "address" in last.lower()):
                continue
            break
        raise LocalVisionError(
            "The local model could not start." + (f" It said: {_last_line(last)}" if last.strip() else "")
        )

    def _spawn(self) -> subprocess.Popen:
        """The process, created suspended and let run only once the brain's
        job has it: no instruction of the runner runs outside the job."""
        flags = (CREATE_NO_WINDOW | CREATE_SUSPENDED) if sys.platform == "win32" else 0
        proc = subprocess.Popen(
            self.args(),
            cwd=str(self.cwd()),
            env=_child_env(self.key),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            creationflags=flags,
        )
        try:
            _into_job(proc)
            _resume(proc)
        except BaseException:
            proc.kill()
            proc.wait(30)
            raise
        return proc

    def _read(self, proc: subprocess.Popen) -> None:
        assert proc.stdout is not None
        for raw in proc.stdout:
            line = raw.decode("utf-8", "replace").rstrip()
            if line:
                self.output.append(line[:300])

    def _wait(self, timeout: float) -> str:
        """ "up" (our child answers), "foreign" (another program has the
        port), "gone" (it ended or was stopped) or "timeout"."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self._closed or not self.running():
                return "gone"
            try:
                with socket.create_connection(("127.0.0.1", self.port), timeout=1.0) as s:
                    if peer_pid(s.getsockname()[1], self.port) != self.pid():
                        return "foreign"  # nothing is sent to it
                    s.sendall(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                    s.settimeout(5.0)
                    reply = s.recv(64)
                if reply.startswith(b"HTTP/1.1 200"):
                    return "up"
            except OSError:
                pass
            time.sleep(0.25)
        return "timeout"

    def client(self) -> httpx.AsyncClient:
        """This event loop's client for the runner: our child only."""
        loop = asyncio.get_running_loop()
        if self._client is None or self._client_loop is not loop or self._client.is_closed:
            self._client = net.loopback_client(
                self.url,
                transport=owned_transport(self.pid),
                timeout=httpx.Timeout(connect=5.0, read=120.0, write=30.0, pool=5.0),
                headers={"authorization": f"Bearer {self.key}"},
            )
            self._client_loop = loop
        return self._client

    def stop(self) -> None:
        """End it, also while it is still starting, and let its files go."""
        with self._life:
            self._closed = True
        self._kill()
        self._release()

    def _kill(self) -> None:
        proc, self.proc = self.proc, None
        self._client = None
        if proc is None:
            return
        if proc.poll() is None:
            proc.kill()
        try:
            proc.wait(30)
        except subprocess.TimeoutExpired:
            pass

    def _release(self) -> None:
        held, self._held = self._held, None
        if held is not None:
            held.close()


def _last_line(text: str) -> str:
    lines = [x for x in text.splitlines() if x.strip()]
    errs = [x for x in lines if " E " in x or "error" in x.lower()]
    return (errs or lines or [""])[-1][-200:]


_server: Server | None = None
_lock = threading.Lock()


def _device_file(spec: str) -> Path:
    return model_dir(spec) / "device.txt"


def _write_device(spec: str, device: str) -> None:
    """device.txt, written to a new file and renamed over the old one: a link
    or a second name left in its place is replaced, never written through."""
    d = model_dir(spec)
    _no_links_above(d)
    fd, tmp = tempfile.mkstemp(prefix="device.", suffix=".tmp", dir=d)
    try:
        with os.fdopen(fd, "w", encoding="ascii") as f:
            f.write(device)
        os.replace(tmp, _device_file(spec))
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def preferred_gpu(spec: str) -> bool:
    """What the setup test found works here: the graphics card, or the CPU."""
    try:
        return _device_file(spec).read_text(encoding="ascii").strip() != "cpu"
    except OSError:
        return True


# --- is there a graphics card llama-server would use? ------------------------

# Vulkan device types (VkPhysicalDeviceType).
VK_INTEGRATED, VK_DISCRETE, VK_CPU = 1, 2, 4
# The model, its vision file and a 16k context take about 4.5 GB on the card;
# with less, llama-server keeps layers on the processor and it gets slow.
FAST_VRAM = 5 * 1024**3


@dataclass(frozen=True)
class GpuDevice:
    kind: int
    name: str
    vram: int  # device-local memory, bytes


def _vulkan_devices() -> list[GpuDevice]:
    """The Vulkan devices of this PC as the runner's Vulkan build sees them
    (the same loader and calls). Empty without a Vulkan driver."""
    if sys.platform != "win32":
        return []
    from ctypes import POINTER, byref, c_char_p, c_int, c_uint32, c_void_p

    system = os.environ.get("SystemRoot") or r"C:\Windows"
    try:
        vk = ctypes.WinDLL(str(Path(system) / "System32" / "vulkan-1.dll"))
    except OSError:
        return []

    class AppInfo(ctypes.Structure):
        _fields_ = [
            ("sType", c_int),
            ("pNext", c_void_p),
            ("pApplicationName", c_char_p),
            ("applicationVersion", c_uint32),
            ("pEngineName", c_char_p),
            ("engineVersion", c_uint32),
            ("apiVersion", c_uint32),
        ]

    class CreateInfo(ctypes.Structure):
        _fields_ = [
            ("sType", c_int),
            ("pNext", c_void_p),
            ("flags", c_uint32),
            ("pApplicationInfo", POINTER(AppInfo)),
            ("enabledLayerCount", c_uint32),
            ("ppEnabledLayerNames", c_void_p),
            ("enabledExtensionCount", c_uint32),
            ("ppEnabledExtensionNames", c_void_p),
        ]

    vk.vkCreateInstance.argtypes = [POINTER(CreateInfo), c_void_p, POINTER(c_void_p)]
    vk.vkCreateInstance.restype = c_int
    vk.vkDestroyInstance.argtypes = [c_void_p, c_void_p]
    vk.vkEnumeratePhysicalDevices.argtypes = [c_void_p, POINTER(c_uint32), c_void_p]
    vk.vkEnumeratePhysicalDevices.restype = c_int
    vk.vkGetPhysicalDeviceProperties.argtypes = [c_void_p, c_void_p]
    vk.vkGetPhysicalDeviceMemoryProperties.argtypes = [c_void_p, c_void_p]
    app = AppInfo(0, None, b"heffy", 1, None, 0, (1 << 22) | (2 << 12))  # Vulkan 1.2
    info = CreateInfo(1, None, 0, ctypes.pointer(app), 0, None, 0, None)
    instance = c_void_p()
    if vk.vkCreateInstance(byref(info), None, byref(instance)) != 0 or not instance:
        return []
    out = []
    try:
        count = c_uint32(0)
        if vk.vkEnumeratePhysicalDevices(instance, byref(count), None) != 0 or not count.value:
            return []
        handles = (c_void_p * count.value)()
        if vk.vkEnumeratePhysicalDevices(instance, byref(count), handles) not in (0, 5):  # 5: VK_INCOMPLETE
            return []
        for h in handles[: count.value]:
            props = ctypes.create_string_buffer(1024)  # VkPhysicalDeviceProperties: 824 bytes
            vk.vkGetPhysicalDeviceProperties(h, props)
            kind = int.from_bytes(props.raw[16:20], "little", signed=True)
            name = props.raw[20:276].split(b"\0")[0].decode("utf-8", "replace")
            mem = ctypes.create_string_buffer(1024)  # VkPhysicalDeviceMemoryProperties: 520 bytes
            vk.vkGetPhysicalDeviceMemoryProperties(h, mem)
            heaps = min(int.from_bytes(mem.raw[260:264], "little"), 16)
            vram = 0
            for i in range(heaps):
                at = 264 + 16 * i
                if int.from_bytes(mem.raw[at + 8 : at + 12], "little") & 1:  # DEVICE_LOCAL
                    vram += int.from_bytes(mem.raw[at : at + 8], "little")
            out.append(GpuDevice(kind, name, vram))
    finally:
        vk.vkDestroyInstance(instance, None)
    return out


def runner_device(devices: list[GpuDevice]) -> GpuDevice | None:
    """The card llama.cpp's Vulkan build picks by default: a dedicated one,
    else the first that is not the processor; None means it runs on the CPU."""
    discrete = [d for d in devices if d.kind == VK_DISCRETE]
    if discrete:
        return max(discrete, key=lambda d: d.vram)
    return next((d for d in devices if d.kind != VK_CPU), None)


def fast_on(device: GpuDevice | None) -> bool:
    """A dedicated card with room for the whole model: steps take seconds.
    Anything else means about a minute a step (measured on the processor)."""
    return device is not None and device.kind == VK_DISCRETE and device.vram >= FAST_VRAM


def speed(spec: str = DEFAULT, devices: Callable[[], list[GpuDevice]] | None = None) -> tuple[bool, str]:
    """(fast, the card's name) for the choice's size line. Once the setup
    test ran, what it found counts more than the card list."""
    try:
        d = runner_device((devices or _vulkan_devices)())
    except (OSError, ValueError, AttributeError):
        d = None
    name = re.sub(r"[^\x20-\x7e]", "", d.name)[:80].strip() if d else ""
    try:
        if _device_file(spec_model(spec)).read_text(encoding="ascii").strip() == "cpu":
            return False, name
    except (OSError, ValueError):
        pass
    return fast_on(d), name


_starting: Server | None = None  # being started, outside the lock
_started = threading.Condition(_lock)


def server(spec: str = DEFAULT, *, factory: Callable[[str], Server] | None = None) -> Server:
    """The one running runner for `spec`, started on first use (blocking).
    The start runs outside the lock, so `stop` (at the brain's exit) never
    waits for minutes of model loading: it kills a start in progress."""
    global _server, _starting
    spec = spec_model(spec)
    with _lock:
        while _starting is not None and _starting.spec == spec:
            _started.wait()
        if _server is not None and _server.spec == spec and _server.running():
            return _server
        old, _server = _server, None
        if _starting is not None:
            old_start, _starting = _starting, None
            old_start.stop()
        s = factory(spec) if factory else Server(spec, gpu=preferred_gpu(spec))
        _starting = s
    try:
        if old is not None:
            old.stop()
        try:
            s.start()
        except LocalVisionError:
            if factory is not None or not s.gpu or s._closed:
                raise
            cpu = Server(spec, gpu=False)  # no working graphics driver: the CPU
            with _lock:
                if _starting is not s:
                    raise
                _starting = s = cpu
            s.start()
        with _lock:
            if _starting is not s:
                s.stop()
                raise LocalVisionError("The local model was stopped while it started.")
            _server = s
            return s
    finally:
        with _lock:
            if _starting is s:
                _starting = None
            _started.notify_all()


def stop() -> None:
    """Stop the runner, also one that is still starting."""
    global _server, _starting
    with _lock:
        both = [x for x in (_server, _starting) if x is not None]
        _server = _starting = None
        _started.notify_all()
    for s in both:
        s.stop()


# The runner is the brain's child: it goes when the brain exits, and the
# brain's job (_into_job) ends it when the brain is killed.
atexit.register(stop)


def preload(spec: str) -> None:
    """Start the runner in the background, so the first request does not wait."""
    try:
        name = spec_model(spec)
    except ValueError:
        return
    if problem(name) is None:
        threading.Thread(target=lambda: _quiet(server, name), name="local-model-start", daemon=True).start()


def _quiet(fn, *a):
    try:
        fn(*a)
    except Exception:
        pass


# --- pointing ----------------------------------------------------------------

# The pointing prompt, the model (Qwen3-VL 2B Q4_K_M with its F16 vision
# file, at the same Hugging Face revision) and starting llama-server from the
# model folder with relative paths come from Opensky (app/local-vision.js,
# app/on-device.js; MIT License, Copyright (c) 2026 Saad Kamal and Opensky
# contributors). The prompt sentence is theirs word for word; the code is ours.
GROUND = (
    "Point to the center of the {target} in this screenshot. Return only one [x,y] pair, "
    "normalized from 0 to 1000 with origin at the top left. No explanation or markdown. "
    "If it is not in this screenshot, return only: none"
)
_PAIR = re.compile(r"(-?\d+(?:\.\d+)?)\s*,\s*(-?\d+(?:\.\d+)?)")


def parse_point(text: str) -> tuple[int, int] | None:
    if text.strip().lower().startswith("none"):
        return None  # the model says it is not there
    m = _PAIR.search(text)
    if not m:
        return None
    x, y = round(float(m.group(1))), round(float(m.group(2)))
    if not (0 <= x <= 1000 and 0 <= y <= 1000):
        return None
    if (x, y) == (0, 0):
        return None  # how the 2B model answers for a target it does not see
    return x, y


async def ground(srv: Server, data_url: str, target: str) -> tuple[int, int] | None:
    """Where `target` is on the screenshot, on the 0-1000 grid, or None."""
    payload = {
        "model": srv.spec,
        "stream": False,
        "max_tokens": 24,
        "temperature": 0.0,
        "messages": [
            {
                "role": "user",
                "content": [
                    {"type": "image_url", "image_url": {"url": data_url}},
                    {"type": "text", "text": GROUND.format(target=target.strip().rstrip("."))},
                ],
            }
        ],
    }
    resp = await srv.client().post(f"{srv.url}/v1/chat/completions", json=payload)
    if resp.status_code >= 400:
        raise LocalVisionError(f"The local model answered HTTP {resp.status_code}.")
    try:
        text = resp.json()["choices"][0]["message"]["content"] or ""
    except (ValueError, KeyError, IndexError, TypeError):
        return None
    return parse_point(text)


# --- the setup test ----------------------------------------------------------

SAMPLE_SIZE = (1280, 720)


def sample_screen() -> tuple[bytes, tuple[int, int, int, int]]:
    """A Save As dialog drawn here (no file to ship), as a JPEG, and the
    Save button's box in its pixels."""
    from PIL import Image, ImageDraw, ImageFont

    w, h = SAMPLE_SIZE
    img = Image.new("RGB", (w, h), (32, 84, 150))
    d = ImageDraw.Draw(img)

    def font(size: int):
        for name in ("segoeui.ttf", "arial.ttf", "DejaVuSans.ttf"):
            try:
                return ImageFont.truetype(name, size)
            except OSError:
                continue
        return ImageFont.load_default(size)

    small, title = font(15), font(14)
    d.rectangle((0, h - 48, w, h), fill=(236, 240, 246))
    d.rounded_rectangle((300, 110, 980, 540), 8, fill=(255, 255, 255), outline=(190, 190, 190))
    d.rectangle((301, 111, 979, 150), fill=(243, 243, 243))
    d.text((314, 121), "Save As", fill=(30, 30, 30), font=title)
    d.text((950, 119), "X", fill=(60, 60, 60), font=title)
    d.rectangle((320, 165, 960, 190), outline=(210, 210, 210))
    d.text((328, 169), "This PC > Documents", fill=(40, 40, 40), font=small)
    for i, name in enumerate(("Invoices", "Taxes 2026", "Quarterly report.docx", "Lease agreement.pdf")):
        d.text((330, 210 + 28 * i), name, fill=(30, 30, 30), font=small)
    d.text((330, 430), "File name:", fill=(30, 30, 30), font=small)
    d.rectangle((420, 425, 960, 452), outline=(160, 160, 160))
    d.text((428, 430), "Quarterly report.docx", fill=(20, 20, 20), font=small)
    save = (775, 492, 864, 520)
    d.rounded_rectangle(save, 4, fill=(0, 95, 184))
    d.text((803, 497), "Save", fill=(255, 255, 255), font=small)
    d.rounded_rectangle((873, 492, 962, 520), 4, fill=(253, 253, 253), outline=(200, 200, 200))
    d.text((893, 497), "Cancel", fill=(20, 20, 20), font=small)
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=70)
    return buf.getvalue(), save


async def selftest(srv: Server) -> float:
    """Ask the model where the Save button is on the sample screen. Returns
    the milliseconds it took; raises when it points anywhere else."""
    jpeg, (x0, y0, x1, y1) = sample_screen()
    url = "data:image/jpeg;base64," + base64.b64encode(jpeg).decode("ascii")
    t0 = time.perf_counter()
    point = await ground(srv, url, "Save button")
    ms = (time.perf_counter() - t0) * 1000
    if point is None:
        raise LocalVisionError("The local model started but gave no answer to the test question.")
    w, h = SAMPLE_SIZE
    x, y = point[0] * w / 1000, point[1] * h / 1000
    if not (x0 <= x <= x1 and y0 <= y <= y1):
        raise LocalVisionError("The local model started but pointed at the wrong place in the test picture.")
    return ms


def check(spec: str = DEFAULT, *, factory: Callable[[str], Server] | None = None) -> tuple[float, str]:
    """Start the runner and pass the test: on the graphics card, or else on
    the CPU, and remember which one worked. Returns (ms, "gpu"|"cpu")."""
    spec = spec_model(spec)
    stop()
    if factory is not None:
        devices: tuple[bool, ...] = (True,)
    else:
        # No card the runner would use: straight to the CPU, so the test
        # says honestly where it ran.
        try:
            on_card = runner_device(_vulkan_devices()) is not None
        except (OSError, ValueError, AttributeError):
            on_card = True
        devices = (True, False) if on_card else (False,)
    error: Exception | None = None
    for gpu in devices:
        srv = factory(spec) if factory else Server(spec, gpu=gpu)
        try:
            srv.start()
            asyncio.run(selftest(srv))  # the first answer warms the model up
            ms = asyncio.run(selftest(srv))
        except (LocalVisionError, httpx.HTTPError) as exc:
            error = exc
            continue
        finally:
            srv.stop()
        device = "gpu" if gpu else "cpu"
        if factory is None:
            _write_device(spec, device)
        return ms, device
    if isinstance(error, LocalVisionError):
        raise error
    raise LocalVisionError(f"The local model did not answer ({type(error).__name__}).")


def loopback_only(url: str) -> bool:
    return urlsplit(url).hostname == "127.0.0.1"
