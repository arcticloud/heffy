"""Exercise the MSI staging step without a toolchain or downloads."""

import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest
from msi_cargo_fixture import cargo_messages

SCRIPT = Path("clients/windows/packaging/build-msi.ps1")


@pytest.mark.skipif(sys.platform != "win32", reason="tests the Windows PowerShell MSI build script")
@pytest.mark.parametrize("checkout", ["plain", "build[2026]"])
def test_msi_uses_literal_checkout_paths(tmp_path, checkout):
    root = tmp_path / checkout
    script = root / SCRIPT
    script.parent.mkdir(parents=True)
    shutil.copyfile(Path(__file__).resolve().parents[1] / SCRIPT, script)
    stage = script.parent / "out/stage"
    stale = stage / "stale.txt"

    command = r"""
    $ErrorActionPreference = 'Stop'
    function cargo {
        $global:LASTEXITCODE = 0
        Get-Content -LiteralPath $env:CARGO_MESSAGES
    }
    function Invoke-WebRequest { throw 'stopped before download' }
    $script = Join-Path $env:CHECKOUT 'clients\windows\packaging\build-msi.ps1'
    # Let the first pass create the private output directory. The second
    # must remove the stale staging file even under a bracketed checkout.
    foreach ($pass in 1, 2) {
        try {
            & $script -PythonSha256 ('0' * 64)
            throw 'expected to stop before download'
        } catch {
            if ($_.Exception.Message -ne 'stopped before download') { throw }
        }
        if ($pass -eq 1) { [IO.File]::WriteAllText($env:STALE, 'stale') }
    }
    exit 0
    """
    subprocess.run(
        [shutil.which("pwsh") or "powershell.exe", "-NoProfile", "-NonInteractive", "-Command", command],
        cwd=tmp_path,
        env={**os.environ, "CHECKOUT": str(root), "CARGO_MESSAGES": str(cargo_messages(root)), "STALE": str(stale)},
        check=True,
        timeout=30,
    )
    assert not stale.exists()
    # The client is installed under Heffy's name, next to the app.
    for name in ("heffy-cli.exe", "heffy.exe"):
        assert (stage / "bin" / name).read_bytes() == b"fixture"
