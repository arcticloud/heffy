"""Checks for the site pages added for launch: download, FAQ and changelog."""

from __future__ import annotations

import html
import importlib.util
import re
import shutil
import subprocess
import sys
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "site"
SRC = SITE / "src"
DOWNLOAD = SRC / "download.html"
FAQ = SRC / "faq.html"
CHANGELOG = SRC / "changelog.html"
GUIDE_FAQ = ROOT / "docs" / "guide" / "faq.md"
OLD_NAME = "free" + "fall"


def html_text(path: Path) -> str:
    raw = path.read_text(encoding="utf-8")
    raw = re.sub(r"<(script|style)[^>]*>.*?</\1>", " ", raw, flags=re.S | re.I)
    text = re.sub(r"<[^>]+>", " ", raw)
    return re.sub(r"\s+", " ", html.unescape(text)).strip()


def load_build_module():
    spec = importlib.util.spec_from_file_location("site_build", SITE / "build.py")
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_site_build_runs_and_pages_exist(tmp_path: Path) -> None:
    site = tmp_path / "site"
    shutil.copytree(SITE, site)
    changelog = ROOT / "CHANGELOG.md"
    if changelog.is_file():
        shutil.copy2(changelog, tmp_path / "CHANGELOG.md")
    result = subprocess.run([sys.executable, str(site / "build.py")], cwd=tmp_path, capture_output=True, text=True)
    assert result.returncode == 0, result.stderr
    assert OLD_NAME not in result.stdout.lower()
    for page in (site / "index.html", site / "src/download.html", site / "src/faq.html", site / "src/changelog.html"):
        assert page.is_file(), page.relative_to(tmp_path)


def test_every_internal_link_resolves() -> None:
    attr_re = re.compile(r"(?:href|src)=\"([^\"]+)\"", re.I)
    pages = sorted(SITE.rglob("*.html"))
    assert pages
    missing: list[str] = []
    for page in pages:
        for match in attr_re.finditer(page.read_text(encoding="utf-8")):
            raw = match.group(1).strip()
            if not raw or raw.startswith(("http://", "https://", "mailto:", "data:", "javascript:")):
                continue
            clean = unquote(raw.split("#", 1)[0].split("?", 1)[0])
            if not clean or clean.startswith("/"):
                continue
            target = (page.parent / clean).resolve()
            if not target.exists():
                # C9 adds site/src/privacy.html; skip that link only while the page is absent.
                if clean == "privacy.html" and not (SRC / "privacy.html").exists():
                    continue
                missing.append(f"{page.relative_to(ROOT)} -> {raw}")
    assert not missing, missing


def test_new_pages_are_linked_from_the_header_and_footer() -> None:
    index = (SITE / "index.html").read_text(encoding="utf-8")
    assert "src/download.html" in index
    assert "src/faq.html" in index
    assert "src/changelog.html" in index
    for page in (DOWNLOAD, FAQ, CHANGELOG):
        text = page.read_text(encoding="utf-8")
        header = text[text.index("<header") : text.index("</header>")]
        footer = text[text.rindex("<footer") : text.index("</footer>", text.rindex("<footer"))]
        for target in ("download.html", "faq.html", "changelog.html"):
            assert target in header, (page.name, target)
            assert target in footer, (page.name, target)


def test_download_page_points_at_the_latest_release_asset() -> None:
    text = DOWNLOAD.read_text(encoding="utf-8")
    assert "https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi" in text
    assert "https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS" in text
    assert "Windows 10 or Windows 11 on a 64-bit PC" in text
    assert "SmartScreen" in text
    assert "macOS beta is coming soon" in text
    assert "linux" not in text.lower()
    assert "—" not in text


def test_faq_page_has_the_same_questions_as_the_guide() -> None:
    assert GUIDE_FAQ.is_file()
    questions = [
        line[3:].strip() for line in GUIDE_FAQ.read_text(encoding="utf-8").splitlines() if line.startswith("## ")
    ]
    assert questions
    page = html_text(FAQ)
    for question in questions:
        assert question in page, question
    assert "—" not in FAQ.read_text(encoding="utf-8")


def test_changelog_is_built_from_the_markdown_when_present(tmp_path: Path) -> None:
    build = load_build_module()
    markdown = tmp_path / "CHANGELOG.md"
    output = tmp_path / "changelog.html"
    markdown.write_text(
        "# Changelog\n\n## 0.2.5\n\n- Added **download** page.\n- See [notes](https://example.com/notes).\n\n"
        "Use `heffy --help`.\n",
        encoding="utf-8",
    )
    build.CHANGELOG_MD = markdown
    build.CHANGELOG_HTML = output
    assert build.build_changelog() == "CHANGELOG.md"
    page = output.read_text(encoding="utf-8")
    assert "<h2>Changelog</h2>" in page
    assert "<h3>0.2.5</h3>" in page
    assert "<strong>download</strong>" in page
    assert '<a href="https://example.com/notes">notes</a>' in page
    assert "<code>heffy --help</code>" in page


def test_changelog_falls_back_to_github_releases(tmp_path: Path) -> None:
    build = load_build_module()
    build.CHANGELOG_MD = tmp_path / "missing.md"
    build.CHANGELOG_HTML = tmp_path / "changelog.html"
    build.build_changelog()
    page = build.CHANGELOG_HTML.read_text(encoding="utf-8")
    assert "https://github.com/arcticloud/heffy/releases" in page
    assert "GitHub Releases" in page


def test_new_site_files_do_not_mention_the_old_name() -> None:
    for page in (DOWNLOAD, FAQ, CHANGELOG, SITE / "build.py", Path(__file__)):
        assert OLD_NAME not in page.read_text(encoding="utf-8").lower(), page.name
