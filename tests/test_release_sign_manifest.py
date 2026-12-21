"""scripts/release-sign-manifest.py: the key is made once outside the repo, in
a file only this account opens, the manifest it signs is the one an installed
Heffy accepts, and only for an installer that is the named version and
signed by the named publisher. Nothing it refuses gets written. Every key
here is a throwaway made by the test."""

from __future__ import annotations

import base64
import hashlib
import importlib.util
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "release-sign-manifest.py"
sys.path.insert(0, str(Path(__file__).parent))

from fake_github import FakeGitHub, write_release  # noqa: E402
from heffy import update  # noqa: E402
from heffy.update import Feed, UpdateError  # noqa: E402

spec = importlib.util.spec_from_file_location("release_sign_manifest", SCRIPT)
rsm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rsm)

PASS = "correct horse battery staple"
windows = pytest.mark.skipif(sys.platform != "win32", reason="Windows Installer and Authenticode are Windows'")


def make_msi(path: Path, version: str) -> bytes:
    """A real Windows Installer database with only a Property table."""
    import ctypes
    from ctypes import wintypes

    msi = ctypes.WinDLL("msi")
    msi.MsiOpenDatabaseW.argtypes = [wintypes.LPCWSTR, ctypes.c_void_p, ctypes.POINTER(wintypes.DWORD)]
    msi.MsiDatabaseOpenViewW.argtypes = [wintypes.DWORD, wintypes.LPCWSTR, ctypes.POINTER(wintypes.DWORD)]
    db = wintypes.DWORD()
    assert msi.MsiOpenDatabaseW(str(path), ctypes.c_void_p(3), ctypes.byref(db)) == 0
    for q in (
        "CREATE TABLE `Property` (`Property` CHAR(72) NOT NULL, `Value` LONGCHAR NOT NULL LOCALIZABLE PRIMARY KEY `Property`)",
        f"INSERT INTO `Property` (`Property`, `Value`) VALUES ('ProductVersion', '{version}')",
    ):
        view = wintypes.DWORD()
        assert msi.MsiDatabaseOpenViewW(db, q, ctypes.byref(view)) == 0
        assert msi.MsiViewExecute(view, 0) == 0
        msi.MsiCloseHandle(view)
    assert msi.MsiDatabaseCommit(db) == 0
    msi.MsiCloseHandle(db)
    return path.read_bytes()


@pytest.fixture
def secret(monkeypatch):
    monkeypatch.setenv(rsm.PASSPHRASE_ENV, PASS)
    # The real cost is checked once below; a cheaper one keeps the rest fast.
    monkeypatch.setattr(rsm, "SCRYPT_N", 2**14)


@pytest.fixture
def made(tmp_path, secret, capsys):
    """A throwaway key pair, a key list with it, and a Windows Installer package of 0.3.0."""
    private = tmp_path / "keys" / "update-key.pem"
    assert rsm.main(["keygen", "--private", str(private), "--id", "test-1"]) == 0
    out = capsys.readouterr().out
    entry = json.loads(out[out.index("{") :])
    keys = tmp_path / "update_keys.json"
    keys.write_text(json.dumps({"schema": 1, "keys": [entry]}))
    msi = tmp_path / "build" / "Heffy-windows-x64.msi"
    msi.parent.mkdir()
    if sys.platform == "win32":
        make_msi(msi, "0.3.0")
    else:
        msi.write_bytes(b"not an msi")
    return private, keys, msi, entry


def sign(private, keys, msi, out, *extra) -> int:
    args = ["sign", "--version", "0.3.0", "--windows", str(msi), "--key", str(private)]
    args += ["--keys", str(keys), "--out", str(out), "--published", "2026-12-20T10:00:00Z"]
    if "--no-source-flag" in extra:
        extra = tuple(a for a in extra if a != "--no-source-flag")
    else:
        args.append("--allow-other-checkout")
    return rsm.main(args + [*extra])


def acl(path: Path) -> tuple[bool, list[str]]:
    """Whether the DACL is protected from inheritance, and the SIDs it names."""
    ps = (
        "$a = Get-Acl -LiteralPath $env:P; $a.AreAccessRulesProtected; "
        "$a.Access | ForEach-Object { $_.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value }"
    )
    out = subprocess.run(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", ps],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env={**{k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}, "P": str(path)},
        check=True,
    ).stdout.split()
    return out[0] == "True", sorted(set(out[1:]))


