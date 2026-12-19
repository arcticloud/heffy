"""The Windows panel shows Heffy's command list ("what can I say") as groups
of phrases (clients/windows-app/ui/app.js commandGroup). Every language's
help text must split into a label and its phrases, with no phrase lost and
no comma or joining word left hanging after a phrase's own words."""

from __future__ import annotations

import json
import shutil
import subprocess
from pathlib import Path

import pytest

from heffy import instant_lang

ROOT = Path(__file__).resolve().parents[1]
APP_JS = ROOT / "clients" / "windows-app" / "ui" / "app.js"
pytestmark = pytest.mark.skipif(not APP_JS.exists() or not shutil.which("node"), reason="needs node and the Windows UI")

# "and" in the help languages: it leads to the next phrase, not part of a note.
JOINERS = {"and", "y", "e", "et", "und", "\u0438", "\u0430", "\u0648", "\u0914\u0930"}

LANGS = ("en", "ru", "es", "pt", "de", "fr", "zh", "ja", "ko", "ar", "hi")

RUNNER = r"""
const fs = require('fs');
const src = fs.readFileSync(process.argv[2], 'utf8');
const a = src.indexOf('  const QUOTES = ');
const b = src.indexOf('  function commandList(');
if (a < 0 || b < 0) throw new Error('commandGroup not found in app.js');
const commandGroup = new Function(src.slice(a, b) + '\nreturn commandGroup;')();
const texts = JSON.parse(fs.readFileSync(process.argv[3], 'utf8'));
const out = {};
for (const [lang, text] of Object.entries(texts)) out[lang] = text.split('\n').map(commandGroup);
fs.writeFileSync(process.argv[4], JSON.stringify(out), 'utf8');
"""


@pytest.fixture(scope="module")
def parsed(tmp_path_factory):
    d = tmp_path_factory.mktemp("help-panel")
    (d / "run.js").write_text(RUNNER, encoding="utf-8")
    (d / "in.json").write_text(json.dumps({c: instant_lang.help_text(c) for c in LANGS}), encoding="utf-8")
    subprocess.run(
        ["node", str(d / "run.js"), str(APP_JS), str(d / "in.json"), str(d / "out.json")], check=True, timeout=30
    )
    return json.loads((d / "out.json").read_text(encoding="utf-8"))


@pytest.mark.parametrize("code", LANGS)
def test_every_help_line_with_phrases_becomes_a_group(parsed, code):
    lines = instant_lang.help_text(code).split("\n")
    groups = parsed[code]
    assert groups[0] is None and groups[-1] is None  # the first and last lines stay as text
    assert all(g for g in groups[1:-1]), [ln for ln, g in zip(lines, groups) if not g]
    for g in groups[1:-1]:
        assert g["label"] and len(g["label"]) <= 40
        assert g["says"] and all(p["say"] for p in g["says"])


@pytest.mark.parametrize("code", LANGS)
def test_no_phrase_is_lost_and_no_joining_word_hangs(parsed, code):
    says = [p for g in parsed[code] if g for p in g["says"]]
    assert len(says) == 26  # the same commands in every language
    for p in says:
        assert p["say"] == p["say"].strip()
        note = p["note"]
        assert note == note.strip(" ,;،、，；"), note
        if note:
            assert len(note) >= 2, note
            assert note.split()[-1] not in JOINERS, note


def test_the_screen_line_keeps_what_each_phrase_does(parsed):
    """The words after a phrase are its own: "copies what Heffy sees", with
    the Russian ", а" ("and") that led to the next phrase dropped."""
    en = {g["label"]: g["says"] for g in parsed["en"] if g}
    assert en["Screen"] == [
        {"say": "screenshot", "note": "copies what Heffy sees"},
        {"say": "label Look here", "note": "shows a note"},
    ]
    assert [p["say"] for p in en["Scroll"]][:2] == ["scroll down", "scroll up a bit"]
    assert all(p["note"] == "" for p in en["Scroll"])
    ru = {g["label"]: g["says"] for g in parsed["ru"] if g}
    screen = ru["Экран"]
    assert screen[0]["note"] == "копирует то, что видит Heffy"
    assert screen[1]["say"] == "надпись Смотри сюда"
