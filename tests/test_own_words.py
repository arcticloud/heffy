import math

import pytest

from heffy import instant, instant_grammar, instant_lang, own_words
from heffy.decide.base import Answer


def test_required_examples():
    assert own_words.asks("что-то тихо, добавь") is True
    assert own_words.asks("make it a bit quieter") is True
    for text in (
        "напиши маме что я опоздаю",
        "delete this file",
        "open Chrome and make it louder",
        "what time is it?",
        "сделай громкость 40",
        "не закрывай окно",
    ):
        assert own_words.asks(text) is False, text


@pytest.mark.parametrize(
    ("true_ru", "false_ru", "true_en", "false_en"),
    [
        # one printable line
        ("сделай потише", "сделай\nпотише", "turn it down a bit", "turn it\ndown"),
        ("сделай потише", "сделай\tпотише", "turn it down a bit", "turn it\tdown"),
        # word limit
        (
            "сделай потише",
            "сделай пожалуйста звук на компьютере немного чуть чуть потише сейчас",
            "make it a bit quieter",
            "please make the sound on this computer a little bit quieter",
        ),
        # character limit
        ("сделай потише", "сделай " + "а" * 75, "make it a bit quieter", "turn the volume down " + "a" * 60),
        # CJK character limit without spaces
        ("もうちょっと静かにして", "あ" * 25, "もうちょっと静かにして", "あ" * 25),
        ("请把声音调小一点", "あ" * 24 + "あ", "もうちょっと静かにして", "あ" * 30),
        # no digit
        ("сделай потише", "сделай громкость 40", "make it a bit quieter", "set volume to 50"),
        # no quote mark
        ("сделай потише", "скажи «привет»", "make it a bit quieter", 'say "hello"'),
        # no @
        ("сделай потише", "сделай тише @user", "make it a bit quieter", "@user make it louder"),
        # no ://
        ("сделай потише", "открой https://example.com", "make it a bit quieter", "open https://example.com"),
        # no dot between two letters
        ("сделай потише", "открой example.com", "make it a bit quieter", "open example.com"),
        # no question mark
        ("сделай потише", "сделай потише？", "make it a bit quieter", "what time is it?"),
        ("сделай потише", "сделай потише؟", "make it a bit quieter", "is it quieter?"),
        # risky
        ("сделай потише", "удали этот файл", "make it a bit quieter", "delete this file"),
        # one clause (filler clauses do not count)
        (
            "Привет, сделай потише",
            "сделай потише и открой хром",
            "Thanks, make it a bit quieter",
            "turn it down and open Chrome",
        ),
        (
            "Сделай потише, пожалуйста",
            "это слишком громко играет музыка, сделай тише",
            "make it a bit quieter, please",
            "turn it down, then open Chrome",
        ),
        # two clauses: only a short comma-joined request without a _THEN word
        (
            "что-то тихо, добавь",
            "сделай тише, потом открой окно",
            "it's too quiet, turn it up",
            "turn it down, then open Chrome",
        ),
        (
            "что-то тихо, добавь",
            "это слишком громко играет музыка, сделай тише",
            "it's too quiet, turn it up",
            "the music is way too loud, turn it down please",
        ),
        (
            "что-то тихо, добавь",
            "open Chrome and make it louder",
            "it's too quiet, turn it up",
            "open Chrome and make it louder",
        ),
        # not opposed
        ("сделай потише", "не закрывай окно", "make it a bit quieter", "don't close the window"),
        # nobody is addressed
        ("сделай потише", "напиши маме что я опоздаю", "make it a bit quieter", "write a letter to Anna"),
        ("сделай потише", "маме напиши что я опоздаю", "make it a bit quieter", "mom make it quieter"),
    ],
)
def test_asks_rules(true_ru, false_ru, true_en, false_en):
    assert own_words.asks(true_ru) is True, true_ru
    assert own_words.asks(false_ru) is False, false_ru
    assert own_words.asks(true_en) is True, true_en
    assert own_words.asks(false_en) is False, false_en


def test_asks_rejects_non_text():
    for value in (None, 5, ["make it quieter"]):
        assert own_words.asks(value) is False


