"""Checks that the translated README files stay in step with the English one."""

from __future__ import annotations

import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[1]
README = ROOT / "README.md"
TRANSLATIONS = sorted((ROOT / "docs" / "i18n").glob("README.*.md"))

HEADING_RE = re.compile(r"(?m)^## ")
IMAGE_RE = re.compile(r"!\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")


def _images(path: pathlib.Path) -> list[pathlib.Path]:
    text = path.read_text(encoding="utf-8")
    images = []
    for target in IMAGE_RE.findall(text):
        if target.startswith(("http://", "https://", "data:", "mailto:", "#")):
            images.append(pathlib.Path(target))
            continue
        images.append((path.parent / target.split("#", 1)[0].split("?", 1)[0]).resolve())
    return images


def _heading_count(path: pathlib.Path) -> int:
    return len(HEADING_RE.findall(path.read_text(encoding="utf-8")))


def _intro(path: pathlib.Path) -> str:
    text = path.read_text(encoding="utf-8")
    match = re.search(r"(?m)^## ", text)
    return text[: match.start()] if match else text


def test_translations_exist() -> None:
    expected = {
        "ar",
        "de",
        "es",
        "fr",
        "hi",
        "ja",
        "ko",
        "pt-BR",
        "ru",
        "zh-CN",
    }
    found = {p.name.removeprefix("README.").removesuffix(".md") for p in TRANSLATIONS}
    assert found == expected


def test_translations_have_same_heading_count() -> None:
    english = _heading_count(README)
    for path in TRANSLATIONS:
        assert _heading_count(path) == english, path


def test_translations_have_same_image_links() -> None:
    english = _images(README)
    for path in TRANSLATIONS:
        assert _images(path) == english, path


def test_translations_do_not_call_the_default_dry_run() -> None:
    for path in TRANSLATIONS:
        assert "dry-run" not in _intro(path).lower(), path
