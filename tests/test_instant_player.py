import asyncio
import json

import pytest

from brain_host import as_brain_host
from heffy import instant, instant_grammar, instant_lang
from heffy.commands import parse_line
from heffy.decide.fake import FakeDecider
from heffy.safety.gate import SafetyGate
from heffy.server import session as session_mod
from test_speed_nav import WINDOWS, client, heard
from test_talk import talk_test

YOUTUBE = {"role": "document", "page": "youtube", "program": "chrome.exe"}


def match(phrase, *, page="youtube", platform="windows", app="chrome.exe"):
    return instant.match(phrase, platform=platform, app=app, page=page)


@pytest.mark.parametrize(
    "en, ru, key",
    [
        ("pause", "на паузу", "k"),
        ("make the video full screen", "разверни видео", "f"),
        ("exit full screen", "сверни видео", "f"),
        ("subtitles", "субтитры", "c"),
        ("theater mode", "режим кинотеатра", "t"),
        ("mini player", "мини-плеер", "i"),
        ("next video", "следующее видео", "shift+n"),
        ("previous video", "предыдущее видео", "shift+p"),
        ("from the start", "с начала", "0"),
        ("faster", "быстрее", "shift+."),
        ("slower", "медленнее", "shift+,"),
    ],
)
def test_player_shortcuts_on_both_platforms(en, ru, key):
    for platform in ("windows", "macos"):
        for phrase in (en, ru):
            intent = match(phrase, platform=platform)
            assert intent.page == "youtube"
            assert instant.plan(intent, 100, 100) == [f"press {key}"]
            ordinary = match(phrase, platform=platform, page=None)
            assert ordinary is None or ordinary.page is None


@pytest.mark.parametrize("page", [None, "other"])
def test_general_shortcuts_keep_their_meaning(page):
    assert match("full screen", page=page).keys == ("f11",)
    assert match("full screen", page=page, platform="macos").keys == ("control", "cmd", "f")
    assert match("pause", page=page).keys == ("playpause",)
    assert match("faster", page=page) is None
    assert match("subtitles", app="notepad.exe") is None


@pytest.mark.parametrize(
    "phrase, keys",
    [
        ("skip ahead", ["l"]),
        ("перемотай вперёд", ["l"]),
        ("назад на 10 секунд", ["j"]),
        ("skip ahead 30 seconds", ["l"] * 3),
        ("skip ahead fifteen seconds", ["l", "right"]),
        ("skip twenty-five seconds back", ["j", "j", "left"]),
        ("отмотай на двадцать семь секунд назад", ["j", "j", "left"]),
        ("перемотай вперёд на полторы минуты", ["l"] * 9),
        ("go back a minute", ["j"] * 6),
        ("skip ahead two minutes", ["l"] * 12),
        ("skip ahead 10 minutes", ["l"] * 60),
        ("skip ahead six hundred seconds", ["l"] * 60),
        ("rewind 8 seconds", ["j"]),
        ("rewind 2.5 seconds", ["left"]),
        ("skip ahead 2 seconds", []),
    ],
)
def test_seek_amounts_round_to_five_seconds(phrase, keys):
    assert instant.plan(match(phrase), 100, 100) == [f"press {key}" for key in keys]
    assert match(phrase, page=None) is None


@pytest.mark.parametrize(
    "phrase, up",
    [
        ("speed 0.25", 0),
        ("speed 1.5", 5),
        ("скорость полтора", 5),
        ("двойная скорость", 7),
        ("нормальная скорость", 3),
        ("speed one point two five", 4),
        ("установи скорость на один и семьдесят пять", 6),
        ("speed 1,75x", 6),
        ("quarter speed", 0),
    ],
)
def test_speed_resets_to_a_quarter_then_steps_up(phrase, up):
    assert instant.plan(match(phrase), 100, 100) == ["press shift+,"] * 7 + ["press shift+."] * up
    assert match(phrase, page=None) is None


@pytest.mark.parametrize(
    "phrase",
    [
        "skip ahead 601 seconds",
        "skip ahead 11 minutes",
        "перемотай на одиннадцать минут назад",
        "skip ahead thirty pages",
        "speed 1.6",
        "скорость 3",
        "how do I turn on subtitles",
    ],
)
def test_non_player_requests_or_invalid_amounts_go_to_the_planner(phrase):
    assert match(phrase) is None


