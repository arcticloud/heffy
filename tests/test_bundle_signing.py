"""Source builds keep macOS permissions across rebuilds (public #831).

`make app-stable` signs with a stable self-signed identity that
app/scripts/local-identity.sh creates on first use, in its own keychain; the
grants then survive every rebuild. A bare bundle.sh, `make app` and the DMG
stay ad-hoc (a Developer ID comes through HEFFY_SIGN_ID). The identity's
creation runs here on fake `security` and `openssl` shims, in a scratch HOME;
nothing here touches a real keychain or builds the app."""

import re
import shutil
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
BUNDLE = ROOT / "app" / "scripts" / "bundle.sh"
LOCAL_IDENTITY = ROOT / "app" / "scripts" / "local-identity.sh"
if not BUNDLE.exists():
    pytest.skip("app/ not present", allow_module_level=True)
if not shutil.which("sh"):
    pytest.skip("needs sh", allow_module_level=True)

NAME = "Heffy Local Signing"
KC = "Library/Keychains/heffy-signing.keychain-db"
PASSFILE = "Library/Application Support/Heffy/signing-keychain.pass"
HASH = "ABCDEF0123ABCDEF0123ABCDEF0123ABCDEF0123"


def shims(tmp_path: Path) -> Path:
    """shims/ holds `security` and `openssl` stand-ins that log their calls
    and answer with fixed output; they come first on PATH."""
    shims = tmp_path / "shims"
    shims.mkdir()
    log = tmp_path / "log"
    log.mkdir()
    security = shims / "security"
    security.write_text(
        "#!/bin/sh\n"
        'printf \'%s\\n\' "$*" >> "$SECURITY_LOG"\n'
        'case "$1" in\n'
        "  find-certificate) printf '  SHA-1 hash: %s\\n' \"$SECURITY_ID\" ;;\n"
        "esac\n",
        encoding="ascii",
    )
    openssl = shims / "openssl"
    openssl.write_text(
        "#!/bin/sh\n"
        'printf \'%s\\n\' "$*" >> "$OPENSSL_LOG"\n'
        "prev=\n"
        'for a in "$@"; do\n'
        '  case "$prev" in -keyout|-out) : > "$a" ;; esac\n'
        '  case "$a" in -keyout|-out) prev=$a ;; *) prev= ;; esac\n'
        "done\n"
        'case "$1 $2" in "rand -hex") echo 0123456789abcdef0123456789abcdef ;; esac\n',
        encoding="ascii",
    )
    security.chmod(0o755)
    openssl.chmod(0o755)
    return shims


def msys_path(path: Path) -> str:
    """C:/x/y in the spelling the sh on this machine splits on (:). A POSIX
    path (the CI runner's /tmp/...) already is that spelling."""
    posix = path.as_posix()
    if len(posix) > 1 and posix[1] == ":":
        return f"/{posix[0].lower()}{posix[2:]}"
    return posix


def run_local_identity(home: Path, shims_dir: Path, env: dict | None = None) -> subprocess.CompletedProcess:
    # The PATH is set inside the shell: Git's own bin/sh.exe puts its programs, a real openssl among them, in front of
    # the one it is given.
    start = 'PATH="$1:/usr/bin:/bin"; export PATH; exec sh "$2"'
    environment = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(home),
        "TMPDIR": msys_path(home.parent),  # Git's own /tmp belongs to the administrator
        "SECURITY_ID": HASH,
        "SECURITY_LOG": str(home / "security.log"),
        "OPENSSL_LOG": str(home / "openssl.log"),
    }
    if env:
        environment.update(env)
    command = ["sh", "-c", start, "sh", msys_path(shims_dir), str(LOCAL_IDENTITY)]
    return subprocess.run(command, env=environment, capture_output=True, text=True, timeout=60)