def test_keygen_writes_an_encrypted_key_and_prints_the_public_entry(made):
    private, _, _, entry = made
    pem = private.read_bytes()
    assert pem.startswith(b"-----BEGIN HEFFY UPDATE KEY-----")
    assert PASS.encode() not in pem
    assert entry["id"] == "test-1" and len(base64.b64decode(entry["ed25519"], validate=True)) == 32
    key = rsm.unseal(pem, PASS.encode())
    from cryptography.hazmat.primitives import serialization

    raw = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    assert base64.b64encode(raw).decode() == entry["ed25519"]
    if sys.platform != "win32":
        assert oct(private.stat().st_mode & 0o777) == "0o600"


def test_the_real_key_cost_is_scrypt_at_two_to_the_eighteen(monkeypatch):
    """The default, which a real keygen uses: 256 MiB and about a second per guess."""
    assert rsm.SCRYPT_N == 2**18
    sealed = rsm.seal(b"\x01" * 32, b"\x02" * 32, PASS.encode())
    doc = json.loads(base64.b64decode("".join(sealed.decode().splitlines()[1:-1])))
    assert (doc["kdf"], doc["n"], doc["r"], doc["p"], doc["cipher"]) == ("scrypt", 2**18, 8, 1, "AES-256-GCM")


@windows
def test_the_key_file_and_a_new_folder_are_this_account_only(made):
    from heffy import _win32

    private = made[0]
    me = _win32.current_user_sid()
    assert acl(private) == (True, [me]), "no inherited entries, nobody else"
    assert acl(private.parent) == (True, [me])


@windows
def test_a_folder_others_can_change_is_refused(tmp_path, secret, capsys):
    shared = tmp_path / "shared"
    shared.mkdir()
    subprocess.run(["icacls", str(shared), "/grant", "*S-1-5-11:(OI)(CI)M"], check=True, capture_output=True)
    assert rsm.main(["keygen", "--private", str(shared / "k.pem"), "--id", "x"]) == 1
    assert "Other accounts can change" in capsys.readouterr().err
    assert not (shared / "k.pem").exists()


def test_a_changed_key_file_or_a_wrong_passphrase_is_refused(made):
    pem = made[0].read_bytes()
    with pytest.raises(rsm.Refused, match="passphrase is wrong"):
        rsm.unseal(pem, b"not the passphrase at all")
    lines = pem.decode().splitlines()
    doc = json.loads(base64.b64decode("".join(lines[1:-1])))
    for change in ({"n": 2**10}, {"n": 2**30}, {"public": base64.b64encode(b"\x00" * 32).decode()}, {"format": "x"}):
        bad = base64.b64encode(json.dumps({**doc, **change}).encode()).decode()
        with pytest.raises(rsm.Refused):
            rsm.unseal(f"{lines[0]}\n{bad}\n{lines[-1]}\n".encode(), PASS.encode())


def test_rekey_keeps_the_key_and_writes_the_current_format(tmp_path, secret, monkeypatch, capsys):
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    key = Ed25519PrivateKey.generate()
    raw = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    folder = tmp_path / "old"
    rsm.private_folder(folder)
    old = folder / "update-key.pem"
    old.write_bytes(
        key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.PKCS8,
            serialization.BestAvailableEncryption(PASS.encode()),
        )
    )
    with pytest.raises(rsm.Refused, match="run rekey"):
        rsm.load_private(old)
    monkeypatch.setenv(rsm.NEW_PASSPHRASE_ENV, PASS)
    assert rsm.main(["rekey", "--private", str(old)]) == 0
    assert base64.b64encode(raw).decode() in capsys.readouterr().out
    back = rsm.load_private(old)
    assert back.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw) == raw
    assert not old.with_name("update-key.pem.new").exists()
    assert rsm.main(["rekey", "--private", str(old)]) == 1
    assert "already" in capsys.readouterr().err


def test_keygen_never_overwrites_and_never_writes_into_the_repo(made, tmp_path, capsys):
    private = made[0]
    before = private.read_bytes()
    assert rsm.main(["keygen", "--private", str(private), "--id", "again"]) == 1
    assert "never overwrites" in capsys.readouterr().err
    assert private.read_bytes() == before
    inside = ROOT / "update-key.pem"
    assert rsm.main(["keygen", "--private", str(inside), "--id", "x"]) == 1
    assert "outside the repository" in capsys.readouterr().err
    assert not inside.exists()


