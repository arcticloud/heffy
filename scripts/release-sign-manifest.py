"""Make and sign heffy-update.json, the file built-in updates trust. Stdlib plus `cryptography`.

    python scripts/release-sign-manifest.py keygen --private %USERPROFILE%/heffy-keys/update-key.pem --id 2026-12
    python scripts/release-sign-manifest.py sign --version 0.3.0 --windows Heffy-windows-x64.msi \
        --publisher <40-hex certificate thumbprint> --key %USERPROFILE%/heffy-keys/update-key.pem --out signed/

`keygen` runs once. It writes the private key, encrypted with a passphrase
(scrypt, then AES-256-GCM), to a file outside this repository that only this
account can open, in a folder nobody else can change, and prints the public
key entry for src/heffy/update_keys.json. `rekey` re-encrypts a key made
by an older version of this script the same way, keeping the key itself.

`sign` refuses a Windows installer whose own ProductVersion is not --version,
and one that is not Authenticode-signed with a valid, timestamped signature
by the certificate whose thumbprint --publisher pins (a name is not enough:
anyone can get a certificate that carries the same name), unless
--allow-unsigned is given (no certificate yet). It refuses to run unless this
checkout is the clean tag v<version>, so the installer to sign is the one
built on this PC from the tagged source and never one taken from the draft
release. It works on one private copy of each installer that nobody can
change while it is checked. It hashes the installers of
one release, writes heffy-update.json and heffy-update.json.sig into --out,
and reads both back through heffy.update exactly as an installed Heffy
would before it says done. It refuses a key that update_keys.json does not
list, unless --allow-unlisted-key is given (a test release).

The passphrase comes from the prompt, or from HEFFY_UPDATE_KEY_PASSPHRASE in
the environment. It is never an argument, so it cannot end up in a shell
history, a process list or a log. Nothing here uploads anything; the steps
are in docs/releasing-updates.md.
"""

from __future__ import annotations

import argparse
import base64
import contextlib
import getpass
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))

from heffy import update  # noqa: E402

PASSPHRASE_ENV = "HEFFY_UPDATE_KEY_PASSPHRASE"
# `rekey` asks for two: this one is the new passphrase; the first is the old key's.
NEW_PASSPHRASE_ENV = "HEFFY_UPDATE_KEY_NEW_PASSPHRASE"
# The installer names a release carries (scripts/ci/release_files.py), by platform.
NAMES = {
    "windows-x64": "Heffy-windows-x64.msi",
    "macos-arm64": "Heffy-macOS.dmg",
    "linux-x86_64": "Heffy-linux-x86_64.AppImage",
}
MIN_PASSPHRASE = 16
THUMBPRINT = re.compile(r"[0-9a-f]{40}")
# What the first version of this script asked for: an old key keeps opening with it.
OLD_MIN_PASSPHRASE = 12

# The key file: scrypt (memory-hard: 256 MiB and about a second per guess on
# a desktop) turns the passphrase into an AES-256-GCM key for the 32-byte
# Ed25519 private key. Everything but the ciphertext is authenticated too.
KEY_FORMAT = "heffy-update-key-1"
SCRYPT_N, SCRYPT_R, SCRYPT_P = 2**18, 8, 1
ARMOR = ("-----BEGIN HEFFY UPDATE KEY-----", "-----END HEFFY UPDATE KEY-----")


class Refused(Exception):
    """A plain sentence for the person running the release."""


def outside_repo(path: Path, what: str) -> Path:
    p = path.expanduser().resolve()
    if p == ROOT or ROOT in p.parents:
        raise Refused(f"The {what} must live outside the repository ({ROOT}), so it can never be committed.")
    return p


def passphrase(
    confirm: bool,
    *,
    env: str = PASSPHRASE_ENV,
    minimum: int = MIN_PASSPHRASE,
    prompt: str = "Passphrase for the update key: ",
) -> bytes:
    value = os.environ.get(env)
    if value is not None:
        text = value
    else:
        if not sys.stdin.isatty():
            raise Refused(f"No passphrase: run this in a terminal, or set {env}.")
        text = getpass.getpass(prompt)
        if confirm and getpass.getpass("The same passphrase again: ") != text:
            raise Refused("The two passphrases differ.")
    if len(text) < minimum:
        raise Refused(f"The passphrase must be at least {minimum} characters long.")
    return text.encode("utf-8")


