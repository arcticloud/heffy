"""Local-first diagnostics bundle: one zip with facts, redacted settings,
the doctor report, recent redacted logs and the last update result.

Nothing leaves this computer until the person chooses to share the zip.
"""

from __future__ import annotations

import copy
import errno
import json
import math
import os
import platform
import re
import shutil
import stat
import sys
import tempfile
import time
import tomllib
import zipfile
from collections import deque
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

from . import __version__
from .brand import NAME
from .redact import redact

MAX_TOTAL_BYTES = 20 * 1024 * 1024
LOG_LINE_LIMIT = 2000
_ZIP_HEADROOM = 64 * 1024
_MASK = "[redacted]"
_MAX_SNAPSHOT_BYTES = 256 * 1024
_MAX_CONFIG_BYTES = 1024 * 1024
_FILE_ATTRIBUTE_REPARSE_POINT = 0x400
_PRIVATE_NAMES = frozenset(
    {
        "history.json",
        "history.json.bad",
        "memory.json",
        "memory.json.bad",
        "app-notes.json",
        "app-notes.json.bad",
        "learned-words.json",
        "tasks.sqlite",
        "tasks.sqlite-journal",
        "tasks.sqlite-wal",
        "tasks.sqlite-shm",
        "settings.json",
        "settings.json.bad",
        "routines.json",
        "routines.json.bad",
    }
)

_SENSITIVE_PARTS = frozenset(
    {
        "key",
        "keys",
        "token",
        "tokens",
        "secret",
        "secrets",
        "password",
        "passwords",
        "passwd",
        "pwd",
        "passcode",
        "passcodes",
        "card",
        "cards",
        "credential",
        "credentials",
        "authorization",
        "auth",
    }
)
_SENSITIVE_JOINED = frozenset(
    {
        "apikey",
        "apikeys",
        "accesskey",
        "accesskeys",
        "secretkey",
        "secretkeys",
        "privatekey",
        "privatekeys",
        "cardnumber",
        "cardnumbers",
        "creditcard",
        "creditcards",
        "accesstoken",
        "accesstokens",
        "refreshtoken",
        "refreshtokens",
        "idtoken",
        "password",
        "passwords",
        "passwd",
        "pwd",
        "passcode",
        "passcodes",
        "secret",
        "secrets",
        "credentials",
        "credential",
        "authorization",
    }
)

_DESKTOP_STRING_FIELDS = (
    "provider",
    "decider",
    "brain_url",
    "mode",
    "capture_mode",
    "live_provider",
    "voice_engine",
    "voice_language",
    "stt",
    "stt_base_url",
    "provider_base_url",
    "wake_word",
    "wake_sensitivity",
    "companion",
    "text_size",
    "font",
)
_DESKTOP_OPTIONAL_STRING_FIELDS = ("speech_model", "voice_name", "private_app", "microphone_id")
_DESKTOP_BOOL_FIELDS = (
    "auto_start_brain",
    "drive_consent",
    "confirm_risky",
    "show_buddy",
    "see_heffy",
    "follow_cursor",
    "drawing_on",
    "memory_enabled",
    "voice_on",
    "voice_local",
    "update_daily_check",
    "disclosure_accepted",
    "onboarded",
    "launch_at_login",
    "wake_on",
    "wake_chime",
    "start_mode_chosen",
    "background_hint_dismissed",
)
_DESKTOP_OPTIONAL_BOOL_FIELDS = ("update_auto",)
_DESKTOP_NUMBER_FIELDS = ("countdown", "voice_rate")
_URL_FIELD_NAMES = frozenset(
    {
        "url",
        "urls",
        "base_url",
        "base_urls",
        "brain_url",
        "stt_base_url",
        "provider_base_url",
        "proxy",
        "dexter_url",
        "endpoint",
        "uri",
    }
)
_PASSWORD_FIELD = re.compile(r'(?i)\b(?:password|passwd|pwd|passcode)"?\s*[:=]\s*')
_URL_SCHEME = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*://")
_TASK_FAILURE_LINES = re.compile(
    r"^task\s+(\S+)\s+(error|max_turns|timeout|stuck|stopped|unverified|failed|refused)\s*:\s*(.*)$"
)
_PROTECTED_SETTINGS_TARGET = "dev.heffy.app/SETTINGS_SAFETY"
_PROTECTED_SETTINGS_LABEL = b"heffy settings safety v1"
_DESKTOP_SOURCE_PROTECTED = "desktop_app_protected"
_DESKTOP_SOURCE_PERSISTED = "desktop_app_persisted_unverified"
_PROTECTED_SAFETY_STRINGS = (
    "mode",
    "provider",
    "decider",
    "live_provider",
    "brain_url",
    "capture_mode",
    "stt",
    "voice_engine",
)
_PROTECTED_SAFETY_BOOLS = (
    "confirm_risky",
    "drive_consent",
    "auto_start_brain",
    "see_heffy",
    "disclosure_accepted",
    "voice_local",
    "memory_enabled",
    "voice_on",
    "show_buddy",
    "drawing_on",
)
_PROTECTED_SAFETY_OPTIONAL_STRINGS = ("private_app", "speech_model", "microphone_id")
_PROTECTED_SAFETY_SHORTCUTS = ("talk_shortcut", "open_shortcut")
_PROTECTED_SAFETY_DEFAULTS: dict[str, Any] = {
    "launch_at_login": False,
    "installer_stamp": None,
    "wake_on": False,
    "wake_word": "Heffy",
    "wake_sensitivity": "normal",
    "wake_chime": True,
    "provider_base_url": "",
    "stt_base_url": "",
    "acting_default": False,
}
_PROTECTED_SAFETY_KEYS = frozenset(
    (
        *_PROTECTED_SAFETY_STRINGS,
        *_PROTECTED_SAFETY_BOOLS,
        *_PROTECTED_SAFETY_OPTIONAL_STRINGS,
        *_PROTECTED_SAFETY_SHORTCUTS,
        "countdown",
        *_PROTECTED_SAFETY_DEFAULTS,
    )
)


def _is_url_field(name: str) -> bool:
    key = name.lower()
    return key in _URL_FIELD_NAMES or key.endswith("_url") or key.endswith("_urls")


def _origin_url(value: str) -> str:
    """Scheme, host and port only: no userinfo, path, query or fragment."""
    # Scrub before urlsplit lowers the hostname: Google keys start with
    # capital AIza and configured secrets may be mixed case.
    text = redact(value.strip())
    marker_host = None
    parsed = text
    if _MASK in parsed:
        # An already-redacted bracketed host (e.g. https://[redacted].example.com)
        # is mistaken for an invalid IPv6 literal by urlsplit.
        marker_host = "redacted-marker"
        parsed = parsed.replace(_MASK, marker_host)
    try:
        parts = urlsplit(parsed)
        host = parts.hostname
        port = parts.port
    except ValueError:
        return "[url]"
    if not parts.scheme or not host:
        return "[url]"
    if marker_host is not None:
        host = host.replace(marker_host, _MASK)
    shown = f"[{host}]" if ":" in host and not host.startswith("[") else host
    return redact(f"{parts.scheme}://{shown}{f':{port}' if port else ''}")