def test_a_short_or_missing_passphrase_is_refused(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv(rsm.PASSPHRASE_ENV, "fifteen chars!!")
    assert rsm.main(["keygen", "--private", str(tmp_path / "k.pem"), "--id", "x"]) == 1
    assert "at least 16" in capsys.readouterr().err
    monkeypatch.delenv(rsm.PASSPHRASE_ENV)
    monkeypatch.setattr(sys.stdin, "isatty", lambda: False, raising=False)
    assert rsm.main(["keygen", "--private", str(tmp_path / "k.pem"), "--id", "x"]) == 1
    assert "No passphrase" in capsys.readouterr().err
    assert not (tmp_path / "k.pem").exists()


@windows
def test_the_signed_manifest_is_what_an_installed_heffy_accepts(made, tmp_path):
    private, keys, msi, _ = made
    out = tmp_path / "signed"
    assert sign(private, keys, msi, out, "--allow-unsigned") == 0
    raw = (out / "heffy-update.json").read_bytes()
    sig = (out / "heffy-update.json.sig").read_bytes()
    update.verify_signature(raw, sig, update.load_keys(keys))
    m = update.parse_manifest(raw)
    a = m.assets["windows-x64"]
    assert (m.version, m.tag, m.notes_url) == (
        "0.3.0",
        "v0.3.0",
        "https://github.com/arcticloud/heffy/releases/tag/v0.3.0",
    )
    data = msi.read_bytes()
    assert (a.name, a.sha256, a.size, a.publisher) == (
        "Heffy-windows-x64.msi",
        hashlib.sha256(data).hexdigest(),
        len(data),
        None,
    )
    assert sorted(p.name for p in out.iterdir()) == ["heffy-update.json", "heffy-update.json.sig"]


@windows
def test_an_installer_of_another_version_is_refused(made, tmp_path, capsys):
    private, keys, msi, _ = made
    make_msi(msi.with_name("x.msi"), "0.2.9")
    msi.unlink()
    msi.with_name("x.msi").rename(msi)
    assert sign(private, keys, msi, tmp_path / "o", "--allow-unsigned") == 1
    assert "says it is version 0.2.9, not 0.3.0" in capsys.readouterr().err
    assert not (tmp_path / "o").exists()


@windows
def test_an_unsigned_installer_is_refused_unless_said_so(made, tmp_path, capsys):
    """Windows' own Get-AuthenticodeSignature reads the real file here."""
    private, keys, msi, _ = made
    assert sign(private, keys, msi, tmp_path / "o") == 1
    assert "--publisher" in capsys.readouterr().err
    assert sign(private, keys, msi, tmp_path / "o", "--publisher", "AB" * 20) == 1
    err = capsys.readouterr().err
    assert "no valid Authenticode signature" in err and "NotSigned" in err
    assert sign(private, keys, msi, tmp_path / "o", "--allow-unsigned", "--publisher", "AB" * 20) == 1
    assert "cannot go with --allow-unsigned" in capsys.readouterr().err
    assert not (tmp_path / "o").exists()


@windows
def test_the_publisher_must_be_the_pinned_certificate(made, tmp_path, monkeypatch, capsys):
    private, keys, msi, _ = made
    pin = "AB" * 20
    signed = {
        "status": "Valid",
        "subject": "CN=Heffy Example, O=Heffy Example, C=BR",
        "thumbprint": pin,
        "timestamped": True,
    }
    monkeypatch.setattr(rsm, "authenticode", lambda p: dict(signed))
    for who in (pin, pin.lower(), f" {pin} "):
        assert sign(private, keys, msi, tmp_path / "o", "--publisher", who) == 0, who
        m = update.parse_manifest((tmp_path / "o" / "heffy-update.json").read_bytes())
        assert m.assets["windows-x64"].publisher == signed["subject"]
    # R1-3: a name is not a pin; anyone can get a certificate that says "Heffy Example".
    for name in ("Heffy Example", "CN=Heffy Example, O=Heffy Example, C=BR"):
        assert sign(private, keys, msi, tmp_path / "p", "--publisher", name) == 1, name
        assert "thumbprint" in capsys.readouterr().err
    assert sign(private, keys, msi, tmp_path / "p", "--publisher", "CD" * 20) == 1
    assert "not by the pinned certificate" in capsys.readouterr().err
    monkeypatch.setattr(rsm, "authenticode", lambda p: {**signed, "timestamped": False})
    assert sign(private, keys, msi, tmp_path / "p", "--publisher", pin) == 1
    assert "without a timestamp" in capsys.readouterr().err
    monkeypatch.setattr(rsm, "authenticode", lambda p: {**signed, "status": "HashMismatch"})
    assert sign(private, keys, msi, tmp_path / "p", "--publisher", pin) == 1
    assert "HashMismatch" in capsys.readouterr().err
    assert not (tmp_path / "p").exists()


@windows
def test_end_to_end_the_windows_download_takes_the_signed_release(made, tmp_path):
    """The files the script wrote, served as a GitHub release, pass update.download."""
    private, keys, msi, _ = made
    out = tmp_path / "signed"
    assert sign(private, keys, msi, out, "--allow-unsigned") == 0
    data = msi.read_bytes()
    feed_dir = tmp_path / "feed"
    write_release(
        feed_dir,
        "0.3.0",
        {"windows-x64": data},
        None,
        manifest=(out / "heffy-update.json").read_bytes(),
        signature=(out / "heffy-update.json.sig").read_bytes(),
    )
    with FakeGitHub(feed_dir) as gh:
        got = update.download("0.2.0", tmp_path / "dl", "windows-x64", Feed.loopback(gh.base, keys_file=keys))
    assert got["status"] == "downloaded"
    assert Path(got["path"]).read_bytes() == data


@windows
def test_a_key_the_build_does_not_list_is_refused_unless_asked(made, tmp_path, capsys):
    private, _, msi, _ = made
    shipped = ROOT / "src" / "heffy" / "update_keys.json"
    out = tmp_path / "o"
    assert sign(private, shipped, msi, out, "--allow-unsigned") == 1
    assert "not in" in capsys.readouterr().err and not out.exists()
    assert sign(private, shipped, msi, out, "--allow-unsigned", "--allow-unlisted-key") == 0
    with pytest.raises(UpdateError):  # and the shipped build still refuses it
        update.verify_signature(
            (out / "heffy-update.json").read_bytes(),
            (out / "heffy-update.json.sig").read_bytes(),
            update.load_keys(shipped),
        )


@windows
def test_a_wrong_passphrase_or_a_key_inside_the_repo_writes_nothing(made, tmp_path, monkeypatch, capsys):
    private, keys, msi, _ = made
    out = tmp_path / "o"
    monkeypatch.setenv(rsm.PASSPHRASE_ENV, "not the passphrase at all")
    assert sign(private, keys, msi, out, "--allow-unsigned") == 1
    assert "passphrase is wrong" in capsys.readouterr().err
    monkeypatch.setenv(rsm.PASSPHRASE_ENV, PASS)
    assert sign(ROOT / "README.md", keys, msi, out, "--allow-unsigned") == 1
    assert "outside the repository" in capsys.readouterr().err
    assert not out.exists()


def test_wrong_installer_name_bad_version_or_empty_file_is_refused(made, tmp_path, capsys):
    private, keys, msi, _ = made
    other = msi.with_name("Heffy-0.3.0-x64.msi")
    other.write_bytes(msi.read_bytes())
    assert sign(private, keys, other, tmp_path / "o", "--allow-unsigned") == 1
    assert "must be named Heffy-windows-x64.msi" in capsys.readouterr().err
    assert (
        rsm.main(
            [
                "sign",
                "--version",
                "v0.3",
                "--windows",
                str(msi),
                "--key",
                str(private),
                "--keys",
                str(keys),
                "--out",
                str(tmp_path / "o"),
            ]
        )
        == 1
    )
    assert "not a version" in capsys.readouterr().err
    empty = tmp_path / "empty" / "Heffy-windows-x64.msi"
    empty.parent.mkdir()
    empty.write_bytes(b"")
    assert sign(private, keys, empty, tmp_path / "o", "--allow-unsigned") == 1
    assert not (tmp_path / "o").exists()


def test_the_passphrase_is_never_an_argument():
    """The passphrase comes from the prompt or the environment only."""
    src = SCRIPT.read_text(encoding="utf-8")
    assert "--passphrase" not in src and "--password" not in src
    run = subprocess.run([sys.executable, str(SCRIPT), "sign", "--help"], capture_output=True, text=True, check=True)
    assert "passphrase" not in run.stdout.lower()


# ---------------------------------------------------------------- R1: the second review
@windows
def test_r1_2_the_hash_is_of_the_bytes_the_checks_read(made, tmp_path, monkeypatch):
    """A file swapped in right after it is hashed is not what gets signed: the
    version check reads the very bytes that were hashed, and nobody can write
    to, rename or replace them while the checks run."""
    private, keys, msi, _ = made
    other = tmp_path / "other" / "Heffy-windows-x64.msi"
    other.parent.mkdir()
    make_msi(other, "0.3.0")
    other.write_bytes(other.read_bytes() + b"\0" * 512)  # a different file, still a package
    real_describe, real_version = rsm.describe, rsm.msi_product_version
    seen = {}

    def describe_then_swap(platform, path):
        got = real_describe(platform, path)
        try:  # the attacker's move, as soon as the hash is known
            os.replace(other, msi)
        except OSError:
            pass
        return got

    def version_of_what_is_read(path):
        seen["sha"] = hashlib.sha256(Path(path).read_bytes()).hexdigest()
        with pytest.raises(OSError):
            Path(path).open("ab")
        with pytest.raises(OSError):
            os.replace(tmp_path / "build" / "Heffy-windows-x64.msi", path)
        return real_version(path)

    monkeypatch.setattr(rsm, "describe", describe_then_swap)
    monkeypatch.setattr(rsm, "msi_product_version", version_of_what_is_read)
    out = tmp_path / "signed"
    assert sign(private, keys, msi, out, "--allow-unsigned") == 0
    m = update.parse_manifest((out / "heffy-update.json").read_bytes())
    assert m.assets["windows-x64"].sha256 == seen["sha"]


@windows
def test_r1_2_a_link_instead_of_the_installer_is_refused(made, tmp_path, capsys):
    private, keys, msi, _ = made
    real = tmp_path / "real" / "Heffy-windows-x64.msi"
    real.parent.mkdir()
    real.write_bytes(msi.read_bytes())
    link = tmp_path / "link" / "Heffy-windows-x64.msi"
    link.parent.mkdir()
    try:
        os.symlink(real, link)
    except OSError:
        pytest.skip("no right to make a symbolic link here")
    assert sign(private, keys, link, tmp_path / "o", "--allow-unsigned") == 1
    assert "link" in capsys.readouterr().err
    assert not (tmp_path / "o").exists()


@windows
def test_r1_9_an_existing_link_in_the_output_folder_is_replaced_not_written_through(made, tmp_path):
    private, keys, msi, _ = made
    out = tmp_path / "signed"
    rsm.private_folder(out)
    victim = tmp_path / "victim.txt"
    victim.write_text("precious")
    os.link(victim, out / "heffy-update.json")
    (out / "heffy-update.json.sig").write_text("old signature")
    assert sign(private, keys, msi, out, "--allow-unsigned") == 0
    assert victim.read_text() == "precious"
    raw = (out / "heffy-update.json").read_bytes()
    update.verify_signature(raw, (out / "heffy-update.json.sig").read_bytes(), update.load_keys(keys))
    assert sorted(p.name for p in out.iterdir()) == ["heffy-update.json", "heffy-update.json.sig"]


@windows
def test_r1_9_the_output_folder_is_private_and_a_bad_write_leaves_the_old_files(made, tmp_path, monkeypatch, capsys):
    private, keys, msi, _ = made
    out = tmp_path / "signed"
    assert sign(private, keys, msi, out, "--allow-unsigned") == 0
    assert acl(out)[0]  # a folder the script made: this account only, no inheritance
    before = {p.name: p.read_bytes() for p in out.iterdir()}
    # What is on disk must read back; if it does not, nothing is replaced.
    real = update.verify_signature
    calls = {"n": 0}

    def fail_on_the_files(raw, sig, keys_):
        calls["n"] += 1
        if calls["n"] == 2:  # the first is the in-memory check, the second reads the written files
            raise UpdateError("the written file does not verify")
        return real(raw, sig, keys_)

    monkeypatch.setattr(update, "verify_signature", fail_on_the_files)
    assert sign(private, keys, msi, out, "--allow-unsigned", "--published", "2026-12-21T10:00:00Z") == 1
    assert "does not verify" in capsys.readouterr().err
    assert {p.name: p.read_bytes() for p in out.iterdir()} == before


def test_r1_9_a_folder_others_can_change_is_not_written_into(made, tmp_path, monkeypatch, capsys):
    private, keys, msi, _ = made
    out = tmp_path / "shared"
    out.mkdir()
    monkeypatch.setattr(
        rsm, "private_folder", lambda p: (_ for _ in ()).throw(rsm.Refused(f"Other accounts can change {p}."))
    )
    assert sign(private, keys, msi, out, "--allow-unsigned") == 1
    assert "Other accounts can change" in capsys.readouterr().err
    assert list(out.iterdir()) == []


def test_r1_10_rekey_asks_for_the_old_passphrase_by_the_old_rules(tmp_path, monkeypatch, capsys):
    """A key made with the old 12-character minimum can still be migrated, to
    a new passphrase that is asked for, confirmed and held to today's rules."""
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    monkeypatch.setattr(rsm, "SCRYPT_N", 2**14)
    old_pass, new_pass = "fourteen-chars", "a much longer new passphrase"
    assert len(old_pass) == 14
    key = Ed25519PrivateKey.generate()
    raw = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    folder = tmp_path / "old"
    rsm.private_folder(folder)
    path = folder / "update-key.pem"
    path.write_bytes(
        key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.PKCS8,
            serialization.BestAvailableEncryption(old_pass.encode()),
        )
    )
    monkeypatch.setenv(rsm.PASSPHRASE_ENV, old_pass)
    # The new one is short: refused, and the old file is untouched.
    monkeypatch.setenv(rsm.NEW_PASSPHRASE_ENV, "too short")
    assert rsm.main(["rekey", "--private", str(path)]) == 1
    assert "at least 16" in capsys.readouterr().err
    assert path.read_bytes().startswith(b"-----BEGIN ENCRYPTED PRIVATE KEY")
    # The new one missing in a script: asked for, not guessed from the old one.
    monkeypatch.delenv(rsm.NEW_PASSPHRASE_ENV)
    monkeypatch.setattr(sys.stdin, "isatty", lambda: False, raising=False)
    assert rsm.main(["rekey", "--private", str(path)]) == 1
    assert rsm.NEW_PASSPHRASE_ENV in capsys.readouterr().err
    monkeypatch.setenv(rsm.NEW_PASSPHRASE_ENV, new_pass)
    assert rsm.main(["rekey", "--private", str(path)]) == 0
    capsys.readouterr()
    monkeypatch.setenv(rsm.PASSPHRASE_ENV, new_pass)
    back = rsm.load_private(path)
    assert back.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw) == raw
    monkeypatch.setenv(rsm.PASSPHRASE_ENV, "the old one, but 16+ long")
    with pytest.raises(rsm.Refused, match="wrong"):
        rsm.load_private(path)


