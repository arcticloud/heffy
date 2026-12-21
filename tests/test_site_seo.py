"""SEO and discoverability checks for the static Heffy site.

The build script writes sitemap.xml and robots.txt from the HTML pages that
exist, and every page carries a title, description, canonical URL, Open Graph
and Twitter tags. The home page also carries SoftwareApplication JSON-LD.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "site"
SITE_URL = "https://heffy.dev"
OLD_NAME = "free" + "fall"
SITEMAP_NS = {"s": "http://www.sitemaps.org/schemas/sitemap/0.9"}


def page_files(site_root: Path = SITE) -> list[Path]:
    pages = [site_root / "index.html"]
    src = site_root / "src"
    if src.is_dir():
        pages.extend(sorted(src.glob("*.html")))
    return [page for page in pages if page.is_file()]


def page_url(page: Path, site_root: Path = SITE) -> str:
    relative = page.relative_to(site_root).as_posix()
    if relative == "index.html":
        return SITE_URL + "/"
    return f"{SITE_URL}/{relative}"


def meta_content(text: str, key: str) -> str | None:
    for tag in re.findall(r"<meta\b[^>]*>", text, re.IGNORECASE):
        if re.search(rf'(?:name|property)=["\']{re.escape(key)}["\']', tag, re.IGNORECASE):
            match = re.search(r'content=["\']([^"\']*)["\']', tag, re.IGNORECASE)
            if match:
                return match.group(1)
    return None


def canonical_href(text: str) -> str | None:
    for tag in re.findall(r"<link\b[^>]*>", text, re.IGNORECASE):
        if re.search(r'rel=["\']canonical["\']', tag, re.IGNORECASE):
            match = re.search(r'href=["\']([^"\']+)["\']', tag, re.IGNORECASE)
            if match:
                return match.group(1)
    return None


def page_title(text: str) -> str | None:
    match = re.search(r"<title>\s*(.*?)\s*</title>", text, re.IGNORECASE | re.DOTALL)
    return match.group(1) if match else None


@pytest.fixture(scope="module")
def built_site(tmp_path_factory: pytest.TempPathFactory) -> Path:
    root = tmp_path_factory.mktemp("site")
    site = root / "site"
    shutil.copytree(SITE, site)
    changelog = ROOT / "CHANGELOG.md"
    if changelog.is_file():
        shutil.copy2(changelog, root / "CHANGELOG.md")
    result = subprocess.run(
        [sys.executable, str(site / "build.py")],
        cwd=root,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr or result.stdout
    return site


def test_pages_exist(built_site: Path) -> None:
    assert page_files(built_site), "expected at least site/index.html"


def test_every_page_has_seo_head_tags(built_site: Path) -> None:
    for page in page_files(built_site):
        text = page.read_text(encoding="utf-8")
        title = page_title(text)
        assert title and title.strip(), f"{page}: missing title"
        description = meta_content(text, "description")
        assert description and description.strip(), f"{page}: missing meta description"
        assert canonical_href(text) == page_url(page, built_site), f"{page}: canonical URL mismatch"
        for key in ("og:type", "og:title", "og:description", "og:url", "og:image"):
            assert meta_content(text, key), f"{page}: missing {key}"
        assert meta_content(text, "og:url") == page_url(page, built_site), f"{page}: og:url mismatch"
        og_title = meta_content(text, "og:title")
        og_description = meta_content(text, "og:description")
        og_image = meta_content(text, "og:image")
        assert "docs/assets/heffy-product.png" in og_image, f"{page}: og:image must reuse docs/assets/heffy-product.png"
        for key, expected in (
            ("twitter:card", "summary_large_image"),
            ("twitter:title", og_title),
            ("twitter:description", og_description),
            ("twitter:image", og_image),
        ):
            assert meta_content(text, key) == expected, f"{page}: {key} mismatch"
        robots = (meta_content(text, "robots") or "").lower()
        assert "noindex" not in robots, f"{page}: still asks search engines not to index"


def test_sitemap_lists_every_page(built_site: Path) -> None:
    sitemap = built_site / "sitemap.xml"
    assert sitemap.is_file(), "site/build.py did not write site/sitemap.xml"
    root = ET.fromstring(sitemap.read_text(encoding="utf-8"))
    urls = [element.text for element in root.findall("s:url/s:loc", SITEMAP_NS)]
    expected = [page_url(page, built_site) for page in page_files(built_site)]
    assert sorted(urls) == sorted(expected), f"sitemap URLs {urls} do not match pages {expected}"
    assert len(urls) == len(set(urls)), "sitemap has duplicate URLs"


def test_robots_allows_crawling_and_points_at_the_sitemap(built_site: Path) -> None:
    robots = (built_site / "robots.txt").read_text(encoding="utf-8")
    assert "User-agent: *" in robots
    assert "Allow: /" in robots
    assert "Disallow: /" not in robots
    assert f"Sitemap: {SITE_URL}/sitemap.xml" in robots


def test_headers_do_not_block_search_engines(built_site: Path) -> None:
    headers = (built_site / "_headers").read_text(encoding="utf-8").lower()
    assert "noindex" not in headers


def test_home_page_has_software_application_json_ld(built_site: Path) -> None:
    html = (built_site / "index.html").read_text(encoding="utf-8")
    blocks = re.findall(
        r'<script\s+type=["\']application/ld\+json["\'][^>]*>(.*?)</script>',
        html,
        re.IGNORECASE | re.DOTALL,
    )
    assert blocks, "home page has no JSON-LD block"
    data = [json.loads(block) for block in blocks]
    apps = [item for item in data if item.get("@type") == "SoftwareApplication"]
    assert apps, "home page has no SoftwareApplication JSON-LD"
    app = apps[0]
    assert app.get("name") == "Heffy"
    assert app.get("operatingSystem") == "Windows"
    assert "MIT" in str(app.get("license", "")).upper()
    blob = json.dumps(app).lower()
    for field in ("aggregaterating", "review", "offers", "price"):
        assert field not in blob, f"JSON-LD should not claim {field}"


def test_llms_txt_describes_heffy_and_links_the_public_docs(built_site: Path) -> None:
    text = (built_site / "llms.txt").read_text(encoding="utf-8")
    lowered = text.lower()
    assert "windows" in lowered and "supported" in lowered
    assert "macos" in lowered and "beta" in lowered
    assert "linux" in lowered and "not supported" in lowered
    for link in (
        "https://github.com/arcticloud/heffy/blob/main/README.md",
        "https://github.com/arcticloud/heffy/tree/main/docs/guide",
        "https://github.com/arcticloud/heffy/blob/main/SECURITY.md",
        "https://github.com/arcticloud/heffy/releases",
    ):
        assert link in text, f"llms.txt is missing {link}"


def test_no_old_brand_name_in_site_outputs(built_site: Path) -> None:
    files = [*page_files(built_site), built_site / "llms.txt", built_site / "robots.txt", built_site / "sitemap.xml"]
    for path in files:
        assert OLD_NAME not in path.read_text(encoding="utf-8").lower(), f"{path.name} still uses the old brand name"


def test_committed_site_matches_generator(built_site: Path) -> None:
    generated = [*page_files(built_site), built_site / "sitemap.xml", built_site / "robots.txt"]
    for path in generated:
        relative = path.relative_to(built_site)
        committed = SITE / relative
        assert committed.read_text(encoding="utf-8") == path.read_text(encoding="utf-8"), (
            f"site/{relative.as_posix()} does not match the generator output; run python site/build.py"
        )