def public_entry(key_id: str, public_raw: bytes) -> dict:
    return {"id": key_id, "ed25519": base64.b64encode(public_raw).decode("ascii")}


# ------------------------------------------------------------------ the key file
def _b64(b: bytes) -> str:
    return base64.b64encode(b).decode("ascii")


def _kdf(secret: bytes, salt: bytes, n: int, r: int, p: int) -> bytes:
    from cryptography.hazmat.primitives.kdf.scrypt import Scrypt

    return Scrypt(salt=salt, length=32, n=n, r=r, p=p).derive(secret)


def seal(private_raw: bytes, public_raw: bytes, secret: bytes, n: int | None = None) -> bytes:
    """The key file's bytes for one Ed25519 key."""
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM

    n = n or SCRYPT_N

    salt, nonce = os.urandom(16), os.urandom(12)
    params = {
        "format": KEY_FORMAT,
        "kdf": "scrypt",
        "n": n,
        "r": SCRYPT_R,
        "p": SCRYPT_P,
        "salt": _b64(salt),
        "cipher": "AES-256-GCM",
        "nonce": _b64(nonce),
        "public": _b64(public_raw),
    }
    aad = json.dumps(params, sort_keys=True).encode("utf-8")
    ct = AESGCM(_kdf(secret, salt, n, SCRYPT_R, SCRYPT_P)).encrypt(nonce, private_raw, aad)
    body = base64.b64encode(json.dumps({**params, "ciphertext": _b64(ct)}, sort_keys=True).encode("utf-8"))
    lines = [body[i : i + 64].decode("ascii") for i in range(0, len(body), 64)]
    return ("\n".join([ARMOR[0], *lines, ARMOR[1]]) + "\n").encode("ascii")


def unseal(data: bytes, secret: bytes):
    """The Ed25519 private key in a key file `seal` wrote."""
    from cryptography.exceptions import InvalidTag
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM

    bad = Refused("The file is not an update key made by this script.")
    text = data.decode("ascii", "replace").strip().splitlines()
    if len(text) < 3 or text[0] != ARMOR[0] or text[-1] != ARMOR[1]:
        raise bad
    try:
        doc = json.loads(base64.b64decode("".join(text[1:-1]), validate=True))
        params = {k: doc[k] for k in ("format", "kdf", "n", "r", "p", "salt", "cipher", "nonce", "public")}
        salt, nonce, public, ct = (
            base64.b64decode(doc[k], validate=True) for k in ("salt", "nonce", "public", "ciphertext")
        )
    except (ValueError, KeyError, TypeError):
        raise bad from None
    sane = (
        params["format"] == KEY_FORMAT
        and params["kdf"] == "scrypt"
        and params["cipher"] == "AES-256-GCM"
        and isinstance(params["n"], int)
        and 2**14 <= params["n"] <= 2**20
        and params["n"] & (params["n"] - 1) == 0
        and (params["r"], params["p"]) == (SCRYPT_R, SCRYPT_P)
        and len(salt) == 16
        and len(nonce) == 12
        and len(public) == 32
    )
    if not sane:
        raise bad
    aad = json.dumps(params, sort_keys=True).encode("utf-8")
    try:
        raw = AESGCM(_kdf(secret, salt, params["n"], SCRYPT_R, SCRYPT_P)).decrypt(nonce, ct, aad)
    except InvalidTag:
        raise Refused("The passphrase is wrong, or the file is not an encrypted update key.") from None
    key = Ed25519PrivateKey.from_private_bytes(raw)
    if key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw) != public:
        raise bad
    return key