def local_data_dir() -> Path:
    """The app's local data folder (logs, update result), per platform."""
    override = os.environ.get("HEFFY_LOCAL_DATA_DIR")
    if override:
        return Path(override).expanduser()
    local_app_data = os.environ.get("LOCALAPPDATA")
    if local_app_data:
        return Path(local_app_data).expanduser() / NAME
    if sys.platform == "win32":
        return Path.home() / "AppData" / "Local" / NAME
    if sys.platform == "darwin":
        return Path.home() / "Library" / "Application Support" / NAME
    xdg = os.environ.get("XDG_DATA_HOME")
    base = Path(xdg).expanduser() if xdg else Path.home() / ".local" / "share"
    return base / NAME


def app_data_dir() -> Path:
    """The desktop app's roaming settings folder (`%APPDATA%/Heffy`)."""
    override = os.environ.get("HEFFY_APP_DATA_DIR")
    if override:
        return Path(override).expanduser()
    app_data = os.environ.get("APPDATA")
    if app_data:
        return Path(app_data).expanduser() / NAME
    if sys.platform == "win32":
        return Path.home() / "AppData" / "Roaming" / NAME
    if sys.platform == "darwin":
        return Path.home() / "Library" / "Application Support" / NAME
    xdg = os.environ.get("XDG_CONFIG_HOME")
    base = Path(xdg).expanduser() if xdg else Path.home() / ".config"
    return base / NAME


def _install_mode() -> str:
    mode = os.environ.get("HEFFY_INSTALL_MODE")
    if mode:
        return mode
    try:
        from .local_vision import installed_brain

        if installed_brain():
            return "installed"
    except Exception:
        pass
    if getattr(sys, "frozen", False):
        return "installed"
    if os.environ.get("HEFFY_OWNER_TOKEN"):
        return "app"
    return "source"


def _field_parts(name: str) -> list[str]:
    text = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", str(name))
    return [p for p in re.split(r"[^A-Za-z0-9]+", text.lower()) if p]


def _is_sensitive_field(name: str) -> bool:
    parts = _field_parts(name)
    if any(p in _SENSITIVE_PARTS for p in parts):
        return True
    return "".join(parts) in _SENSITIVE_JOINED


def _is_numeric_token_budget(name: str, value: Any) -> bool:
    """max_tokens / token_limit and similar count budgets are not credentials."""
    if isinstance(value, bool):
        return False
    if isinstance(value, str):
        try:
            float(value.strip())
        except ValueError:
            return False
    elif not isinstance(value, (int, float)):
        return False
    parts = _field_parts(name)
    if not any(part in ("token", "tokens") for part in parts):
        return False
    budget_parts = {"max", "min", "num", "total", "budget", "limit", "count"}
    return any(part in budget_parts for part in parts)


def _redact_scalar(value: Any, *, url: bool = False) -> Any:
    if isinstance(value, str):
        if url and _URL_SCHEME.match(value.strip()):
            return _origin_url(value)
        return redact(value)
    if isinstance(value, bool) or value is None:
        return value
    if isinstance(value, (int, float)):
        text = str(value)
        scrubbed = redact(text)
        return scrubbed if scrubbed != text else value
    return redact(str(value))


def _redact_structure(value: Any, field: str | None = None, *, url: bool = False) -> Any:
    if field is not None and _is_sensitive_field(field) and value not in (None, "", [], {}):
        if _is_numeric_token_budget(field, value):
            return value
        return _MASK
    name = "" if field is None else str(field)
    if isinstance(value, dict):
        out: dict[str, Any] = {}
        child_url = url or name.lower() in {"base_urls", "urls"}
        for key, item in value.items():
            key_text = redact(str(key))
            out[key_text] = _redact_structure(item, str(key), url=child_url)
        return out
    if isinstance(value, (list, tuple)):
        return [_redact_structure(item, url=url) for item in value]
    return _redact_scalar(value, url=url or _is_url_field(name))


def redact_settings(settings: dict[str, Any]) -> dict[str, Any]:
    """A settings dict with key/token/password/card fields masked, URLs cut to origins, text scrubbed."""
    redacted = _redact_structure(settings, url=True)
    return redacted if isinstance(redacted, dict) else {}