def test_the_local_identity_is_created_in_its_own_keychain_once(tmp_path):
    home = tmp_path / "home"
    home.mkdir()
    out = run_local_identity(home, shims(tmp_path))
    assert out.returncode == 0, out.stderr
    assert out.stdout.strip() == HASH, out.stdout
    security_log = (home / "security.log").read_text(encoding="utf-8")
    assert "create-keychain" in security_log and "import" in security_log, security_log
    assert "login.keychain" not in security_log, "the identity never goes into the login keychain"
    assert "set-key-partition-list" in security_log, "codesign must reach the key without a dialog"
    openssl_log = (home / "openssl.log").read_text(encoding="utf-8")
    assert "-x509" in openssl_log, openssl_log
    passfile = home / PASSFILE
    assert passfile.exists(), "the keychain password is kept in Application Support"
    text = LOCAL_IDENTITY.read_text(encoding="utf-8")
    assert '( umask 077; openssl rand -hex 24 > "$PASSFILE" )' in text, "only this user reads it"


def test_the_second_run_reuses_the_saved_identity_without_creating(tmp_path):
    home = tmp_path / "home"
    home.mkdir()
    (home / KC).parent.mkdir(parents=True)
    (home / KC).write_bytes(b"")
    (home / PASSFILE).parent.mkdir(parents=True)
    (home / PASSFILE).write_text("0123456789abcdef\n", encoding="ascii")
    out = run_local_identity(home, shims(tmp_path))
    assert out.returncode == 0, out.stderr
    assert out.stdout.strip() == HASH, out.stdout
    security_log = (home / "security.log").read_text(encoding="utf-8")
    assert "unlock-keychain -p 0123456789abcdef" in security_log, security_log
    assert "create-keychain" not in security_log and "import" not in security_log, security_log


def test_a_keychain_without_its_password_file_fails_instead_of_recreating(tmp_path):
    home = tmp_path / "home"
    (home / KC).parent.mkdir(parents=True)
    (home / KC).write_bytes(b"")
    out = run_local_identity(home, shims(tmp_path))
    assert out.returncode == 1
    assert "delete it to start over" in out.stderr, out.stderr
    if (home / "security.log").exists():
        security_log = (home / "security.log").read_text(encoding="utf-8")
        assert "create-keychain" not in security_log and "import" not in security_log, security_log


def test_how_to_undo_it_is_written_down():
    text = LOCAL_IDENTITY.read_text(encoding="utf-8")
    assert "security delete-keychain" in text and KC in text
    assert "signing-keychain.pass" in text


def test_make_app_is_adhoc_and_app_stable_keeps_the_permissions():
    makefile = (ROOT / "Makefile").read_text(encoding="utf-8")
    assert re.search(r"(?m)^app:\n\tscripts/install.sh$", makefile)
    assert re.search(r"(?m)^app-stable:\n\tHEFFY_LOCAL_SIGN=1 scripts/install.sh$", makefile)
    install = (ROOT / "scripts" / "install.sh").read_text(encoding="utf-8")
    assert '"$ROOT/app/scripts/bundle.sh"' in install
    assert "HEFFY_LOCAL_SIGN" not in install, "the default stays ad-hoc; only app-stable asks for stable"


def test_the_dmg_never_uses_the_local_identity_and_the_bare_bundle_stays_adhoc():
    dmg = (ROOT / "scripts" / "build_dmg.sh").read_text(encoding="utf-8")
    assert 'HEFFY_CONFIG=release "$ROOT/app/scripts/bundle.sh"' in dmg
    assert "HEFFY_LOCAL_SIGN" not in dmg
    bundle = BUNDLE.read_text(encoding="utf-8")
    # A local identity only when it is asked for; the default is the Developer
    # ID or ad-hoc (`codesign ... --sign -`).
    assert '[ "${HEFFY_LOCAL_SIGN:-0}" = 1 ]' in bundle
    assert "--sign -" in bundle
    assert 'echo "    rebuilding drops macOS permissions; HEFFY_LOCAL_SIGN=1 (make app-stable) keeps them"' in bundle
