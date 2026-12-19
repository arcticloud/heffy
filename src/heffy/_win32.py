"""Small Win32 helpers shared by the Windows-only backends.

ctypes only: no new dependency, and nothing here is imported on other platforms
except for the shared tag constant (which is plain data).
"""

from __future__ import annotations

import ctypes
import sys

# Marks our own injected events in dwExtraInfo so the input hook can tell
# agent input from real user input, like Quartz's kCGEventSourceUserData tag.
OUR_TAG = 0x05C7D1FE

_DPI_AWARE = False


def ensure_dpi_aware() -> None:
    """Put the process in per-monitor DPI-aware mode (once).

    Display rects, cursor positions and mouse injection then all share the
    same physical virtual-screen pixel space instead of being virtualized by
    Windows at non-100% scaling.
    """
    global _DPI_AWARE
    if _DPI_AWARE or sys.platform != "win32":
        return
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    # Windows 10 1703+ supports per-monitor awareness v2.
    set_context = getattr(user32, "SetProcessDpiAwarenessContext", None)
    if set_context and set_context(ctypes.c_void_p(-4)):
        _DPI_AWARE = True
        return

    # Earlier builds support v1. If the host already set a DPI mode, Windows
    # rejects changes. Verify that the current mode still gives physical pixels.
    shcore = ctypes.WinDLL("shcore", use_last_error=True)
    per_monitor = 2
    if shcore.SetProcessDpiAwareness(per_monitor) != 0:
        current = ctypes.c_int()
        if shcore.GetProcessDpiAwareness(None, ctypes.byref(current)) != 0 or current.value != per_monitor:
            raise RuntimeError("Per-monitor DPI awareness unavailable. Run Heffy in a fresh Python process.")
    _DPI_AWARE = True


# ------------------------------------------------------------------ file ownership
# Who may own, or be granted write access to, a program Heffy runs (the
# Codex CLI): this user and the accounts that can already act as the system,
# like root and admin on macOS. The same rule as the Windows client's
# `trust::decide` (clients/windows/src/trust.rs).
_SYSTEM_SIDS = frozenset(
    {
        "S-1-5-18",  # LocalSystem
        "S-1-5-32-544",  # BUILTIN\Administrators
        "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",  # TrustedInstaller
    }
)
# OWNER RIGHTS stands for the owner, who is checked on its own: an entry for
# it may hold write rights, but it is never an owner itself.
_OWNER_RIGHTS = "S-1-3-4"
# Rights that let a holder change the file or folder, or what it contains:
# write or append data (add a file or a folder), delete a child, delete,
# change the permissions or the owner, generic write and generic all.
_WRITE_RIGHTS = 0x2 | 0x4 | 0x40 | 0x10000 | 0x40000 | 0x80000 | 0x10000000 | 0x40000000
_INHERIT_ONLY_ACE = 0x08
_ACCESS_ALLOWED_ACE = 0x00
_ACCESS_ALLOWED_CALLBACK_ACE = 0x09
_DENIED_TYPES = {0x01, 0x06, 0x0A, 0x0C}  # access denied, object, callback, callback object
_AUDIT_TYPES = {0x02, 0x03, 0x07, 0x08, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, 0x13}  # system audit and alarm, labels
# Rights that let a holder read the folder or its children (the control
# endpoint's token is there), plus [_WRITE_RIGHTS] above. Traverse (0x20)
# and synchronize (0x100000) alone grant no data access: Windows profiles
# carry those for packaged-app capability SIDs.
_READ_RIGHTS = 0x1 | 0x8 | 0x20_000 | 0x8000_0000 | 0x1000_0000
_CREATOR_OWNER = "S-1-3-0"
# The home directory itself belongs to this user, SYSTEM and Administrators.
_HOME_SYSTEM_SIDS = frozenset({"S-1-5-18", "S-1-5-32-544"})


def _sid_string(advapi32, kernel32, psid) -> str | None:
    out = ctypes.c_wchar_p()
    if not advapi32.ConvertSidToStringSidW(psid, ctypes.byref(out)):
        return None
    try:
        return out.value
    finally:
        kernel32.LocalFree(out)


