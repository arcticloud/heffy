"""The website states the current release facts: what runs where, and which
release is the newest.

AI answers quote these pages, so a page that names a platform Heffy does not
support, or an old release as the newest, gets repeated as fact. Heffy's site
lives in site/ (built from site/src by site/build.py) with llms.txt beside it.
"""

from __future__ import annotations

import re
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "site"
VERSION = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))["project"]["version"]

# Phrases that would tell a reader the wrong platform matrix (llms.txt says
# Windows is supported, macOS is a beta, Linux is not supported yet) or name
# an old release as the newest.
STALE = [
    "Heffy runs on macOS today",
    "Heffy runs on macOS 14 or later, and Windows",
    "Linux: supported",
    "macOS: supported",
    "Linux is supported",
    "macOS is out of beta",
    f"the newest release is {VERSION.rsplit('.', 1)[0]}.4",
]


def pages() -> list[Path]:
    return sorted((SITE / "src").rglob("*.html")) + [SITE / "llms.txt"]


def test_no_page_repeats_the_wrong_platform_or_release():
    found = [
        f"{p.relative_to(SITE)}: {phrase}"
        for p in pages()
        for phrase in STALE
        if phrase in p.read_text(encoding="utf-8")
    ]
    assert found == []


def test_the_changelog_names_the_tree_version_as_the_newest_release():
    """A page that names an old release as the newest gets quoted as fact."""
    text = (SITE / "src" / "changelog.html").read_text(encoding="utf-8")
    newest = re.search(r"<h3>\[(\d+\.\d+\.\d+)\] - (\d{4}-\d{2}-\d{2})</h3>", text)
    assert newest and newest.group(1) == VERSION, f"{newest and newest.group(1)} != tree version {VERSION}"
    assert newest.group(2), "the release is dated"
    assert f"releases/tag/v{VERSION}" in text, "the changelog links the release"


def test_llms_txt_states_the_platform_matrix():
    text = (SITE / "llms.txt").read_text(encoding="utf-8")
    platforms = text.split("## Platforms", 1)[1].split("##", 1)[0]
    assert "Windows 10 and Windows 11" in platforms and "supported" in platforms
    assert "macOS: beta" in platforms, "macOS is a beta, no more is claimed"
    assert "Linux: not supported yet" in platforms, "Linux is said so plainly"
