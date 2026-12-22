"""Everyday phrases Heffy answers or runs itself: the time, the date and the volume level.

No model, key, network or real input: the session wire tests use the fake WebSocket client.
"""

import asyncio
import json
from datetime import datetime

import pytest

from heffy import instant, instant_everyday
from heffy.commands import Command, parse_line
from heffy.safety.gate import SafetyGate
from brain_host import as_brain_host
from test_instant import NoNetwork, ack, client, send, until

DOWN = "press volumedown"
UP = "press volumeup"


def match(text, platform="windows"):
    return instant.match(text, platform=platform)


# ------------------------------------------------------------------ the phrases
@pytest.mark.parametrize(
    "said, n, lang",
    [
        ("поставь громкость на 50 процентов", 50, "ru"),
        ("сделай громкость 40%", 40, "ru"),
        ("установи звук на 30", 30, "ru"),
        ("громкость 50", 50, "ru"),
        ("звук на 60 процентов", 60, "ru"),
        ("громкость на десять", 10, "ru"),
        ("громкость на двадцать", 20, "ru"),
        ("громкость тридцать", 30, "ru"),
        ("громкость сорок", 40, "ru"),
        ("поставь громкость на пятьдесят", 50, "ru"),
        ("громкость шестьдесят", 60, "ru"),
        ("громкость семьдесят", 70, "ru"),
        ("громкость восемьдесят", 80, "ru"),
        ("громкость девяносто", 90, "ru"),
        ("громкость сто", 100, "ru"),
        ("громкость на максимум", 100, "ru"),
        ("громкость на полную", 100, "ru"),
        ("громкость на минимум", 0, "ru"),
        ("громкость на половину", 50, "ru"),
        ("поставь громкость на 0", 0, "ru"),
        ("поставь громкость на 100 процентов", 100, "ru"),
        ("поставь на 50 процентов", 50, "ru"),
        ("сделай 30%", 30, "ru"),
        ("установи на 100 процентов", 100, "ru"),
        ("Пожалуйста, поставь громкость на 50 процентов!", 50, "ru"),
        ("set the volume to 50 percent", 50, "en"),
        ("turn the volume to 40%", 40, "en"),
        ("set volume at 30", 30, "en"),
        ("volume 50", 50, "en"),
        ("half volume", 50, "en"),
        ("full volume", 100, "en"),
        ("set the volume to ten", 10, "en"),
        ("volume twenty", 20, "en"),
        ("set the volume to thirty percent", 30, "en"),
        ("volume forty", 40, "en"),
        ("set the volume to fifty", 50, "en"),
        ("volume sixty", 60, "en"),
        ("volume seventy", 70, "en"),
        ("volume eighty", 80, "en"),
        ("set the volume to ninety", 90, "en"),
        ("volume hundred", 100, "en"),
        ("set the volume to one hundred percent", 100, "en"),
        ("volume 0", 0, "en"),
        ("volume 100", 100, "en"),
        ("set the volume to half", 50, "en"),
        ("turn the volume to maximum", 100, "en"),
        ("Hey Heffy, set the volume to 50 percent.", 50, "en"),
    ],
)
def test_volume_phrases_ask_for_a_level(said, n, lang):
    got = match(said)
    assert got == instant.Intent("volume", count=n, lang=lang)


@pytest.mark.parametrize(
    "said, kind, lang",
    [
        ("сколько времени", "clock", "ru"),
        ("Сколько сейчас времени?", "clock", "ru"),
        ("который час", "clock", "ru"),
        ("какое сегодня число", "date", "ru"),
        ("Какой сегодня день?", "date", "ru"),
        ("Хеффи, который час?", "clock", "ru"),
        ("what time is it", "clock", "en"),
        ("What's the time?", "clock", "en"),
        ("what's the date", "date", "en"),
        ("what day is it", "date", "en"),
        ("what day is it today?", "date", "en"),
        ("Hey Heffy, what time is it?", "clock", "en"),
    ],
)
def test_time_and_date_phrases_keep_the_language_of_the_question(said, kind, lang):
    got = match(said)
    assert got == instant.Intent(kind, lang=lang)
    assert got.kind in instant.SPOKEN


