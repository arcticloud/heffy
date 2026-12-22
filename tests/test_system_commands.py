"""Brightness and locking the computer by voice or text, with no model.

Nothing here locks this computer or touches its screen: the session tests use the fake WebSocket client, and the
real calls are in the Windows client (clients/windows/src/win/system.rs).
"""

import asyncio
import json
from importlib import resources

import pytest

from brain_host import as_brain_host
from heffy import instant, instant_lang
from heffy.commands import Command, parse_line
from heffy.decide.local import risky
from heffy.safety.gate import SafetyGate
from test_instant import NoNetwork, until
from test_server import ack, client, send

SYSTEM = ("open", "open.launch", "open.launch.direct", "system.basic")
ROWS = {
    row["id"]: row
    for row in json.loads(resources.files("heffy").joinpath("instant_grammar.json").read_text(encoding="utf-8"))
    if "system" in row
}


def match(text, platform="windows"):
    return instant.match(text, platform=platform, app="notepad.exe")


# ------------------------------------------------------------------ the phrases
@pytest.mark.parametrize(
    "said, action, lang",
    [
        ("lock the computer", "lock", "en"),
        ("Lock my PC.", "lock", "en"),
        ("заблокируй компьютер", "lock", "ru"),
        ("Хеффи, заблокируй экран, пожалуйста", "lock", "ru"),
        ("brighter", "brightness +10", "en"),
        ("make the screen a bit brighter", "brightness +10", "en"),
        ("dim the screen", "brightness -10", "en"),
        ("ярче", "brightness +10", "ru"),
        ("сделай экран темнее", "brightness -10", "ru"),
        ("убавь яркость", "brightness -10", "ru"),
        ("brightness 40", "brightness 40", "en"),
        ("set the brightness to 30 percent", "brightness 30", "en"),
        ("set the screen brightness to half", "brightness 50", "en"),
        ("яркость 60", "brightness 60", "ru"),
        ("поставь яркость на 70 процентов", "brightness 70", "ru"),
        ("яркость на пятьдесят", "brightness 50", "ru"),
        ("яркость на максимум", "brightness 100", "ru"),
        ("full brightness", "brightness 100", "en"),
        ("яркость на минимум", "brightness 5", "ru"),
        ("bildschirm sperren", "lock", "de"),
        ("sube el brillo", "brightness +10", "es"),
        ("锁屏", "lock", "zh"),
        ("画面をロックして", "lock", "ja"),
    ],
)
def test_phrases_ask_for_one_system_action_on_windows_only(said, action, lang):
    got = match(said)
    assert got is not None and (got.kind, got.text, got.lang) == ("system", action, lang)
    (line,) = instant.plan(got, 0, 0)
    assert line == f"system {action}" and isinstance(parse_line(line), Command)
    assert match(said, "macos") is None and match(said, "linux") is None


@pytest.mark.parametrize(
    "said",
    [
        "lock the door",
        "lock it",
        "unlock the computer",
        "lock the file",
        "заблокируй пользователя",
        "заблокируй сайт",
        "сделай фото ярче",
        "сделай кнопку темнее",
        "make the photo brighter",
        "brightness",
        "brightness 101",
        "яркость 150",
        "what is the brightness",
        "какая сейчас яркость",
        "restart the computer",
        "выключи компьютер",
    ],
)
def test_everything_else_stays_with_the_planner(said):
    assert match(said) is None


def test_no_phrase_of_these_commands_counts_as_dangerous_in_any_language():
    """After the name a dangerous request is asked first. Dimming and locking are not: nothing is lost."""
    assert set(ROWS) == {"brightness_up", "brightness_down", "brightness_max", "brightness_min", "lock_computer"}
    for code in instant_lang.LANGS:
        lang = instant_lang.load(code)
        for row_id, row in ROWS.items():
            templates = row.get(code) or lang.everyday[row_id]
            for phrase in (p for template in templates for p in instant_lang.expand(template)):
                assert not risky(phrase), (code, phrase)


# ------------------------------------------------------------------ the line and the gate
def test_only_exact_lines_are_commands_and_prose_is_not():
    assert parse_line("system lock").args == {"action": "lock"}
    assert parse_line("system brightness -10").args == {"action": "brightness", "level": -10, "relative": True}
    for prose in ("System settings are open.", "system", "system brightness 101", "system lock now", "system shutdown"):
        assert parse_line(prose) is None


@pytest.mark.parametrize("line", ["system lock", "system brightness 60"])
def test_a_model_never_gets_to_send_it(monkeypatch, line):
    for platform, origin, allowed in [
        ("windows", None, False),
        ("windows", "user", False),
        ("windows", "wake", False),
        ("windows", "mcp", False),
        ("macos", "instant", False),
        ("windows", "instant", True),
    ]:
        as_brain_host(monkeypatch, platform)
        gate = SafetyGate(platform=platform)
        gate.origin = origin
        verdict = asyncio.run(gate.check(parse_line(line)))
        assert verdict.action == ("allow" if allowed else "deny"), (platform, origin)


