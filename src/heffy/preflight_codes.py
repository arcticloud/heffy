"""Stable installer/first-run preflight reason codes for `heffy-cli doctor`.

This is the doctor's mirror of `clients/windows-app/src/preflight.rs`: the
same reason codes, the same plain sentence and the same one action for each
problem. `tests/test_preflight_codes.py` parses the Rust source and fails if
either list changes alone.

`heffy-cli doctor --json` has a `compatibility` check built from these codes;
the doctor never prints file contents, paths or secrets, only this fixed
table and short fixed words.
"""

from __future__ import annotations

import os
import platform
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

# Windows 10 1703, build 15063. Derived from the Windows APIs the shipped
# binary itself imports: GetDpiForWindow and friends need Windows 10 1607
# (build 14393) and SetProcessDpiAwarenessContext needs 1703 (build 15063).
# On an older build Windows refuses to load heffy.exe at all, before the
# gate could run; the installer would have to check that (a documented WiX
# deferral in the report). Same value as `preflight::MIN_WINDOWS_BUILD`.
MIN_WINDOWS_BUILD = 15_063  # Windows 11 is build 22000+
MIN_FREE_DISK_BYTES = 2 * 1024 * 1024 * 1024
SETTINGS_FILE = "settings.json"
# The channels Microsoft's loader reports besides the stable Evergreen
# runtime; a PC whose only runtime is a preview channel is one the shell
# runs on. Same list as `preflight::WEBVIEW2_CHANNELS`.
WEBVIEW2_CHANNELS = ("beta", "dev", "canary")
# Microsoft's documented EdgeUpdate Clients GUIDs: the stable WebView2
# Runtime and the Beta, Dev and Canary preview-channel runtimes.
WEBVIEW2_CLIENT = r"{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
WEBVIEW2_CHANNEL_CLIENTS = {
    "beta": r"{2CD8A007-E189-409D-A2C8-9AF4EF3C72AA}",
    "dev": r"{0D50BFEC-CD6A-4F9A-964C-C7416E3ACB10}",
    "canary": r"{65C35B14-6C1D-4122-AC46-7148CC9D6497}",
}
WEBVIEW2_CLIENTS = (WEBVIEW2_CLIENT, *WEBVIEW2_CHANNEL_CLIENTS.values())
WEBVIEW2_CANARY_CLIENT = WEBVIEW2_CHANNEL_CLIENTS["canary"]
# The Application folder name for each runtime client. Preview channels are
# Edge browser channel installs, not the Evergreen WebView2 Runtime folder.
WEBVIEW2_RUNTIME_FOLDERS = {
    WEBVIEW2_CLIENT: "EdgeWebView",
    WEBVIEW2_CHANNEL_CLIENTS["beta"]: "Edge Beta",
    WEBVIEW2_CHANNEL_CLIENTS["dev"]: "Edge Dev",
    WEBVIEW2_CANARY_CLIENT: "Edge SxS",
}
# Microsoft's documented check ("Detect if a WebView2 Runtime is already
# installed"): the `pv` value under EdgeUpdate\Clients for the stable and
# preview-channel GUIDs, in both machine hives and the per-user hive. The
# registry entry keeps its hive and GUID so the runtime files are checked in
# the matching Program Files or LOCALAPPDATA Application folder; a stale
# numeric `pv` with a missing or empty folder is not an installed runtime.
WEBVIEW2_PLACES = [
    (hive, rf"{root}\Microsoft\EdgeUpdate\Clients\{guid}")
    for guid in WEBVIEW2_CLIENTS
    for hive, root in (
        ("HKLM", r"SOFTWARE\WOW6432Node"),
        ("HKLM", r"SOFTWARE"),
        ("HKCU", r"Software"),
    )
]