@pytest.mark.parametrize(
    "said",
    [
        "volume",
        "Volume.",
        "громкость",
        "звук",
        "громкость на",
        "volume 101",
        "громкость 101",
        "volume 1000",
        "громкость 150",
        "volume -1",
        "volume 50.5",
        "громкость пятьдесят пять",
        "громкость 50 рублей",
        "volume to loud",
        "what time is it in Tokyo",
        "сколько времени в Токио",
        "сколько времени займёт дорога",
        "what time is it tomorrow",
        "какое число завтра",
        "what day is it in Tokyo",
        "weather",
        "какая погода",
        "what's the weather",
    ],
)
def test_everything_else_stays_with_the_planner(said):
    assert match(said) is None


def test_volume_alone_and_the_existing_louder_phrases_are_unchanged():
    assert match("volume") is None and match("громкость") is None
    # The grammar rows for louder and quieter still win, with their own 5 presses.
    for said in ("louder", "volume up", "громче"):
        got = match(said)
        assert got is not None and got.kind == "press" and got.keys == ("volumeup",) and got.count == 5


@pytest.mark.parametrize("platform", ["macos", "linux"])
def test_volume_steps_differently_off_windows_so_the_matcher_refuses_volume_there(platform):
    for said in ("volume 50", "set the volume to 50 percent", "half volume", "громкость 50", "громкость на минимум"):
        assert match(said, platform=platform) is None
    # The answers do not touch the volume keys: they work everywhere.
    assert match("what time is it", platform=platform) == instant.Intent("clock", lang="en")
    assert match("какое сегодня число", platform=platform) == instant.Intent("date", lang="ru")


# ------------------------------------------------------------------ the plan
@pytest.mark.parametrize(
    "said, ups",
    [
        ("volume 0", 0),
        ("громкость 0", 0),
        ("громкость на минимум", 0),
        ("volume 100", 50),
        ("громкость на 100 процентов", 50),
        ("full volume", 50),
        ("volume 50", 25),
        ("громкость на половину", 25),
        ("half volume", 25),
        ("громкость 40", 20),
        ("set the volume to sixty percent", 30),
    ],
)
def test_volume_plan_goes_down_to_zero_then_up_to_the_level(said, ups):
    got = match(said)
    assert got is not None and got.kind == "volume"
    lines = instant.plan(got, 640, 400)
    assert lines == [DOWN] * 50 + [UP] * ups
    for line in lines:
        cmd = parse_line(line, width=640, height=400)
        assert isinstance(cmd, Command) and cmd.verb == "press"
        assert tuple(cmd.args["keys"]) in (("volumedown",), ("volumeup",))


@pytest.mark.parametrize("platform", ["windows", "linux"])
def test_volume_keys_are_safe_and_never_ask_the_risk_model(monkeypatch, platform):
    as_brain_host(monkeypatch, platform)
    gate = SafetyGate(platform=platform)
    for text in [DOWN, UP]:
        cmd = parse_line(text, width=640, height=400)
        assert isinstance(cmd, Command) and not gate.needs_risk_check(cmd)
        assert asyncio.run(gate.check(cmd)).action == "allow"


# ------------------------------------------------------------------ the answers
@pytest.mark.parametrize(
    "kind, lang, at, text",
    [
        ("clock", "ru", datetime(2026, 12, 22, 14, 5), "Сейчас 14:05."),
        ("clock", "en", datetime(2026, 12, 22, 14, 5), "It is 2:05 PM."),
        ("clock", "ru", datetime(2026, 12, 22, 9, 7), "Сейчас 9:07."),
        ("clock", "en", datetime(2026, 12, 22, 0, 5), "It is 12:05 AM."),
        ("clock", "en", datetime(2026, 12, 22, 12, 0), "It is 12:00 PM."),
        ("date", "ru", datetime(2026, 12, 22, 14, 5), "Сегодня вторник, 22 декабря."),
        ("date", "en", datetime(2026, 12, 22, 14, 5), "Today is Tuesday, December 22."),
        ("date", "ru", datetime(2026, 3, 8, 0, 0), "Сегодня воскресенье, 8 марта."),
        ("date", "en", datetime(2026, 7, 4, 9, 0), "Today is Saturday, July 4."),
        ("date", "ru", datetime(2026, 7, 4, 9, 0), "Сегодня суббота, 4 июля."),
        ("date", "en", datetime(2026, 1, 1, 9, 0), "Today is Thursday, January 1."),
    ],
)
def test_answer_uses_the_small_tables_and_the_fixed_time(kind, lang, at, text):
    assert instant_everyday.answer(kind, lang, at) == text


