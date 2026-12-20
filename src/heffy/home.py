"""The brain's folder in the user's home.

On every platform, Windows, macOS and Linux, it is `~/.heffy`: the folder a
person sees in their profile carries the product's name, and the macOS app's
control helper and existing data use the same folder. Builds before the
Heffy rename kept their files in the folder of the project Heffy started
from; on Windows `migrate_legacy` moves what is in it into the new folder
once, when the app starts its brain, and keeps one compatibility acting lock
there so an older build started later still excludes this one.

The acting lock (safety/acting.py), the control endpoint (server), the data
folder (config.data_dir) and the speech and wake models live here. The
Windows app guards the folder (clients/windows/src/datadir.rs) and finds the
models in it (clients/windows-app/src/controller/speech.rs).
"""

from __future__ import annotations

import os
import stat
import sys
import tempfile
from pathlib import Path

NAME = ".heffy"
LEGACY_NAME = "." + "free" + "fall"  # what a Windows build from before the rename used
# Kept in the old folder after the move: the acting lock an older Windows
# build takes, so it still excludes this one whichever starts first.
COMPAT_LOCK = "acting.lock"
HOME_ACCESS_EXIT = 73  # brainhost.rs
HOME_ERROR_EXIT = 74
# The command line and the brain never act with administrator rights: a
# start refused for elevation exits with this code, distinct from the usage
# and configuration code 2.
ELEVATED_EXIT = 77


class ElevatedProcessError(OSError):
    pass


class HomeWriteError(OSError):
    def __init__(self, directory: Path, cause: OSError):
        self.repairable = isinstance(cause, PermissionError) or getattr(cause, "winerror", None) == 5
        super().__init__(f'Heffy could not write to its data folder at "{directory}". {cause}')


def require_normal_user() -> None:
    if sys.platform != "win32":
        return
    from ._win32 import process_elevated

    try:
        elevated = process_elevated()
    except OSError as exc:
        raise ElevatedProcessError(f"Heffy could not check its Windows permissions. {exc}") from exc
    if elevated:
        raise ElevatedProcessError(
            "Heffy is running as administrator. Open Heffy from the Start menu with your usual permissions."
        )


def home_dir() -> Path:
    """`~/.heffy` in the user's home. Never creates it."""
    return Path.home() / NAME


def ensure_home(directory: Path | None = None) -> Path:
    directory = home_dir() if directory is None else directory
    if sys.platform != "win32":
        directory.mkdir(mode=0o700, exist_ok=True)
        return directory

    from ._win32 import create_private_directory, home_directory_problem

    require_normal_user()
    try:
        create_private_directory(str(directory))
    except FileExistsError:
        info = directory.lstat()
        reparse = getattr(info, "st_file_attributes", 0) & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)
        if not stat.S_ISDIR(info.st_mode) or reparse:
            raise OSError("The path must be a folder in your profile, with no link or junction.") from None
        # A folder made by an older build (or by hand) may exist with a broad
        # ACL. Writing to it can succeed while anyone else can read its
        # control token, so check privacy too and make the failure repairable.
        if problem := home_directory_problem(str(directory)):
            raise PermissionError(
                f'Heffy could not verify that its data folder at "{directory}" is private: {problem} '
                "Heffy can repair its folder permissions."
            ) from None
    return directory


def mkdir_private(directory: Path, *, mode: int = 0o700) -> None:
    """Use the private Windows home ACL even when a nested folder is made first."""
    if sys.platform == "win32":
        root = home_dir()
        if directory.is_relative_to(root):
            ensure_home(root)
            if directory != root:
                directory.mkdir(parents=True, exist_ok=True)
            return
    directory.mkdir(mode=mode, parents=True, exist_ok=True)


def check_writable() -> None:
    """Probe the same directory and file operations the control endpoint needs."""
    directory = home_dir()
    try:
        ensure_home(directory)
        with tempfile.NamedTemporaryFile(dir=directory, prefix=".heffy-write-") as probe:
            probe.write(b"\0")
    except ElevatedProcessError:
        raise
    except OSError as exc:
        raise HomeWriteError(directory, exc) from exc


def legacy_dir() -> Path | None:
    """The folder an older Windows build used, when it is not the current
    one and exists."""
    if sys.platform != "win32":
        return None
    old = Path.home() / LEGACY_NAME
    return old if old.is_dir() and not old.is_symlink() and not _is_junction(old) else None


def migrate_legacy(home: Path | None = None) -> list[str]:
    """Windows: move what an older build kept in the folder of the project
    Heffy started from into `~/.heffy` (`_migrate`). A no-op elsewhere.
    Returns the names moved."""
    if sys.platform != "win32":
        return []
    return _migrate(Path.home() if home is None else home, LEGACY_NAME, NAME)


def moved_note(moved: list[str]) -> str:
    """The brain's log line after `migrate_legacy` moved something. It does not
    spell out the old folder's name, which carries the name of the project
    Heffy started from: the person sees only where things are now."""
    return f"moved {', '.join(moved)} from the folder an older version used to ~/{NAME}"


def _migrate(base: Path, old_name: str, new_name: str) -> list[str]:
    """Move each entry of `base/old_name` that `base/new_name` does not have
    yet into it. A name both folders hold stays where it is (the new one
    wins), and so does anything Windows will not move (a file an older brain
    still has open): the next start tries again. An old folder that is a link
    or a junction is left alone.

    The old folder itself stays, holding one validated compatibility acting
    lock (`COMPAT_LOCK`): an older Windows build started later takes that same
    lock instead of creating its own beside a new build that is already
    acting, and the new build acquires it too (safety/acting.py)."""
    old, new = base / old_name, base / new_name
    try:
        if not old.is_dir() or old.is_symlink() or _is_junction(old):
            return []
        ensure_home(new)
        moved = []
        for entry in sorted(old.iterdir()):
            if entry.name == COMPAT_LOCK:
                continue  # stays in the old folder as the compatibility lock
            target = new / entry.name
            if target.exists() or target.is_symlink():
                continue
            try:
                os.rename(entry, target)
                moved.append(entry.name)
            except OSError:
                continue
        lock = old / COMPAT_LOCK
        if not lock.exists() and not lock.is_symlink():
            try:
                fd = os.open(lock, os.O_CREAT | os.O_WRONLY, 0o600)
                os.close(fd)
            except OSError:
                pass
        return moved
    except OSError:
        return []


def _is_junction(p: Path) -> bool:
    is_junction = getattr(p, "is_junction", None)
    return bool(is_junction and is_junction())