# Ordered exactly like `Code::name()` and `message()` in preflight.rs.
CODES: dict[str, tuple[str, str]] = {
    "unsupported_windows": (
        "Heffy needs Windows 10 or Windows 11, and this PC runs a different version of Windows.",
        "Install Heffy on a PC with Windows 10 or Windows 11, then start it again.",
    ),
    "unsupported_arch": (
        "Heffy needs a 64-bit x64 version of Windows, and this PC has a different processor type.",
        "Install Heffy on a PC with a 64-bit x64 processor, then start it again.",
    ),
    "s_mode": (
        "This PC is in S mode, which only allows apps from the Microsoft Store, so Heffy cannot run here.",
        "Open Settings > System > Activation, switch out of S mode, then install Heffy again.",
    ),
    "low_disk": (
        "This PC does not have enough free disk space to set up Heffy.",
        "Free at least 2 GB of space on the drive where Heffy is installed and saves your data, then start Heffy again.",
    ),
    "webview2_missing": (
        "Heffy needs the Microsoft Edge WebView2 Runtime to show its windows, and it is not installed on this PC.",
        "Install the Microsoft Edge WebView2 Runtime from Microsoft's website, then start Heffy again.",
    ),
    "heffy_running_blocks_upgrade": (
        "Heffy is still running, and it must be closed before it can be updated.",
        "Quit Heffy from its tray icon, then run the installer again.",
    ),
    "old_version_blocks_upgrade": (
        "A newer version of Heffy is already installed, so this older version cannot replace it.",
        "Start the newer installed version of Heffy from the Start menu, or uninstall it before installing this one.",
    ),
    "no_permission": (
        "Heffy does not have permission to write to its data folder, so it cannot save your settings.",
        "Start Heffy from the Start menu as your usual Windows user, or ask an administrator to repair the folder's permissions.",
    ),
    "uac_declined": (
        "Heffy needs your permission to finish installing, and that permission was not given.",
        "Run the Heffy installer again and choose Yes when Windows asks for permission.",
    ),
}

_ARCHES = {
    "AMD64": "x64",
    "X86_64": "x64",
    "ARM64": "arm64",
    "AARCH64": "arm64",
    "X86": "x86",
    "I386": "x86",
    "I686": "x86",
}


@dataclass(frozen=True)
class Facts:
    """What the preflight saw. Tests build a ready PC and change one field."""

    windows_major: int = 10
    windows_build: int = 22_631
    arch: str = "x64"
    s_mode: bool = False
    free_disk_bytes: int = 8 * 1024 * 1024 * 1024
    disk_space_known: bool = True
    webview2_installed: bool = True
    heffy_running: bool = False
    old_version_blocks_upgrade: bool = False
    can_write_data_dir: bool = True
    # The local data folder holds the WebView2 profile (%LOCALAPPDATA%\Heffy\WebView2).
    can_write_local_dir: bool = True
    uac_declined: bool = False
    first_run: bool = True


def message(code: str) -> tuple[str, str]:
    """(plain sentence, one action) for a reason code; KeyError if unknown."""
    return CODES[code]


def blocker(facts: Facts) -> str | None:
    """The first reason Heffy cannot run, or None when this PC is ready."""
    if facts.windows_major < 10 or (facts.windows_major == 10 and facts.windows_build < MIN_WINDOWS_BUILD):
        return "unsupported_windows"
    if facts.arch != "x64":
        return "unsupported_arch"
    if facts.s_mode:
        return "s_mode"
    if facts.first_run and facts.disk_space_known and facts.free_disk_bytes < MIN_FREE_DISK_BYTES:
        return "low_disk"
    if not facts.webview2_installed:
        return "webview2_missing"
    if not facts.can_write_data_dir or not facts.can_write_local_dir:
        return "no_permission"
    if facts.uac_declined:
        return "uac_declined"
    if facts.heffy_running:
        return "heffy_running_blocks_upgrade"
    if facts.old_version_blocks_upgrade:
        return "old_version_blocks_upgrade"
    return None


def _heffy_dir(env_name: str) -> Path:
    base = os.environ.get(env_name, "")
    if not base:
        base = tempfile.gettempdir()
    return Path(base) / "Heffy"


def data_dir() -> Path:
    """The same destination as `settings::data_dir()`: `%APPDATA%\\Heffy`."""
    return _heffy_dir("APPDATA")


def local_dir() -> Path:
    """The same destination as `settings::local_dir()`: `%LOCALAPPDATA%\\Heffy`."""
    return _heffy_dir("LOCALAPPDATA")


def _windows_version() -> tuple[int, int]:
    version = sys.getwindowsversion()
    return int(version.major), int(version.build)


def _path_exists(path: Path) -> bool | None:
    """True or False from a path lookup, or None when Windows denies the
    lookup. A denied lookup stays unknown instead of pretending the path is
    missing."""
    try:
        return path.exists()
    except OSError:
        return None


