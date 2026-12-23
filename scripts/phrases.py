"""What Heffy does with your words without a model, and what a language still lacks.

    python scripts/phrases.py "new tab" "make it louder"   # what each phrase runs
    python scripts/phrases.py --app notepad "new tab"      # with another app in front (default: chrome)
    python scripts/phrases.py --page youtube "subtitles"   # with a YouTube page in front
    python scripts/phrases.py --language de                # everyday commands without a German phrase

For people who add phrases of their language: docs/translating-commands.md.
Nothing is clicked, typed or sent.
"""

from __future__ import annotations

import argparse
import json
import sys
from importlib import resources
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "src"))

from heffy import instant, instant_lang  # noqa: E402

SCROLLED = (0.0, 0, 360)  # a scroll a moment ago, so that "again" means something


def explain(text: str, app: str = "chrome", page: str | None = None) -> str:
    """One line: the command `text` runs, or that it goes to the model."""
    i = instant.match(text, app=app, page=page, platform="windows", last_scroll=SCROLLED, now=1.0)
    if i is None:
        return "goes to the model"
    details = {
        "press": "+".join(i.keys) + (f" x{i.count}" if i.count > 1 else ""),
        "keys": " ".join(i.combos),
        "scroll": "down" if i.dy > 0 or i.pages > 0 else "up",
        "click": f"{i.button}, {i.count} time(s)",
    }.get(i.kind, i.text)
    return " ".join(part for part in (i.kind, details, f"[{i.lang}{', ' + i.rule if i.rule else ''}]") if part)


def missing(code: str) -> list[str]:
    """Everyday commands `code` has no phrase for: "id: an English phrase"."""
    rows = json.loads(resources.files("heffy").joinpath("instant_grammar.json").read_text(encoding="utf-8"))
    known = instant_lang.load(code).everyday
    return [
        f"{row['id']}: {instant_lang.expand(row['en'][0])[0]}"
        for row in rows
        if code not in row and row["id"] not in known and row["id"] != "type_text"
    ]


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("phrase", nargs="*", help="words a person would say, each phrase in quotes")
    ap.add_argument("--app", default="chrome", help="the app in front (default: chrome)")
    ap.add_argument("--page", choices=("youtube",), help="the site in front, for commands of its own")
    ap.add_argument("--language", choices=instant_lang.LANGS, help="list the everyday commands it has no phrase for")
    args = ap.parse_args(argv)
    if not args.phrase and not args.language:
        ap.error("give a phrase in quotes, or --language")
    sys.stdout.reconfigure(encoding="utf-8")
    for text in args.phrase:
        print(f"{text}: {explain(text, args.app, args.page)}")
    if args.language:
        rows = missing(args.language)
        print("\n".join(rows) or f"{args.language} has a phrase for every everyday command")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
