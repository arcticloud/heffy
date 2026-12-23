"""scripts/phrases.py: what a phrase runs, for people who add phrases of their language."""

from __future__ import annotations

import importlib.util
from pathlib import Path

import pytest

from heffy import instant_lang

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("phrases_script", ROOT / "scripts" / "phrases.py")
phrases = importlib.util.module_from_spec(spec)
spec.loader.exec_module(phrases)


@pytest.mark.parametrize(
    ("text", "line"),
    [
        ("new tab", "press control+t [en]"),
        ("make it louder", "press volumeup x5 [en, volume_up]"),
        ("scroll down", "scroll down [en]"),
        ("write a poem about autumn", "goes to the model"),
    ],
)
def test_a_phrase_is_explained_in_one_line(text, line):
    assert phrases.explain(text) == line


def test_the_app_in_front_counts():
    assert phrases.explain("new tab", app="notepad") == "goes to the model"


def test_the_site_in_front_counts():
    assert phrases.explain("subtitles") == "goes to the model"
    assert phrases.explain("subtitles", page="youtube") == "press c [en, youtube_captions]"
    assert phrases.explain("skip ahead 15 seconds", page="youtube") == "keys l right [en, youtube_seek]"


@pytest.mark.parametrize("code", instant_lang.LANGS)
def test_every_language_has_a_phrase_for_every_everyday_command(code):
    assert phrases.missing(code) == []


def test_missing_names_the_command_and_an_english_phrase(monkeypatch):
    lang = instant_lang.load("de")
    monkeypatch.setitem(lang.everyday, "copy", lang.everyday["copy"])
    monkeypatch.delitem(lang.everyday, "copy")
    assert [row.split(":")[0] for row in phrases.missing("de")] == ["copy"]


def test_the_command_line_prints_each_phrase(capsys, monkeypatch):
    monkeypatch.setattr("sys.stdout.reconfigure", lambda **kw: None, raising=False)
    assert phrases.main(["new tab", "--language", "de"]) == 0
    out = capsys.readouterr().out
    assert "new tab: press control+t [en]" in out and "every everyday command" in out
