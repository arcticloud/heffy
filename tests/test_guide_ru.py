"""Checks for the Russian user guide in docs/guide/ru.

The Russian guide has the same five pages and the same number of ## headings
as the English guide. Every relative link resolves, links to guide pages stay
inside the Russian folder, and no paragraph is Latin-only once code and quoted
button names are removed.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
GUIDE = ROOT / "docs" / "guide"
RU = GUIDE / "ru"

PAGES = (
    "getting-started.md",
    "what-heffy-can-do.md",
    "safety.md",
    "troubleshooting.md",
    "faq.md",
)
GUIDE_PAGE_NAMES = set(PAGES)
LINK = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
FENCE = re.compile(r"```.*?```", re.DOTALL)
CYRILLIC = re.compile(r"[\u0400-\u04ff]")
LATIN = re.compile(r"[A-Za-z]")
INLINE_CODE = re.compile(r"`[^`\n]*`")
QUOTED = re.compile(r'"[^"\n]*"|«[^»\n]*»')
BOLD = re.compile(r"\*\*([^*\n]+)\*\*")
LINK_URL = re.compile(r"\]\([^)\s]+(?:\s+\"[^\"]*\")?\)")
EXTERNAL_PREFIXES = ("http://", "https://", "mailto:", "#")


def russian_pages() -> list[Path]:
    return sorted(RU.glob("*.md"))


def heading_levels(text: str) -> list[int]:
    return [len(line) - len(line.lstrip("#")) for line in text.splitlines() if re.match(r"^#{1,6} ", line)]


def test_same_files_and_heading_structure_as_english_guide() -> None:
    assert {path.name for path in russian_pages()} == set(PAGES)
    for name in PAGES:
        english = (GUIDE / name).read_text(encoding="utf-8")
        russian = (RU / name).read_text(encoding="utf-8")
        assert heading_levels(russian) == heading_levels(english), name

        english_h2 = sum(1 for line in english.splitlines() if line.startswith("## "))
        russian_h2 = sum(1 for line in russian.splitlines() if line.startswith("## "))
        assert russian_h2 == english_h2, name


def test_every_relative_link_resolves_and_stays_russian_for_guide_pages() -> None:
    for page in russian_pages():
        text = page.read_text(encoding="utf-8")
        for target in LINK.findall(text):
            if target.startswith(EXTERNAL_PREFIXES):
                continue
            path_part = target.split("#", 1)[0]
            if not path_part:
                continue
            destination = (page.parent / path_part).resolve()
            assert destination.exists(), f"{page.name}: link {target!r} resolves to {destination}, which is missing"
            if destination.name in GUIDE_PAGE_NAMES:
                assert destination.parent == RU.resolve(), (
                    f"{page.name}: guide link {target!r} leaves the Russian folder"
                )


def blocks_after_code_removal(text: str) -> list[str]:
    without_fences = FENCE.sub("\n\n", text)
    blocks: list[str] = []
    current: list[str] = []
    for line in without_fences.splitlines():
        if line.strip():
            current.append(line.strip())
        elif current:
            blocks.append("\n".join(current))
            current = []
    if current:
        blocks.append("\n".join(current))
    return blocks


def test_no_latin_only_paragraphs_except_code_and_button_names() -> None:
    for page in russian_pages():
        text = page.read_text(encoding="utf-8")
        for block in blocks_after_code_removal(text):
            # Ignore Markdown table separator lines if one is ever added.
            if set(block.replace("|", "").replace("-", "").replace(":", "").strip()) == set():
                continue
            cleaned = INLINE_CODE.sub("", block)
            cleaned = QUOTED.sub("", cleaned)
            cleaned = BOLD.sub("", cleaned)
            cleaned = LINK_URL.sub("]", cleaned)
            cleaned = re.sub(r"https?://\S+", "", cleaned)
            if LATIN.search(cleaned):
                assert CYRILLIC.search(cleaned), f"{page.name}: Latin-only block: {block[:120]!r}"
