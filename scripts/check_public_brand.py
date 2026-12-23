#!/usr/bin/env python3
"""Check the public branding surface and relative asset paths.

Run from anywhere:  python3 scripts/check_public_brand.py
Exit code 0 means every check passed.
"""

from __future__ import annotations

import pathlib
import re
import subprocess
import sys
from urllib.parse import unquote

ROOT = pathlib.Path(__file__).resolve().parents[1]
errors: list[str] = []

# The upstream project's old name is written once, in the README attribution.
# Built from pieces so this tracked script itself has no occurrence.
OLD = "free" + "fall"
OLD_RE = re.compile(OLD, re.IGNORECASE)
ATTRIBUTION = f"Heffy began as a fork of {OLD.capitalize()} by Walid Boulanouar (MIT)."


def fail(msg: str) -> None:
    errors.append(msg)
    print(f"FAIL  {msg}")


def ok(msg: str) -> None:
    print(f"ok    {msg}")


def check_md_assets() -> None:
    md_files = [
        ROOT / "README.md",
        ROOT / "ARCHITECTURE.md",
        ROOT / "CONTRIBUTING.md",
        ROOT / "SECURITY.md",
        *sorted((ROOT / "docs").rglob("*.md")),
    ]
    md_files = [p for p in md_files if p.exists()]
    img_re = re.compile(r"!\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
    html_img_re = re.compile(r"<img[^>]+src=\"([^\"]+)\"", re.I)
    count = 0
    for path in md_files:
        text = path.read_text(encoding="utf-8")
        for m in list(img_re.finditer(text)) + list(html_img_re.finditer(text)):
            raw = m.group(1).strip()
            if raw.startswith(("http://", "https://", "data:", "mailto:", "#")):
                continue
            target = unquote(raw.split("#", 1)[0].split("?", 1)[0])
            if not target:
                continue
            resolved = (path.parent / target).resolve()
            count += 1
            if not resolved.exists():
                fail(f"{path.relative_to(ROOT)}: missing image asset {raw!r} -> {resolved}")
    ok(f"markdown image paths checked ({count} references)")


def check_html_assets() -> None:
    html_files = [ROOT / "site" / "index.html", *sorted((ROOT / "site").rglob("*.html"))]
    seen: set[pathlib.Path] = set()
    attr_re = re.compile(r"(?:src|href)=\"([^\"]+)\"", re.I)
    count = 0
    for path in html_files:
        if path in seen:
            continue
        seen.add(path)
        text = path.read_text(encoding="utf-8")
        base = path.parent
        for m in attr_re.finditer(text):
            raw = m.group(1).strip()
            if not raw or raw.startswith(("http://", "https://", "mailto:", "#", "data:", "javascript:", "{{")):
                continue
            if raw.startswith("/"):
                continue
            target = unquote(raw.split("#", 1)[0].split("?", 1)[0])
            if not target:
                continue
            resolved = (base / target).resolve()
            count += 1
            if not resolved.exists():
                fail(f"{path.relative_to(ROOT)}: missing asset {raw!r} -> {resolved}")
    ok(f"html asset paths checked ({count} references in {len(seen)} files)")


def check_site_build() -> None:
    r = subprocess.run([sys.executable, str(ROOT / "site" / "build.py")], cwd=ROOT, capture_output=True, text=True)
    if r.returncode != 0:
        fail(f"site/build.py failed: {r.stderr.strip()}")
        return
    built = (ROOT / "site" / "index.html").read_text(encoding="utf-8")
    if "{{" in built:
        fail("site/index.html still has template placeholders")
    if f"arcticloud/{OLD}" in built:
        fail("site/index.html still links to the upstream repository")
    ok("python3 site/build.py validates the static site/index.html")


def read_public(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8") if path.exists() else ""


def _tracked_text_files() -> list[pathlib.Path]:
    try:
        out = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT)
        names = out.decode("utf-8").split("\0")
        candidates = [ROOT / n for n in names if n]
    except Exception:
        candidates = [p for p in ROOT.rglob("*") if p.is_file() and ".git" not in p.parts]
    files = []
    for p in candidates:
        if not p.is_file():
            continue
        data = p.read_bytes()
        if b"\x00" in data[:8192]:
            continue
        try:
            data.decode("utf-8")
        except UnicodeDecodeError:
            continue
        files.append(p)
    return files


def check_old_name_only_in_attribution() -> None:
    occurrences = 0
    for path in _tracked_text_files():
        rel = path.relative_to(ROOT).as_posix()
        for i, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if not OLD_RE.search(line):
                continue
            occurrences += len(OLD_RE.findall(line))
            if rel == "README.md" and line.strip() == ATTRIBUTION:
                continue
            fail(f"{rel}:{i}: old project name outside the README attribution: {line.strip()[:120]}")
    readme_lines = [l for l in read_public(ROOT / "README.md").splitlines() if l.strip()]
    if not readme_lines or readme_lines[-1].strip() != ATTRIBUTION:
        fail("README.md: the attribution line must be the very last line")
    if occurrences != 1:
        fail(f"tracked files: expected exactly 1 old-name occurrence, found {occurrences}")
    ok("tracked files: the old project name appears only in the README attribution")


def check_public_heffy() -> None:
    check_old_name_only_in_attribution()

    # 1. The old repository URLs, built dynamically, are gone from the public surface.
    old_urls = (
        f"walidboulanouar/{OLD}",
        f"arcticloud/{OLD}",
        f"walidboulanouar.github.io/{OLD}",
    )
    sh = read_public(ROOT / "docs" / "install.sh")
    if "LEGACY" not in "\n".join(sh.splitlines()[:12]):
        fail("docs/install.sh: not clearly marked LEGACY at the top")
    for old in old_urls:
        if old in sh:
            fail(f"docs/install.sh: still contains old link {old}")
    ok("docs/install.sh: marked LEGACY, no old repo links")

    public_files = [
        ROOT / "README.md",
        ROOT / "ARCHITECTURE.md",
        ROOT / "CONTRIBUTING.md",
        ROOT / "SECURITY.md",
        ROOT / "BENCHMARKS.md",
        *sorted((ROOT / "docs").rglob("*.md")),
        ROOT / "docs" / "install.sh",
        *sorted((ROOT / "site").rglob("*.html")),
        *sorted((ROOT / "clients").glob("*README.md")),
        ROOT / "clients" / "MONOREPO.md",
    ]
    for path in public_files:
        if not path.exists():
            continue
        for i, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if any(old in line for old in old_urls) and "LEGACY" not in line:
                if path.name == "install.sh":
                    continue
                fail(f"{path.relative_to(ROOT)}:{i}: old repository URL: {line.strip()[:120]}")
    ok("public docs/site: no old repository URLs")

    # 2. Required visuals and mermaid diagrams are present and referenced.
    readme = read_public(ROOT / "README.md")
    for asset in ("docs/assets/readme/title.webp", "docs/assets/readme/hero.webp", "docs/assets/readme/privacy.webp"):
        if asset not in readme:
            fail(f"README.md: missing visual {asset}")
        if not (ROOT / asset).is_file():
            fail(f"missing file {asset}")
    # The card that heffy.dev shows in links lives here, although the README no longer uses it.
    if not (ROOT / "docs/assets/heffy-product.png").is_file():
        fail("missing file docs/assets/heffy-product.png")
    arch = read_public(ROOT / "ARCHITECTURE.md")
    if arch.count("```mermaid") < 3:
        fail("ARCHITECTURE.md: expected 3 Mermaid diagrams")
    for asset in (
        "docs/assets/heffy-architecture.png",
        "docs/assets/heffy-safety-flow.png",
        "docs/assets/heffy-update-pipeline.png",
    ):
        if asset not in arch:
            fail(f"ARCHITECTURE.md: missing diagram {asset}")
    ok("README + ARCHITECTURE: banner, film and 3 rendered/Mermaid diagrams referenced")


def main() -> int:
    check_md_assets()
    check_html_assets()
    check_site_build()
    check_public_heffy()
    if errors:
        print(f"\n{len(errors)} check(s) failed")
        return 1
    print("\nAll public branding checks passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