# ------------------------------------------------- a file only this account opens
def _owner_only(folder: bool):
    """SECURITY_ATTRIBUTES whose DACL names this account only, protected
    from inheritance (Windows), and the buffer that must outlive it."""
    import ctypes
    from ctypes import wintypes

    from heffy import _win32

    me = _win32.current_user_sid()
    if not me:
        raise Refused("Could not read this account's id.")
    sddl = f"D:P(A;{'OICI;' if folder else ';'}FA;;;{me})"
    advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
    sd = ctypes.c_void_p()
    advapi32.ConvertStringSecurityDescriptorToSecurityDescriptorW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.c_void_p,
    ]
    if not advapi32.ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, 1, ctypes.byref(sd), None):
        raise Refused("Could not describe the key file's permissions.")

    class SA(ctypes.Structure):
        _fields_ = [
            ("nLength", wintypes.DWORD),
            ("lpSecurityDescriptor", ctypes.c_void_p),
            ("bInheritHandle", wintypes.BOOL),
        ]

    return SA(ctypes.sizeof(SA), sd, False), sd


def _free(sd) -> None:
    import ctypes

    kernel32 = ctypes.WinDLL("kernel32")
    kernel32.LocalFree.argtypes = [ctypes.c_void_p]
    kernel32.LocalFree(sd)


def private_folder(path: Path) -> None:
    """`path` exists, and nobody but this account (and the system) can add,
    rename or delete what is in it. A new folder gets a DACL for this account
    only; an existing one that others can change is refused."""
    if sys.platform != "win32":
        if not path.exists():
            path.mkdir(parents=True, mode=0o700)
        if path.stat().st_mode & 0o022:
            raise Refused(f"Other accounts can change {path}. Use a folder only you can change.")
        return
    import ctypes
    from ctypes import wintypes

    from heffy import _win32

    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        sa, sd = _owner_only(folder=True)
        try:
            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel32.CreateDirectoryW.argtypes = [wintypes.LPCWSTR, ctypes.c_void_p]
            if not kernel32.CreateDirectoryW(str(path), ctypes.byref(sa)):
                raise Refused(f"Could not make {path} (error {ctypes.get_last_error()}).")
        finally:
            _free(sd)
    if not _win32.only_trusted_can_write(str(path)):
        raise Refused(
            f"Other accounts can change {path}, so the key could be swapped or deleted there. "
            "Use a folder only you can change (a new folder this script makes is), on an NTFS drive."
        )


def create_private(path: Path):
    """A new file, opened for writing, that only this account can open (no
    inherited permissions). It must not exist, and a link in its place is not
    followed."""
    if sys.platform != "win32":
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
        return os.fdopen(fd, "wb")
    import ctypes
    import msvcrt
    from ctypes import wintypes

    sa, sd = _owner_only(folder=False)
    try:
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.CreateFileW.argtypes = [
            wintypes.LPCWSTR,
            wintypes.DWORD,
            wintypes.DWORD,
            ctypes.c_void_p,
            wintypes.DWORD,
            wintypes.DWORD,
            wintypes.HANDLE,
        ]
        kernel32.CreateFileW.restype = wintypes.HANDLE
        # GENERIC_WRITE, no sharing, CREATE_NEW, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT
        h = kernel32.CreateFileW(str(path), 0x40000000, 0, ctypes.byref(sa), 1, 0x80 | 0x00200000, None)
        if h in (None, wintypes.HANDLE(-1).value):
            raise Refused(f"Could not create {path} (error {ctypes.get_last_error()}).")
    finally:
        _free(sd)
    fd = msvcrt.open_osfhandle(h, os.O_WRONLY | getattr(os, "O_BINARY", 0))
    return os.fdopen(fd, "wb")


def write_private(path: Path, data: bytes) -> None:
    with create_private(path) as f:
        f.write(data)


