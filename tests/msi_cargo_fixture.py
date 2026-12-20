"""Cargo's two bin artifacts and app resources for offline staging tests."""

import json
import shutil
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
# build-msi.ps1 reads the release version from these before it builds.
VERSION_FILES = ("clients/Cargo.toml", "pyproject.toml", "src/heffy/__init__.py")
BUILD_SCRIPT = Path("clients/windows/packaging/build-msi.ps1")

# PowerShell on Unix keeps the backslash in Join-Path results, so join the
# copied script's paths with '/'. Outside Windows the output folder is created
# without the ACL check: PowerShell there has no WindowsIdentity or Get-Acl.
UNIX_JOIN_PATH = r"""function Join-Path {
  param([string] $Path, [string] $ChildPath)
  [IO.Path]::Combine($Path.Replace('\', '/'), $ChildPath.Replace('\', '/'))
}
"""


def copy_build_script(root: Path) -> Path:
    """Copies the MSI build script into the test checkout `root`."""
    script = root / BUILD_SCRIPT
    script.parent.mkdir(parents=True)
    source = REPO / BUILD_SCRIPT
    if sys.platform == "win32":
        shutil.copyfile(source, script)
        return script
    text = source.read_text(encoding="utf-8")
    acl_call = "Protect-OutDir $Out\n"
    strict_mode = "Set-StrictMode -Version Latest\n"
    assert text.count(acl_call) == 1 and text.count(strict_mode) == 1
    text = text.replace(acl_call, "New-Item -ItemType Directory -Force -Path $Out | Out-Null\n")
    text = text.replace(strict_mode, strict_mode + UNIX_JOIN_PATH)
    script.write_text(text, encoding="utf-8")
    return script


def cargo_messages(root: Path) -> Path:
    """Also copies the files that carry the version into the checkout `root`."""
    for name in VERSION_FILES:
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(REPO / name, root / name)
    out = root / "clients/target/release"
    out.mkdir(parents=True)
    messages = []
    for name in ("heffy-windows", "heffy"):
        exe = out / f"{name}.exe"
        exe.write_bytes(b"fixture")
        messages.append(
            {
                "reason": "compiler-artifact",
                "target": {"name": name, "kind": ["bin"]},
                "executable": str(exe),
                "package_id": name,
            }
        )
    for name in ("heffy.ico", "heffy-app.res"):
        (out / name).write_bytes(b"fixture")
    messages.append({"reason": "build-script-executed", "package_id": "heffy", "out_dir": str(out)})
    log = root / "cargo.jsonl"
    log.write_text("".join(json.dumps(m) + "\n" for m in messages), encoding="ascii")
    return log
