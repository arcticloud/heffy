"""Builds the generated site pages and checks the committed ones.

site/src/changelog.html is generated from CHANGELOG.md when that file exists,
and falls back to a link to GitHub Releases when it does not. The other pages
are committed as they are.
"""

from __future__ import annotations

import html
import pathlib
import re

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
SRC = HERE / "src"
CHANGELOG_MD = ROOT / "CHANGELOG.md"
CHANGELOG_HTML = SRC / "changelog.html"
RELEASES_URL = "https://github.com/arcticloud/heffy/releases"

PAGE_HEAD = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<meta name="description" content="{description}">
<meta name="robots" content="noindex">
<meta name="theme-color" content="#0E0F12">
<link rel="icon" href="../assets/img/favicon.png" type="image/png">
<link rel="apple-touch-icon" href="../assets/img/favicon-180.png">
<link rel="preload" href="../assets/fonts/funnel-display.woff2" as="font" type="font/woff2" crossorigin>
<link rel="preload" href="../assets/fonts/funnel-sans.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="../assets/style.css">
</head>
<body>
<a class="skip" href="#main">Skip to content</a>

<header class="nav" id="nav">
  <div class="wrap nav-in">
    <a class="mark" href="../index.html" aria-label="Heffy home"><img class="mark-ic" src="../assets/img/favicon-180.png" alt="" width="34" height="34">Heffy</a>
    <nav class="nav-links" id="navlinks" aria-label="Sections">
      <a href="../index.html">Home</a>
      <a href="download.html">Download</a>
      <a href="faq.html">FAQ</a>
      <a href="changelog.html">Changelog</a>
      <a class="nav-pt" href="../index.html#partners">Partners<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8h9M8.5 4l4 4-4 4"/></svg></a>
    </nav>
    <div class="nav-r">
      <a class="btn btn-dark btn-sm gh-star" href="https://github.com/arcticloud/heffy" title="Star Heffy on GitHub"><svg class="gh-ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12"/></svg><span class="gh-l">Star</span></a>
      <a class="btn btn-light btn-sm" href="download.html"><svg class="ic-win" viewBox="0 0 24 24" aria-hidden="true"><path d="M3 3h8.5v8.5H3zM12.5 3H21v8.5h-8.5zM3 12.5h8.5V21H3zM12.5 12.5H21V21h-8.5z"/></svg>Download</a>
      <button class="menu" type="button" id="menu" aria-expanded="false" aria-controls="navlinks" aria-label="Open menu"><i></i><i></i></button>
    </div>
  </div>
</header>
"""

PAGE_FOOT = """
<footer class="foot">
  <div class="wrap foot-in">
    <span>MIT license</span>
    <span class="foot-links"><a href="https://github.com/arcticloud/heffy">GitHub</a><a href="https://github.com/arcticloud/heffy/releases">Releases</a><a href="download.html">Download</a><a href="faq.html">FAQ</a><a href="changelog.html">Changelog</a><a href="privacy.html">Privacy</a></span>
  </div>
</footer>

<script src="../assets/ch/manifest.js" defer></script>
<script src="../assets/app.js" defer></script>
</body>
</html>
"""

CHANGELOG_TEMPLATE = (
    PAGE_HEAD.format(
        title="Changelog: what changed in Heffy",
        description="Every release of Heffy and what changed in it.",
    )
    + """
<main id="main">
<section class="sec sec-tight doc">
  <div class="wrap">
    <div class="sec-head compact">
      <div><p class="label">Changelog</p><h2>What changed in Heffy.</h2></div>
      <p class="lead"><b>Every release is listed here with the changes in it.</b> The newest release is at the top.</p>
    </div>
    <article class="card doc-card md">
{body}
    </article>
    <div class="doc-actions"><a class="btn btn-dark" href="{releases}">See all releases on GitHub</a></div>
  </div>
