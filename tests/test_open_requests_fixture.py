"""The Windows client opens what the brain matched, in every language.

The client compares the target of a launch with the person's own words
(clients/core/src/open.rs) and refuses anything else. The same phrase tables
feed both sides, so every "open X" the brain takes without a model has to be a
match there as well: clients/core/tests/fixtures/open_requests.json holds such
requests with the target the brain sends for each, and
clients/core/tests/open_requests.rs reads it.

After a change to the phrases: python tests/test_open_requests_fixture.py
"""

from __future__ import annotations

import json
from pathlib import Path

from heffy import instant, instant_lang

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "clients/core/tests/fixtures/open_requests.json"
CLIENT = ROOT / "clients/core/src/open_words.rs"
PHRASES = ROOT / "src/heffy/instant_phrases"
NAMES = ("Chrome", "YouTube", "Notepad", "example.com")
# English and Russian have rules of their own (instant.py) and a list of the words around a command.
SAID = {
    "en": (
        ("open {x}", "open up {x}", "launch {x}", "start {x}", "go to {x}", "switch to {x}", "visit {x}"),
        ("Chrome", "Google Chrome", "Notepad", "Downloads", "YouTube", "Pinterest", "example.com", "VS Code"),
        ("", "please ", "Heffy, ", "hey Heffy ", "can you ", "could you please ", "and then "),
        ("", ".", " please", ", please!", " for me"),
    ),
    "ru": (
        ("открой {x}", "открыть {x}", "запусти {x}", "открой мне {x}", "зайди на {x}", "перейди на {x}"),
        ("Хром", "Google Chrome", "блокнот", "загрузки", "ютуб", "Пинтерест", "example.com"),
        ("", "пожалуйста, ", "Хеффи, ", "эй Хеффи, ", "давай ", "а теперь ", "ты можешь "),
        ("", ".", " пожалуйста", ", пожалуйста!", " там"),
    ),
}
# A search on a site and a new document are opens too.
MORE = {
    "en": (
        "search youtube for funny cats",
        "now search youtube for funny cats please",
        "can you find funny cats on youtube",
        "hey Heffy, google the weather",
        "open a google doc",
        "open a new google doc",
        "create a new google doc",
        "please make a new google sheet",
        "open Pinterest, please, for me",
        "open up the browser for me",
    ),
    "ru": (
        "найди на ютубе смешных котов",
        "давай найди смешных котов на ютубе",
        "а теперь поищи котов на ютубе, пожалуйста",
        "слушай, загугли погоду",
        "включи котов на ютубе",
        "открой гугл документ",
        "создай новый гугл документ",
        "теперь создай новую гугл таблицу",
        "привет, открой, пожалуйста, Пинтерест",
        "открой вс код",
    ),
}


def around(lang: str) -> list[str]:
    """Every phrase of instant_tidy.json in its place around an open."""
    data = json.loads((PHRASES.parent / "instant_tidy.json").read_text(encoding="utf-8"))
    words = {key: [p for t in data[key] for p in instant_lang.expand(t)] for key in data if key != "about"}
    verb, site, app = ("open", "YouTube", "Chrome") if lang == "en" else ("открой", "ютуб", "Хром")
    mine = {key: [p for p in ps if p.isascii() == (lang == "en")] for key, ps in words.items()}
    return [
        *(f"{p} {verb} {site}" for p in mine["leads"] + mine["asks"] + mine["please"]),
        *(f"{verb} {p} {site}" for p in mine["around"] + mine["before"] + mine["site"] + mine["the"]),
        *(f"{verb} {p} {app}" for p in mine["app"]),
        *(f"{verb} {site} {p}" for p in mine["around"] + mine["after"] + mine["please"]),
        *(f"{verb} {p}" for p in mine["browser"]),
        *(f"{p} {name}" for p in mine[f"open_{lang}"] for name in (site, app)),
        *(f"{p} {site}" for p in mine[f"go_{lang}"]),
    ]


def said(lang: str) -> list[str]:
    if lang in SAID:
        verbs, names, leads, trails = SAID[lang]
        plain = [v.replace("{x}", n) for v in verbs for n in names]
        # Every way to begin and to end with a few of the names, not all of them.
        both = [lead + v.replace("{x}", n) + t for v in verbs[:2] for n in names[2:6] for lead in leads for t in trails]
        return [*plain, *both, *MORE[lang], *around(lang)]
    table = instant_lang.load(lang)
    data = json.loads((PHRASES / f"{lang}.json").read_text(encoding="utf-8"))
    names = (*NAMES, *data["names"])
    phrases = [p for t in data["args"]["open"] for p in instant_lang.expand(t)]
    out = [phrases[i % len(phrases)].replace("{x}", name) for i, name in enumerate(names)]
    out += [p.replace("{x}", name) for p in phrases for name in NAMES[:2]]
    first, gap = phrases[0].replace("{x}", "Chrome"), " " if table.spaces else ""
    out += [f"{word}{gap}{first}" for word in data["polite"]["lead"]]
    out += [f"{first}{gap}{word}" for word in data["polite"]["trail"]]
    out += [phrases[0].replace("{x}", f"{word}{gap}{names[4]}") for word in data["strip"]["lead"]]
    out += [phrases[0].replace("{x}", f"{names[4]}{gap}{word}") for word in data["strip"]["trail"]]
    return [*out, first + ".", first[0].upper() + first[1:] + "!"]


def build() -> list[dict]:
    rows = []
    for lang in instant_lang.LANGS:
        for text in dict.fromkeys(said(lang)):
            found = instant.match(text, platform="windows")
            if found is not None and found.kind == "open" and instant.launchable(found.text):
                rows.append({"lang": lang, "said": text, "target": found.text})
    return rows


def written(rows: list[dict]) -> str:
    return "[\n" + ",\n".join(json.dumps(row, ensure_ascii=False) for row in rows) + "\n]\n"


def test_the_client_is_checked_with_the_requests_the_brain_opens():
    rows = json.loads(FIXTURE.read_text(encoding="utf-8"))
    assert rows == build(), "run python tests/test_open_requests_fixture.py, then the Rust test open_requests"


def test_every_language_is_in_it():
    rows = json.loads(FIXTURE.read_text(encoding="utf-8"))
    client = CLIENT.read_text(encoding="utf-8")
    for lang in instant_lang.LANGS[1:]:  # English has no table of its own there
        assert f"instant_phrases/{lang}.json" in client, f"add {lang}.json to tables() in {CLIENT.name}"
    for lang in instant_lang.LANGS:
        mine = [row for row in rows if row["lang"] == lang]
        assert len(mine) >= 20, lang
        assert {"https://www.youtube.com", "Downloads"} <= {row["target"] for row in mine}, lang


if __name__ == "__main__":
    FIXTURE.write_text(written(build()), encoding="utf-8", newline="\n")