# ------------------------------------------------------------------ the session
async def one_command(ws):
    return (await until(ws, "computer.commands"))["cmds"]


def windows_client(mode, capabilities=SYSTEM):
    return client(
        mode,
        platform="windows",
        capabilities=list(capabilities),
        modes=["dry-run", "background", "drive"],
        drive_consent=True,
    )


@pytest.mark.parametrize("mode", ["dry-run", "background", "drive"])
def test_a_typed_request_sends_one_line_with_the_number_of_its_task(monkeypatch, mode):
    as_brain_host(monkeypatch, "windows")
    net = NoNetwork(monkeypatch)

    async def run():
        async with windows_client(mode) as (ws, s):
            await send(ws, "input.text.append", text="яркость 60")
            active = await until(ws, "task.updated", state="active")
            assert (active["planned_by"], active["local"], active["origin"]) == ("builtin", "command", "user")
            (cmd,) = await one_command(ws)
            assert cmd["line"] == "system brightness 60" and cmd["mode"] == mode
            assert cmd["task_id"] == str(active["task_id"])
            await ack(ws, cmd)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 2)

    asyncio.run(run())
    assert not net.calls


def test_a_request_after_the_name_runs_at_once_and_asks_nothing(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    NoNetwork(monkeypatch)

    async def run():
        async with windows_client("drive") as (ws, s):
            await s.start("ярче", origin="wake")
            active = await until(ws, "task.updated", state="active")
            assert (active["planned_by"], active["origin"]) == ("builtin", "wake")
            (cmd,) = await one_command(ws)
            assert cmd["line"] == "system brightness +10"
            await ack(ws, cmd)
            await until(ws, "task.updated", state="done")

    asyncio.run(run())


@pytest.mark.parametrize("said, words", [("lock my computer", "Locking."), ("заблокируй компьютер", "Блокирую.")])
def test_locking_is_said_before_it_is_done(monkeypatch, said, words):
    as_brain_host(monkeypatch, "windows")
    NoNetwork(monkeypatch)

    async def run():
        async with windows_client("background") as (ws, s):
            await send(ws, "input.text.append", text=said)
            seen = []
            async with asyncio.timeout(3):
                while "computer.commands" not in seen:
                    event = json.loads(await ws.recv())
                    seen.append(event["type"])
                    if event["type"] == "say":
                        assert event["data"]["text"] == words and event["data"]["local"] is True
                    if event["type"] == "computer.commands":
                        (cmd,) = event["data"]["cmds"]
            assert "say" in seen and cmd["line"] == "system lock"
            await ack(ws, cmd)
            await until(ws, "task.updated", state="done")

    asyncio.run(run())


@pytest.mark.parametrize(
    "said, error, message",
    [
        ("яркость 60", "brightness_unsupported", "Этот монитор не даёт программам менять яркость."),
        ("brighter", "brightness_unsupported", "This monitor does not let programs change its brightness."),
        ("dim the screen", "system_timeout", "The screen did not take the new brightness. Say it once more."),
        ("lock the pc", "system_failed", "Windows did not lock the computer. Press Win+L."),
    ],
)
def test_a_refusal_is_one_plain_sentence_in_the_language_of_the_request(monkeypatch, said, error, message):
    as_brain_host(monkeypatch, "windows")
    NoNetwork(monkeypatch)

    async def run():
        async with windows_client("drive") as (ws, s):
            await send(ws, "input.text.append", text=said)
            (cmd,) = await one_command(ws)
            await send(
                ws,
                "computer.command.results",
                results=[dict(cmd_id=cmd["cmd_id"], at=1, ok=False, error=error)],
            )
            assert (await until(ws, "error"))["message"] == message
            await until(ws, "task.updated", state="stopped")

    asyncio.run(run())


@pytest.mark.parametrize(
    "mode, capabilities, start",
    [
        ("drive", ("open", "open.launch", "open.launch.direct"), dict(user=True)),  # an older client
        ("dry-run", ("system.basic",), dict(user=True)),  # nothing is done for real in this Dry-run
        ("drive", SYSTEM, dict(origin="mcp")),  # another agent asked, not the person
    ],
)
def test_it_goes_to_the_planner_when_it_may_not_run(monkeypatch, mode, capabilities, start):
    as_brain_host(monkeypatch, "windows")
    NoNetwork(monkeypatch)
    ran = []

    async def run():
        async with windows_client(mode, capabilities) as (ws, s):

            async def no_instant(*a, **kw):
                ran.append(a)

            monkeypatch.setattr(s, "run_instant", no_instant)
            with pytest.raises(Exception, match="Demo model|a model was built"):  # both are said by the planner's path
                await s.start("lock the computer", **start)

    asyncio.run(run())
    assert not ran