def _exists(path: Path) -> bool:
    """A path lookup that Windows denies is an unknown answer, never an
    exception that aborts the doctor before it printed anything."""
    return _path_exists(path) is True


def _is_dir(path: Path) -> bool:
    try:
        return path.is_dir()
    except OSError:
        return False


def _first_run() -> bool:
    return not _exists(data_dir() / SETTINGS_FILE)


def _s_mode_enabled() -> bool:
    try:
        import winreg

        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\CI\Policy") as key:
            value, _kind = winreg.QueryValueEx(key, "SkuPolicyRequired")
        return int(value) == 1
    except (OSError, ImportError, ValueError, TypeError):
        return False


def _valid_webview2_version(value: object) -> bool:
    """A real runtime version: 3 or 4 dot-separated ASCII numbers, positive
    first number, not all zeros, optionally followed by `-{beta,dev,canary}`
    (Microsoft's loader reports a preview-channel runtime with the channel
    name appended, and a PC whose only runtime is a preview channel is one
    the shell runs on). Rejects malformed and stale placeholders. Same
    policy as `preflight::valid_webview2_version`."""
    if not isinstance(value, str):
        return False
    text = value.strip()
    if not text or len(text) > 64:
        return False
    numbers, channel = (text.split("-", 1) + [""])[:2] if "-" in text else (text, "")
    if not channel and numbers != text:
        # A dash with nothing after it is junk, not a channel.
        return False
    if channel and ("-" in channel or channel.lower() not in WEBVIEW2_CHANNELS):
        return False
    parts = numbers.split(".")
    if not 3 <= len(parts) <= 4:
        return False
    for part in parts:
        if not part or len(part) > 5 or not part.isascii() or not part.isdigit():
            return False
        try:
            int(part)
        except ValueError:
            return False
    return int(parts[0]) > 0


def _windows_registry_value(hive: str, path: str, name: str) -> object | None:
    try:
        import winreg
    except ImportError:
        return None
    roots = {"HKLM": winreg.HKEY_LOCAL_MACHINE, "HKCU": winreg.HKEY_CURRENT_USER}
    try:
        with winreg.OpenKey(roots[hive], path) as key:
            value, _kind = winreg.QueryValueEx(key, name)
        return value
    except OSError:
        return None


def _read_webview2_registry(query=None) -> list[tuple[str, str, object]]:
    """The `(hive, client GUID, pv)` value of every documented EdgeUpdate
    Clients key: the stable runtime GUID and the Beta, Dev and Canary
    preview-channel GUIDs, in HKLM\\SOFTWARE\\WOW6432Node,
    HKLM\\SOFTWARE and HKCU\\Software. Missing keys and values are skipped;
    a key with no `pv` contributes nothing."""
    read = _windows_registry_value if query is None else query
    values: list[tuple[str, str, object]] = []
    for hive, path in WEBVIEW2_PLACES:
        try:
            value = read(hive, path, "pv")
        except OSError:
            continue
        if value is not None:
            values.append((hive, path.rsplit("\\", 1)[-1], value))
    return values


def _webview2_runtime_folders(hive: str = "HKLM", client: str = WEBVIEW2_CLIENT) -> list[Path]:
    """The install roots for this registry hive and client GUID.

    Machine entries check the Program Files roots. The per-user HKCU entry
    also checks LOCALAPPDATA, where per-user WebView2 and Beta/Dev installs
    live. Canary always installs as `Edge SxS` under LOCALAPPDATA. Each
    client uses its own Microsoft\\Application folder name."""
    folder = WEBVIEW2_RUNTIME_FOLDERS.get(client, "EdgeWebView")
    roots = []
    if hive == "HKCU" or client == WEBVIEW2_CANARY_CLIENT:
        local = os.environ.get("LOCALAPPDATA", "")
        if local:
            roots.append(Path(local) / "Microsoft" / folder / "Application")
    for env_name in ("ProgramFiles(x86)", "ProgramFiles"):
        base = os.environ.get(env_name, "")
        if base:
            roots.append(Path(base) / "Microsoft" / folder / "Application")
    return roots