def current_user_sid() -> str | None:
    """This process's user SID as a string (S-1-5-21-...), or None."""
    if sys.platform != "win32":
        return None
    from ctypes import wintypes

    advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.GetCurrentProcess.restype = wintypes.HANDLE
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.LocalFree.argtypes = [ctypes.c_void_p]
    advapi32.ConvertSidToStringSidW.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_wchar_p)]
    advapi32.OpenProcessToken.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.HANDLE)]
    advapi32.GetTokenInformation.argtypes = [
        wintypes.HANDLE,
        ctypes.c_int,
        ctypes.c_void_p,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
    ]
    token = wintypes.HANDLE()
    if not advapi32.OpenProcessToken(kernel32.GetCurrentProcess(), 0x0008, ctypes.byref(token)):  # TOKEN_QUERY
        return None
    try:
        size = wintypes.DWORD()
        advapi32.GetTokenInformation(token, 1, None, 0, ctypes.byref(size))  # TokenUser
        if not size.value:
            return None
        buf = ctypes.create_string_buffer(size.value)
        if not advapi32.GetTokenInformation(token, 1, buf, size, ctypes.byref(size)):
            return None
        # TOKEN_USER starts with SID_AND_ATTRIBUTES, whose first field is the SID pointer.
        psid = ctypes.c_void_p.from_buffer(buf).value
        return _sid_string(advapi32, kernel32, psid)
    finally:
        kernel32.CloseHandle(token)


def process_elevated() -> bool:
    from ctypes import wintypes

    advapi = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    advapi.OpenProcessToken.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.HANDLE)]
    advapi.GetTokenInformation.argtypes = [
        wintypes.HANDLE,
        ctypes.c_int,
        ctypes.c_void_p,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
    ]
    token = wintypes.HANDLE()
    if not advapi.OpenProcessToken(kernel.GetCurrentProcess(), 0x0008, ctypes.byref(token)):  # TOKEN_QUERY
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        value, size = wintypes.DWORD(), wintypes.DWORD()
        if not advapi.GetTokenInformation(token, 20, ctypes.byref(value), ctypes.sizeof(value), ctypes.byref(size)):
            raise ctypes.WinError(ctypes.get_last_error())  # TokenElevation
        return bool(value.value)
    finally:
        kernel.CloseHandle(token)


def private_directory_sddl(user: str) -> str:
    """The protected ACL of one private folder: this user, SYSTEM and
    Administrators, all inheriting full control. The owner is the user too,
    so access never rests on OWNER RIGHTS alone."""
    return f"O:{user}D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)"


def create_private_directory(path: str) -> None:
    """Create one directory with its ACL in place before anything can use it."""
    from ctypes import wintypes

    user = current_user_sid()
    if user is None:
        raise OSError("Windows did not report the current account's SID.")
    advapi = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)

    class SecurityAttributes(ctypes.Structure):
        _fields_ = [
            ("length", wintypes.DWORD),
            ("descriptor", ctypes.c_void_p),
            ("inherit_handle", wintypes.BOOL),
        ]

    convert = advapi.ConvertStringSecurityDescriptorToSecurityDescriptorW
    convert.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p]
    kernel.LocalFree.argtypes = [ctypes.c_void_p]
    kernel.CreateDirectoryW.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(SecurityAttributes)]
    kernel.CreateDirectoryW.restype = wintypes.BOOL
    descriptor = ctypes.c_void_p()
    sddl = private_directory_sddl(user)
    if not convert(sddl, 1, ctypes.byref(descriptor), None):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        attributes = SecurityAttributes(ctypes.sizeof(SecurityAttributes), descriptor, False)
        if not kernel.CreateDirectoryW(path, ctypes.byref(attributes)):
            error = ctypes.get_last_error()
            if error == 183:  # ERROR_ALREADY_EXISTS
                raise FileExistsError(error, "The folder already exists.", path)
            raise ctypes.WinError(error)
    finally:
        kernel.LocalFree(descriptor)


