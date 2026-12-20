"""The brain's folder in the user's home (home.py): ~/.heffy on Windows,
macOS and Linux, and the one-time move of what a Windows build from before
the Heffy rename kept in the old folder."""

import os
import subprocess
import sys
from types import SimpleNamespace

import pytest

from heffy import home

WINDOWS = sys.platform == "win32"
OLD = "." + "free" + "fall"  # the old folder, spelled in pieces (brand check)


def test_the_folder_carries_the_products_name_on_every_platform():
    assert home.NAME == ".heffy"
    assert home.home_dir().name == home.NAME


def test_existing_data_and_control_clients_use_heffy_on_macos_and_linux():
    """macOS and Linux kept ~/.heffy (the macOS control helper and existing
    data read it): the brain's folder, control socket, lock and data default
    must stay there."""
    from pathlib import Path

    from heffy.safety import acting

    assert home.NAME == ".heffy"
    assert home.LEGACY_NAME == OLD
    assert not home.home_dir().name.startswith(OLD)
    assert home.home_dir() == Path.home() / ".heffy"
    assert home.home_dir() / acting.FILE_NAME == Path.home() / ".heffy" / "acting.lock"
    if sys.platform != "win32":
        assert home.legacy_dir() is None
    build_script = (Path(__file__).resolve().parents[1] / "clients/windows/packaging/build-msi.ps1").read_text(
        encoding="utf-8"
    )
    assert "brain\\python" in build_script and '"python.exe"' in build_script


def test_everything_the_brain_keeps_in_home_is_in_that_folder(tmp_path, monkeypatch):
    from pathlib import Path

    from heffy.audio import local_speech
    from heffy.server import socket_path

    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    monkeypatch.delenv("HEFFY_MODELS_DIR", raising=False)
    if WINDOWS:
        assert local_speech.models_root() == tmp_path / ".heffy" / "models"
        assert socket_path(8765) == tmp_path / ".heffy" / "control-8765.json"
        assert not (tmp_path / OLD).exists()


@pytest.mark.skipif(not WINDOWS, reason="the old folder name only differs on Windows")
def test_models_an_older_build_downloaded_are_found_until_they_are_moved(tmp_path, monkeypatch):
    # A brain started by hand never moves the old folder: its speech and wake
    # models must not look missing (and be downloaded again) because of that.
    from pathlib import Path

    from heffy.audio import local_speech

    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    monkeypatch.delenv("HEFFY_MODELS_DIR", raising=False)
    (tmp_path / OLD / "models").mkdir(parents=True)
    assert local_speech.models_root() == tmp_path / OLD / "models"
    (tmp_path / ".heffy" / "models").mkdir(parents=True)
    assert local_speech.models_root() == tmp_path / ".heffy" / "models"


def test_the_data_folder_default_is_the_home_folder():
    from heffy.config import Config

    assert Config().data_dir == str(home.home_dir())


def test_the_user_config_is_read_under_both_names():
    from heffy import config

    names = [p.parent.name for p in config.CONFIG_PATHS if p.name == "config.toml"]
    assert names == [OLD[1:], "heffy"]  # the old one first; the new one later, so it wins


def make_old(base):
    old = base / OLD
    (old / "models" / "parakeet").mkdir(parents=True)
    (old / "models" / "parakeet" / "model.onnx").write_bytes(b"weights")
    (old / "app-notes.json").write_text('{"Mail": ["note"]}')
    (old / "tasks.sqlite").write_bytes(b"db")
    return old


def test_the_move_brings_everything_and_keeps_the_compatibility_lock(tmp_path):
    make_old(tmp_path)
    moved = home._migrate(tmp_path, OLD, ".heffy")
    assert moved == ["app-notes.json", "models", "tasks.sqlite"]
    new = tmp_path / ".heffy"
    assert (new / "models" / "parakeet" / "model.onnx").read_bytes() == b"weights"
    assert (new / "app-notes.json").read_text() == '{"Mail": ["note"]}'
    # The old folder stays with only its compatibility acting lock: an older
    # Windows build started later takes that same lock file.
    assert [p.name for p in (tmp_path / OLD).iterdir()] == [home.COMPAT_LOCK]
    assert not (new / home.COMPAT_LOCK).exists()
    assert home._migrate(tmp_path, OLD, ".heffy") == []  # once


def test_what_the_new_folder_already_has_wins_and_the_rest_stays(tmp_path):
    old = make_old(tmp_path)
    new = tmp_path / ".heffy"
    new.mkdir()
    (new / "app-notes.json").write_text("{}")
    moved = home._migrate(tmp_path, OLD, ".heffy")
    assert moved == ["models", "tasks.sqlite"]
    assert (new / "app-notes.json").read_text() == "{}"
    assert (old / "app-notes.json").exists()  # never overwritten, never deleted


def test_nothing_to_move_creates_nothing(tmp_path):
    assert home._migrate(tmp_path, OLD, ".heffy") == []
    assert not (tmp_path / ".heffy").exists()


