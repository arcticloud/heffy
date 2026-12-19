"""The brain's folder in the user's home (home.py): ~/.heffy everywhere."""

import subprocess
import sys
from types import SimpleNamespace

import pytest

from heffy import home

WINDOWS = sys.platform == "win32"


def test_the_folder_carries_the_products_name():
    assert home.NAME == ".heffy"
    assert home.home_dir().name == home.NAME


def test_everything_the_brain_keeps_in_home_is_in_that_folder(tmp_path, monkeypatch):
    from pathlib import Path

    from heffy.audio import local_speech
    from heffy.server import socket_path

    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    monkeypatch.delenv("HEFFY_MODELS_DIR", raising=False)
    if WINDOWS:
        assert local_speech.models_root() == tmp_path / ".heffy" / "models"
        assert socket_path(8765) == tmp_path / ".heffy" / "control-8765.json"
        # Before the rename a second folder (the one older builds kept their
        # data in) had to stay absent; there is only one folder name now.


def test_the_data_folder_default_is_the_home_folder():
    from heffy.config import Config

    assert Config().data_dir == str(home.home_dir())


def test_the_user_config_is_read_under_heffy():
    from heffy import config

    names = [p.parent.name for p in config.CONFIG_PATHS if p.name == "config.toml"]
    assert names == ["heffy"]


def test_an_elevated_brain_cannot_create_its_home(monkeypatch, tmp_path, capsys):
    from heffy import _win32, cli

    directory = tmp_path / ".heffy"
    monkeypatch.setattr(home, "sys", SimpleNamespace(platform="win32"))
    monkeypatch.setattr(home, "home_dir", lambda: directory)
    monkeypatch.setattr(_win32, "process_elevated", lambda: True)

    assert cli.main(["serve", "--provider", "fake:x"]) == home.ELEVATED_EXIT
    assert "Heffy is running as administrator." in capsys.readouterr().err
    with pytest.raises(home.ElevatedProcessError):
        home.check_writable()
    assert not directory.exists()


def test_access_denied_reports_the_path_and_reason_before_the_brain_starts(monkeypatch, tmp_path, capsys):
    from heffy import _win32, cli

    directory = tmp_path / ".heffy"
    directory.mkdir()
    monkeypatch.setattr(cli, "sys", SimpleNamespace(platform="win32", stderr=sys.stderr))
    monkeypatch.setattr(home, "sys", SimpleNamespace(platform="win32"))
    monkeypatch.setattr(home, "home_dir", lambda: directory)
    monkeypatch.setattr(_win32, "process_elevated", lambda: False)
    monkeypatch.setattr(_win32, "create_private_directory", lambda path: None)

    def deny(**kwargs):
        assert kwargs["dir"] == directory
        raise PermissionError(13, "Access is denied")

    monkeypatch.setattr(home.tempfile, "NamedTemporaryFile", deny)
    assert cli.main(["serve", "--provider", "fake:x"]) == home.HOME_ACCESS_EXIT
    out = capsys.readouterr()
    assert "heffy-home-error:" in out.err
    assert str(directory) in out.err
    assert "Access is denied" in out.err
    assert "brain listening" not in out.out


def test_the_write_check_leaves_no_probe_file(monkeypatch, tmp_path):
    directory = tmp_path / ".heffy"
    monkeypatch.setattr(home, "home_dir", lambda: directory)
    home.check_writable()
    assert list(directory.iterdir()) == []


def test_the_private_windows_acl_names_the_user_sid_not_only_owner_rights():
    from heffy import _win32

    sddl = _win32.private_directory_sddl("S-1-5-21-1-2-3-1001")
    assert sddl.startswith("O:S-1-5-21-1-2-3-1001D:P")
    assert "(A;OICI;FA;;;S-1-5-21-1-2-3-1001)" in sddl
    assert "(A;OICI;FA;;;BA)" in sddl and "(A;OICI;FA;;;SY)" in sddl
    assert "OW" not in sddl and "S-1-3-4" not in sddl