def only_trusted_can_write(path: str, user_sid: str | None = None) -> bool:
    """Windows: `path` (a file or folder) is owned by this user or the system
    (SYSTEM, Administrators, TrustedInstaller), and its DACL grants write,
    delete or permission changes to nobody else. False when it cannot tell
    (no such path, no DACL, an entry it does not understand)."""
    if sys.platform != "win32":
        return False
    from ctypes import wintypes

    user_sid = user_sid or current_user_sid()
    if not user_sid:
        return False
    advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.LocalFree.argtypes = [ctypes.c_void_p]
    advapi32.ConvertSidToStringSidW.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_wchar_p)]
    advapi32.GetNamedSecurityInfoW.argtypes = [
        wintypes.LPCWSTR,
        ctypes.c_int,
        wintypes.DWORD,
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
    ]
    advapi32.GetNamedSecurityInfoW.restype = wintypes.DWORD
    advapi32.GetAce.argtypes = [ctypes.c_void_p, wintypes.DWORD, ctypes.POINTER(ctypes.c_void_p)]

    owner, dacl, sd = ctypes.c_void_p(), ctypes.c_void_p(), ctypes.c_void_p()
    # SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION
    err = advapi32.GetNamedSecurityInfoW(
        str(path), 1, 0x1 | 0x4, ctypes.byref(owner), None, ctypes.byref(dacl), None, ctypes.byref(sd)
    )
    if err != 0:
        return False
    try:
        if not dacl.value:
            return False  # a NULL DACL grants everyone everything
        # ACL header: AclRevision (1), Sbz1 (1), AclSize (2), AceCount (2), Sbz2 (2).
        count = ctypes.c_ushort.from_address(dacl.value + 4).value
        aces = []
        for i in range(count):
            ace = ctypes.c_void_p()
            if not advapi32.GetAce(dacl, i, ctypes.byref(ace)):
                return False
            kind = ctypes.c_ubyte.from_address(ace.value).value
            flags = ctypes.c_ubyte.from_address(ace.value + 1).value
            mask = ctypes.c_uint32.from_address(ace.value + 4).value
            sid = _sid_string(advapi32, kernel32, ace.value + 8) if kind in _ALLOWED_TYPES else None
            aces.append((kind, flags, mask, sid))
        return trusted_security(_sid_string(advapi32, kernel32, owner), aces, user_sid)
    finally:
        kernel32.LocalFree(sd)


_ALLOWED_TYPES = (_ACCESS_ALLOWED_ACE, _ACCESS_ALLOWED_CALLBACK_ACE)


def trusted_security(owner: str | None, aces, user_sid: str) -> bool:
    """The rule of `only_trusted_can_write` on a read security descriptor:
    `owner` its owner SID, `aces` its DACL entries in order as (type, flags,
    access mask, SID string or None). Owned by this user or the system, and
    no entry grants write, delete or permission changes to anyone else."""
    trusted = _SYSTEM_SIDS | {user_sid}
    if owner not in trusted:
        return False
    for kind, flags, mask, sid in aces:
        if kind in _DENIED_TYPES or kind in _AUDIT_TYPES or flags & _INHERIT_ONLY_ACE:
            continue  # takes rights away, or applies only to what is created inside
        if kind not in _ALLOWED_TYPES:
            return False  # an object ACE: not expected on files, so not trusted
        if mask & _WRITE_RIGHTS and (sid is None or (sid != _OWNER_RIGHTS and sid not in trusted)):
            return False
    return True


