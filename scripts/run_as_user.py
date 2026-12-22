"""Run a command without administrator rights: python scripts/run_as_user.py python -m pytest

Heffy does not work as administrator, and neither do the tests that start the real `heffy` command. CI machines and
administrator terminals run everything with full rights, so this starts the command with a copy of the current token
that has them taken away (the one Windows itself would give a program without "Run as administrator"). The command
uses the same console, folder and environment, and its exit code is passed on. Elsewhere it just runs the command.
"""

from __future__ import annotations

import ctypes
import subprocess
import sys

TOKEN_ALL_ACCESS = 0xF01FF
LUA_TOKEN = 0x4  # CreateRestrictedToken: administrators for refusals only, ordinary privileges
TOKEN_USER, TOKEN_OWNER, TOKEN_DEFAULT_DACL, TOKEN_INTEGRITY_LEVEL = 1, 4, 6, 25
MEDIUM = "S-1-16-8192"
STARTF_USESTDHANDLES = 0x100


def run(command: list[str]) -> int:
    from ctypes import wintypes as w

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    advapi = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel.GetCurrentProcess.restype = w.HANDLE
    kernel.GetStdHandle.restype = w.HANDLE

    class Label(ctypes.Structure):  # TOKEN_MANDATORY_LABEL
        _fields_ = [("sid", ctypes.c_void_p), ("attributes", w.DWORD)]

    class Startup(ctypes.Structure):  # STARTUPINFOW
        _fields_ = [
            ("cb", w.DWORD),
            *((name, w.LPWSTR) for name in ("reserved", "desktop", "title")),
            *((name, w.DWORD) for name in ("x", "y", "width", "height", "columns", "rows", "fill", "flags")),
            *((name, w.WORD) for name in ("show", "reserved_size")),
            ("reserved_data", ctypes.c_void_p),
            *((name, w.HANDLE) for name in ("stdin", "stdout", "stderr")),
        ]

    class Started(ctypes.Structure):  # PROCESS_INFORMATION
        _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]

    def ok(result):
        if not result:
            raise ctypes.WinError(ctypes.get_last_error())
        return result

    full, user, sid = w.HANDLE(), w.HANDLE(), ctypes.c_void_p()
    ok(advapi.OpenProcessToken(w.HANDLE(kernel.GetCurrentProcess()), TOKEN_ALL_ACCESS, ctypes.byref(full)))
    ok(advapi.CreateRestrictedToken(full, LUA_TOKEN, 0, None, 0, None, 0, None, ctypes.byref(user)))
    ok(advapi.ConvertStringSidToSidW(MEDIUM, ctypes.byref(sid)))
    label = Label(sid, 0x20)  # SE_GROUP_INTEGRITY
    size = ctypes.sizeof(label) + advapi.GetLengthSid(sid)
    ok(advapi.SetTokenInformation(user, TOKEN_INTEGRITY_LEVEL, ctypes.byref(label), size))

    # Who may use what the command creates. A CI machine's token names only the administrators there, and then the
    # command could start no program of its own: "Access is denied".
    need, name, rules, acl = w.DWORD(), w.LPWSTR(), ctypes.c_void_p(), ctypes.c_void_p()
    advapi.GetTokenInformation(full, TOKEN_USER, None, 0, ctypes.byref(need))
    whose = ctypes.create_string_buffer(need.value)
    ok(advapi.GetTokenInformation(full, TOKEN_USER, whose, need, ctypes.byref(need)))
    person = ctypes.c_void_p.from_buffer(whose)  # TOKEN_USER begins with the pointer to the SID
    ok(advapi.ConvertSidToStringSidW(person, ctypes.byref(name)))
    allow = "".join(f"(A;;GA;;;{who})" for who in (name.value, "SY", "BA"))
    to_rules = advapi.ConvertStringSecurityDescriptorToSecurityDescriptorW
    ok(to_rules(f"D:{allow}", 1, ctypes.byref(rules), None))
    ok(advapi.GetSecurityDescriptorDacl(rules, ctypes.byref(w.BOOL()), ctypes.byref(acl), ctypes.byref(w.BOOL())))
    for what, value in ((TOKEN_OWNER, person), (TOKEN_DEFAULT_DACL, acl)):
        ok(advapi.SetTokenInformation(user, what, ctypes.byref(value), ctypes.sizeof(value)))

    startup = Startup(cb=ctypes.sizeof(Startup), flags=STARTF_USESTDHANDLES)
    for number, name in ((-10, "stdin"), (-11, "stdout"), (-12, "stderr")):
        handle = kernel.GetStdHandle(w.DWORD(number & 0xFFFFFFFF))
        if handle:
            kernel.SetHandleInformation(w.HANDLE(handle), 1, 1)  # HANDLE_FLAG_INHERIT
        setattr(startup, name, handle)
    line = ctypes.create_unicode_buffer(subprocess.list2cmdline(command))
    started = Started()
    ok(
        advapi.CreateProcessAsUserW(
            user, None, line, None, None, True, 0, None, None, ctypes.byref(startup), ctypes.byref(started)
        )
    )
    code = w.DWORD()
    kernel.WaitForSingleObject(w.HANDLE(started.process), 0xFFFFFFFF)
    ok(kernel.GetExitCodeProcess(w.HANDLE(started.process), ctypes.byref(code)))
    return code.value


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    sys.exit(run(sys.argv[1:]) if sys.platform == "win32" else subprocess.run(sys.argv[1:]).returncode)
