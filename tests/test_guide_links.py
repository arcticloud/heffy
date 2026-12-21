"""Checks for the user guide in docs/guide.

Every relative link in the guide must resolve, and every quoted button name in
the guide must exist in the Windows app's UI files.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
GUIDE = ROOT / "docs" / "guide"
UI_FILES = (
    ROOT / "clients" / "windows-app" / "ui" / "index.html",
    ROOT / "clients" / "windows-app" / "ui" / "app.js",
)

REQUIRED_PAGES = (
    "getting-started.md",
    "what-heffy-can-do.md",
    "safety.md",
    "troubleshooting.md",
    "faq.md",
)

LINK = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
QUOTED = re.compile(r'"([^"\n]+)"')
FENCE = re.compile(r"```.*?```", re.DOTALL)

EXTERNAL_PREFIXES = ("http://", "https://", "mailto:", "#")


def pages() -> list[Path]:
    return sorted(GUIDE.glob("*.md"))


def test_required_guide_pages_exist() -> None:
    missing = [name for name in REQUIRED_PAGES if not (GUIDE / name).is_file()]
    assert not missing, f"missing guide pages: {', '.join(missing)}"


def test_every_relative_link_resolves() -> None:
    assert GUIDE.is_dir(), "docs/guide is missing"
    for page in pages():
        text = page.read_text(encoding="utf-8")
        for target in LINK.findall(text):
            if target.startswith(EXTERNAL_PREFIXES):
                continue
            path_part = target.split("#", 1)[0]
            if not path_part:
                continue
            destination = (page.parent / path_part).resolve()
            assert destination.exists(), f"{page.name}: link {target!r} resolves to {destination}, which is missing"


def test_quoted_button_names_exist_in_the_windows_ui() -> None:
    ui = "\n".join(path.read_text(encoding="utf-8") for path in UI_FILES)
    assert pages(), "docs/guide has no pages to check"
    quoted = 0
    for page in pages():
        text = FENCE.sub("", page.read_text(encoding="utf-8"))
        for name in QUOTED.findall(text):
            quoted += 1
            assert name in ui, f"{page.name}: quoted button name {name!r} is not in index.html or app.js"
    assert quoted >= 20, f"expected the guide to quote button names, found only {quoted}"