def _encode_json(value: Any, *, pretty: bool = True) -> bytes:
    if pretty:
        return (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def _json_bytes(value: Any) -> bytes:
    return _encode_json(_redact_structure(value))


def _fit_json(value: Any, max_bytes: int) -> bytes:
    """Valid JSON bytes for `value`, replaced by a compact valid stub if too big."""
    redacted = _redact_structure(value)
    data = _encode_json(redacted)
    if len(data) <= max_bytes:
        return data
    stub: dict[str, Any] = {"truncated": True, "original_bytes": len(data)}
    if isinstance(redacted, dict):
        for key, item in redacted.items():
            if key in stub or not isinstance(item, (str, int, float, bool, type(None))):
                continue
            candidate = {**stub, str(key): item}
            if len(_encode_json(candidate, pretty=False)) <= max_bytes:
                stub = candidate
    out = _encode_json(stub, pretty=False)
    if len(out) <= max_bytes:
        return out
    minimal = _encode_json({"truncated": True}, pretty=False)
    if len(minimal) <= max_bytes:
        return minimal
    empty = b"{}"
    return empty if len(empty) <= max_bytes else b""


def _facts(extra_facts: dict[str, Any] | None) -> dict[str, Any]:
    facts: dict[str, Any] = {
        "app_version": __version__,
        "os": platform.system(),
        "os_version": platform.release(),
        "arch": platform.machine(),
        "install_mode": _install_mode(),
        "python_version": platform.python_version(),
    }
    if extra_facts:
        for key, value in extra_facts.items():
            facts[str(key)] = value
    return facts


def _sockets_available() -> bool:
    import socket

    try:
        with socket.socket():
            return True
    except Exception:
        return False


def _absolute(path: str | Path) -> Path:
    return Path(os.path.abspath(os.path.expanduser(str(path))))


def _is_reparse(info: os.stat_result) -> bool:
    if stat.S_ISLNK(info.st_mode):
        return True
    return bool(getattr(info, "st_file_attributes", 0) & _FILE_ATTRIBUTE_REPARSE_POINT)


def _trusted_root(root: Path) -> tuple[Path, os.stat_result] | None:
    """A real directory whose whole ancestor chain is free of links/junctions."""
    # Check top-down: lstat of a child can traverse a link/junction in a
    # parent, which on Windows can mean opening a UNC share.
    info: os.stat_result | None = None
    for node in reversed((root, *root.parents)):
        try:
            info = node.lstat()
        except OSError:
            return None
        if not stat.S_ISDIR(info.st_mode) or _is_reparse(info):
            return None
    if info is None:
        return None
    return root, info


def _lstat_without_reparse(path: Path, *, want_dir: bool) -> os.stat_result | None:
    """Lstat every prefix top-down without traversing a link/junction.

    Windows uses this before CreateFileW/os.open so a junction to a UNC share
    cannot trigger remote SMB authentication merely by opening the target.
    """
    absolute = _absolute(path)
    parts = absolute.parts
    if not parts:
        return None
    prefix = Path(parts[0])
    try:
        info = prefix.lstat()
    except OSError:
        return None
    if _is_reparse(info) or not stat.S_ISDIR(info.st_mode):
        return None
    for index, part in enumerate(parts[1:], start=1):
        prefix = prefix / part
        try:
            info = prefix.lstat()
        except OSError:
            return None
        if _is_reparse(info):
            return None
        last = index == len(parts) - 1
        if last:
            if want_dir:
                if not stat.S_ISDIR(info.st_mode):
                    return None
            elif not stat.S_ISREG(info.st_mode) or getattr(info, "st_nlink", 1) > 1:
                return None
        elif not stat.S_ISDIR(info.st_mode):
            return None
    return info


def _same_file(left: os.stat_result, right: os.stat_result) -> bool:
    return (left.st_dev, left.st_ino) == (right.st_dev, right.st_ino)


def _within(path: Path, root: Path) -> bool:
    try:
        p = os.path.normcase(str(path))
        r = os.path.normcase(str(root))
        return os.path.commonpath([p, r]) == r
    except ValueError:
        return False


def _parent_folders_safe(root: Path, path: Path) -> bool:
    try:
        parts = path.relative_to(root).parts
    except ValueError:
        return False
    if not parts:
        return False
    current = root
    for part in parts[:-1]:
        current = current / part
        try:
            info = current.lstat()
        except OSError:
            return False
        if not stat.S_ISDIR(info.st_mode) or _is_reparse(info):
            return False
    return True


def _fd_location(fd: int) -> str | None:
    """The opened handle's location, when the OS can report it."""
    if os.name == "nt":
        return None
    try:
        return os.readlink(f"/proc/self/fd/{fd}")
    except OSError:
        return None


def _same_location(left: str | os.PathLike[str], right: str | os.PathLike[str]) -> bool:
    return os.path.normcase(os.path.normpath(str(left))) == os.path.normcase(os.path.normpath(str(right)))


def _open_under_root(root: Path, expected: Path, root_stat: os.stat_result | None = None) -> int | None:
    """Open `expected` by walking verified directory handles from the filesystem anchor."""
    try:
        parts = expected.relative_to(root).parts
    except ValueError:
        return None
    if not parts:
        return None
    dir_flags = os.O_RDONLY | getattr(os, "O_DIRECTORY", 0)
    dir_flags |= getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
    file_flags = os.O_RDONLY | getattr(os, "O_BINARY", 0)
    file_flags |= getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
    file_flags |= getattr(os, "O_NONBLOCK", 0)
    current: int | None = None
    try:
        anchor = root.anchor or os.sep
        current = os.open(anchor, dir_flags)
        root_parts = root.parts
        start = 1 if root_parts and root_parts[0] == anchor else 0
        for part in root_parts[start:]:
            try:
                next_fd = os.open(part, dir_flags, dir_fd=current)
            except OSError:
                return None
            os.close(current)
            current = next_fd
            if not stat.S_ISDIR(os.fstat(current).st_mode):
                return None
        if root_stat is not None and not _same_file(root_stat, os.fstat(current)):
            return None
        for part in parts[:-1]:
            try:
                next_fd = os.open(part, dir_flags, dir_fd=current)
            except OSError:
                return None
            os.close(current)
            current = next_fd
            if not stat.S_ISDIR(os.fstat(current).st_mode):
                return None
        try:
            return os.open(parts[-1], file_flags, dir_fd=current)
        except OSError:
            return None
    except OSError:
        return None
    finally:
        if current is not None:
            try:
                os.close(current)
            except OSError:
                pass


def _windows_file_details(handle) -> tuple[str | None, tuple[int, int] | None]:
    """Final path and (attributes, reparse tag) for an open Windows handle."""
    import ctypes
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

    class FILE_ATTRIBUTE_TAG_INFO(ctypes.Structure):
        _fields_ = [("FileAttributes", wintypes.DWORD), ("ReparseTag", wintypes.DWORD)]

    kernel32.GetFileInformationByHandleEx.argtypes = [
        wintypes.HANDLE,
        ctypes.c_int,
        ctypes.c_void_p,
        wintypes.DWORD,
    ]
    kernel32.GetFileInformationByHandleEx.restype = wintypes.BOOL
    tag_info = FILE_ATTRIBUTE_TAG_INFO()
    ok = kernel32.GetFileInformationByHandleEx(
        wintypes.HANDLE(handle), 9, ctypes.byref(tag_info), ctypes.sizeof(tag_info)
    )
    attrs = (tag_info.FileAttributes, tag_info.ReparseTag) if ok else None

    get_path = kernel32.GetFinalPathNameByHandleW
    get_path.argtypes = [wintypes.HANDLE, wintypes.LPWSTR, wintypes.DWORD, wintypes.DWORD]
    get_path.restype = wintypes.DWORD
    size = 260
    final = None
    for _ in range(32):
        buf = ctypes.create_unicode_buffer(size)
        needed = get_path(wintypes.HANDLE(handle), buf, size, 0)
        if not needed:
            break
        if needed < size:
            final = buf.value
            break
        size = needed + 1
    return final, attrs


def _windows_path_key(path: str) -> str:
    text = path
    if text.startswith("\\\\?\\UNC\\"):
        text = "\\\\" + text[8:]
    elif text.startswith("\\\\?\\"):
        text = text[4:]
    return os.path.normcase(os.path.normpath(text))


def _windows_long_path(path: Path) -> str:
    """`path` with every short name (RUNNER~1) written out, the way Windows names an opened file. Only for a path
    whose folders were checked for links before."""
    import ctypes
    from ctypes import wintypes

    get_long = ctypes.WinDLL("kernel32", use_last_error=True).GetLongPathNameW
    get_long.argtypes = [wintypes.LPCWSTR, wintypes.LPWSTR, wintypes.DWORD]
    get_long.restype = wintypes.DWORD
    size = get_long(str(path), None, 0)
    buf = ctypes.create_unicode_buffer(size + 1)
    return buf.value if size and 0 < get_long(str(path), buf, size) < size else str(path)


def _windows_open_anchored(root: Path, expected: Path) -> tuple[int, os.stat_result] | None:
    """Validate the opened root/file handles' real locations on Windows."""
    import ctypes
    import msvcrt
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    create_file = kernel32.CreateFileW
    create_file.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.LPVOID,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.HANDLE,
    ]
    create_file.restype = ctypes.c_void_p
    close_handle = kernel32.CloseHandle
    close_handle.argtypes = [wintypes.HANDLE]
    close_handle.restype = wintypes.BOOL
    if _lstat_without_reparse(root, want_dir=True) is None:
        return None
    if _lstat_without_reparse(expected, want_dir=False) is None:
        return None
    handle = create_file(str(root), 0x80, 1 | 2, None, 3, 0x02000000 | 0x00200000, None)
    if not handle or handle in (-1, ctypes.c_void_p(-1).value):
        return None
    try:
        root_path, root_attrs = _windows_file_details(handle)
        if root_path is None or root_attrs is None:
            return None
        attrs, _tag = root_attrs
        if not attrs & 0x10 or attrs & _FILE_ATTRIBUTE_REPARSE_POINT:
            return None
        if _windows_path_key(root_path) != _windows_path_key(_windows_long_path(root)):
            return None
        # Re-check immediately before os.open; keep the post-open handle checks too.
        if _lstat_without_reparse(expected, want_dir=False) is None:
            return None
        flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_CLOEXEC", 0)
        flags |= getattr(os, "O_NONBLOCK", 0)
        try:
            fd = os.open(expected, flags)
        except OSError:
            return None
        try:
            opened = os.fstat(fd)
            if not stat.S_ISREG(opened.st_mode) or getattr(opened, "st_nlink", 1) > 1 or _is_reparse(opened):
                os.close(fd)
                return None
            file_handle = msvcrt.get_osfhandle(fd)
            file_path, file_attrs = _windows_file_details(file_handle)
            if file_path is None or file_attrs is None:
                os.close(fd)
                return None
            file_attributes, _file_tag = file_attrs
            if file_attributes & (_FILE_ATTRIBUTE_REPARSE_POINT | 0x10):
                os.close(fd)
                return None
            if _windows_path_key(file_path) != _windows_path_key(_windows_long_path(expected)):
                os.close(fd)
                return None
            if not _within(Path(_windows_path_key(file_path)), Path(_windows_path_key(root_path))):
                os.close(fd)
                return None
            return fd, opened
        except Exception:
            try:
                os.close(fd)
            except OSError:
                pass
            raise
    finally:
        close_handle(handle)