def test_rows_in_browser_and_notepad():
    browser = own_words.rows("windows", "chrome.exe")
    notepad = own_words.rows("windows", "notepad.exe")
    assert "reload" in {row["id"] for row in browser}
    assert "reload" not in {row["id"] for row in notepad}
    assert "volume_down" in {row["id"] for row in notepad}


def test_rows_youtube_page():
    browser = own_words.rows("windows", "chrome.exe")
    youtube = own_words.rows("windows", "chrome.exe", page="youtube")
    other = own_words.rows("windows", "chrome.exe", page="example")
    assert "youtube_play_pause" not in {row["id"] for row in browser}
    assert "youtube_play_pause" not in {row["id"] for row in other}
    assert "youtube_play_pause" in {row["id"] for row in youtube}
    assert "reload" in {row["id"] for row in youtube}
    assert "reload" in {row["id"] for row in other}


def test_rows_never_hold_a_never_id():
    for platform in ("windows", "macos", "linux"):
        for app in ("chrome.exe", "notepad.exe", "explorer.exe", None):
            for page in (None, "youtube"):
                ids = {row["id"] for row in own_words.rows(platform, app, page=page)}
                assert not ids & own_words.NEVER


def test_rows_only_offer_working_rows():
    for row in own_words.rows("windows", "winword.exe"):
        assert "keys" in row
        assert row["wake"] is True
        assert "page" not in row
    assert all("youtube_" not in row["id"] for row in own_words.rows("windows", "notepad.exe", page="youtube"))


def test_question_lists_every_row_once_and_ends_with_none():
    rows = own_words.rows("windows", "chrome.exe", page="youtube")
    question = own_words.question(rows)
    assert question.name == "own_words"
    assert question.kind == "choice"
    assert question.options == [row["id"] for row in rows] + ["none"]
    assert len(question.options) == len(set(question.options))
    lines = question.instructions.splitlines()
    assert lines[0] == (
        "The text is what a person said to a voice assistant on a computer. Pick the command they ask for. "
        "Pick a command only when the whole request is exactly this one action, done to the window, tab, sound or "
        "page in front. A complaint about this computer that one of the commands settles asks for that command: the "
        "sound is too loud means quieter, the screen is too dark means brighter. Pick none when they ask for anything "
        "more or anything else, name a person, a file, a site or a program, ask a question, only talk, or when you are "
        "not sure."
    )
    assert len(lines) == len(rows) + 2
    for row, line in zip(rows, lines[1:-1], strict=True):
        assert line == f"{row['id']}: {instant_lang.expand(row['en'][0])[0]}"
    assert lines[-1] == "none: anything else"


@pytest.mark.parametrize(
    ("spec", "expected"),
    [
        ("openai:gpt-6-luna", True),
        ("openai-decisions:x", True),
        ("decisions", True),
        ("gemini-decision", True),
        ("gemini:gemini-decision-2", True),
        ("jev:model", True),
        ("typesafe:x", True),
        ("nemotron", True),
        ("local", False),
        ("heuristic", False),
        ("none", False),
        ("fake", False),
        ("structured:openai:gpt-6-luna", False),
        ("", False),
        ("unknown", False),
    ],
)
def test_usable(spec, expected):
    assert own_words.usable(spec) is expected


OPTIONS = [{"id": "volume_down"}, {"id": "mute"}]


def test_pick_with_probabilities():
    high = Answer("own_words", "choice", choice="volume_down", probabilities={"volume_down": 0.95, "mute": 0.05})
    low = Answer("own_words", "choice", choice="volume_down", probabilities={"volume_down": 0.5, "mute": 0.5})
    assert own_words.pick(high, OPTIONS) == "volume_down"
    assert own_words.pick(high, ["volume_down", "mute", "none"]) == "volume_down"
    assert own_words.pick(low, OPTIONS) is None


def test_pick_with_confidence():
    high = Answer("own_words", "choice", choice="volume_down", confidence=0.95)
    low = Answer("own_words", "choice", choice="volume_down", confidence=0.5)
    assert own_words.pick(high, OPTIONS) == "volume_down"
    assert own_words.pick(low, OPTIONS) is None


