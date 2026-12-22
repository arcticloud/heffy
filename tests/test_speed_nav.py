"""Wake-driven speed navigation: an exact scroll or an exact browser
navigation phrase (next/previous/new tab, back, forward, find on page) heard
after the wake word runs on the instant path without the planner on a modern
Windows direct client in Background or Drive. The safety gate still decides
every line as before (back and forward keep their usual question); old
clients, other platforms, other modes, other shortcuts and non-browser apps
stay guarded."""

import asyncio
import json
import time

import pytest

from brain_host import as_brain_host
from heffy.decide.fake import FakeDecider
from heffy.decide.local import LocalDecider
from heffy.server import session as session_mod
from test_instant import frame as page_frame
from test_open_launch import DIRECT, LAUNCH
from test_server import ack, client, send
from test_wake import new_session

MODES = ["dry-run", "background", "drive", "guide"]
WINDOWS = dict(platform="windows", capabilities=DIRECT, modes=MODES, drive_consent=True)


async def heard(ws, s, text, *, front=None, focus=None, move_after_scroll=False, error="", user=False):
    """A request heard after the wake word: it starts directly on the
    session (no mic flow), with the frontmost app the client reports.
    Returns (commands, confirmations, final task.updated data)."""
    if front is not None:
        state = dict(held=[], frontmost_app=front)
        if focus is not None:
            state["ax_focus"] = focus
        await send(ws, "client.state", **state)
        for _ in range(50):  # let the socket handler record the report first
            await asyncio.sleep(0)
        assert s.state.get("frontmost_app") == front
    sent, confirmations = [], []
    await s.start(text, user=user, origin=None if user else "wake")
    async with asyncio.timeout(5):
        while True:
            event = json.loads(await ws.recv())
            kind, data = event["type"], event["data"]
            if kind == "computer.commands":
                for cmd in data["cmds"]:
                    sent.append(cmd)
                    if error:
                        await send(
                            ws,
                            "computer.command.results",
                            results=[dict(cmd_id=cmd["cmd_id"], at=1, ok=False, error=error)],
                        )
                    else:
                        await ack(ws, cmd)
                    if move_after_scroll and cmd["line"].startswith("scroll "):
                        await asyncio.sleep(0.05)
                        seq = s.ring.seq + 1
                        await ws.send(page_frame(seq, "gray"))
                        await send(ws, "media.frame.meta", seq=seq, display=7)
            elif kind == "confirm.request":
                confirmations.append(data)
                await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=True)
            elif (
                kind == "task.updated"
                and data.get("title") == text
                and data.get("state") in ("done", "stopped", "failed", "cancelled")
            ):
                return sent, confirmations, data


def routed(
    monkeypatch,
    text,
    *,
    mode="background",
    capabilities=DIRECT,
    platform="windows",
    front=None,
    target=None,
    focus=None,
):
    """The in-memory routing of one wake request: which path it took
    ('instant' or 'planner') and what the instant path was told."""
    as_brain_host(monkeypatch, platform)
    seen = {}

    async def run():
        s, _ = await new_session(monkeypatch, capabilities=capabilities)
        s.modes, s.consent = set(MODES), True
        s.mode, s.target_app = mode, target
        s.platform = platform
        if front is not None:
            s.state["frontmost_app"] = front
        if focus is not None:
            s.state["ax_focus"] = focus
            s.state_t = time.monotonic()

        async def run_instant(t, intent, *a, **kw):
            seen.update(kw, kind=intent.kind, via="instant")

        async def plan(b, t, routine=None):
            seen.update(via="planner", origin=b.gate.origin, request=b.gate.request)

        monkeypatch.setattr(s, "run_instant", run_instant)
        monkeypatch.setattr(s, "plan", plan)
        monkeypatch.setattr(session_mod, "scripted", lambda *_: False)
        d = await s.start(text, origin="wake")
        await s.job
        seen["origin"] = d["origin"]
        seen["wake_task"] = d["task_id"] in s.wake_tasks and d["task_id"] not in s.user_tasks

    asyncio.run(run())
    return seen


