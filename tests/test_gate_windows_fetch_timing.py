"""The Windows download-and-run patterns (S1) stay linear on adversarial input.

WINDOWS_FETCH_RUN, WINDOWS_FETCH_PROGRAM and the `open` name check are kept
apart from the deny patterns the Rust gate compiles, so they are swept here,
the way tests/test_gate_backtracking.py sweeps those: every prefix with every
unit, repeated n times and to the 2,000-character `type` cap. A search must
not grow faster than linear and must finish in a few ms at the cap. The sweep
runs in a child process, so a search that never ends fails the test instead
of hanging it."""

import os
import subprocess
import sys
import time

from machine_speed import over

from heffy.safety import gate as g

PREFIXES = [
    "",
    "irm x",
    "irm x |",
    "irm x | ",
    "irm x | % {",
    "powershell",
    "powershell -c ",
    "& ",
    "certutil",
    "regsvr32",
    "rundll32",
    "bitsadmin",
    "msiexec",
    "mshta",
    "curl.exe",
    "iwr x -OutFile a",
    "cmd /c ",
    "new-object net.webclient",
]
UNITS = [
    "irm ",
    "irm",
    "irm x",
    "|",
    "| ",
    "||",
    "| %{",
    "| % {",
    "{",
    "}",
    "(",
    "$(",
    "( ",
    " -a",
    " -",
    "-",
    " ",
    "x",
    ".",
    ".e",
    ".exe",
    "a.ex",
    "certutil ",
    "certutil",
    " /i:",
    "/i:",
    "http",
    "https:",
    "\\\\",
    "\\",
    "url",
    " url.dll",
    "regsvr32 ",
    "rundll32 ",
    "bitsadmin ",
    "/transfer",
    "msiexec ",
    "mshta ",
    "powershell ",
    "pwsh -",
    "pwsh -a b",
    "python ",
    "python -",
    "cmd ",
    "& ",
    ". ",
    "| powershell",
    "| cmd",
    "| iex",
    "new-object ",
    "net.webclient",
    "curl ",
    "iwr x ",
    "^",
    ";",
    "&",
    "\n",
    "a/",
    " $",
    "foreach-object {",
]
CHECKS = {
    "fetch_runs": g.windows_fetch_runs,
    "fetch_program": g.WINDOWS_FETCH_PROGRAM.search,
    "fetch_program_readings": g.windows_fetch_program,
    "opens_shell": g.opens_shell,
}
SIZES = (10, 20, 40, 80)
CAP = 2000
FLOOR_MS = 0.5
MAX_RATIO = 3.0
CAP_MS = 10.0
TRIES = (5, 15, 31)
TIMEOUT_S = 600


def _ms(check, text: str, runs: int) -> float:
    best = float("inf")
    for _ in range(runs):
        start = time.perf_counter()
        check(text)
        best = min(best, time.perf_counter() - start)
    return best * 1000


def _grows(check, small: str, big: str) -> bool:
    for runs in TRIES:
        s, b = _ms(check, small, runs), _ms(check, big, runs)
        if not (b > FLOOR_MS and b > MAX_RATIO * max(s, FLOOR_MS / 2)):
            return False
    return True


def _sweep() -> list[str]:
    slow = []
    for prefix in PREFIXES:
        for unit in UNITS:
            for name, check in CHECKS.items():
                label = f"{name} {prefix!a} + {unit!a}"
                small, big = prefix + unit * SIZES[-2], prefix + unit * SIZES[-1]
                cap = prefix + unit * max(1, (CAP - len(prefix)) // len(unit))
                half = prefix + unit * max(1, (CAP // 2 - len(prefix)) // len(unit))
                pairs = [(small, big)]
                if bool(check(half)) == bool(check(cap)):
                    pairs.append((half, cap))
                if any(_grows(check, a, b) for a, b in pairs):
                    slow.append(f"{label}: grows faster than linear")
                if all(over(_ms(check, cap, runs), CAP_MS) for runs in TRIES):
                    slow.append(f"{label}: over {CAP_MS} ms at the cap")
    return slow


def test_the_windows_fetch_patterns_stay_linear():
    child = subprocess.run(
        [sys.executable, __file__],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env={**os.environ, "PYTHONIOENCODING": "utf-8"},
        timeout=TIMEOUT_S,
    )
    assert child.returncode == 0, child.stdout + child.stderr
    assert child.stdout.strip().endswith("done"), child.stdout + child.stderr
    slow = [line for line in child.stdout.splitlines() if line.startswith("slow ")]
    assert not slow, slow


def test_the_longest_inputs_found_stay_fast():
    # Worst inputs found while writing the patterns: open pipes and scopes
    # that never close, one start per few characters.
    for text in (
        "irm x | % {" + "& " * 1000,
        "irm x " + "| " * 1000,
        ("powershell -a" * 200)[:2000],
        ("certutil " * 250)[:2000],
        ("irm " * 500)[:2000],
        ("iwr x -OutFile a" + ".e" * 1000)[:2000],
    ):
        for check in CHECKS.values():
            assert not over(_ms(check, text, 5), CAP_MS), (check, text[:40])


# S1 review, F11: two inputs grew four times per doubling, found at 4,000 and
# 6,000 characters (a Return checks the whole typed line, up to about 6,000).
LONG_UNITS = [
    "net.webclient).downloada ",
    "/cmd ",
    "-cmd ",
    "[net.webclient]::new().downloads ",
    "net.http.httpclient ",
    "python -c urlopen ",
    "node fetch ",
    "rundll32 ",
    "certutil ",
    "`",
    "'a'+'b'",
    '""',
    "| wsl ",
    "| py ",
]


def _within(check, small: str, big: str) -> bool:
    """Twice the input costs at most MAX_RATIO times as much and stays
    under 4 * CAP_MS, on at least one of the TRIES (a busy machine slows a
    single run, not every run)."""
    for runs in TRIES:
        s, b = _ms(check, small, runs), _ms(check, big, runs)
        if not over(b, 4 * CAP_MS) and b <= MAX_RATIO * max(s, FLOOR_MS):
            return True
    return False


def test_the_review_inputs_stay_linear_up_to_six_thousand_characters():
    for unit in LONG_UNITS:
        for check in CHECKS.values():
            small = (unit * (3000 // len(unit) + 1))[:3000]
            big = (unit * (6000 // len(unit) + 1))[:6000]
            assert _within(check, small, big), (unit, check)


if __name__ == "__main__":
    for line in _sweep():
        print("slow " + line, flush=True)
    print("done", flush=True)


# S1 review, F11: the old deny pattern grew four times per doubling on a
# shell's name inside a switch (`-cmd -cmd ...`, 260 ms at 6,000 characters),
# and the deobfuscated readings (windows_readings) run it up to four times.
DENY_UNITS = ["-cmd ", "/cmd ", "cmd -c ", "-powershell ", "a`b '' -cmd ^", "%comspec% /a "]


def _deny(text: str) -> bool:
    return any(g.windows_deny(t) for t in g.windows_readings(text))


def test_the_windows_deny_check_stays_linear_up_to_six_thousand_characters():
    for unit in DENY_UNITS:
        for prefix in ("", "powershell ", "cmd "):
            small = prefix + (unit * (3000 // len(unit) + 1))[:3000]
            big = prefix + (unit * (6000 // len(unit) + 1))[:6000]
            assert _within(_deny, small, big), (prefix, unit)