def _open_input(path: Path, roots: list[Path]) -> tuple[Any, os.stat_result] | None:
    """Open `path` once as a regular, single-link file under a real root.

    Rejects redirected roots/ancestors/folders (symlinks or Windows junctions),
    directory links, reparse-point files and multiply linked files. On POSIX,
    reads are anchored to verified directory handles (openat with O_NOFOLLOW).
    Containment is checked against the non-resolved root and the opened handle
    is the one callers read.
    """
    expected = _absolute(path)
    use_dir_fd = os.name != "nt" and os.open in getattr(os, "supports_dir_fd", set())
    for raw_root in roots:
        trusted = _trusted_root(_absolute(raw_root))
        if trusted is None:
            continue
        root, root_stat = trusted
        if not expected.is_relative_to(root):
            continue
        if os.name == "nt":
            opened = _windows_open_anchored(root, expected)
            if opened is None:
                continue
            fd, info = opened
            try:
                return os.fdopen(fd, "rb"), info
            except Exception:
                try:
                    os.close(fd)
                except OSError:
                    pass
                raise
        if use_dir_fd:
            fd = _open_under_root(root, expected, root_stat)
            if fd is None:
                continue
            try:
                opened = os.fstat(fd)
                if not stat.S_ISREG(opened.st_mode) or getattr(opened, "st_nlink", 1) > 1:
                    os.close(fd)
                    continue
                location = _fd_location(fd)
                if location is not None and not _same_location(location, expected):
                    os.close(fd)
                    continue
                return os.fdopen(fd, "rb"), opened
            except Exception:
                try:
                    os.close(fd)
                except OSError:
                    pass
                raise
        if not _parent_folders_safe(root, expected):
            continue
        try:
            before = expected.lstat()
        except OSError:
            continue
        if not stat.S_ISREG(before.st_mode) or _is_reparse(before):
            continue
        if getattr(before, "st_nlink", 1) > 1:
            continue
        flags = os.O_RDONLY | getattr(os, "O_BINARY", 0)
        flags |= getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0) | getattr(os, "O_NONBLOCK", 0)
        try:
            fd = os.open(expected, flags)
        except OSError:
            continue
        try:
            opened = os.fstat(fd)
            if not stat.S_ISREG(opened.st_mode) or getattr(opened, "st_nlink", 1) > 1 or not _same_file(before, opened):
                os.close(fd)
                continue
            try:
                after = expected.lstat()
            except OSError:
                os.close(fd)
                continue
            if _is_reparse(after) or not _same_file(opened, after):
                os.close(fd)
                continue
            location = _fd_location(fd)
            if location is not None and not _same_location(location, expected):
                os.close(fd)
                continue
            return os.fdopen(fd, "rb"), opened
        except Exception:
            try:
                os.close(fd)
            except OSError:
                pass
            raise
    return None


def _read_small(path: Path, roots: list[Path], limit: int) -> bytes | None:
    opened = _open_input(path, roots)
    if opened is None:
        return None
    handle, info = opened
    try:
        if info.st_size > limit:
            return None
        return handle.read(limit + 1)
    except OSError:
        return None
    finally:
        handle.close()


def _vetted_desktop_snapshot(
    raw: Any,
    *,
    source: str = _DESKTOP_SOURCE_PERSISTED,
    verified: bool = False,
    note: str = "Persisted desktop settings.json values only; effective settings are unverified.",
) -> dict[str, Any] | None:
    if not isinstance(raw, dict):
        return None
    out: dict[str, Any] = {
        "settings_source": source,
        "settings_verified": verified,
        "note": note,
    }
    for key in _DESKTOP_STRING_FIELDS:
        if key in raw:
            value = raw.get(key)
            if isinstance(value, str) and len(value) <= 2048:
                out[key] = value
    for key in _DESKTOP_OPTIONAL_STRING_FIELDS:
        if key in raw:
            value = raw.get(key)
            if isinstance(value, str) and len(value) <= 2048:
                out[key] = value
            elif value is None:
                out[key] = None
    for key in _DESKTOP_BOOL_FIELDS:
        if key in raw:
            value = raw.get(key)
            if isinstance(value, bool):
                out[key] = value
    for key in _DESKTOP_OPTIONAL_BOOL_FIELDS:
        if key in raw:
            value = raw.get(key)
            if isinstance(value, bool):
                out[key] = value
            elif value is None:
                out[key] = None
    for key in _DESKTOP_NUMBER_FIELDS:
        if key in raw:
            value = raw.get(key)
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                number = float(value)
                if -1_000_000 < number < 1_000_000:
                    out[key] = value
    providers = raw.get("custom_providers")
    if isinstance(providers, list):
        vetted: list[dict[str, str]] = []
        for item in providers[:20]:
            if not isinstance(item, dict):
                continue
            entry: dict[str, str] = {}
            for field in ("name", "base_url", "model"):
                value = item.get(field)
                if isinstance(value, str) and len(value) <= 2048:
                    entry[field] = value
            if entry:
                vetted.append(entry)
        out["custom_providers"] = vetted
    if out.get("voice_local") is True:
        speech_model = out.get("speech_model")
        if isinstance(speech_model, str) and speech_model:
            out["effective_stt"] = speech_model
    elif out.get("voice_local") is False:
        stt = out.get("stt")
        out["effective_stt"] = stt if isinstance(stt, str) else ""
    return redact_settings(out)


def _protected_shortcut(value: Any) -> dict[str, Any] | None:
    if not isinstance(value, dict):
        return None
    for key in ("ctrl", "shift", "alt", "win"):
        if not isinstance(value.get(key), bool):
            return None
    vk = value.get("vk")
    if not isinstance(vk, int) or isinstance(vk, bool) or not 0 <= vk <= 0xFFFFFFFF:
        return None
    return {"ctrl": value["ctrl"], "shift": value["shift"], "alt": value["alt"], "win": value["win"], "vk": vk}