</section>
</main>
"""
    + PAGE_FOOT
)

FALLBACK_BODY = """      <h3>Release notes live on GitHub Releases</h3>
      <p>There is no changelog file in this checkout yet. The latest versions and their notes are on the GitHub Releases page.</p>"""


def _inline(text: str) -> str:
    """Render the small set of inline Markdown used by a changelog."""
    text = html.escape(text, quote=False)
    code_spans: list[str] = []

    def keep_code(match: re.Match[str]) -> str:
        token = f"\x00CODE{len(code_spans)}\x00"
        code_spans.append(f"<code>{match.group(1)}</code>")
        return token

    text = re.sub(r"`([^`]+)`", keep_code, text)

    def link(match: re.Match[str]) -> str:
        label, href = match.group(1), match.group(2)
        return f'<a href="{href}">{label}</a>'

    text = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", link, text)
    text = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", text)
    text = re.sub(r"\*([^*]+)\*", r"<em>\1</em>", text)
    for index, span in enumerate(code_spans):
        text = text.replace(f"\x00CODE{index}\x00", span)
    return text


def _is_table_rule(line: str) -> bool:
    parts = [part.strip() for part in line.strip().strip("|").split("|")]
    return bool(parts) and all(re.fullmatch(r":?-{3,}:?", part) for part in parts)


def markdown_to_html(markdown: str) -> str:
    """Convert a changelog Markdown file to simple HTML with stdlib only."""
    lines = markdown.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    out: list[str] = []
    i = 0
    while i < len(lines):
        line = lines[i]
        stripped = line.strip()

        if stripped.startswith("```"):
            language = stripped[3:].strip()
            code_lines: list[str] = []
            i += 1
            while i < len(lines) and not lines[i].strip().startswith("```"):
                code_lines.append(lines[i])
                i += 1
            i += 1
            cls = f' class="language-{html.escape(language)}"' if language else ""
            out.append(f"<pre><code{cls}>{html.escape(chr(10).join(code_lines))}</code></pre>")
            continue

        if not stripped:
            i += 1
            continue

        heading = re.match(r"^(#{1,6})\s+(.*)$", stripped)
        if heading:
            level = min(len(heading.group(1)) + 1, 6)
            out.append(f"<h{level}>{_inline(heading.group(2).strip())}</h{level}>")
            i += 1
            continue

        if re.fullmatch(r"(-{3,}|\*{3,}|_{3,})", stripped):
            out.append("<hr>")
            i += 1
            continue

        if stripped.startswith("|") and i + 1 < len(lines) and _is_table_rule(lines[i + 1]):
            headers = [cell.strip() for cell in stripped.strip("|").split("|")]
            i += 2
            rows: list[list[str]] = []
            while i < len(lines) and lines[i].strip().startswith("|"):
                rows.append([cell.strip() for cell in lines[i].strip().strip("|").split("|")])
                i += 1
            table = ["<table><thead><tr>"]
            table.extend(f"<th>{_inline(cell)}</th>" for cell in headers)
            table.append("</tr></thead><tbody>")
            for row in rows:
                table.append("<tr>" + "".join(f"<td>{_inline(cell)}</td>" for cell in row) + "</tr>")
            table.append("</tbody></table>")
            out.append("".join(table))
            continue

        if re.match(r"^[-*+]\s+", stripped):
            items: list[str] = []
            while i < len(lines):
                current = lines[i]
                if re.match(r"^\s*[-*+]\s+", current):
                    items.append(re.sub(r"^\s*[-*+]\s+", "", current))
                elif current.startswith(("  ", "\t")) and current.strip() and items:
                    items[-1] += " " + current.strip()
                else:
                    break
                i += 1
            out.append("<ul>" + "".join(f"<li>{_inline(item)}</li>" for item in items) + "</ul>")
            continue

        if re.match(r"^\d+\.\s+", stripped):
            items = []
            while i < len(lines) and re.match(r"^\s*\d+\.\s+", lines[i]):
                items.append(re.sub(r"^\s*\d+\.\s+", "", lines[i]))
                i += 1
            out.append("<ol>" + "".join(f"<li>{_inline(item)}</li>" for item in items) + "</ol>")
            continue

        if stripped.startswith(">"):
            quote: list[str] = []
            while i < len(lines) and lines[i].strip().startswith(">"):
                quote.append(lines[i].strip()[1:].strip())
                i += 1
            out.append(f"<blockquote><p>{_inline(' '.join(quote))}</p></blockquote>")
            continue

        paragraph = [stripped]
        i += 1
        while i < len(lines):
            nxt = lines[i].strip()
            if (
                not nxt
                or nxt.startswith(("#", "```", ">", "|"))
                or re.match(r"^([-*+]\s+|\d+\.\s+)", nxt)
                or re.fullmatch(r"(-{3,}|\*{3,}|_{3,})", nxt)
            ):
                break
            paragraph.append(nxt)
            i += 1
        out.append(f"<p>{_inline(' '.join(paragraph))}</p>")

    return "\n".join(out)


def build_changelog() -> str:
    """Write site/src/changelog.html from CHANGELOG.md or the fallback."""
    if CHANGELOG_MD.is_file():
        body = markdown_to_html(CHANGELOG_MD.read_text(encoding="utf-8"))
        source = "CHANGELOG.md"
    else:
        body = FALLBACK_BODY
        source = "the GitHub Releases fallback"
    CHANGELOG_HTML.write_text(
        CHANGELOG_TEMPLATE.replace("{body}", body).replace("{releases}", RELEASES_URL),
        encoding="utf-8",
    )
    return source


def main() -> int:
    index_html = (HERE / "index.html").read_text(encoding="utf-8")
    if "{{" in index_html:
        raise SystemExit("site/index.html has template placeholders")
    for page in (HERE / "index.html", *sorted(SRC.glob("*.html"))):
        if page == CHANGELOG_HTML:
            continue
        if "{{" in page.read_text(encoding="utf-8"):
            raise SystemExit(f"{page.relative_to(ROOT)} has template placeholders")
    source = build_changelog()
    print(f"site/index.html is static and ready; changelog built from {source}")
    return 0


if __name__ == "__main__":
    # Do not raise SystemExit here: C17 appends a top-level discoverability build after this guard.
    main()


# 026-C17 start
SITE_URL = "https://heffy.dev"
OG_IMAGE = "https://raw.githubusercontent.com/arcticloud/heffy/main/docs/assets/heffy-product.png"


def seo_pages() -> list[pathlib.Path]:
    pages = [HERE / "index.html"]
    src = HERE / "src"
    if src.is_dir():
        pages.extend(sorted(src.glob("*.html")))
    return [page for page in pages if page.is_file()]


def page_url(page: pathlib.Path) -> str:
    relative = page.relative_to(HERE).as_posix()
    if relative == "index.html":
        return SITE_URL + "/"
    return f"{SITE_URL}/{relative}"


def has_meta(text: str, key: str) -> bool:
    return re.search(rf'<meta\b[^>]*(?:name|property)=["\']{re.escape(key)}["\']', text, re.IGNORECASE) is not None


def ensure_head_tags(page: pathlib.Path) -> None:
    text = page.read_text(encoding="utf-8")
    title_match = re.search(r"<title>\s*(.*?)\s*</title>", text, re.IGNORECASE | re.DOTALL)
    desc_match = re.search(r'<meta\s+name=["\']description["\']\s+content=["\']([^"\']*)["\']', text, re.IGNORECASE)
    if not title_match or not desc_match:
        return
    title = title_match.group(1)
    description = desc_match.group(1)
    url = page_url(page)

    text = re.sub(
        r'(<meta\s+name=["\']robots["\']\s+content=["\'])[^"\']*(["\'])',
        r"\1index, follow\2",
        text,
        count=1,
        flags=re.IGNORECASE,
    )

    additions: list[str] = []
    if not re.search(r'<link\b[^>]*rel=["\']canonical["\']', text, re.IGNORECASE):
        additions.append(f'<link rel="canonical" href="{url}">')
    if not has_meta(text, "robots"):
        additions.append('<meta name="robots" content="index, follow">')
    for key, content in (
        ("og:type", "website"),
        ("og:site_name", "Heffy"),
        ("og:title", title),
        ("og:description", description),
        ("og:url", url),
        ("og:image", OG_IMAGE),
        ("twitter:card", "summary_large_image"),
        ("twitter:title", title),
        ("twitter:description", description),
        ("twitter:image", OG_IMAGE),
    ):
        if not has_meta(text, key):
            attribute = "name" if key.startswith("twitter:") else "property"
            additions.append(f'<meta {attribute}="{key}" content="{content}">')

    if additions:
        addition = "\n".join(additions) + "\n"
        text = re.sub(r"</head>", addition + "</head>", text, count=1, flags=re.IGNORECASE)
        page.write_text(text, encoding="utf-8")


def build_discoverability() -> None:
    pages = seo_pages()
    for page in pages:
        ensure_head_tags(page)
    urls = [page_url(page) for page in pages]
    sitemap = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
        *(f"  <url><loc>{url}</loc></url>" for url in urls),
        "</urlset>",
    ]
    (HERE / "sitemap.xml").write_text("\n".join(sitemap) + "\n", encoding="utf-8")
    robots = f"User-agent: *\nAllow: /\n\nSitemap: {SITE_URL}/sitemap.xml\n"
    (HERE / "robots.txt").write_text(robots, encoding="utf-8")
    print(f"sitemap.xml lists {len(urls)} page(s) and robots.txt allows search engines")


if __name__ == "__main__":
    build_discoverability()
# 026-C17 end