def _git(repo, *a):
    subprocess.run(["git", "-C", str(repo), *a], check=True, capture_output=True, text=True)


@pytest.fixture
def checkout(tmp_path, monkeypatch):
    repo = tmp_path / "src-checkout"
    repo.mkdir()
    _git(repo, "init", "-q")
    _git(repo, "config", "user.email", "t@example.invalid")
    _git(repo, "config", "user.name", "t")
    _git(repo, "config", "commit.gpgsign", "false")
    (repo / "a.txt").write_text("one")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-qm", "one")
    monkeypatch.setattr(rsm, "ROOT", repo)
    return repo


def test_r1_3_signing_needs_the_clean_checkout_of_the_release_tag(made, tmp_path, checkout, capsys, monkeypatch):
    """The MSI is the one built from the tagged source on this PC, not one
    taken from the draft: the script refuses to sign from any other checkout."""
    private, keys, msi, _ = made
    if sys.platform != "win32":
        # msi.dll is Windows-only, so the fake MSI has no readable ProductVersion.
        monkeypatch.setattr(rsm, "msi_product_version", lambda _path: "0.3.0")
    args = ("--no-source-flag", "--allow-unsigned")
    assert sign(private, keys, msi, tmp_path / "o", *args) == 1
    assert "no tag v0.3.0" in capsys.readouterr().err
    _git(checkout, "tag", "v0.3.0")
    (checkout / "a.txt").write_text("changed after the tag")
    assert sign(private, keys, msi, tmp_path / "o", *args) == 1
    assert "not clean" in capsys.readouterr().err
    _git(checkout, "checkout", "-q", "--", "a.txt")
    (checkout / "a.txt").write_text("two")
    _git(checkout, "commit", "-qam", "two")
    assert sign(private, keys, msi, tmp_path / "o", *args) == 1
    assert "not at the tag v0.3.0" in capsys.readouterr().err
    _git(checkout, "checkout", "-q", "v0.3.0")
    assert not (tmp_path / "o").exists()
    if sys.platform == "win32":
        assert sign(private, keys, msi, tmp_path / "o", *args) == 0