def _validated_protected_settings(raw: Any) -> dict[str, Any] | None:
    """Validate and fill a protected copy the way Rust deserializes Safety."""
    if not isinstance(raw, dict):
        return None
    if set(raw) - _PROTECTED_SAFETY_KEYS:
        return None
    out: dict[str, Any] = {}
    for key in _PROTECTED_SAFETY_STRINGS:
        value = raw.get(key)
        if not isinstance(value, str):
            return None
        out[key] = value
    for key in _PROTECTED_SAFETY_BOOLS:
        value = raw.get(key)
        if not isinstance(value, bool):
            return None
        out[key] = value
    for key in _PROTECTED_SAFETY_OPTIONAL_STRINGS:
        value = raw.get(key)
        if value is not None and not isinstance(value, str):
            return None
        out[key] = value
    countdown = raw.get("countdown")
    if not isinstance(countdown, (int, float)) or isinstance(countdown, bool) or not math.isfinite(countdown):
        return None
    out["countdown"] = countdown
    for key in _PROTECTED_SAFETY_SHORTCUTS:
        shortcut = _protected_shortcut(raw.get(key))
        if shortcut is None:
            return None
        out[key] = shortcut
    for key, default in _PROTECTED_SAFETY_DEFAULTS.items():
        if key in raw:
            value = raw[key]
            if key == "installer_stamp":
                if value is not None and not isinstance(value, str):
                    return None
            elif isinstance(default, bool):
                if not isinstance(value, bool):
                    return None
            elif not isinstance(value, str):
                return None
            out[key] = value
        else:
            out[key] = default
    return out


def _read_protected_settings() -> dict[str, Any] | None:
    """The desktop app's protected settings copy in Windows Credential Manager."""
    if sys.platform != "win32":
        return None
    try:
        import win32cred
        import win32crypt

        service = os.environ.get("HEFFY_KEYCHAIN_SERVICE") or "dev.heffy.app"
        cred = win32cred.CredRead(f"{service}/SETTINGS_SAFETY", win32cred.CRED_TYPE_GENERIC)
        blob = cred.get("CredentialBlob")
        if not isinstance(blob, (bytes, bytearray)) or not blob:
            return None
        _description, plain = win32crypt.CryptUnprotectData(bytes(blob), _PROTECTED_SETTINGS_LABEL, None, None, 1)
        value = json.loads(bytes(plain).decode("utf-8"))
        return value if isinstance(value, dict) else None
    except Exception:
        return None


def _desktop_snapshot() -> dict[str, Any] | None:
    folder = _absolute(app_data_dir())
    raw = _read_small(folder / "settings.json", [folder], _MAX_SNAPSHOT_BYTES)
    persisted: dict[str, Any] | None = None
    persisted_bad = False
    if raw is not None:
        try:
            value = json.loads(raw.decode("utf-8-sig"))
            if isinstance(value, dict):
                persisted = value
            else:
                persisted_bad = True
        except (UnicodeError, ValueError):
            persisted_bad = True
    protected = _validated_protected_settings(_read_protected_settings())
    if protected is not None:
        combined = {**(persisted or {}), **protected}
        return _vetted_desktop_snapshot(
            combined,
            source=_DESKTOP_SOURCE_PROTECTED,
            verified=True,
            note=(
                "Vetted, redacted snapshot from the desktop app's protected settings copy "
                "(with non-protected values from settings.json)."
            ),
        )
    if persisted is not None:
        return _vetted_desktop_snapshot(
            persisted,
            source=_DESKTOP_SOURCE_PERSISTED,
            verified=False,
            note=(
                "Persisted desktop settings.json values; the desktop app's protected copy "
                "was unavailable, so effective settings are unverified."
            ),
        )
    if persisted_bad:
        return {
            "settings_source": _DESKTOP_SOURCE_PERSISTED,
            "settings_verified": False,
            "note": "Desktop settings.json could not be parsed; effective desktop settings are unverified.",
        }
    return None


def _standalone_settings(cfg) -> dict[str, Any]:
    out = redact_settings(cfg.public_dict())
    out["settings_source"] = "standalone_python"
    out["settings_verified"] = False
    out["note"] = "Standalone Python configuration, not the desktop app's effective settings."
    return out


def _effective_config(cfg, snapshot: dict[str, Any] | None):
    if not snapshot or not str(snapshot.get("settings_source") or "").startswith("desktop_app"):
        return cfg
    effective = copy.copy(cfg)
    for field in ("provider", "decider", "stt", "live_provider", "stt_base_url", "stt_language"):
        value = snapshot.get(field)
        if isinstance(value, str) and value:
            setattr(effective, field, value)
    if snapshot.get("voice_local") and isinstance(snapshot.get("speech_model"), str) and snapshot["speech_model"]:
        effective.stt = snapshot["speech_model"]
    base_url = snapshot.get("provider_base_url")
    if isinstance(base_url, str) and base_url:
        urls = dict(getattr(effective, "base_urls", {}) or {})
        urls["openai-compatible"] = base_url
        effective.base_urls = urls
    return effective


def _port_from_url(url: Any) -> int | None:
    if not isinstance(url, str) or not url.strip():
        return None
    try:
        parts = urlsplit(url.strip())
        port = parts.port
    except ValueError:
        return None
    if port is not None and 1 <= port <= 65535:
        return port
    return None


_CONTROL_FILE = re.compile(r"^control-(\d+)\.json$")


def _windows_home_private(home: Path) -> bool:
    """Windows home ACL check before reading a control token from it."""
    if sys.platform != "win32":
        return True
    try:
        from ._win32 import home_directory_problem

        return home_directory_problem(str(home)) is None
    except Exception:
        return False


def _control_endpoint() -> tuple[int, int, str] | None:
    """Read and validate the Windows control endpoint once.

    Returns (brain_port, control_port, token): the filename names the brain's
    WebSocket port while the JSON `port` is the ephemeral Windows control
    channel used only to ask it for health.
    """
    try:
        from .home import home_dir
    except Exception:
        return None
    home = _absolute(home_dir())
    if _trusted_root(home) is None or not _windows_home_private(home):
        return None
    try:
        files = list(home.glob("control-*.json"))
    except OSError:
        return None
    found: list[tuple[float, Path]] = []
    for path in files:
        match = _CONTROL_FILE.match(path.name)
        if not match:
            continue
        try:
            brain_port = int(match.group(1))
            mtime = path.lstat().st_mtime
        except (OSError, ValueError):
            continue
        if 1 <= brain_port <= 65535:
            found.append((mtime, path))
    for _, path in sorted(found, reverse=True):
        match = _CONTROL_FILE.match(path.name)
        if not match:
            continue
        brain_port = int(match.group(1))
        raw = _read_small(path, [home], 4096)
        if raw is None:
            continue
        try:
            endpoint = json.loads(raw.decode("utf-8-sig"))
        except (UnicodeError, ValueError):
            continue
        if isinstance(endpoint, dict):
            port = endpoint.get("port")
            token = endpoint.get("token")
            if (
                isinstance(port, int)
                and not isinstance(port, bool)
                and 1 <= port <= 65535
                and isinstance(token, str)
                and 1 <= len(token) <= 512
            ):
                return brain_port, port, token
    return None


