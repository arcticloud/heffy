"""The owner decision records under docs/adr/ keep the agreed structure.

Each ADR must state its context, list at least three genuinely different
options, and end with a recommendation. Every link must use https.

On the 026 integration baseline, tests/conftest.py has two inherited Linux
collection blockers: test_acting_lock.py reads heffy.safety.acting.legacy_lock_path
and test_install_ps1.py calls ctypes.windll at import time. The autouse fixtures
also patch heffy.safety.acting.legacy_lock_path and heffy.home.migrate_legacy
for every test. Run this text-only file with --noconftest to avoid those
unrelated fixture errors.
"""

from __future__ import annotations

import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
ADR_DIR = ROOT / "docs" / "adr"
EXPECTED = {
    "0001-mandatory-authenticode.md",
    "0002-signed-runtime-config.md",
    "0003-opt-in-diagnostics-telemetry.md",
}


def adr_files() -> list[Path]:
    return sorted(path for path in ADR_DIR.glob("*.md") if path.is_file())


def test_the_three_owner_decision_records_exist() -> None:
    names = {path.name for path in adr_files()}
    assert EXPECTED <= names, f"missing ADR files: {sorted(EXPECTED - names)}"


def _section(text: str, heading: str) -> str:
    match = re.search(
        rf"^##\s+{re.escape(heading)}\s*$(.*?)(?=^##\s+|\Z)",
        text,
        flags=re.MULTILINE | re.DOTALL,
    )
    assert match, f"missing heading: ## {heading}"
    return match.group(1)


@pytest.mark.parametrize("path", adr_files(), ids=lambda path: path.name)
def test_adr_has_required_headings_options_and_https_links(path: Path) -> None:
    text = path.read_text(encoding="utf-8")

    _section(text, "Context")
    options = _section(text, "Options")
    recommendation = _section(text, "Recommendation")
    assert recommendation.strip(), f"{path.name}: empty Recommendation"

    option_blocks = re.split(r"^###\s+", options, flags=re.MULTILINE)[1:]
    assert len(option_blocks) >= 3, f"{path.name}: expected at least 3 options, got {len(option_blocks)}"
    for index, block in enumerate(option_blocks, 1):
        lowered = block.lower()
        for label in ("what it costs", "what it protects against", "what the user sees", "what changes in code and ci"):
            assert label in lowered, f"{path.name}: option {index} lacks {label!r}"

    for target in re.findall(r"\[[^\]]*\]\(([^)\s]+)\)", text):
        assert target.startswith("https://"), f"{path.name}: non-https markdown link {target!r}"
    for target in re.findall(r"<([^>]+)>", text):
        if "://" in target:
            assert target.startswith("https://"), f"{path.name}: non-https autolink {target!r}"
    for url in re.findall(r"https?://[^\s)\]>]+", text):
        assert url.startswith("https://"), f"{path.name}: non-https URL {url!r}"
    assert "http://" not in text, f"{path.name}: contains an http:// URL"