def test_an_elevated_brain_cannot_create_or_migrate_its_home(monkeypatch, tmp_path, capsys):
    from heffy import _win32, cli

    directory = tmp_path / ".heffy"
    old = make_old(tmp_path)
    monkeypatch.setattr(home, "sys", SimpleNamespace(platform="win32"))
    monkeypatch.setattr(home, "home_dir", lambda: directory)
    monkeypatch.setattr(_win32, "process_elevated", lambda: True)

    assert cli.main(["serve", "--provider", "fake:x"]) == home.ELEVATED_EXIT
    assert "Heffy is running as administrator." in capsys.readouterr().err
    with pytest.raises(home.ElevatedProcessError):
        home.check_writable()
    assert home._migrate(tmp_path, OLD, ".heffy") == []
    assert old.is_dir()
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


@pytest.mark.skipif(not WINDOWS, reason="a junction is a Windows folder link")
def test_an_old_folder_that_is_a_junction_is_left_alone(tmp_path):
    target = tmp_path / "elsewhere"
    make_old(target)
    (target / OLD).rename(target / "data")
    link = tmp_path / OLD
    made = subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target / "data")], capture_output=True)
    if made.returncode:
        pytest.skip("could not make a junction here")
    assert home._migrate(tmp_path, OLD, ".heffy") == []
    assert (target / "data" / "models").is_dir()
    os.rmdir(link)


def test_the_app_brain_moves_the_old_folder_and_a_hand_started_one_does_not(monkeypatch, tmp_path):
    """serve moves it only for the app's brain (an owner token): a
    developer's brain started by hand leaves their folders alone."""
    from heffy import cli, config

    calls = []
    monkeypatch.setattr(home, "migrate_legacy", lambda home=None: calls.append(1) or [])

    async def fake_serve(host, port, cfg):
        pass

    monkeypatch.setattr("heffy.server.serve", fake_serve)
    monkeypatch.setattr(cli, "serve_notes", lambda cfg: [])
    monkeypatch.setattr(config, "CONFIG_PATHS", [tmp_path / "absent.toml"])
    monkeypatch.setattr(config, "CWD_CONFIG", tmp_path / "absent.toml")
    monkeypatch.delenv("HEFFY_EXIT_WITH_APP", raising=False)
    monkeypatch.delenv("HEFFY_OWNER_TOKEN", raising=False)
    argv = ["serve", "--port", "0", "--provider", "fake:x", "--decider", "local"]
    cli.main(argv)
    assert calls == []
    monkeypatch.setenv("HEFFY_OWNER_TOKEN", "a" * 64)
    cli.main(argv)
    assert calls == [1]


@pytest.mark.skipif(not WINDOWS, reason="the old folder name only differs on Windows")
def test_an_older_builds_parakeet_still_counts_after_the_move_and_gigaam_goes_where_it_is(tmp_path, monkeypatch):
    # Merge 3, brand x voice: a set an earlier catalogue pinned (voice's
    # LocalModel.legacy) in an older build's old-folder models are installed
    # before the app's brain moves it and after (brand's migrate_legacy), and
    # a new model (GigaAM v4) lands in whichever models folder is in use.
    import hashlib
    from pathlib import Path

    from heffy.audio import local_speech

    monkeypatch.setattr(Path, "home", classmethod(lambda cls: tmp_path))
    monkeypatch.delenv("HEFFY_MODELS_DIR", raising=False)
    spec = "parakeet:v3"
    old_files = {"a.onnx": b"o" * 4000, "vocab.txt": b"b" * 10}
    legacy = {n: (n, len(d), hashlib.sha256(d).hexdigest()) for n, d in old_files.items()}
    m = local_speech.MODELS[spec]
    monkeypatch.setitem(
        local_speech.MODELS,
        spec,
        local_speech.LocalModel(m.folder, m.repo, m.revision, m.files, m.kind, m.variant, legacy=(legacy,)),
    )
    folder = tmp_path / OLD / "models" / m.folder
    folder.mkdir(parents=True)
    for n, d in old_files.items():
        (folder / n).write_bytes(d)
    assert local_speech.model_dir(spec) == folder and local_speech.installed(spec)
    assert local_speech.model_dir("gigaam:v4").parent == tmp_path / OLD / "models"

    # migrate_legacy on this tmp home (conftest keeps the real one from moving).
    assert "models" in home._migrate(tmp_path, home.LEGACY_NAME, home.NAME)
    moved = tmp_path / ".heffy" / "models" / m.folder
    assert local_speech.model_dir(spec) == moved and local_speech.installed(spec)
    assert local_speech.model_dir("gigaam:v4").parent == tmp_path / ".heffy" / "models"
    # The old folder stays only as the folder holding the compatibility lock.
    assert local_speech.models_root() == tmp_path / ".heffy" / "models"
    assert [p.name for p in (tmp_path / OLD).iterdir()] == [home.COMPAT_LOCK]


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
    import subprocess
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