def _control_endpoint_port() -> int | None:
    endpoint = _control_endpoint()
    return None if endpoint is None else endpoint[0]


_LOG_PORT = re.compile(r"--- the brain listens on port (\d+)")


def _port_from_logs(logs_text: dict[str, str]) -> int | None:
    for kind in ("brain", "app", "update"):
        matches = _LOG_PORT.findall(logs_text.get(kind, ""))
        if matches:
            try:
                port = int(matches[-1])
            except ValueError:
                continue
            if 1 <= port <= 65535:
                return port
    return None


def _doctor_port(
    snapshot: dict[str, Any] | None,
    logs_text: dict[str, str] | None = None,
    endpoint: tuple[int, int, str] | None = None,
) -> int:
    if endpoint is not None:
        return endpoint[0]
    log_port = _port_from_logs(logs_text or {})
    if log_port is not None:
        return log_port
    if snapshot:
        port = _port_from_url(snapshot.get("brain_url"))
        if port is not None:
            return port
    raw = os.environ.get("HEFFY_PORT", "")
    try:
        port = int(raw)
        if 1 <= port <= 65535:
            return port
    except ValueError:
        pass
    return 8765


def _refresh_report_summary(result: dict[str, Any]) -> None:
    checks = result.get("checks")
    if not isinstance(checks, dict):
        return
    result["ok"] = all(c.get("ok") for c in checks.values() if isinstance(c, dict) and c.get("required"))
    fixes: list[str] = []
    for check in checks.values():
        if isinstance(check, dict) and check.get("fix") and check["fix"] not in fixes:
            fixes.append(check["fix"])
    result["fixes"] = fixes


def _offline_chatgpt_model(result: dict[str, Any], captured: dict[str, Any]) -> None:
    answer = captured.get("answer")
    value = answer.get("value") if isinstance(answer, dict) else None
    provider = value.get("provider") if isinstance(value, dict) else None
    if not isinstance(provider, str):
        return
    vendor = provider.split(":", 1)[0].strip().lower()
    if vendor not in ("chatgpt", "codex"):
        return
    checks = result.get("checks")
    model = checks.get("model") if isinstance(checks, dict) else None
    if not isinstance(model, dict) or model.get("status") not in ("ready", "not_signed_in"):
        return
    from . import doctor_report

    checks["model"] = doctor_report.check(
        False,
        "unknown",
        f"Heffy uses {provider}, but its ChatGPT sign-in state is unknown here. Diagnostics export does not launch Codex.",
        "Run heffy-cli doctor to check the ChatGPT sign-in live.",
        required=True,
    )
    _refresh_report_summary(result)


def _offline_model_stale(result: dict[str, Any], captured: dict[str, Any]) -> None:
    """Mark an old or unknown-age model check stale: the export cannot refresh it."""
    from . import doctor_report
    from .health import MODEL_CHECK_FRESH_S

    checks = result.get("checks")
    model = checks.get("model") if isinstance(checks, dict) else None
    if not isinstance(model, dict) or model.get("status") != "ready":
        return
    answer = captured.get("answer")
    value = answer.get("value") if isinstance(answer, dict) else None
    health = value if isinstance(value, dict) else {}
    spec = str(health.get("provider") or "")
    if spec.split(":", 1)[0].strip().lower() == "fake":
        return
    current = health.get("model_check")
    fresh = (
        isinstance(current, dict)
        and current.get("spec") == spec
        and current.get("ok") is True
        and current.get("listed") is not False
        and isinstance(current.get("at"), (int, float))
        and not isinstance(current.get("at"), bool)
        and 0 <= time.time() - current["at"] <= MODEL_CHECK_FRESH_S
    )
    if fresh:
        return
    checks["model"] = doctor_report.check(
        False,
        "stale",
        (
            f"Heffy uses {spec}, but the brain's last model check is stale or has no usable time, "
            "and diagnostics export does not contact the provider."
        ),
        "Open Heffy, go to Settings > Models and press Check connection, then export diagnostics again.",
        required=True,
    )
    _refresh_report_summary(result)


def _windows_health(port: int, token: str) -> dict[str, Any] | None:
    """Ask the validated Windows control endpoint for health without reopening its file."""
    import asyncio

    async def request() -> dict[str, Any] | None:
        try:
            async with asyncio.timeout(5):
                reader, writer = await asyncio.open_connection("127.0.0.1", port, limit=1 << 20)
        except (OSError, TimeoutError):
            return None
        try:
            writer.write(json.dumps({"op": "health", "token": token}).encode() + b"\n")
            await writer.drain()
            async with asyncio.timeout(5):
                line = await reader.readline()
            answer = json.loads(line)
            return answer if isinstance(answer, dict) else {"error": "malformed answer"}
        except (OSError, ValueError, TimeoutError):
            return {"error": "no answer"}
        finally:
            writer.close()

    return asyncio.run(request())


def _doctor_text(
    cfg,
    max_bytes: int | None = None,
    *,
    port: int | None = None,
    endpoint: tuple[int, int, str] | None = None,
) -> bytes:
    from . import doctor_report

    port = 8765 if port is None else port
    captured: dict[str, Any] = {}

    def ask(brain_port: int):
        if sys.platform == "win32":
            if endpoint is not None and endpoint[0] == brain_port:
                answer = _windows_health(endpoint[1], endpoint[2])
            else:
                answer = None
        else:
            answer = doctor_report.ask_brain(brain_port)
        captured["answer"] = answer
        return answer

    def check_without_refresh(_port: int) -> dict[str, Any]:
        """Report the model check the brain already sent; never ask it to call a provider."""
        answer = captured.get("answer")
        value = answer.get("value") if isinstance(answer, dict) else None
        current = value.get("model_check") if isinstance(value, dict) else None
        return {"value": current} if isinstance(current, dict) else {"value": None}

    def offline_plan(_cfg) -> bool:
        """Skip `codex login status`: the live check is not needed for a snapshot."""
        return True

    offline = {"ask": lambda _port: None, "port_open": lambda _port: False}
    verified_windows_endpoint = sys.platform != "win32" or endpoint is not None
    try:
        if _sockets_available() and verified_windows_endpoint:
            result = doctor_report.report(cfg, port, ask=ask, check=check_without_refresh, plan=offline_plan)
        else:
            result = doctor_report.report(cfg, port, check=check_without_refresh, plan=offline_plan, **offline)
    except Exception:
        try:
            # No live brain or network: still produce the offline checks.
            result = doctor_report.report(cfg, port, check=check_without_refresh, plan=offline_plan, **offline)
        except Exception as exc:
            result = {
                "schema": 1,
                "name": NAME.lower(),
                "version": __version__,
                "ok": False,
                "checks": {},
                "fixes": [f"The doctor report could not run ({type(exc).__name__})."],
            }
    if isinstance(result, dict):
        _offline_chatgpt_model(result, captured)
        _offline_model_stale(result, captured)
    return _fit_json(result, max_bytes) if max_bytes is not None else _json_bytes(result)