# ------------------------------------------------------------- the speed path
def test_a_wake_scroll_runs_without_the_planner_risk_or_a_question(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client("background", **WINDOWS) as (ws, s):
            return await heard(ws, s, "scroll down", move_after_scroll=True)

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ["scroll 64 48 0 360"]
    assert confirmations == [] and decider.calls == []
    assert done["state"] == "done" and done["origin"] == "wake"


def test_a_wake_previous_tab_presses_the_browser_chord_without_the_planner(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client("background", **WINDOWS) as (ws, s):
            return await heard(ws, s, "go to the previous tab", front="chrome.exe")

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ["press control+shift+tab"]
    assert confirmations == [] and decider.calls == []
    assert done["state"] == "done" and done["origin"] == "wake"


def test_a_wake_next_tab_from_a_phrase_table_language(monkeypatch):
    """The Russian phrase table names next_tab, so the chord runs without the
    English tab grammar."""
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)
    text = "\u0441\u043b\u0435\u0434\u0443\u044e\u0449\u0430\u044f \u0432\u043a\u043b\u0430\u0434\u043a\u0430"

    async def run():
        async with client("background", **WINDOWS) as (ws, s):
            return await heard(ws, s, text, front="msedge.exe")

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ["press control+tab"]
    assert confirmations == [] and decider.calls == []
    assert done["state"] == "done" and done["origin"] == "wake"


def test_drive_mode_and_the_reported_frontmost_app(monkeypatch):
    """The speed path also works in Drive with the browser the client
    reports in front (no target app)."""
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client("drive", **WINDOWS) as (ws, s):
            return await heard(ws, s, "next tab", front="Google Chrome")

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ["press control+tab"]
    assert confirmations == [] and decider.calls == []
    assert done["state"] == "done" and done["origin"] == "wake"


def test_the_speed_path_routes_the_intent_and_marks_the_task_wake(monkeypatch):
    seen = routed(monkeypatch, "scroll down")
    assert seen["via"] == "instant" and seen["kind"] == "scroll"
    assert seen["origin"] == "wake" and seen["wake_task"] is True
    assert seen["request"] == "scroll down"


# ------------------------------------------------------------- who is excluded
def test_an_older_client_without_the_direct_capability_plans(monkeypatch):
    seen = routed(monkeypatch, "scroll down", capabilities=LAUNCH)
    assert seen["via"] == "planner" and seen["origin"] == "wake"


def test_a_macos_client_plans(monkeypatch):
    seen = routed(monkeypatch, "scroll down", platform="macos")
    assert seen["via"] == "planner" and seen["origin"] == "wake"


@pytest.mark.parametrize("mode", ["dry-run", "guide"])
def test_dry_run_and_guide_ask_the_planner(monkeypatch, mode):
    seen = routed(monkeypatch, "scroll down", mode=mode)
    assert seen["via"] == "planner" and seen["origin"] == "wake"


def test_without_a_browser_in_front_a_tab_request_plans(monkeypatch):
    seen = routed(monkeypatch, "next tab", front="Notes")
    assert seen["via"] == "planner" and seen["origin"] == "wake"


def test_with_no_app_reported_a_tab_request_plans(monkeypatch):
    seen = routed(monkeypatch, "next tab", front=None)
    assert seen["via"] == "planner" and seen["origin"] == "wake"


@pytest.mark.parametrize(
    "text",
    [
        "find",
        "open the find bar",
        "forward",
        "press ctrl+t",
        "press ctrl+f",
        "press ctrl+r",
        "press alt+left",
        "press alt+right",
        "press ctrl+shift+tab",
        "press ctrl+w",
        "new tab with gmail",
        "go back to the inbox",
        "click",
        "screenshot",
        'type "hello"',
    ],
)
def test_every_other_shortcut_and_action_still_plans(monkeypatch, text):
    seen = routed(monkeypatch, text, front="chrome.exe")
    assert seen["via"] == "planner" and seen["origin"] == "wake"


@pytest.mark.parametrize(
    "text, line",
    [
        ("new tab", "press control+t"),
        ("open a new tab", "press control+t"),
        ("go back", "press option+left"),
        ("go forward", "press option+right"),
        ("atr\u00e1s", "press option+left"),
        ("nueva pesta\u00f1a", "press control+t"),
        ("ir adelante", "press option+right"),
        ("find on page", "press control+f"),
        ("find on this page", "press control+f"),
        ("\u043d\u043e\u0432\u0430\u044f \u0432\u043a\u043b\u0430\u0434\u043a\u0430", "press control+t"),
        ("\u043d\u0430\u0437\u0430\u0434", "press option+left"),
        ("\u0432\u043f\u0435\u0440\u0451\u0434", "press option+right"),
        (
            "\u043d\u0430\u0439\u0434\u0438 \u043d\u0430 \u0441\u0442\u0440\u0430\u043d\u0438\u0446\u0435",
            "press control+f",
        ),
    ],
)
def test_a_wake_browser_navigation_runs_locally_without_the_planner(monkeypatch, text, line):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client("background", **WINDOWS) as (ws, s):
            return await heard(ws, s, text, front="chrome.exe")

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == [line]
    asked = 1 if line in ("press option+left", "press option+right") else 0
    assert len(confirmations) == asked and len(decider.calls) == asked
    assert done["state"] == "done" and done["origin"] == "wake"


@pytest.mark.parametrize(
    "text",
    [
        "new tab",
        "open a new tab",
        "go back",
        "go forward",
        "find on page",
        "find on this page",
        "\u043d\u043e\u0432\u0430\u044f \u0432\u043a\u043b\u0430\u0434\u043a\u0430",
        "\u043d\u0430\u0437\u0430\u0434",
        "\u0432\u043f\u0435\u0440\u0451\u0434",
        "\u043d\u0430\u0439\u0434\u0438 \u043d\u0430 \u0441\u0442\u0440\u0430\u043d\u0438\u0446\u0435",
    ],
)
@pytest.mark.parametrize("front", ["Notes", None])
def test_browser_navigation_outside_a_browser_or_unknown_app_plans(monkeypatch, text, front):
    seen = routed(monkeypatch, text, front=front)
    assert seen["via"] == "planner" and seen["origin"] == "wake"


def test_a_repeat_of_the_last_scroll_still_plans(monkeypatch):
    """A browser is in front, but "again" repeats the last scroll: not the
    exact safe scroll the wake path allows."""
    as_brain_host(monkeypatch, "windows")
    seen = {}

    async def run():
        s, _ = await new_session(monkeypatch, capabilities=DIRECT)
        s.modes, s.mode = set(MODES), "background"
        s.platform = "windows"
        s.state["frontmost_app"] = "chrome.exe"
        s.last_scroll = s.last_instant_scroll = (s.clock.now(), 0, 360)

        async def run_instant(t, intent, *a, **kw):
            seen.update(kw, kind=intent.kind, via="instant")

        async def plan(b, t, routine=None):
            seen.update(via="planner", origin=b.gate.origin)

        monkeypatch.setattr(s, "run_instant", run_instant)
        monkeypatch.setattr(s, "plan", plan)
        monkeypatch.setattr(session_mod, "scripted", lambda *_: False)
        await s.start("again", origin="wake")
        await s.job

    asyncio.run(run())
    assert seen["via"] == "planner" and seen["origin"] == "wake"


# ----------------------------------------------------------- the guard itself
def test_start_instant_refuses_a_disallowed_wake_intent(monkeypatch):
    as_brain_host(monkeypatch, "windows")

    async def run():
        s, _ = await new_session(monkeypatch, capabilities=DIRECT)
        s.modes, s.mode = set(MODES), "background"
        s.platform = "windows"
        s.state["frontmost_app"] = "chrome.exe"
        from heffy import instant

        intent = instant.match("press ctrl+r", platform="windows", app="chrome.exe")
        with pytest.raises(ValueError, match="a wake request runs no instant command"):
            await s.start_instant("press ctrl+r", intent, origin="wake")

    asyncio.run(run())


@pytest.mark.parametrize(
    "text, line",
    [
        ("перейди на вторую вкладку", "press control+2"),
        ("zoom in", "press control+="),
        ("reload", "press control+r"),
        ("undo", "press control+z"),
        ("обнови страницу", "press control+r"),
    ],
)
def test_new_browser_shortcuts_work_with_yandex_in_front(monkeypatch, text, line):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client("background", **WINDOWS) as (ws, s):
            return await heard(ws, s, text, front="browser.exe")

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == [line]
    assert confirmations == [] and decider.calls == []
    assert done["state"] == "done" and done["origin"] == "wake"


def test_a_request_to_close_the_tab_reaches_the_gate(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: LocalDecider())

    async def run():
        async with client("background", **WINDOWS) as (ws, s):
            return await heard(ws, s, "close this tab", front="browser.exe")

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ["press control+w"]
    assert confirmations == [] and done["state"] == "done"


@pytest.mark.parametrize("text", ["напечатай Привет", "paste", "cut", "delete one character"])
def test_editing_shortcuts_require_a_known_nonsecret_focus(monkeypatch, text):
    assert routed(monkeypatch, text, front="notepad.exe")["via"] == "planner"
    password = {"role": "field", "title": "Password"}
    assert routed(monkeypatch, text, front="notepad.exe", focus=password)["via"] == "planner"
    editor = {"role": "field", "title": "Name"}
    assert routed(monkeypatch, text, front="notepad.exe", focus=editor)["via"] == "instant"


@pytest.mark.parametrize("typed", [False, True])
@pytest.mark.parametrize("configured", [False, True])
def test_missing_app_falls_back_to_the_planner_once_if_configured(monkeypatch, typed, configured):
    as_brain_host(monkeypatch, "windows")
    monkeypatch.setattr(session_mod, "scripted", lambda *_: False)
    planned = []
    text = "открой Почта Боба"

    async def run():
        async with client("background", **WINDOWS) as (ws, s):

            def require_key(_):
                if not configured:
                    raise session_mod.MissingKey("openrouter", "TEST_PLANNER_KEY")

            async def plan(b, t, routine=None):
                planned.append((t.title, b.gate.request, b.gate.origin))
                s.tasks.done(t.id)
                s.current = None
                await s.publish_tasks()

            monkeypatch.setattr(s, "require_key", require_key)
            monkeypatch.setattr(s, "plan", plan)
            return await heard(ws, s, text, error="open_not_found", user=typed)

    sent, questions, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ['open "Почта Боба"']
    assert questions == []
    assert planned == ([(text, text, "user" if typed else "wake")] if configured else [])
    assert done["state"] == ("done" if configured else "stopped")


def test_name_then_everyday_shortcut_uses_the_open_conversation(monkeypatch):
    from test_talk import talk_test

    async def scenario(rig):
        await rig.name()
        await rig.say("switch to the second tab")
        await rig.quiet(1.5)
        await rig.until(lambda: bool(rig.ran))
        assert rig.ran == [("press", "control+2", "wake")]
        assert rig.ws.of("confirm.request") == []

    talk_test(monkeypatch, scenario, front="browser.exe")