def open_held(path: Path):
    """`path` opened for reading, and kept so nobody can write to, rename or
    delete it (nor rename a folder above it) while the file object lives
    (Windows; elsewhere the private copy [`verified_copy`] makes is the
    protection). A link in its place is refused, never followed."""
    if sys.platform != "win32":
        try:
            fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
        except OSError as e:
            raise Refused(f"Could not read {path} ({e.strerror}); a link is not accepted in its place.") from None
        return os.fdopen(fd, "rb")
    import ctypes
    import msvcrt
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateFileW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        ctypes.c_void_p,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.HANDLE,
    ]
    kernel32.CreateFileW.restype = wintypes.HANDLE
    # GENERIC_READ, FILE_SHARE_READ only, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT
    h = kernel32.CreateFileW(str(path), 0x80000000, 1, None, 3, 0x80 | 0x00200000, None)
    if h in (None, wintypes.HANDLE(-1).value):
        raise Refused(f"Could not read {path} (error {ctypes.get_last_error()}); is it open for writing elsewhere?")
    fd = msvcrt.open_osfhandle(h, os.O_RDONLY | getattr(os, "O_BINARY", 0))
    f = os.fdopen(fd, "rb")
    if os.fstat(f.fileno()).st_file_attributes & 0x400:  # FILE_ATTRIBUTE_REPARSE_POINT
        f.close()
        raise Refused(f"{path.name} is a link, not the installer itself. Name the installer file.")
    return f


def keygen(private: Path, key_id: str) -> dict:
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    path = outside_repo(private, "private key")
    if path.exists():
        raise Refused(f"{path} already exists. Heffy never overwrites an update key.")
    private_folder(path.parent)
    secret = passphrase(confirm=True)
    key = Ed25519PrivateKey.generate()
    raw = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    priv = key.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw, serialization.NoEncryption())
    write_private(path, seal(priv, raw, secret))
    return public_entry(key_id, raw)


def rekey(private: Path) -> dict:
    """A key from an older version of this script (PKCS8 with the library's
    default encryption) re-encrypted as `keygen` writes it now; the key
    itself, and so its entry in update_keys.json, stays the same."""
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    path = outside_repo(private, "private key")
    try:
        data = path.read_bytes()
    except OSError as e:
        raise Refused(f"Could not read the private key at {path} ({e.strerror}).") from None
    if data.startswith(ARMOR[0].encode()):
        raise Refused(f"{path} is already in the current format.")
    private_folder(path.parent)
    # The old key opens with the rules it was made under; the new passphrase
    # is a separate one, asked for twice, and held to today's.
    old = passphrase(confirm=False, minimum=OLD_MIN_PASSPHRASE, prompt="Current passphrase of the old key file: ")
    try:
        key = serialization.load_pem_private_key(data, password=old)
    except (ValueError, TypeError):
        raise Refused("The passphrase is wrong, or the file is not an encrypted update key.") from None
    if not isinstance(key, Ed25519PrivateKey):
        raise Refused("The key is not an Ed25519 key.")
    secret = passphrase(confirm=True, env=NEW_PASSPHRASE_ENV, prompt="New passphrase for the key file: ")
    raw = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    priv = key.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw, serialization.NoEncryption())
    new = path.with_name(path.name + ".new")
    if new.exists():
        new.unlink()
    write_private(new, seal(priv, raw, secret))
    back = unseal(new.read_bytes(), secret)
    if back.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw) != raw:
        new.unlink()
        raise Refused("The re-encrypted key did not read back as the same key; nothing was changed.")
    os.replace(new, path)
    return public_entry("unchanged", raw)


def load_private(path: Path):
    path = outside_repo(path, "private key")
    try:
        data = path.read_bytes()
    except OSError as e:
        raise Refused(f"Could not read the private key at {path} ({e.strerror}).") from None
    if not data.startswith(ARMOR[0].encode()):
        raise Refused(
            f"{path} is not an update key in the current format. If an older version of this script made it, run rekey first."
        )
    return unseal(data, passphrase(confirm=False))