def private_home_security(owner: str | None, aces, user_sid: str) -> bool:
    """The privacy rule for an existing ~/.heffy directory, on a read
    security descriptor (`owner` SID and DACL entries as in
    `trusted_security`). The owner and every entry that can read or change
    the folder or its children must be this user, SYSTEM or Administrators.
    Inherited entries count, so a broad parent or a stale inheritance rule
    makes the folder non-private. OWNER RIGHTS (the owner) and CREATOR OWNER
    (inherit-only, for whoever creates a child: that user could already write
    there) are accepted, as are entries that only grant traverse/synchronize."""
    if not user_sid or owner not in (_HOME_SYSTEM_SIDS | {user_sid}) or aces is None:
        return False
    allowed = _HOME_SYSTEM_SIDS | {user_sid}
    for kind, flags, mask, sid in aces:
        if kind in _DENIED_TYPES or kind in _AUDIT_TYPES:
            continue
        if kind not in _ALLOWED_TYPES:
            return False
        if not mask & (_READ_RIGHTS | _WRITE_RIGHTS):
            continue  # traverse/synchronize only: no data access
        if sid == _OWNER_RIGHTS:
            continue
        if sid == _CREATOR_OWNER and flags & _INHERIT_ONLY_ACE:
            continue
        if sid is None or sid not in allowed:
            return False
    return True


def home_directory_problem(path: str, user_sid: str | None = None) -> str | None:
    """None when `path` (an existing folder) has the private home ACL:
    owned by this user, SYSTEM or Administrators, and its DACL (explicit and
    inherited entries) grants read or change access only to those three.
    Otherwise a short reason a person can read. A missing/unreadable ACL is
    not private. Off Windows only a message."""
    if sys.platform != "win32":
        return "Windows did not check the folder permissions."
    from ctypes import wintypes

    user_sid = user_sid or current_user_sid()
    if not user_sid:
        return "Windows did not report the current account's SID."
    advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.LocalFree.argtypes = [ctypes.c_void_p]
    advapi32.ConvertSidToStringSidW.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_wchar_p)]
    advapi32.GetNamedSecurityInfoW.argtypes = [
        wintypes.LPCWSTR,
        ctypes.c_int,
        wintypes.DWORD,
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
    ]
    advapi32.GetNamedSecurityInfoW.restype = wintypes.DWORD
    advapi32.GetAce.argtypes = [ctypes.c_void_p, wintypes.DWORD, ctypes.POINTER(ctypes.c_void_p)]

    owner, dacl, sd = ctypes.c_void_p(), ctypes.c_void_p(), ctypes.c_void_p()
    err = advapi32.GetNamedSecurityInfoW(
        str(path), 1, 0x1 | 0x4, ctypes.byref(owner), None, ctypes.byref(dacl), None, ctypes.byref(sd)
    )
    if err != 0:
        return "Windows could not read the folder's permissions."
    try:
        owner_sid = _sid_string(advapi32, kernel32, owner) if owner.value else None
        if not dacl.value:
            return "the folder has no access list, so anyone may enter it."
        count = ctypes.c_ushort.from_address(dacl.value + 4).value
        aces = []
        for i in range(count):
            ace = ctypes.c_void_p()
            if not advapi32.GetAce(dacl, i, ctypes.byref(ace)):
                return "Windows could not read the folder's access list."
            kind = ctypes.c_ubyte.from_address(ace.value).value
            flags = ctypes.c_ubyte.from_address(ace.value + 1).value
            mask = ctypes.c_uint32.from_address(ace.value + 4).value
            sid = _sid_string(advapi32, kernel32, ace.value + 8) if kind in _ALLOWED_TYPES else None
            aces.append((kind, flags, mask, sid))
        if private_home_security(owner_sid, aces, user_sid):
            return None
        allowed = _HOME_SYSTEM_SIDS | {user_sid}
        if owner_sid not in allowed:
            return f"the folder is owned by {owner_sid or 'an unknown account'}."
        for kind, flags, mask, sid in aces:
            if kind in _DENIED_TYPES or kind in _AUDIT_TYPES or kind not in _ALLOWED_TYPES:
                if kind not in _DENIED_TYPES and kind not in _AUDIT_TYPES:
                    return "the folder has an unknown access entry."
                continue
            if not mask & (_READ_RIGHTS | _WRITE_RIGHTS):
                continue
            if sid == _OWNER_RIGHTS or (sid == _CREATOR_OWNER and flags & _INHERIT_ONLY_ACE):
                continue
            if sid not in allowed:
                return f"the folder grants access to {sid or 'an unknown account'}."
        return "the folder's access list is too broad."
    finally:
        kernel32.LocalFree(sd)
