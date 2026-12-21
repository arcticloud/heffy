#!/usr/bin/env python3
"""Render each HTML diagram in docs/diagrams to docs/assets/heffy-<name>.png.

Playwright is optional. Install it with the visuals extra and its Chromium
browser before running this script.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DIAGRAMS = ROOT / "docs" / "diagrams"
ASSETS = ROOT / "docs" / "assets"
WIDTH = 1600
HEIGHT = 1000
INSTALL_HINT = (
    "Playwright is not installed, so the diagrams cannot be rendered.\n"
    "Install the optional extra and the Chromium browser:\n"
    '  pip install -e ".[visuals]"\n'
    "  playwright install chromium"
)


def asset_path(diagram: Path) -> Path:
    """The PNG under docs/assets that a diagram source renders to."""
    return ASSETS / f"heffy-{diagram.stem}.png"


def render_targets(diagrams_dir: Path = DIAGRAMS) -> list[tuple[Path, Path]]:
    """Every docs/diagrams/*.html source and its matching docs/assets PNG."""
    return [(diagram, asset_path(diagram)) for diagram in sorted(diagrams_dir.glob("*.html"))]


def load_playwright():
    """Return Playwright's sync_playwright entry point, or None when missing."""
    try:
        from playwright.sync_api import sync_playwright
    except ImportError:
        return None
    return sync_playwright


def render(targets: list[tuple[Path, Path]], sync_playwright) -> None:
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(headless=True)
        try:
            page = browser.new_page(viewport={"width": WIDTH, "height": HEIGHT})
            for diagram, asset in targets:
                asset.parent.mkdir(parents=True, exist_ok=True)
                page.goto(diagram.resolve().as_uri(), wait_until="networkidle")
                page.evaluate("() => document.fonts.ready")
                page.screenshot(path=str(asset), full_page=False)
                print(f"{diagram.relative_to(ROOT)} -> {asset.relative_to(ROOT)}")
        finally:
            browser.close()


def main() -> int:
    targets = render_targets()
    if not targets:
        print(f"No diagrams found in {DIAGRAMS}", file=sys.stderr)
        return 1
    sync_playwright = load_playwright()
    if sync_playwright is None:
        print(INSTALL_HINT, file=sys.stderr)
        return 2
    render(targets, sync_playwright)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
