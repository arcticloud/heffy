"""scripts/run_as_user.py: a command started from an administrator terminal has ordinary rights and works normally."""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "run_as_user.py"


def run(code: str) -> subprocess.CompletedProcess:
    command = [sys.executable, str(SCRIPT), sys.executable, "-c", code]
    return subprocess.run(command, capture_output=True, text=True, timeout=60)


def test_the_exit_code_and_the_output_come_back():
    done = run("import sys; print('said'); sys.exit(3)")
    assert (done.returncode, done.stdout.strip()) == (3, "said"), done.stderr


def test_the_command_is_no_administrator_and_starts_programs_of_its_own():
    done = run(
        "import ctypes, subprocess, sys\n"
        "subprocess.run([sys.executable, '-c', 'pass'], check=True)\n"
        "print(int(sys.platform == 'win32' and ctypes.windll.shell32.IsUserAnAdmin()))"
    )
    assert (done.returncode, done.stdout.strip()) == (0, "0"), done.stderr