def _log_candidates(roots: list[Path]) -> dict[str, list[Path]]:
    candidates: dict[str, list[Path]] = {"app": [], "brain": [], "update": []}
    for root in roots:
        candidates["app"].extend([root / "logs" / "app.1.log", root / "logs" / "app.log"])
        candidates["brain"].extend([root / "logs" / "brain.1.log", root / "logs" / "brain.log"])
        candidates["update"].extend(
            [
                root / "updates" / "update.1.log",
                root / "updates" / "update.log",
                root / "logs" / "update.1.log",
                root / "logs" / "update.log",
                root / "update.log",
            ]
        )
    return candidates


def _redact_password_records(text: str) -> str:
    """Replace each complete quoted password value, including multiline records,
    before the log is split into lines."""
    out: list[str] = []
    pos = 0
    while True:
        match = _PASSWORD_FIELD.search(text, pos)
        if not match:
            out.append(text[pos:])
            break
        out.append(text[pos : match.end()])
        if match.end() < len(text) and text[match.end()] in "\"'":
            quote = text[match.end()]
            index = match.end() + 1
            closed = False
            while index < len(text):
                char = text[index]
                if char == "\\":
                    index += 2
                    continue
                if char == quote:
                    closed = True
                    index += 1
                    break
                index += 1
            out.append(quote + _MASK + quote)
            pos = index if closed else len(text)
        else:
            pos = match.end()
    return "".join(out)


def _tail_lines(handle, size: int, limit: int = LOG_LINE_LIMIT) -> list[str]:
    # Read a bounded tail of the file: earlier bytes cannot fit the 20 MB cap anyway.
    read_cap = max(MAX_TOTAL_BYTES * 2 + 64 * 1024, 64 * 1024)
    start = max(0, size - read_cap)
    handle.seek(start)
    raw = handle.read(read_cap + 1)
    text = raw.decode("utf-8", errors="replace")
    if start:
        newline = text.find("\n")
        if newline >= 0:
            text = text[newline + 1 :]
    text = _redact_password_records(text)
    lines: deque[str] = deque(maxlen=limit)
    for line in text.splitlines():
        lines.append(line)
    return list(lines)


def _ambiguous_password_record(line: str) -> bool:
    """A record with an unclosed/escaped-out password quote is dropped rather than risk a fragment."""
    for match in _PASSWORD_FIELD.finditer(line):
        index = match.end()
        if index >= len(line) or line[index] not in "\"'":
            continue
        quote = line[index]
        pos = index + 1
        closed = False
        while pos < len(line):
            char = line[pos]
            if char == "\\":
                if pos + 1 >= len(line):
                    return True
                pos += 2
                continue
            if char == quote:
                closed = True
                break
            pos += 1
        if not closed:
            return True
    return False


def _safe_task_log_line(line: str) -> str:
    """Keep only the task id and status from free-form failure records."""
    match = _TASK_FAILURE_LINES.match(line)
    if not match:
        return line
    task_id, status, detail = match.groups()
    if status == "refused":
        code = detail.strip()
        if code in ("acting_lock", "agent_acting"):
            return f"task {task_id} {status}: {code}"
    return f"task {task_id} {status}"


def _logs_text(roots: list[Path]) -> dict[str, str]:
    out: dict[str, str] = {}
    for kind, paths in _log_candidates(roots).items():
        seen: set[tuple[int, int]] = set()
        blocks: list[str] = []
        for path in paths:
            opened = _open_input(path, roots)
            if opened is None:
                continue
            handle, info = opened
            identity = (info.st_dev, info.st_ino)
            if identity in seen:
                handle.close()
                continue
            seen.add(identity)
            try:
                source_lines = _tail_lines(handle, info.st_size)
            except OSError:
                continue
            finally:
                handle.close()
            # Complete records were already masked above; redact each remaining line
            # so large tails are not cut off by redact()'s per-text scan cap.
            safe = [_safe_task_log_line(line) for line in source_lines if not _ambiguous_password_record(line)]
            redacted_lines = [redact(line) for line in safe]
            if redacted_lines:
                blocks.append("\n".join(redacted_lines))
        if blocks:
            out[kind] = "\n".join(blocks) + "\n"
    return out


def _update_result(local_dir: Path, roots: list[Path]) -> Any | None:
    opened = _open_input(local_dir / "update-result.json", roots)
    if opened is None:
        return None
    handle, info = opened
    try:
        size = info.st_size
        if size > MAX_TOTAL_BYTES:
            return {"truncated": True, "original_bytes": size}
        raw = handle.read(MAX_TOTAL_BYTES + 1)
    except OSError:
        return None
    finally:
        handle.close()
    if len(raw) > MAX_TOTAL_BYTES:
        return {"truncated": True, "original_bytes": len(raw)}
    try:
        return json.loads(raw.decode("utf-8-sig"))
    except (UnicodeError, TypeError, ValueError):
        return {"status": "invalid_json"}


def _truncate_tail(text: str, max_bytes: int) -> bytes:
    raw = text.encode("utf-8")
    if len(raw) <= max_bytes:
        return raw
    if max_bytes <= 0:
        return b""
    tail = raw[-max_bytes:]
    newline = tail.find(b"\n")
    if 0 <= newline < len(tail) - 1:
        tail = tail[newline + 1 :]
    return tail.decode("utf-8", errors="ignore").encode("utf-8")