# ------------------------------------------------------------- the installers
def msi_product_version(path: Path) -> str | None:
    """The ProductVersion property inside a Windows Installer package, read
    with Windows' own msi.dll (System32), or None."""
    if sys.platform != "win32":
        return None
    import ctypes
    from ctypes import wintypes

    sysdir = ctypes.create_unicode_buffer(260)
    ctypes.WinDLL("kernel32").GetSystemDirectoryW(sysdir, 260)
    msi = ctypes.WinDLL(os.path.join(sysdir.value, "msi.dll"))
    msi.MsiOpenDatabaseW.argtypes = [wintypes.LPCWSTR, ctypes.c_void_p, ctypes.POINTER(wintypes.DWORD)]
    msi.MsiDatabaseOpenViewW.argtypes = [wintypes.DWORD, wintypes.LPCWSTR, ctypes.POINTER(wintypes.DWORD)]
    msi.MsiViewExecute.argtypes = [wintypes.DWORD, wintypes.DWORD]
    msi.MsiViewFetch.argtypes = [wintypes.DWORD, ctypes.POINTER(wintypes.DWORD)]
    msi.MsiRecordGetStringW.argtypes = [wintypes.DWORD, wintypes.UINT, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]
    msi.MsiCloseHandle.argtypes = [wintypes.DWORD]
    db, view, rec = wintypes.DWORD(), wintypes.DWORD(), wintypes.DWORD()
    try:
        if msi.MsiOpenDatabaseW(str(path), None, ctypes.byref(db)) != 0:
            return None
        q = "SELECT `Value` FROM `Property` WHERE `Property`='ProductVersion'"
        if msi.MsiDatabaseOpenViewW(db, q, ctypes.byref(view)) != 0 or msi.MsiViewExecute(view, 0) != 0:
            return None
        if msi.MsiViewFetch(view, ctypes.byref(rec)) != 0:
            return None
        buf, n = ctypes.create_unicode_buffer(64), wintypes.DWORD(64)
        if msi.MsiRecordGetStringW(rec, 1, buf, ctypes.byref(n)) != 0:
            return None
        v = buf.value.strip()
    finally:
        for h in (rec, view, db):
            if h.value:
                msi.MsiCloseHandle(h)
    parts = v.split(".")
    if len(parts) == 4 and parts[3] == "0":
        v = ".".join(parts[:3])
    return v


