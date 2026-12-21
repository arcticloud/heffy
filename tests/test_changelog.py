"""CHANGELOG.md keeps the Keep a Changelog shape and names What The Person Sees.

The release notes script must print exactly one version's section. These tests
read text only, so they can run with --noconftest while the integration
baseline still has its unrelated collection blockers.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
CHANGELOG = ROOT / "CHANGELOG.md"
SCRIPT = ROOT / "scripts" / "release_notes.py"
OLD_NAME = "free" + "fall"

HEADING = re.compile(r"^## \[(?P<version>[^\]]+)\](?: - (?P<date>\d{4}-\d{2}-\d{2}))?\s*$", re.MULTILINE)
SECTION_END = re.compile(r"^(?=## |\[[^\]]+\]:)", re.MULTILINE)


def parse() -> dict[str, tuple[str | None, str]]:
    text = CHANGELOG.read_text(encoding="utf-8")
    matches = list(HEADING.finditer(text))
    out: dict[str, tuple[str | None, str]] = {}
    for index, match in enumerate(matches):
        limit = matches[index + 1].start() if index + 1 < len(matches) else len(text)
        chunk = text[match.start() : limit]
        end = SECTION_END.search(chunk, match.end() - match.start())
        if end:
            chunk = chunk[: end.start()]
        out[match.group("version")] = (match.group("date"), chunk.strip())
    return out


def test_changelog_has_the_keep_a_changelog_opening_and_unreleased_first() -> None:
    text = CHANGELOG.read_text(encoding="utf-8")
    assert text.startswith("# Changelog\n")
    assert "Keep a Changelog" in text
    versions = [m.group("version") for m in HEADING.finditer(text)]
    assert versions[0] == "Unreleased", versions
    assert len(versions) == len(set(versions)), "each version appears once"


def test_every_released_version_has_a_date_and_release_sections() -> None:
    found = parse()
    released = {v: value for v, value in found.items() if v != "Unreleased"}
    assert {"0.2.5", "0.2.4", "0.2.3", "0.2.0", "0.1.0"} <= set(released)
    for version, (date, body) in released.items():
        assert date and re.fullmatch(r"\d{4}-\d{2}-\d{2}", date), f"{version}: missing date"
        assert any(line.startswith("### ") for line in body.splitlines()), f"{version}: no Keep a Changelog subsections"
        bullets = [line for line in body.splitlines() if line.startswith("- ")]
        assert bullets, f"{version}: no entries"
        for bullet in bullets:
            sentence = bullet[2:].strip()
            assert sentence.endswith("."), f"{version}: entry is not a full sentence: {bullet}"
            assert sentence[0].isupper() or sentence[0].isdigit(), f"{version}: entry starts oddly: {bullet}"
            assert "—" not in sentence, f"{version}: em dash in: {bullet}"
            assert OLD_NAME not in sentence.lower(), f"{version}: old brand name in: {bullet}"


def test_changelog_has_no_old_brand_name_anywhere() -> None:
    assert OLD_NAME not in CHANGELOG.read_text(encoding="utf-8").lower()


def run_notes(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=30,
    )


@pytest.mark.parametrize("version", ["0.2.5", "0.2.4", "0.2.3", "0.2.0", "0.1.0", "Unreleased"])
def test_release_notes_script_prints_the_right_section(version: str) -> None:
    result = run_notes(version)
    assert result.returncode == 0, result.stderr
    expected = parse()[version][1]
    assert result.stdout.strip() == expected


def test_release_notes_script_accepts_a_v_tag() -> None:
    plain = run_notes("0.2.5")
    tagged = run_notes("v0.2.5")
    assert tagged.returncode == 0, tagged.stderr
    assert tagged.stdout == plain.stdout
    assert "## [0.2.5] - 2026-12-19" in tagged.stdout
    assert "## [0.2.4]" not in tagged.stdout


def test_release_notes_script_reports_an_unknown_version() -> None:
    result = run_notes("9.9.9")
    assert result.returncode != 0
    assert "9.9.9" in result.stderr
    assert result.stdout == ""
