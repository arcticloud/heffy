"""One version for a release: scripts/ci/release_version.py (release.yml) and
the same check in build-msi.ps1 refuse a tag, a -Version or a tree whose
versions differ, so an installed Heffy never calls itself older than it is."""

from __future__ import annotations

import importlib.util
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("release_version", ROOT / "scripts" / "ci" / "release_version.py")
rv = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rv)

MSI_SCRIPT = ROOT / "clients/windows/packaging/build-msi.ps1"
RELEASE_YML = ROOT / ".github/workflows/release.yml"
PS = shutil.which("pwsh") or shutil.which("powershell.exe")


def tree(tmp_path: Path, cargo: str, py: str, init: str) -> Path:
    (tmp_path / "clients").mkdir(parents=True)
    (tmp_path / "src" / "heffy").mkdir(parents=True)
    (tmp_path / "clients" / "Cargo.toml").write_text(
        f'[workspace]\nmembers = ["a"]\n\n[workspace.package]\nedition = "2024"\nversion = "{cargo}"\n\n'
        '[workspace.dependencies]\nserde = { version = "1.0.0" }\n'
    )
    (tmp_path / "pyproject.toml").write_text(
        f'[build-system]\nrequires = ["x"]\n\n[project]\nname = "heffy"\nversion = "{py}"\n'
        'dependencies = ["cryptography==51.0.1"]\n'
    )
    (tmp_path / "src" / "heffy" / "__init__.py").write_text(f'"""x"""\n\n__version__ = "{init}"\n')
    return tmp_path


def test_this_tree_has_one_version():
    found = rv.tree_versions()
    assert len(set(found.values())) == 1, found
    assert rv.problems(None) == []
    v = next(iter(found.values()))
    assert rv.problems(f"v{v}") == [] and rv.problems(v) == []


def test_a_tag_that_is_not_the_tree_version_is_refused():
    v = next(iter(rv.tree_versions().values()))
    major, minor, patch = v.split(".")
    bad = rv.problems(f"v{major}.{minor}.{int(patch) + 1}")
    assert bad and "raise clients/Cargo.toml, pyproject.toml and src/heffy/__init__.py together" in bad[0]


def test_versions_that_differ_are_refused(tmp_path):
    root = tree(tmp_path, "0.3.0", "0.3.0", "0.2.0")
    bad = rv.problems("v0.3.0", root)
    assert bad == ["the versions differ: clients/Cargo.toml 0.3.0, pyproject.toml 0.3.0, src/heffy/__init__.py 0.2.0"]
    assert rv.problems(None, tree(tmp_path / "b", "0.3", "0.3", "0.3"))[0] == "'0.3' is not MAJOR.MINOR.PATCH"


def test_release_yml_checks_the_tag_before_the_msi_and_the_draft():
    text = RELEASE_YML.read_text(encoding="utf-8")
    msi = text[text.index("  msi:") : text.index("  release:")]
    draft = text[text.index("  release:") :]
    for job in (msi, draft):
        assert "scripts/ci/release_version.py" in job
    assert msi.index("scripts/ci/release_version.py") < msi.index("build-msi.ps1 -HostPython")


def block() -> str:
    text = MSI_SCRIPT.read_text(encoding="utf-8")
    m = re.search(r"^# >>> version.*?^# <<< version$", text, re.S | re.M)
    assert m, "the version block markers are gone from build-msi.ps1"
    return m.group(0)


def test_build_msi_checks_the_version_before_it_builds_anything():
    text = MSI_SCRIPT.read_text(encoding="utf-8")
    assert '[string] $Version = "",' in text, "no second copy of the version in the script"
    assert text.index("$Version = Get-ReleaseVersion $Root $Version") < text.index("Protect-OutDir $Out\n")


@pytest.mark.skipif(sys.platform != "win32" or not PS, reason="needs PowerShell")
@pytest.mark.parametrize(
    ("versions", "given", "want"),
    [
        (("0.3.0", "0.3.0", "0.3.0"), "", "0.3.0"),
        (("0.3.0", "0.3.0", "0.3.0"), "0.3.0", "0.3.0"),
        (("0.3.0", "0.3.0", "0.3.0"), "0.4.0", "-Version 0.4.0 is not the version in the tree (0.3.0)"),
        (("0.3.0", "0.2.0", "0.3.0"), "0.3.0", "the versions differ"),
        (("0.3", "0.3", "0.3"), "", "is not MAJOR.MINOR.PATCH"),
    ],
)
def test_the_msi_build_reads_the_same_version(tmp_path, versions, given, want):
    root = tree(tmp_path / "t", *versions)
    lib = tmp_path / "version-block.ps1"
    lib.write_text(block(), encoding="utf-8")
    script = tmp_path / "go.ps1"
    script.write_text(
        "$ErrorActionPreference = 'Stop'\nSet-StrictMode -Version Latest\n. $env:LIB\n"
        "try { Write-Output (Get-ReleaseVersion $env:ROOT $env:GIVEN) } catch { Write-Output ('ERR ' + $_.Exception.Message) }\n",
        encoding="utf-8",
    )
    r = subprocess.run(
        [PS, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(script)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env={**os.environ, "LIB": str(lib), "ROOT": str(root), "GIVEN": given},
        timeout=60,
    )
    out = r.stdout.strip()
    if want.startswith("0."):
        assert out == want, r.stderr
    else:
        assert out.startswith("ERR") and want in out, out