def _allocate(sizes: dict[str, int], budget: int) -> dict[str, int]:
    allocation: dict[str, int] = {}
    remaining, left = budget, dict(sizes)
    while left:
        share = max(0, remaining // len(left))
        small = [name for name, size in left.items() if size <= share]
        if not small:
            for name in left:
                allocation[name] = share
            break
        for name in small:
            allocation[name] = left.pop(name)
            remaining -= allocation[name]
    for name in sizes:
        allocation.setdefault(name, 0)
    return allocation


def _publish_without_replacing(temp_path: Path, dest: Path) -> None:
    try:
        os.link(temp_path, dest)
        return
    except FileExistsError:
        raise
    except OSError as exc:
        unsupported = {
            errno.EPERM,
            errno.EACCES,
            errno.EOPNOTSUPP,
            errno.ENOSYS,
            getattr(errno, "ENOTSUP", errno.EOPNOTSUPP),
        }
        if exc.errno not in unsupported:
            raise
    if os.name == "nt":
        os.rename(temp_path, dest)
        return
    fd = os.open(dest, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    created = os.fstat(fd)
    try:
        target = os.fdopen(fd, "wb")
        fd = -1
        with target, temp_path.open("rb") as source:
            shutil.copyfileobj(source, target)
    except BaseException:
        if fd != -1:
            try:
                os.close(fd)
            except OSError:
                pass
        try:
            current = dest.lstat()
        except OSError:
            current = None
        if current is not None and _same_file(created, current):
            try:
                dest.unlink()
            except OSError:
                pass
        raise


def _write_zip(dest: Path, entries: list[tuple[str, bytes]]) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    fd, temp_name = tempfile.mkstemp(prefix=f".{dest.name}.", suffix=".tmp", dir=str(dest.parent))
    os.close(fd)
    temp_path = Path(temp_name)
    try:
        with zipfile.ZipFile(temp_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            for name, data in entries:
                archive.writestr(name, data)
        _publish_without_replacing(temp_path, dest)
    finally:
        try:
            if temp_path.exists():
                temp_path.unlink()
        except OSError:
            pass


def _load_config_bounded(
    path: str | Path | None = None,
    overrides: dict[str, Any] | None = None,
    *,
    app_owned: bool = False,
    app_provider: str | None = None,
):
    """Load config like config.load_config, but read files through the
    verified/root-bounded input path and a bounded size, so a symlink in the
    profile or working folder cannot pull in a file outside its folder."""
    from dataclasses import fields

    from . import config as config_module
    from .config import Config, ConfigError

    if app_owned:
        config_module._drop_app_env()
    cfg = Config()
    named: set[str] = set()
    cwd_config = Path(config_module.CWD_CONFIG)
    if path is not None:
        config_paths: list[tuple[Path, bool]] = [(Path(path).expanduser(), True)]
    else:
        config_paths = [(Path(p), False) for p in config_module.CONFIG_PATHS]
    for original, explicit in config_paths:
        expanded = original.expanduser()
        absolute = _absolute(expanded)
        raw = _read_small(absolute, [absolute.parent], _MAX_CONFIG_BYTES)
        if raw is None:
            if explicit:
                raise ConfigError(f"cannot read config {expanded}: file is missing or unreadable")
            continue
        try:
            # Windows PowerShell 5.1 writes a leading BOM with -Encoding UTF8.
            data = tomllib.loads(raw.decode("utf-8-sig"))
            cwd = not explicit and (original == cwd_config or expanded == cwd_config.expanduser())
            if cwd:
                data = config_module._untrusted(data)
            if app_owned:
                data = config_module._untrusted(data, expanded)
            if cwd or app_owned:
                data = config_module._only_adds_exclusions(cfg, data)
            named |= config_module._apply(cfg, data)
        except (OSError, ValueError) as exc:
            detail = exc.strerror if isinstance(exc, OSError) else str(exc)
            raise ConfigError(f"cannot read config {expanded}: {detail}") from exc
    for f in fields(cfg):
        if f.name in config_module.INTERNAL_FIELDS or f.name in config_module.FILE_ONLY_FIELDS:
            continue
        env = f"HEFFY_{f.name.upper()}"
        raw_value = os.environ.get(env)
        if raw_value is not None and not isinstance(getattr(cfg, f.name), dict):
            setattr(cfg, f.name, config_module._coerce(getattr(cfg, f.name), raw_value, env))
            named.add(f.name)
    for env, name in config_module.HEFFY_ENVS.items():
        if os.environ.get(env):
            setattr(cfg, name, config_module._coerce(getattr(cfg, name), os.environ[env], env))
            named.add(name)
    if overrides:
        named |= config_module._apply(cfg, {k: v for k, v in overrides.items() if v is not None})
    if app_provider and not (overrides or {}).get("provider"):
        config_module._app_provider(cfg, app_provider, "provider" in named)
    cfg.named = frozenset(named)
    if not cfg.data_dir.strip():
        raise ConfigError("data_dir cannot be blank (check HEFFY_DATA_DIR or the config file)")
    if not cfg.runs_dir.strip():
        raise ConfigError("runs_dir cannot be blank (check --runs-dir, HEFFY_RUNS_DIR or the config file)")
    if not 1 <= cfg.ring_size <= sys.maxsize:
        raise ConfigError(f"ring_size must be between 1 and {sys.maxsize} (check HEFFY_RING_SIZE or the config file)")
    if cfg.max_turns < 0:
        raise ConfigError(
            "max_turns must be 0 (the mode's default) or more (check --max-turns, HEFFY_MAX_TURNS or the config file)"
        )
    if cfg.frames_per_turn < 1:
        raise ConfigError("frames_per_turn must be at least 1 (check HEFFY_FRAMES_PER_TURN or the config file)")
    early = str(cfg.stt_early or "auto").strip().lower()
    if early not in ("auto", "on", "off"):
        raise ConfigError(
            f"stt_early must be auto, on or off, not {cfg.stt_early!r} (check HEFFY_STT_EARLY or the config file)"
        )
    cfg.stt_early = early
    from . import net

    try:
        cfg.proxy = net.check_proxy(cfg.proxy)
    except ValueError as exc:
        raise ConfigError(f"{exc} (check the config file)") from None
    net.configure(cfg.proxy)
    from .safety.egress import keep_local

    cfg.kept_local = keep_local(cfg)
    return cfg


def load_config_bounded(
    path: str | Path | None = None,
    overrides: dict[str, Any] | None = None,
    *,
    app_owned: bool = False,
    app_provider: str | None = None,
):
    """Public entry point for CLI paths that must use bounded config reads."""
    return _load_config_bounded(path, overrides, app_owned=app_owned, app_provider=app_provider)


def export_bundle(
    dest_path: str | Path,
    extra_facts: dict[str, Any] | None = None,
    *,
    cfg=None,
    local_dir: str | Path | None = None,
) -> Path:
    """Write the diagnostics zip to `dest_path` and return it.

    Offline: no provider is called, no subprocess is launched, and no files
    outside the Heffy data folders are read. The total uncompressed size is
    capped at 20 MB. An existing destination is never replaced.
    """
    dest = Path(dest_path).expanduser()
    loaded = cfg is None
    if loaded:
        from .config import Config, ConfigError

        try:
            cfg = _load_config_bounded()
        except ConfigError:
            cfg = Config()
        if "data_dir" not in getattr(cfg, "named", ()) and not os.environ.get("HEFFY_DATA_DIR"):
            from .home import home_dir

            cfg.data_dir = str(home_dir())
    data_dir = _absolute(cfg.data_dir)
    local = _absolute(local_dir) if local_dir is not None else _absolute(local_data_dir())
    roots = [local, data_dir]
    snapshot = _desktop_snapshot()
    settings_value = snapshot if snapshot is not None else _standalone_settings(cfg)
    doctor_cfg = _effective_config(cfg, snapshot)
    logs_text = _logs_text(roots)
    endpoint = _control_endpoint()
    doctor_port = _doctor_port(snapshot, logs_text, endpoint)

    update_value = _update_result(local, roots)
    metadata_count = 3 + (1 if update_value is not None else 0)
    headroom = min(_ZIP_HEADROOM, MAX_TOTAL_BYTES // 64)
    content_cap = max(1, MAX_TOTAL_BYTES - headroom)
    meta_budget = max(1, content_cap // (2 * metadata_count))

    entries: list[tuple[str, bytes]] = [
        ("facts.json", _fit_json(_facts(extra_facts), meta_budget)),
        ("settings-redacted.json", _fit_json(settings_value, meta_budget)),
        ("doctor.txt", _doctor_text(doctor_cfg, meta_budget, port=doctor_port, endpoint=endpoint)),
    ]
    if update_value is not None:
        entries.append(("update-result.json", _fit_json(update_value, meta_budget)))

    log_sizes = {kind: len(text.encode("utf-8")) for kind, text in logs_text.items()}
    used_meta = sum(len(data) for _, data in entries)
    remaining = max(0, content_cap - used_meta)
    allocation = _allocate(log_sizes, remaining)
    for kind, text in logs_text.items():
        entries.append((f"logs/{kind}.txt", _truncate_tail(text, allocation.get(kind, 0))))

    _write_zip(dest, entries)
    return dest