@pytest.mark.parametrize(
    "role",
    ["textfield", "AXSearchField", "textarea", "combobox", "edit", "securefield", "field", "", "unknown", None],
)
def test_search_or_unknown_focus_has_no_player_letters(role):
    focus = {**YOUTUBE, "role": role}
    session = object.__new__(session_mod.Session)
    session.state = {"frontmost_app": "chrome.exe", "ax_focus": focus}
    session.target_app = None
    assert session.input_page() is None
    assert match("full screen", page=session.input_page()).keys == ("f11",)
    assert match("subtitles", page=session.input_page()) is None


@pytest.mark.parametrize(
    ("title", "page"),
    [("", "youtube"), ("YouTube Video Player", "youtube"), ("Add a comment...", None), ("Введите комментарий", None)],
)
def test_the_comment_box_is_a_group_that_takes_text(title, page):
    session = object.__new__(session_mod.Session)
    session.platform, session.target_app = "windows", None
    session.state = {"ax_focus": {**YOUTUBE, "role": "group", "title": title}}
    assert session.input_page() == page


@pytest.mark.parametrize("code", instant_lang.LANGS)
def test_every_language_controls_the_player(code):
    rows = [row for row in instant_grammar._load()[0].values() if row.get("page") == "youtube"]
    assert rows
    for row in rows:
        templates = row.get(code) or instant_lang.load(code).everyday[row["id"]]
        for phrase in [phrase for template in templates for phrase in instant_lang.expand(template)]:
            found = match(phrase)
            assert found is not None and found.rule == row["id"], (code, phrase)


def test_input_page_uses_the_app_and_the_latest_focus():
    session = object.__new__(session_mod.Session)
    session.platform, session.target_app = "windows", None
    session.state = {"ax_focus": YOUTUBE}
    assert session.input_page() == "youtube"
    session.target_app = "notepad.exe"
    assert session.input_page() is None
    session.target_app = "chrome.exe"
    assert session.input_page() == "youtube"
    session.state["ax_focus"] = {**YOUTUBE, "program": "cmd.exe"}
    assert session.input_page() is None
    session.state = {}
    assert session.input_page() is None


@pytest.mark.parametrize(
    "phrase, lines",
    [
        ("full screen", ["press f"]),
        ("next video", ["press shift+n"]),
        ("from the start", ["press 0"]),
        ("skip ahead 25 seconds", ["press l", "press l", "press right"]),
        ("speed 1.5", ["press shift+,"] * 7 + ["press shift+."] * 5),
        ("skip ahead 2 seconds", []),
    ],
)
def test_player_goes_through_the_wire_gate_without_a_model_or_confirmation(monkeypatch, phrase, lines):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client("background", **WINDOWS) as (ws, session):
            return await heard(ws, session, phrase, front="chrome.exe", focus=YOUTUBE)

    sent, questions, done = asyncio.run(run())
    assert [cmd["line"] for cmd in sent] == lines
    assert questions == [] and decider.calls == []
    assert done["state"] == "done" and done["origin"] == "wake"


def test_player_focus_is_rechecked_before_dispatch():
    page = "youtube"
    gate = SafetyGate()
    gate.player_page = lambda: page
    cmd = parse_line("press f")
    verdict = asyncio.run(gate.assess(cmd))
    assert verdict.action == "allow"
    page = None
    assert gate.ordered_verdict(cmd, verdict).action == "deny"


def test_name_then_player_command_has_no_questions(monkeypatch):
    async def scenario(rig):
        state = {"frontmost_app": "chrome.exe", "ax_focus": YOUTUBE}
        await rig.s.receive(json.dumps({"type": "client.state", "data": state}))
        await rig.name()
        await rig.say("skip ahead 25 seconds")
        await rig.quiet(1.5)
        await rig.until(lambda: bool(rig.ran))
        assert rig.ran == [("keys", "", "wake")]
        assert rig.ws.of("confirm.request") == []

    talk_test(monkeypatch, scenario, front="chrome.exe")
