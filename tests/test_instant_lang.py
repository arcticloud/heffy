"""Instant commands in other languages: the phrase tables (instant_lang.py,
instant_phrases/*.json) and how instant.match reads what they find.

The phrases live in tests/fixtures/instant_lang_cases.json, read as UTF-8,
so this file stays ASCII like the code it tests."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from heffy import instant, instant_grammar, instant_lang
from heffy.audio import utterance

ROOT = Path(__file__).resolve().parent.parent
CASES = json.loads((ROOT / "tests" / "fixtures" / "instant_lang_cases.json").read_text(encoding="utf-8"))
PHRASES = ROOT / "src" / "heffy" / "instant_phrases"
NOW = 1000.0
RECENT = (NOW - 1.0, 0, 360)


def said(text, *, last_scroll=RECENT, app="chrome.exe", platform="windows"):
    """What instant.match makes of `text`, in the words of the cases file."""
    i = instant.match(text, last_scroll=last_scroll, now=NOW, platform=platform, app=app)
    if i is None:
        return None
    if i.kind == "scroll":
        return "down" if (i.dy > 0 or i.pages > 0) else "up"
    if i.kind == "press":
        return "press:" + "+".join(i.keys)
    if i.kind == "click":
        return "click" + ("2" if i.count == 2 else "R" if i.button == "right" else "")
    if i.kind in ("open", "type", "label", "run"):
        return f"{i.kind}:{i.text}"
    return i.kind


def _cases(which):
    for code, table in CASES.items():
        if code == "about":
            continue
        for n, row in enumerate(table[which]):
            yield pytest.param(code, row, id=f"{code}-{n}")


@pytest.mark.parametrize(("code", "row"), list(_cases("yes")))
def test_a_whole_phrase_is_the_command(code, row):
    text, expected = row
    if expected.startswith("open:https://"):
        assert instant.match(text, platform="windows", app="chrome.exe") == instant.Intent(
            "open", text=expected.removeprefix("open:"), lang=code
        ), text
    else:
        assert said(text) == expected, text


@pytest.mark.parametrize(("code", "text"), list(_cases("no")))
def test_a_near_miss_goes_to_the_model(code, text):
    assert said(text) is None, text


def test_every_language_of_the_cases_has_a_table_and_the_reverse():
    assert set(CASES) - {"about"} == set(instant_lang.LANGS)
    assert {p.stem for p in PHRASES.glob("*.json")} == set(instant_lang.LANGS)


@pytest.mark.parametrize("code", instant_lang.LANGS)
def test_every_table_loads_and_has_its_texts(code):
    lang = instant_lang.load(code)
    raw = json.loads((PHRASES / f"{code}.json").read_text(encoding="utf-8"))
    assert raw["lang"] == code
    assert set(raw["commands"]) <= instant_lang.COMMANDS
    assert set(raw["args"]) <= instant_lang.ARGS
    for key in instant_lang.TEXTS:
        assert instant_lang.text(code, key, name="x", count=2).strip()
    assert instant_lang.help_text(code).count("\n") >= 5
    assert lang.code == code


@pytest.mark.parametrize("code", instant_lang.LANGS)
def test_every_example_in_the_help_answer_is_a_command(code):
    # "What can I say" must not teach phrases that then go to the model.
    lines = instant_lang.help_text(code).splitlines()
    quotes = {
        "en": "\u201c\u201d",
        "es": "\u201c\u201d",
        "pt": "\u201c\u201d",
        "zh": "\u201c\u201d",
        "hi": "\u201c\u201d",
        "ru": "\xab\xbb",
        "ar": "\xab\xbb",
        "de": "\u201e\u201c",
        "fr": "\xab\xbb",
        "ja": "\u300c\u300d",
        "ko": "\u2018\u2019",
    }[code]
    import re

    examples = re.findall(re.escape(quotes[0]) + "(.+?)" + re.escape(quotes[1]), "\n".join(lines))
    assert len(examples) >= 6, examples
    for ex in examples:
        ex = ex.strip()
        if code == "fr":
            ex = ex.strip("\u202f\xa0 ")
        assert said(ex) is not None, (code, ex)


def test_no_phrase_is_a_stop_word():
    # Stop words run before instant commands on voice: a table phrase that is
    # one would never run, and "cancel" must never mean "undo".
    for code in instant_lang.LANGS:
        lang = instant_lang.load(code)
        for phrase in lang.table:
            assert not utterance.is_stop(phrase), (code, phrase)
        for templates in lang.everyday.values():
            for template in templates:
                for phrase in instant_lang.expand(template):
                    assert not utterance.is_stop(phrase), (code, phrase)


def test_two_languages_never_give_one_phrase_two_meanings():
    seen = {}
    for code in instant_lang.LANGS:
        lang = instant_lang.load(code)
        for key, command in lang.table.items():
            if key in seen and seen[key][1] != command:
                pytest.fail(f"{key!r}: {seen[key]} vs {(code, command)}")
            seen.setdefault(key, (code, command))
    for (page, code, key), row in instant_grammar._load()[1].items():
        # The English and Russian grammar keeps its existing phrases. On a site with rows of its own
        # a phrase may mean something else than elsewhere, but never two things.
        if page is None and code in ("en", "ru"):
            continue
        command = "find" if row["id"] == "find_on_page" else row["id"]
        place = key if page is None else (page, key)
        if place in seen and seen[place][1] != command:
            pytest.fail(f"{place!r}: {seen[place]} vs {(code, command)}")
        seen.setdefault(place, (code, command))


def test_again_needs_a_scroll_just_before():
    for text in ("\u0435\u0449\u0451", "\u0435\u0449\u0451 \u043d\u0435\u043c\u043d\u043e\u0433\u043e"):
        assert said(text, last_scroll=None) is None
        assert said(text, last_scroll=(NOW - 20.0, 0, 360)) is None
        assert said(text) == "repeat"


def test_browser_keys_need_a_browser():
    for text in (
        "\u043d\u0430\u0437\u0430\u0434",
        "\u043d\u043e\u0432\u0430\u044f \u0432\u043a\u043b\u0430\u0434\u043a\u0430",
        "atr\xe1s",
    ):
        assert said(text, app="notepad.exe") is None
        assert said(text, app=None) is None
    # Scrolling works anywhere.
    assert (
        said("\u043f\u0440\u043e\u043a\u0440\u0443\u0442\u0438 \u0432\u043d\u0438\u0437", app="notepad.exe") == "down"
    )


def test_the_help_answers_in_the_language_it_was_asked_in():
    i = instant.match("\u0447\u0442\u043e \u044f \u043c\u043e\u0433\u0443 \u0441\u043a\u0430\u0437\u0430\u0442\u044c")
    assert i.kind == "help" and i.lang == "ru"
    assert instant.match("what can I say").lang == "en"


def test_a_comma_name_in_russian_remains_one_app():
    i = instant.match(
        "\u041e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436, \u041c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442"
    )
    assert i.kind == "open" and i.text == "Microsoft Edge"
    assert instant.launchable(i.text)
    i = instant.match(
        "\u041e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436, \u041c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442."
    )
    assert i.kind == "open" and i.text == "Microsoft Edge"


def test_a_label_is_short_and_plain():
    assert said("label " + "x" * instant.MAX_LABEL_CHARS) == "label:" + "x" * instant.MAX_LABEL_CHARS
    assert said("label " + "x" * (instant.MAX_LABEL_CHARS + 1)) is None
    assert said('label "Look here"') == "label:Look here"


def test_the_plan_of_a_label_and_a_screenshot():
    i = instant.match("label Look here")
    assert instant.plan(i, 1000, 800, pointer=(10, 20)) == ['label 10 20 "Look here"']
    assert instant.plan(i, 1000, 800) == ['label 500 400 "Look here"']
    assert instant.plan(instant.match("screenshot"), 1000, 800) == ["copy 0 0 1000 800"]


def test_the_code_stays_ascii():
    # Phrases live in the UTF-8 data files; code that a pipe or a console
    # could mangle holds none of them.
    for path in (
        ROOT / "src" / "heffy" / "instant_lang.py",
        ROOT / "src" / "heffy" / "server" / "local_routines.py",
        Path(__file__),
    ):
        assert path.read_bytes().isascii(), path


def test_a_bad_template_is_refused_not_hung():
    with pytest.raises(ValueError):
        instant_lang.expand("(a|b")
    assert len(instant_lang.expand("(a|b) [c|d] (e|f)")) == 12
