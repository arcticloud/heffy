"""The brain's folder in the user's home.

On Windows it is `%USERPROFILE%\\.heffy`; on macOS and Linux it is
`~/.heffy`. The folder a person sees in their profile carries the product's
name.

The acting lock (safety/acting.py), the control endpoint (server), the data
folder (config.data_dir) and the speech and wake models live here. The
Windows app guards the folder (clients/windows/src/datadir.rs) and finds the
models in it (clients/windows-app/src/controller/speech.rs).
"""

from __future__ import annotations

import stat
import sys
import tempfile
from pathlib import Path

NAME = ".heffy"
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