def authenticode(path: Path) -> dict:
    """Windows' own reading of the file's Authenticode signature: status
    ("Valid", "NotSigned", ...), the signer's subject and thumbprint, and
    whether it carries a timestamp."""
    if sys.platform != "win32":
        return {"status": "Unknown", "subject": "", "thumbprint": "", "timestamped": False}
    ps = (
        "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); "
        "$s = Get-AuthenticodeSignature -LiteralPath $env:HEFFY_SIGNED_FILE; "
        "[pscustomobject]@{status=[string]$s.Status; subject=[string]$s.SignerCertificate.Subject; "
        "thumbprint=[string]$s.SignerCertificate.Thumbprint; timestamped=[bool]$s.TimeStamperCertificate} "
        "| ConvertTo-Json -Compress"
    )
    sysroot = os.environ.get("SystemRoot", r"C:\Windows")
    exe = os.path.join(sysroot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe")
    # Windows PowerShell builds its own module path; one inherited from
    # PowerShell 7 would stop it loading Get-AuthenticodeSignature.
    env = {k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}
    env["HEFFY_SIGNED_FILE"] = str(path)
    run = subprocess.run(
        [exe, "-NoProfile", "-NonInteractive", "-Command", ps],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=env,
    )
    try:
        got = json.loads(run.stdout)
    except ValueError:
        raise Refused(f"Could not read the Authenticode signature of {path.name}.") from None
    return {
        k: got.get(k) or ("" if k != "timestamped" else False)
        for k in ("status", "subject", "thumbprint", "timestamped")
    }


def check_windows(path: Path, version: str, publisher: str | None, allow_unsigned: bool) -> str | None:
    """The Windows installer is this version and, unless `allow_unsigned`,
    signed by `publisher`. Returns the publisher to put in the manifest."""
    got = msi_product_version(path)
    if got != version:
        raise Refused(
            f"{path.name} says it is version {got or 'unknown'}, not {version}. Sign the manifest for the installer that release built."
        )
    if allow_unsigned:
        if publisher:
            raise Refused("--publisher names a signature, so it cannot go with --allow-unsigned.")
        return None
    if not publisher:
        raise Refused(
            "Name the certificate the installer is signed with by its thumbprint with --publisher, or pass --allow-unsigned."
        )
    pin = publisher.strip().replace(" ", "").lower()
    if not THUMBPRINT.fullmatch(pin):
        raise Refused(
            "--publisher must be the certificate's thumbprint (40 hexadecimal characters), not a name: "
            "anyone can get a certificate that carries the same name."
        )
    sig = authenticode(path)
    if sig["status"] != "Valid":
        raise Refused(
            f"{path.name} has no valid Authenticode signature (Windows says {sig['status'] or 'nothing'}). "
            "Sign it first, or pass --allow-unsigned while there is no certificate."
        )
    if not sig["timestamped"]:
        raise Refused(f"{path.name} is signed without a timestamp, so the signature would expire with the certificate.")
    if sig["thumbprint"].lower() != pin:
        raise Refused(f"{path.name} is signed by {sig['subject']}, not by the pinned certificate {pin}.")
    return sig["subject"]


def _hash_of(f, limit: int) -> tuple[str, int]:
    h = hashlib.sha256()
    size = 0
    for block in iter(lambda: f.read(1 << 20), b""):
        h.update(block)
        size += len(block)
        if size > limit:
            break
    return h.hexdigest(), size


def describe(platform: str, path: Path) -> dict:
    """Name, SHA-256 and size of the installer at `path`, read through a
    handle nobody can write to while it is open."""
    p = Path(os.path.abspath(path.expanduser()))
    if p.name != NAMES[platform]:
        raise Refused(f"The {platform} installer must be named {NAMES[platform]}, as in the release, not {p.name}.")
    try:
        with open_held(p) as f:
            digest, size = _hash_of(f, update.MAX_ASSET_BYTES)
    except OSError as e:
        raise Refused(f"Could not read {p} ({e.strerror}).") from None
    if not 0 < size <= update.MAX_ASSET_BYTES:
        raise Refused(f"{p.name} is {size} bytes; an update must be between 1 byte and 2 GiB.")
    return {"name": p.name, "sha256": digest, "size": size}


@contextlib.contextmanager
def verified_copy(platform: str, path: Path):
    """The installer, described and ready to be checked, as one unchangeable
    file: it is read once through a handle nobody can write to, copied into a
    new folder only this account can open, and held there until the caller is
    done. Hashing, the version, the Authenticode signature and the publisher
    are all asked of that copy, so what is signed is what was checked. Yields
    (the copy's path, its description)."""
    p = Path(os.path.abspath(path.expanduser()))
    if p.name != NAMES[platform]:
        raise Refused(f"The {platform} installer must be named {NAMES[platform]}, as in the release, not {p.name}.")
    work = Path(tempfile.gettempdir()) / f"heffy-sign-{os.urandom(8).hex()}"
    private_folder(work)
    held = None
    try:
        with open_held(p) as src:
            copy = work / p.name
            digest = hashlib.sha256()
            size = 0
            try:
                with create_private(copy) as dst:
                    for block in iter(lambda: src.read(1 << 20), b""):
                        size += len(block)
                        if size > update.MAX_ASSET_BYTES:
                            break
                        digest.update(block)
                        dst.write(block)
            except OSError as e:
                raise Refused(f"Could not copy {p} ({e.strerror}).") from None
            if not 0 < size <= update.MAX_ASSET_BYTES:
                raise Refused(f"{p.name} is {size} bytes; an update must be between 1 byte and 2 GiB.")
            held = open_held(copy)
            described = describe(platform, copy)
            if described["sha256"] != digest.hexdigest() or described["size"] != size:
                raise Refused(f"The private copy of {p.name} does not match what was read; nothing was signed.")
            yield copy, described
    finally:
        if held is not None:
            held.close()
        shutil.rmtree(work, ignore_errors=True)


def build(
    version: str,
    files: dict[str, Path],
    publisher: str | None,
    team_id: str | None,
    published: str,
    allow_unsigned: bool = False,
    mirrors: list[str] | None = None,
) -> bytes:
    if not update.SEMVER.fullmatch(version):
        raise Refused(f"{version!r} is not a version like 0.3.0.")
    if not files:
        raise Refused("Name at least one installer (--windows, --macos or --linux).")
    assets = {}
    for plat, path in files.items():
        with verified_copy(plat, path) as (copy, a):
            if plat == "windows-x64":
                a["publisher"] = check_windows(copy, version, publisher, allow_unsigned)
            if plat == "macos-arm64":
                a["team_id"] = team_id
            assets[plat] = a
    manifest = {
        "schema": 1,
        "version": version,
        "tag": f"v{version}",
        "published": published,
        "notes_url": f"https://github.com/{update.FEED_REPO}/releases/tag/v{version}",
        "assets": assets,
    }
    if mirrors:
        # Optional fallback download URLs for the installer; signed with the
        # rest of the manifest. Must pass the same host and egress rules.
        for mirror in mirrors:
            if (
                not isinstance(mirror, str)
                or not mirror
                or any(c.isspace() for c in mirror)
                or not mirror.startswith(("https://", "http://"))
            ):
                raise Refused(f"Each --mirror must be a full http(s) URL, got {mirror!r}.")
        manifest["mirrors"] = list(mirrors)
    return (json.dumps(manifest, indent=2, sort_keys=True) + "\n").encode("utf-8")


def check_source(version: str) -> None:
    """The installer is built from this checkout, and this checkout is the
    tag `v<version>` with nothing changed: the MSI to sign is the one made on
    this PC from the tagged source, never one taken from the draft release."""
    tag = f"v{version}"

    def git(*a: str) -> subprocess.CompletedProcess:
        try:
            return subprocess.run(["git", "-C", str(ROOT), *a], capture_output=True, text=True, encoding="utf-8")
        except OSError:
            raise Refused("git is needed to check which source the installer was built from.") from None

    want = git("rev-parse", "--verify", "--quiet", f"refs/tags/{tag}^{{commit}}")
    if want.returncode != 0:
        raise Refused(
            f"This checkout has no tag {tag}. Check out the release tag, build the installer from it, then sign."
        )
    if git("status", "--porcelain", "--untracked-files=no").stdout.strip():
        raise Refused(
            f"This checkout is not clean, so the installer is not built from the tag {tag}. Commit or undo the changes."
        )
    if git("rev-parse", "HEAD").stdout.strip() != want.stdout.strip():
        raise Refused(
            f"This checkout is not at the tag {tag}. Run: git checkout {tag}, rebuild the installer and sign that one."
        )


def sign(args) -> list[Path]:
    from cryptography.hazmat.primitives import serialization

    files = {
        p: Path(v)
        for p, v in (("windows-x64", args.windows), ("macos-arm64", args.macos), ("linux-x86_64", args.linux))
        if v
    }
    published = args.published or time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    raw = build(args.version, files, args.publisher, args.team_id, published, args.allow_unsigned, args.mirror)
    if not args.allow_other_checkout:
        check_source(args.version)
    key = load_private(Path(args.key))
    public = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    signature = base64.b64encode(key.sign(raw)) + b"\n"

    # Read both back the way an installed Heffy does.
    keys_file = Path(args.keys) if args.keys else update.KEYS_FILE
    listed = update.load_keys(keys_file)
    if public not in listed:
        if not args.allow_unlisted_key:
            raise Refused(
                f"This key is not in {keys_file}, so no installed Heffy would accept the update. "
                "Add its entry there first, or pass --allow-unlisted-key for a test release."
            )
        listed = [public]
    try:
        update.verify_signature(raw, signature, listed)
        m = update.parse_manifest(raw)
    except update.UpdateError as e:
        raise Refused(str(e)) from None
    if m.version != args.version or set(m.assets) != set(files):
        raise Refused("The manifest did not read back as written.")

    return publish(
        Path(args.out), {update.MANIFEST_NAME: raw, update.SIGNATURE_NAME: signature}, listed, args.version, set(files)
    )


def publish(out: Path, files: dict[str, bytes], listed: list[bytes], version: str, platforms: set[str]) -> list[Path]:
    """Writes the files into `out`, a folder only this account can change,
    as new files under other names, reads those back the way an installed
    Heffy does, and only then moves them over the final names: a file or a
    link already called that is replaced, never written through."""
    out = Path(os.path.abspath(out.expanduser()))
    out.parent.mkdir(parents=True, exist_ok=True)
    private_folder(out)

    def read_back(paths: dict[str, Path]) -> None:
        try:
            with open_held(paths[update.MANIFEST_NAME]) as f, open_held(paths[update.SIGNATURE_NAME]) as g:
                raw, sig = f.read(), g.read()
            update.verify_signature(raw, sig, listed)
            m = update.parse_manifest(raw)
        except (OSError, update.UpdateError) as e:
            raise Refused(f"What was written does not read back: {e}") from None
        if raw != files[update.MANIFEST_NAME] or sig != files[update.SIGNATURE_NAME]:
            raise Refused("What was written is not what was signed.")
        if m.version != version or set(m.assets) != platforms:
            raise Refused("The manifest did not read back as written.")

    stage = {name: out / f"{name}.{os.urandom(6).hex()}.new" for name in files}
    try:
        for name, data in files.items():
            write_private(stage[name], data)
        read_back(stage)
        final = {name: out / name for name in files}
        for name in files:
            os.replace(stage[name], final[name])
    finally:
        for t in stage.values():
            with contextlib.suppress(OSError):
                t.unlink()
    read_back(final)
    return list(final.values())


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="release-sign-manifest", description=__doc__.split("\n\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    k = sub.add_parser("keygen", help="make the update key pair, once")
    k.add_argument("--private", required=True, help="where to write the encrypted private key (outside the repo)")
    k.add_argument("--id", required=True, help="a name for the key in update_keys.json, e.g. 2026-12")
    r = sub.add_parser("rekey", help="re-encrypt a key an older version of this script made")
    r.add_argument("--private", required=True, help="the encrypted private key")
    s = sub.add_parser("sign", help="write and sign heffy-update.json for one release")
    s.add_argument("--version", required=True)
    s.add_argument("--windows", help="Heffy-windows-x64.msi of this release")
    s.add_argument("--macos", help="Heffy-macOS.dmg of this release")
    s.add_argument("--linux", help="Heffy-linux-x86_64.AppImage of this release")
    s.add_argument(
        "--publisher", help="the thumbprint of the certificate that signed the MSI (Authenticode), 40 hex characters"
    )
    s.add_argument(
        "--allow-unsigned", action="store_true", help="the MSI has no Authenticode signature (no certificate yet)"
    )
    s.add_argument(
        "--allow-other-checkout",
        action="store_true",
        help="sign although this checkout is not the clean tag of --version (tests only)",
    )
    s.add_argument("--team-id", help="the Apple Team ID the DMG is signed with")
    s.add_argument("--key", required=True, help="the encrypted private key from keygen")
    s.add_argument("--keys", help="the key list to check against (default: src/heffy/update_keys.json)")
    s.add_argument("--allow-unlisted-key", action="store_true", help="sign with a key the key list lacks (tests)")
    s.add_argument("--published", help="the release time, UTC, like 2026-12-20T10:00:00Z (default: now)")
    s.add_argument(
        "--mirror",
        action="append",
        default=[],
        metavar="URL",
        help="optional fallback URL of the installer file, signed into the manifest (up to 4)",
    )
    s.add_argument("--out", required=True, help="the folder for heffy-update.json and its .sig")
    args = p.parse_args(argv)
    try:
        if args.cmd == "keygen":
            entry = keygen(Path(args.private), args.id)
            print(f"Wrote the encrypted private key to {Path(args.private).expanduser().resolve()}.")
            print("Add this entry to the keys list in src/heffy/update_keys.json:")
            print(json.dumps(entry, indent=2))
        elif args.cmd == "rekey":
            entry = rekey(Path(args.private))
            print(f"Re-encrypted {Path(args.private).expanduser().resolve()}; its public key is {entry['ed25519']}.")
        else:
            for path in sign(args):
                print(f"wrote {path}")
            print("Both files read back as an installed Heffy reads them. Upload them to the draft release.")
    except Refused as e:
        print(f"release-sign-manifest: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
