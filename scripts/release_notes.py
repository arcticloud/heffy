#!/usr/bin/env python3
"""Print one version's section from CHANGELOG.md.

Usage:
    python scripts/release_notes.py VERSION

VERSION may be a plain version such as 0.2.5, a tag such as v0.2.5, or
Unreleased. The script prints the Markdown section (its heading and body)
for release notes and exits nonzero when the version is missing.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CHANGELOG = ROOT / "CHANGELOG.md"

HEADING = re.compile(r"^## \[(?P<version>[^\]]+)\](?: - (?P<date>\d{4}-\d{2}-\d{2}))?\s*$", re.M)
SECTION_END = re.compile(r"^(?=## |\[[^\]]+\]:)", re.M)


def normalize(version: str) -> str:
    version = version.strip()
    if version.lower() == "unreleased":
        return "Unreleased"
    return version.removeprefix("v")


def sections(text: str) -> dict[str, str]:
    """Return each version heading and body keyed by its version string."""
    found: dict[str, str] = {}
    headings = list(HEADING.finditer(text))
    for index, match in enumerate(headings):
        start = match.start()
        limit = headings[index + 1].start() if index + 1 < len(headings) else len(text)
        chunk = text[start:limit]
        end = SECTION_END.search(chunk, match.end() - start)
        if end:
            chunk = chunk[: end.start()]
        found[match.group("version")] = chunk.strip()
    return found


def notes_for(version: str, changelog: Path = CHANGELOG) -> str | None:
    wanted = normalize(version)
    return sections(changelog.read_text(encoding="utf-8")).get(wanted)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Print one version section from CHANGELOG.md")
    parser.add_argument("version", help="version such as 0.2.5, tag v0.2.5, or Unreleased")
    args = parser.parse_args(argv)
    notes = notes_for(args.version)
    if notes is None:
        print(f"release_notes: no section for {args.version!r} in {CHANGELOG.name}", file=sys.stderr)
        return 1
    print(notes)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