def test_an_existing_private_folder_is_accepted_but_a_link_is_refused(monkeypatch, tmp_path):
    from heffy import _win32

    directory = tmp_path / ".heffy"
    directory.mkdir()
    monkeypatch.setattr(home, "sys", SimpleNamespace(platform="win32"))
    monkeypatch.setattr(home, "home_dir", lambda: directory)
    monkeypatch.setattr(_win32, "process_elevated", lambda: False)
    monkeypatch.setattr(
        _win32, "create_private_directory", lambda path: (_ for _ in ()).throw(FileExistsError(17, "exists"))
    )
    monkeypatch.setattr(_win32, "home_directory_problem", lambda path: None)
    assert home.ensure_home() == directory

    monkeypatch.setattr(home.stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400, raising=False)
    link_info = SimpleNamespace(st_mode=0o040700 | home.stat.S_IFDIR, st_file_attributes=0x400)
    monkeypatch.setattr(type(directory), "lstat", lambda self: link_info)
    with pytest.raises(OSError, match="no link or junction"):
        home.ensure_home()


def test_private_home_security_accepts_only_trusted_sids_and_inherited_entries():
    from heffy import _win32

    me = "S-1-5-21-1-2-3-1001"
    system = "S-1-5-18"
    admins = "S-1-5-32-544"
    everyone = "S-1-1-0"
    users = "S-1-5-32-545"
    full = 0x1F01FF
    read = 0x1200A9

    def allow(sid, mask, flags=0, kind=0):
        return (kind, flags, mask, sid)

    ok = [allow(me, full, 3), allow(system, full, 3), allow(admins, full, 3)]
    assert _win32.private_home_security(me, ok, me)
    assert _win32.private_home_security(system, ok, me)
    assert _win32.private_home_security(admins, ok, me)
    # An inherited entry counts just like an explicit one.
    assert not _win32.private_home_security(me, ok + [allow(users, read, 0x10)], me)
    assert not _win32.private_home_security(me, ok + [allow(everyone, 0x2, 0x10 | 0x08)], me)
    assert not _win32.private_home_security(me, ok + [allow(everyone, full)], "S-1-5-21-1-2-3-9999")
    # Traverse/synchronize only for a capability SID is not data access;
    # OWNER RIGHTS and inherit-only CREATOR OWNER stand for the owner.
    assert _win32.private_home_security(me, ok + [allow("S-1-15-3-1024-1", 0x20 | 0x100000, 0x10)], me)
    assert _win32.private_home_security(me, ok + [allow("S-1-3-4", full, 0x10)], me)
    assert _win32.private_home_security(me, ok + [allow("S-1-3-0", full, 0x08 | 0x10)], me)
    assert not _win32.private_home_security(me, ok + [allow("S-1-3-0", full, 0)], me)
    # A deny entry takes rights away, not adds them; a NULL DACL grants all.
    assert _win32.private_home_security(me, ok + [allow(everyone, full, kind=1)], me)
    assert not _win32.private_home_security(me, None, me)
    assert not _win32.private_home_security(me, [allow(None, full)], me)
    assert not _win32.private_home_security(me, ok, "")


def test_an_existing_home_with_a_broad_acl_is_reported_repairable(monkeypatch, tmp_path):
    from heffy import _win32

    directory = tmp_path / ".heffy"
    directory.mkdir()
    monkeypatch.setattr(home, "sys", SimpleNamespace(platform="win32"))
    monkeypatch.setattr(home, "home_dir", lambda: directory)
    monkeypatch.setattr(_win32, "process_elevated", lambda: False)
    monkeypatch.setattr(
        _win32, "create_private_directory", lambda path: (_ for _ in ()).throw(FileExistsError(17, "exists"))
    )
    monkeypatch.setattr(_win32, "home_directory_problem", lambda path: "the folder grants access to S-1-1-0.")
    with pytest.raises(PermissionError, match="not private|is private") as exc:
        home.ensure_home()
    assert "repair" in str(exc.value)
    with pytest.raises(home.HomeWriteError) as wrapped:
        home.check_writable()
    assert wrapped.value.repairable


@pytest.mark.skipif(not WINDOWS, reason="Windows ACLs")
def test_windows_existing_home_acl_is_checked_and_a_broad_acl_fails(tmp_path):
    from heffy import _win32

    user = _win32.current_user_sid()
    assert user
    directory = tmp_path / ".heffy"
    directory.mkdir()
    icacls = ["icacls", str(directory)]

    def run(args):
        return subprocess.run(icacls + args, check=True, capture_output=True)

    run(
        [
            "/inheritance:r",
            "/grant:r",
            f"*{user}:(OI)(CI)F",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)F",
            "/grant:r",
            "*S-1-5-32-544:(OI)(CI)F",
            "/Q",
        ]
    )
    assert _win32.home_directory_problem(str(directory)) is None
    run(["/grant", "*S-1-1-0:(OI)(CI)R", "/Q"])
    problem = _win32.home_directory_problem(str(directory))
    assert problem and "S-1-1-0" in problem
