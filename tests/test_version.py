"""One version for a release: every copy matches pyproject.toml, and the Release
workflow refuses a tag that does not. A copy that lags makes a release that
reports the wrong version (heffy --version, the MSI, the Mac updater)."""

from __future__ import annotations

import plistlib
import re
import tomllib
from pathlib import Path

import pytest

import heffy

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))["project"]["version"]


def test_the_version_is_a_release_version():
    assert re.fullmatch(r"\d+\.\d+\.\d+", VERSION), VERSION


def test_the_package_reports_it():
    assert heffy.__version__ == VERSION


def test_the_client_crates_and_their_lock_entries_carry_it():
    cargo = tomllib.loads((ROOT / "clients" / "Cargo.toml").read_text(encoding="utf-8"))
    assert cargo["workspace"]["package"]["version"] == VERSION
    lock = tomllib.loads((ROOT / "clients" / "Cargo.lock").read_text(encoding="utf-8"))
    ours = {p["name"]: p["version"] for p in lock["package"] if p["name"].startswith("heffy-") and "source" not in p}
    assert ours, "no workspace crates in Cargo.lock"
    assert {name: VERSION for name in ours} == ours


def test_the_mac_app_carries_it():
    plist = ROOT / "app" / "Resources" / "Heffy-Info.plist"
    if not plist.exists():
        pytest.skip("no Mac app in this tree")
    assert plistlib.loads(plist.read_bytes())["CFBundleShortVersionString"] == VERSION


def test_the_mac_app_shows_it_in_settings():
    swift = ROOT / "app" / "Sources" / "HeffyCore" / "Protocol.swift"
    if not swift.exists():
        pytest.skip("no Mac app in this tree")
    text = swift.read_text(encoding="utf-8")
    assert re.findall(r'public static let version = "([^"]+)"', text) == [VERSION]
    # The hello's client name carries MAJOR.MINOR only.
    major_minor = ".".join(VERSION.split(".")[:2])
    assert re.findall(r'public static let clientName = "Heffy\.app/([^"]+)"', text) == [major_minor]


def test_the_msi_build_defaults_to_it():
    """Heffy's MSI takes the tree's version (Get-ReleaseVersion reads
    pyproject.toml, clients/Cargo.toml and src/heffy/__init__.py, which must
    agree), and an explicit -Version must match it (the release tag)."""
    script = (ROOT / "clients" / "windows" / "packaging" / "build-msi.ps1").read_text(encoding="utf-8")
    assert '[string] $Version = "",' in script, "no hardcoded version: the default is the tree's"
    assert "$Version = Get-ReleaseVersion $Root $Version" in script
    for tree_file in ("'clients/Cargo.toml'", "'pyproject.toml'", "'src/heffy/__init__.py'"):
        assert tree_file in script, tree_file
    assert 'throw "-Version $Given is not the version in the tree' in script


def test_the_msi_check_example_names_it():
    script = (ROOT / "clients" / "windows" / "packaging" / "check-msi.ps1").read_text(encoding="utf-8")
    assert re.findall(r"out/Heffy-(\d+\.\d+\.\d+)-x64\.msi", script) == [VERSION]


def test_the_release_workflow_refuses_a_tag_for_another_version():
    """Heffy's release workflow checks the tag against the tree in the msi job
    and again in the draft-release job, so a tag that is not the tree's version
    can build but can never reach a published release."""
    text = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
    for job in ("msi", "release"):
        m = re.search(rf"(?ms)^  {job}:\n(.*?)(?=^  [\w-]+:\n|\Z)", text)
        assert m, f"no {job} job in release.yml"
        body = m.group(1)
        assert "release_version.py" in body and "TAG" in body, job
    # The draft-release job needs every build job, so its check gates publishing.
    m = re.search(r"(?ms)^  release:\n(.*?)(?=^  [\w-]+:\n|\Z)", text)
    assert "needs: [dmg, appimage, msi]" in m.group(1)