def test_time_and_date_are_answered_by_the_session_with_no_model_call(monkeypatch):
    NoNetwork(monkeypatch)
    fixed = datetime(2026, 12, 22, 14, 5)

    async def run():
        async with client("dry-run") as (ws, s):
            monkeypatch.setattr(s.clock, "now", lambda: 0.0)
            monkeypatch.setattr(s.clock, "wall", lambda t: fixed.timestamp())
            for said, answer in [
                ("сколько времени", "Сейчас 14:05."),
                ("который час", "Сейчас 14:05."),
                ("what time is it", "It is 2:05 PM."),
                ("what's the time", "It is 2:05 PM."),
                ("какое сегодня число", "Сегодня вторник, 22 декабря."),
                ("какой сегодня день", "Сегодня вторник, 22 декабря."),
                ("what's the date", "Today is Tuesday, December 22."),
                ("what day is it today", "Today is Tuesday, December 22."),
            ]:
                await send(ws, "input.text.append", text=said)
                say = await until(ws, "say", local=True)
                assert say["text"] == answer
                done = await until(ws, "task.updated", title=said, state="done")
                assert done["local"] == "answer"
                await asyncio.wait_for(s.job, 1)
            assert s.current is None

    asyncio.run(run())


def test_the_time_heard_after_the_name_is_answered_at_once(monkeypatch):
    NoNetwork(monkeypatch)
    fixed = datetime(2026, 12, 22, 14, 5)

    async def run():
        async with client("dry-run") as (ws, s):
            monkeypatch.setattr(s.clock, "now", lambda: 0.0)
            monkeypatch.setattr(s.clock, "wall", lambda t: fixed.timestamp())
            await s.start("what time is it", origin="wake")
            say = await until(ws, "say", local=True)
            assert say["text"] == "It is 2:05 PM."
            done = await until(ws, "task.updated", state="done")
            assert done["local"] == "answer"
            assert done["origin"] == "wake"
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


# ------------------------------------------------------------------ the session path
def test_dry_run_volume_posts_the_presses_in_dry_run_mode_and_presses_nothing(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    NoNetwork(monkeypatch)
    expected = [DOWN] * 50 + [UP] * 25

    async def run():
        async with client("dry-run") as (ws, s):
            await send(ws, "input.text.append", text="громкость на 50 процентов")
            lines = []
            async with asyncio.timeout(20):
                while len(lines) < len(expected):
                    event = json.loads(await ws.recv())
                    if event["type"] != "computer.commands":
                        continue
                    for c in event["data"]["cmds"]:
                        lines.append(c["line"])
                        assert c["mode"] == "dry-run"
                        await ack(ws, c)
            assert lines == expected
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 2)
            assert s.mode == "dry-run"  # every line went out as dry-run: the client posts no input

    asyncio.run(run())


def test_wake_nav_intent_allows_the_answers_and_volume_on_a_direct_windows_client(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("dry-run") as (ws, s):
            for said in ("what time is it", "какое сегодня число"):
                intent = match(said, platform="windows")
                assert s.wake_nav_intent(intent, said, None, "dry-run") is True
                assert s.wake_nav_intent(intent, said, None, "guide") is True
            vol = match("volume 50", platform="windows")
            monkeypatch.setattr(s, "launch_direct", lambda: True)
            s.platform = "windows"
            assert s.wake_nav_intent(vol, "volume 50", None, "background") is True
            assert s.wake_nav_intent(vol, "volume 50", None, "drive") is True
            assert s.wake_nav_intent(vol, "volume 50", None, "dry-run") is False

    asyncio.run(run())