def test_pick_without_probabilities_accepts_choice():
    answer = Answer("own_words", "choice", choice="mute")
    assert own_words.pick(answer, OPTIONS) == "mute"


def test_pick_none_and_odd_answers():
    none = Answer("own_words", "choice", choice="none", probabilities={"none": 0.99})
    assert own_words.pick(none, OPTIONS) is None
    unknown = Answer("own_words", "choice", choice="format_disk", probabilities={"format_disk": 0.99})
    assert own_words.pick(unknown, OPTIONS) is None
    nan = Answer("own_words", "choice", choice="volume_down", probabilities={"volume_down": math.nan})
    assert own_words.pick(nan, OPTIONS) is None
    nan_confidence = Answer("own_words", "choice", choice="volume_down", confidence=math.nan)
    assert own_words.pick(nan_confidence, OPTIONS) is None
    inf = Answer("own_words", "choice", choice="volume_down", confidence=math.inf)
    assert own_words.pick(inf, OPTIONS) is None
    assert own_words.pick(None, OPTIONS) is None
    assert own_words.pick(object(), OPTIONS) is None
    assert own_words.pick(Answer("own_words", "choice", choice=5), OPTIONS) is None
    assert own_words.pick(Answer("own_words", "choice", choice="mute", confidence="0.99"), OPTIONS) is None
    assert own_words.pick(Answer("own_words", "choice", choice="mute", confidence=True), OPTIONS) is None
    assert own_words.pick(Answer("own_words", "choice", choice="mute", probabilities=["mute"]), OPTIONS) is None
    assert (
        own_words.pick(Answer("own_words", "choice", choice="mute", probabilities={"volume_down": 0.99}), OPTIONS)
        is None
    )


def test_intent_matches_grammar_for_each_own_phrase():
    cases = [
        ("reload", "en", "chrome.exe", None),
        ("volume_down", "en", None, None),
        ("volume_down", "ru", None, None),
        ("mute", "ru", None, None),
        ("minimize", "ru", None, None),
        ("youtube_play_pause", "ru", "chrome.exe", "youtube"),
        ("new_tab", "en", "chrome.exe", None),
        ("bold", "ru", "winword.exe", None),
        ("new_folder", "en", "explorer.exe", None),
    ]
    for rule, code, app, page in cases:
        row = instant_grammar.by_id(rule)
        phrase = instant_lang.expand(row[code][0])[0].replace("{x}", "Hello")
        expected = instant_grammar.match(phrase, "windows", app, page=page)
        got = own_words.intent(rule, phrase, "windows", app, page=page)
        assert expected is not None and isinstance(got, instant.Intent), phrase
        assert got == expected, phrase
        assert got.lang == code


def test_intent_uses_language_of_text():
    quiet = own_words.intent("volume_down", "сделай потише", "windows", None)
    quiet_en = own_words.intent("volume_down", "make it quieter", "windows", None)
    assert quiet is not None and quiet.lang == "ru"
    assert quiet_en is not None and quiet_en.lang == "en"


def test_intent_refuses_never_rows_wrong_page_and_unknown_rule():
    assert own_words.intent("close_window", "закрой окно", "windows", "chrome.exe") is None
    assert own_words.intent("youtube_play_pause", "пауза", "windows", "chrome.exe") is None
    assert own_words.intent("youtube_play_pause", "пауза", "windows", "chrome.exe", page="youtube") is not None
    assert own_words.intent("unknown_rule", "сделай потише", "windows", None) is None


def test_by_id_and_row_intent():
    row = instant_grammar.by_id("reload")
    assert row is not None and row["id"] == "reload"
    assert instant_grammar.by_id("unknown_rule") is None
    assert instant_grammar.row_intent(instant_grammar.by_id("type_text"), "windows", None) is None
    assert instant_grammar.row_intent(row, "windows", "notepad.exe") is None
    got = instant_grammar.row_intent(row, "windows", "chrome.exe", "ru")
    assert isinstance(got, instant.Intent) and got.kind == "press" and got.rule == "reload" and got.lang == "ru"
    assert instant_grammar.row_intent(row, "windows", "chrome.exe") == instant_grammar.match(
        "reload", "windows", "chrome.exe", page=None
    )