def _webview2_runtime_exists(version: str, roots: list[Path] | None = None) -> bool:
    """The loader refuses a registry entry whose runtime files are gone, so
    the doctor must too: a numeric `pv` whose runtime directory is missing or
    empty is a stale leftover, never an installed runtime."""
    # A preview-channel pv is registered under its numeric version.
    numeric = version.split("-", 1)[0]
    for root in roots if roots is not None else _webview2_runtime_folders():
        folder = root / numeric
        try:
            with os.scandir(folder) as entries:
                if next(entries, None) is not None:
                    return True
        except OSError:
            continue
    return False


def _webview2_installed(read=None, runtime_exists=None) -> bool:
    """True when any documented `pv` value names a real runtime: non-empty
    and not `0.0.0.0`, on the stable runtime GUID or a preview-channel GUID,
    per-machine or per-user (Microsoft's documented registry check), and its
    numeric version has a non-empty runtime directory under the matching
    hive and client Application folder."""
    values = _read_webview2_registry() if read is None else read()
    for item in values:
        if isinstance(item, tuple) and len(item) == 3:
            hive, client, value = item
        else:
            hive, client, value = "HKLM", WEBVIEW2_CLIENT, item
        if not isinstance(value, str) or not _valid_webview2_version(value):
            continue
        text = value.strip()
        if runtime_exists is None:
            ok = _webview2_runtime_exists(text, _webview2_runtime_folders(hive, client))
        else:
            ok = runtime_exists(text)
        if ok:
            return True
    return False


def _win_dir_writable(path: Path, right: int | None = None) -> bool:
    """Ask Windows whether this directory grants `right` (a file access
    right) to this token, through the effective DACL (os.access only checks
    the read-only attribute on Windows). Opening an existing directory does
    not change it. Default: add-file, what writing the settings needs."""
    if not _is_dir(path):
        return False
    try:
        import ctypes
        from ctypes import wintypes

        desired = FILE_ADD_FILE if right is None else right
        FILE_SHARE_ALL = 0x00000001 | 0x00000002 | 0x00000004
        OPEN_EXISTING = 3
        FILE_FLAG_BACKUP_SEMANTICS = 0x02000000
        FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000
        INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value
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
        create_file.restype = wintypes.HANDLE
        close_handle = kernel32.CloseHandle
        close_handle.argtypes = [wintypes.HANDLE]
        close_handle.restype = wintypes.BOOL
        handle = create_file(
            str(path),
            desired,
            FILE_SHARE_ALL,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
        if handle is None or handle == INVALID_HANDLE_VALUE:
            return False
        close_handle(handle)
        return True
    except (OSError, AttributeError, ValueError):
        return False


FILE_ADD_FILE = 0x0002
FILE_ADD_SUBDIRECTORY = 0x0004


def _dir_writable(path: Path, right: int | None = None) -> bool:
    if sys.platform == "win32":
        return _win_dir_writable(path, right)
    return os.access(path, os.W_OK)


def _writable_folder(target: Path | str | None = None, probe=None) -> bool:
    """Effective write permission on the real data folder destination. A
    regular file occupying the folder is refused, just as Rust's
    `create_dir_all` refuses it. When the folder does not exist yet, the
    nearest existing ancestor must allow *creating* the folder, which on
    Windows is the add-subdirectory right, not add-file. A denied lookup is
    a failed check, never a missing folder that a writable ancestor masks."""
    folder = Path(target) if target is not None else data_dir()
    check = probe or _dir_writable
    found = _path_exists(folder)
    if found is None:
        return False
    if found:
        return _is_dir(folder) and bool(check(folder, None))
    for candidate in folder.parents:
        found = _path_exists(candidate)
        if found is None:
            return False
        if found:
            return _is_dir(candidate) and bool(check(candidate, FILE_ADD_SUBDIRECTORY))
    return False


def disk_destinations(data: Path | None = None, local: Path | None = None, exe_dir: Path | None = None) -> list[Path]:
    """The folders whose volumes are probed: roaming data, local data and the
    program folder, matching `preflight::disk_destinations`."""
    dirs = [data if data is not None else data_dir(), local if local is not None else local_dir()]
    install = exe_dir if exe_dir is not None else Path(sys.executable).resolve().parent
    dirs.append(install)
    return dirs


def _caller_free_bytes(path: Path) -> int | None:
    """The bytes this user can still write on the volume that holds `path`
    (its nearest existing folder): what Windows calls the free space
    available to the caller, the same number `GetDiskFreeSpaceExW` gives the
    app. Volume-wide free space would ignore a disk quota and report ready
    on a volume the app cannot actually use. None when Windows cannot
    answer; never a fake zero."""
    existing = next((candidate for candidate in [path, *path.parents] if _exists(candidate)), None)
    if existing is None:
        return None
    if sys.platform == "win32":
        try:
            import ctypes
            from ctypes import wintypes

            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            get_free = kernel32.GetDiskFreeSpaceExW
            get_free.argtypes = [
                wintypes.LPCWSTR,
                ctypes.POINTER(wintypes.ULARGE_INTEGER),
                wintypes.LPVOID,
                wintypes.LPVOID,
            ]
            get_free.restype = wintypes.BOOL
            available = wintypes.ULARGE_INTEGER(0)
            if not get_free(str(existing), ctypes.byref(available), None, None):
                return None
            return int(available.value)
        except (OSError, AttributeError, ValueError):
            return None
    # POSIX statvfs f_bavail is also the caller's available bytes.
    try:
        import os

        st = os.statvfs(existing)
        return int(st.f_bavail * st.f_frsize)
    except OSError:
        return None


def _disk_space(destinations: list[Path], probe=None) -> tuple[int, bool]:
    """(minimum bytes available to the caller over destinations that
    answered, any answered). A failed probe is unknown, never reported as
    zero free space."""
    stat = probe or _caller_free_bytes
    minimum: int | None = None
    for dest in destinations:
        try:
            value = stat(dest)
        except OSError:
            continue
        if value is None:
            continue
        try:
            free = int(value)
        except (TypeError, ValueError):
            continue
        minimum = free if minimum is None else min(minimum, free)
    if minimum is None:
        return 0, False
    return minimum, True


def _live_disk() -> tuple[int, bool]:
    return _disk_space(disk_destinations())


def _local_dir_writable() -> bool:
    return _writable_folder(local_dir())


@dataclass(frozen=True)
class Probes:
    """The live probe adapters, injectable so tests cover inspect() offline."""

    platform: str
    windows_version: object
    machine: object
    s_mode: object
    disk: object
    webview2: object
    writable: object
    writable_local: object
    first_run: object


def live_probes() -> Probes:
    return Probes(
        platform=sys.platform,
        windows_version=_windows_version,
        machine=platform.machine,
        s_mode=_s_mode_enabled,
        disk=_live_disk,
        webview2=_webview2_installed,
        writable=_writable_folder,
        writable_local=_local_dir_writable,
        first_run=_first_run,
    )


def inspect(probes: Probes | None = None) -> Facts | None:
    """Facts for this PC on Windows; None on other systems, where the
    Windows preflight does not apply."""
    p = probes if probes is not None else live_probes()
    if p.platform != "win32":
        return None
    major, build = p.windows_version()
    arch_name = _ARCHES.get((p.machine() or "").upper(), "other")
    free, known = p.disk()
    return Facts(
        windows_major=int(major),
        windows_build=int(build),
        arch=arch_name,
        s_mode=bool(p.s_mode()),
        free_disk_bytes=int(free),
        disk_space_known=bool(known),
        webview2_installed=bool(p.webview2()),
        # Installer/upgrade conditions: a running app is normal for doctor
        # and a declined permission prompt leaves no state to read later.
        heffy_running=False,
        old_version_blocks_upgrade=False,
        can_write_data_dir=bool(p.writable()),
        can_write_local_dir=bool(p.writable_local()),
        uac_declined=False,
        first_run=bool(p.first_run()),
    )


def _facts_or_inspect(facts: Facts | None) -> tuple[bool, Facts | None]:
    if facts is not None:
        return True, facts
    current = inspect()
    return current is not None, current


def doctor_lines(facts: Facts | None = None) -> list[str]:
    """Plain lines for `heffy-cli doctor`; only fixed words, no paths."""
    applicable, current = _facts_or_inspect(facts)
    if not applicable or current is None:
        return ["This Windows compatibility check does not apply on this system."]
    code = blocker(current)
    if code is None:
        return ["This PC meets Heffy's requirements."]
    sentence, action = message(code)
    return [f"{code}: {sentence}", f"Action: {action}"]


def doctor_fix(facts: Facts | None = None) -> str | None:
    """The one action for the first blocker, or None on a ready PC."""
    applicable, current = _facts_or_inspect(facts)
    if not applicable or current is None:
        return None
    code = blocker(current)
    return None if code is None else message(code)[1]
