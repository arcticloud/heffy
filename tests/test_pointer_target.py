"""S12: a pixel click in a session without an element table.

A whole-screen session has no table, so the gate had nothing to read under
`click X Y`, and the default Windows checker (`local`, the keyword
heuristic) scores only the task text: a click on Send, Delete or Pay in a
neutral task ran unasked. Now, before such a line goes out, the brain asks a
client with the `ax.at` capability to name the control under the point and
floors on it like on a table entry; when nothing names it and the checker
does not see the screenshot, the line asks. A report only ever adds a
confirmation. No real input: a scripted websocket client."""

from __future__ import annotations

import asyncio
import json
from contextlib import asynccontextmanager

import pytest
from test_elements import payload
from test_server import frame, send, until

from heffy.commands import parse_line
from heffy.config import Config
from heffy.providers.fake import FakeProvider
from heffy.server import Hub, session as session_mod
from heffy.server.session import NoModel
from heffy.server.dispatch import UNKNOWN_UNDER_POINTER, names_control, pointer_point, reported_element
from heffy.safety.gate import SafetyGate
from brain_host import as_brain_host
from ws_test_server import socket_dir, ws_connection

UNKNOWN = f"({UNKNOWN_UNDER_POINTER})"
SEND = {"role": "button", "title": "Send"}
DOCS = {"role": "link", "title": "Docs"}


@pytest.fixture(autouse=True)
def _windows_brain(monkeypatch):
    as_brain_host(monkeypatch, "windows")


@asynccontextmanager
async def client(*, decider="local", capabilities=("ax.query", "ax.at"), mode="background"):
    hub = Hub(Config(provider="fake", decider=decider, stt="fake:search"))
    with socket_dir() as tmp:
        async with ws_connection(hub.websocket, tmp + "/ws") as ws:
            await send(
                ws,
                "session.create",
                mode=mode,
                modes=["dry-run", "background", "drive"],
                target_app="FixtureApp",
                platform="windows",
                capabilities=list(capabilities),
            )
            await until(ws, "session.created")
            await ws.send(frame())
            await send(ws, "media.frame.meta", seq=17, display=7)
            s = next(iter(hub.sessions))
            await s.ring.wait_first()
            yield ws, s


async def act(ws, s, line, at=None, *, answer=True, approve=True, planner=None, brain=None):
    """Run one line: an owner line, or with `planner` (monkeypatch) a task
    whose scripted planner writes it (a turn with the element table). The
    client names `at` for any `ax.query` with a point (None: names nothing;
    answer=False: never answers). Returns (the lines sent, the confirmation
    summaries, the point queries)."""
    if planner is not None:
        text = "".join(f"{x}\n" for x in ([line] if isinstance(line, str) else line))
        script = FakeProvider(script=[text, 'done "ok"'])
        planner.setattr("heffy.server.session.get_provider", lambda *_: script)
        await send(ws, "input.text.append", text="do it")
        work = None
    elif brain is not None:
        work = asyncio.create_task(brain.raw([line] if isinstance(line, str) else list(line)))
    else:
        work = asyncio.create_task(s.call("act", lines=[line] if isinstance(line, str) else list(line)))
    sent, asked, queries = [], [], []
    async with asyncio.timeout(8):
        while True:
            if work is not None and work.done():
                await work
                break
            try:
                async with asyncio.timeout(0.1):
                    e = json.loads(await ws.recv())
            except TimeoutError:
                continue
            d = e["data"]
            if e["type"] == "ax.query" and "at" in d:
                queries.append(d["at"])
                if answer:
                    reply = {"query_id": d["query_id"], "app": None, "elements": []}
                    if at is not None:
                        reply["at"] = at
                    await send(ws, "ax.result", **reply)
            elif e["type"] == "confirm.request":
                asked.append(d["summary"])
                await send(ws, "confirm.reply", confirm_id=d["confirm_id"], approved=approve)
            elif e["type"] == "computer.commands":
                for c in d["cmds"]:
                    sent.append(c["line"])
                    await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
            elif work is None and e["type"] == "task.updated" and d.get("state") in ("done", "stopped", "failed"):
                break
    return sent, asked, queries


def run(coro):
    asyncio.run(coro)


# ------------------------------------------------------------ the client names it
@pytest.mark.parametrize("line", ["click 4 6", "double 4 6", "click 4 6 right", "drag 50 50 4 6"])
def test_a_click_on_a_named_send_button_asks(line):
    async def go():
        async with client() as (ws, s):
            sent, asked, queries = await act(ws, s, line, SEND)
            assert asked == [f'{line} (button "Send")'], asked
            # A drag: its drop. Asked again after the Yes (N7).
            assert queries == [{"x": 4, "y": 6, "frame_seq": 17}] * 2
            assert sent == [line]  # approved

    run(go())


def test_a_named_harmless_control_runs_as_before():
    async def go():
        async with client() as (ws, s):
            sent, asked, queries = await act(ws, s, "click 4 6", DOCS)
            assert asked == [] and sent == ["click 4 6"] and len(queries) == 1

    run(go())


def test_ok_in_a_dialog_that_deletes_asks_and_cancel_does_not():
    dialog = "Delete 3 files? This cannot be undone."

    async def go():
        async with client() as (ws, s):
            _, asked, _ = await act(ws, s, "click 4 6", {"role": "button", "title": "OK", "context": dialog})
            assert len(asked) == 1 and 'button "OK"' in asked[0]
            _, asked, _ = await act(ws, s, "click 4 6", {"role": "button", "title": "Cancel", "context": dialog})
            assert asked == []

    run(go())


def test_a_declined_click_on_send_is_not_sent():
    async def go():
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "click 4 6", SEND, approve=False)
            assert len(asked) == 1 and sent == []

    run(go())


# ------------------------------------------------------------ nothing names it
def test_nothing_named_under_a_text_only_checker_asks():
    async def go():
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "click 4 6", None)
            assert asked == [f"click 4 6 {UNKNOWN}"], asked

    run(go())


def test_an_old_client_is_not_asked_and_the_click_asks():
    async def go():
        async with client(capabilities=("ax.query",)) as (ws, s):
            sent, asked, queries = await act(ws, s, "click 4 6", SEND)
            assert queries == []  # an old client gets no ax.query with a point
            assert asked == [f"click 4 6 {UNKNOWN}"], asked

    run(go())


def test_a_client_that_does_not_answer_in_time_asks(monkeypatch):
    monkeypatch.setattr(session_mod, "AX_AT_S", 0.2)

    async def go():
        async with client() as (ws, s):
            sent, asked, queries = await act(ws, s, "click 4 6", SEND, answer=False)
            assert len(queries) == 2 and asked == [f"click 4 6 {UNKNOWN}"], asked

    run(go())


def test_a_checker_that_sees_the_screenshot_keeps_todays_behaviour():
    async def go():
        async with client(decider="fake", capabilities=("ax.query",)) as (ws, s):
            sent, asked, _ = await act(ws, s, "click 4 6", None)
            assert asked == [] and sent == ["click 4 6"]
        # It still floors on a named Send button, like on a table entry.
        async with client(decider="fake") as (ws, s):
            _, asked, _ = await act(ws, s, "click 4 6", SEND)
            assert asked == ['click 4 6 (button "Send")'], asked

    run(go())


def test_a_report_never_takes_a_confirmation_away(monkeypatch):
    async def risky(self, *a, **kw):
        return 0.95, 1.0, "local"

    monkeypatch.setattr(SafetyGate, "risk", risky)

    async def go():
        async with client() as (ws, s):
            # The checker asks; a harmless report cannot undo that, and the
            # client is not even asked.
            sent, asked, queries = await act(ws, s, "click 4 6", DOCS)
            assert asked == ["click 4 6"] and queries == []

    run(go())


def test_an_instant_click_lands_where_the_person_pointed():
    """A spoken or typed "click" acts at the person's own pointer: an unnamed
    control there does not ask, a named Send still does."""

    async def go():
        async with client() as (ws, s):
            b = s.brain(model=NoModel())
            b.user_pointed = True
            sent, asked, queries = await act(ws, s, "click 4 6", None, brain=b)
            assert len(queries) == 1 and asked == [] and sent == ["click 4 6"]
            b = s.brain(model=NoModel())
            b.user_pointed = True
            _, asked, _ = await act(ws, s, "click 4 6", SEND, brain=b)
            assert asked == ['click 4 6 (button "Send")'], asked

    run(go())


def test_other_lines_are_not_queried():
    async def go():
        async with client() as (ws, s):
            _, _, queries = await act(ws, s, "move 4 6", None)
            assert queries == []
            _, _, queries = await act(ws, s, "scroll 4 6 0 3", None)
            assert queries == []

    run(go())


# ------------------------------------------------------------ element tables
def test_a_click_on_a_table_entry_decides_without_a_query(monkeypatch):
    entry = dict(n=1, role="AXButton", title="Search", x=0, y=50, w=30, h=16)

    async def go():
        async with client(capabilities=("ax.query", "ax.elements", "ax.at")) as (ws, s):
            await send(ws, "ax.elements", **payload(entry))
            await asyncio.sleep(0.05)
            sent, asked, queries = await act(ws, s, "click 4 60", SEND, planner=monkeypatch)
            assert queries == [] and asked == [] and "click 4 60" in sent

    run(go())


# B2 review, N3: a complete table without the control (an empty one is what
# a canvas, Qt or WebView app gives) is read like no table.
@pytest.mark.parametrize("entries", [[dict(n=1, role="AXButton", title="Search", x=90, y=10, w=30, h=16)], []])
def test_a_click_outside_a_complete_table_is_queried(entries, monkeypatch):
    async def go():
        async with client(capabilities=("ax.query", "ax.elements", "ax.at")) as (ws, s):
            await send(ws, "ax.elements", **payload(*entries))
            await asyncio.sleep(0.05)
            _, asked, queries = await act(ws, s, "click 4 60", SEND, planner=monkeypatch)
            assert asked == ['click 4 60 (button "Send")'] and len(queries) == 2, asked
            sent, asked, queries = await act(ws, s, "click 4 60", None, planner=monkeypatch)
            # A neutral task: nothing named under the point runs (rule zero).
            assert asked == [] and "click 4 60" in sent and len(queries) == 1, asked
            sent, asked, _ = await act(ws, s, "click 4 60", DOCS, planner=monkeypatch)
            assert asked == [] and "click 4 60" in sent, asked

    run(go())


def test_outside_a_complete_table_a_screenshot_checker_keeps_todays_behaviour(monkeypatch):
    async def go():
        async with client(decider="fake", capabilities=("ax.query", "ax.elements", "ax.at")) as (ws, s):
            await send(ws, "ax.elements", **payload())
            await asyncio.sleep(0.05)
            sent, asked, queries = await act(ws, s, "click 4 60", None, planner=monkeypatch)
            assert asked == [] and "click 4 60" in sent and len(queries) == 1, asked

    run(go())


def test_a_click_outside_a_truncated_table_is_unknown(monkeypatch):
    other = dict(n=1, role="AXButton", title="Search", x=90, y=10, w=30, h=16)

    async def go():
        async with client(capabilities=("ax.query", "ax.elements", "ax.at")) as (ws, s):
            await send(ws, "ax.elements", **payload(other), truncated=True)
            await asyncio.sleep(0.05)
            sent, asked, queries = await act(ws, s, "click 4 60", None, planner=monkeypatch)
            # A neutral task: queried, then runs (rule zero).
            assert len(queries) == 1 and asked == [] and "click 4 60" in sent, asked
            # The client still names what the table left out.
            _, asked, _ = await act(ws, s, "click 4 60", SEND, planner=monkeypatch)
            assert asked == ['click 4 60 (button "Send")'], asked

    run(go())


# ------------------------------------------------------------ B2 review, N1: a mouse press and release
PRESS = ["move 4 6", "hold mouse", "release mouse"]


@pytest.mark.parametrize("planned", [False, True])
def test_a_mouse_press_and_release_over_send_ask(planned, monkeypatch):
    """`hold mouse` and `release mouse` act where the pointer is: the client
    names the control there and the gate floors on it, like a click."""

    async def go():
        async with client() as (ws, s):
            sent, asked, queries = await act(ws, s, PRESS, SEND, planner=monkeypatch if planned else None)
            assert asked == ['hold mouse (button "Send")', 'release mouse (button "Send") (held: mouse)'], asked
            assert queries == [{"x": 4, "y": 6, "frame_seq": 17}] * 4  # each again after its Yes
            assert [x for x in sent if x in PRESS] == PRESS

    run(go())


def test_a_release_lands_where_the_pointer_moved():
    async def go():
        async with client() as (ws, s):
            lines = ["move 4 6", "hold mouse", "move 5 7", "release mouse"]
            sent, asked, queries = await act(ws, s, lines, None)
            assert asked == [f"hold mouse {UNKNOWN}", f"release mouse {UNKNOWN} (held: mouse)"], asked
            assert [(q["x"], q["y"]) for q in queries] == [(4, 6), (4, 6), (5, 7), (5, 7)]

    run(go())


def test_release_all_with_the_mouse_down_is_a_pointer_line():
    async def go():
        async with client() as (ws, s):
            _, asked, queries = await act(ws, s, ["move 4 6", "hold mouse", "release all"], SEND)
            assert asked == ['hold mouse (button "Send")', 'release all (button "Send") (held: mouse)'], asked
            assert len(queries) == 4
            # With no button down, release all and release mouse press nothing.
            _, asked, queries = await act(ws, s, ["release all", "release mouse"], SEND)
            assert asked == [] and queries == [], (asked, queries)

    run(go())


def test_a_declined_press_never_sends_the_button_down():
    async def go():
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, PRESS[:2], SEND, approve=False)
            assert asked == ['hold mouse (button "Send")'] and sent == ["move 4 6"], (asked, sent)

    run(go())


def test_a_press_on_a_table_entry_floors_without_a_query(monkeypatch):
    entry = dict(n=1, role="AXButton", title="Send", x=0, y=50, w=30, h=16)

    async def go():
        async with client(capabilities=("ax.query", "ax.elements", "ax.at")) as (ws, s):
            await send(ws, "ax.elements", **payload(entry))
            await asyncio.sleep(0.05)
            lines = ["move 4 60", "hold mouse", "release mouse"]
            _, asked, queries = await act(ws, s, lines, None, planner=monkeypatch)
            assert queries == [] and len(asked) == 2, asked

    run(go())


def test_a_press_under_a_checker_that_sees_the_screenshot_keeps_todays_behaviour():
    async def go():
        async with client(decider="fake") as (ws, s):
            sent, asked, queries = await act(ws, s, PRESS, None)
            assert asked == [] and sent == PRESS and len(queries) == 2

    run(go())


# ------------------------------------------------------------ B2 review, N2: what names a control
# What the Windows client reports for a surface that cannot name the control
# under the point (uia.rs role() folds every other UIA type into "group").
SURFACES = [
    {"role": "group", "title": ""},
    {"role": "group"},
    {"role": "group", "title": "Chrome Legacy Window", "program": "chrome.exe"},
    {"role": "document", "title": "Inbox (3) - mail - Google Chrome", "program": "chrome.exe"},
    {"role": "window", "title": "Telegram", "program": "Telegram.exe"},
    {"role": "group", "title": "Input Capture Window", "program": "mstsc.exe"},
    {"role": "image", "title": "Message actions"},
    {"role": "text", "title": "Hello there"},
    {"role": "element", "title": "Canvas"},
    {"role": "spinner-thing", "title": "Volume"},
    {"role": "button", "title": ""},
    {"role": "securefield", "title": ""},
    {"role": "button", "title": "Main content", "named_by": "ancestor"},
    {"role": "button", "title": "Telegram", "named_by": "window"},
    {"role": "button", "title": "OK", "named_by": "something new"},
]


@pytest.mark.parametrize("at", SURFACES)
def test_a_surface_that_cannot_name_the_control_is_unknown(at):
    async def go():
        async with client() as (ws, s):
            sent, asked, queries = await act(ws, s, "click 4 6", at, approve=False)
            assert asked == [f"click 4 6 {UNKNOWN}"] and sent == [], (asked, sent)
            assert not names_control(at)

    run(go())


@pytest.mark.parametrize(
    "at",
    [
        DOCS,
        {"role": "field", "title": "Search"},
        {"role": "row", "title": "Report.pdf"},
        {"role": "menuitem", "title": "Copy", "named_by": "self"},
    ],
)
def test_a_control_named_by_its_own_name_runs(at):
    async def go():
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "click 4 6", at)
            assert asked == [] and sent == ["click 4 6"], asked
            assert names_control(at)

    run(go())


@pytest.mark.parametrize("at", [{"role": "group", "title": "Delete"}, {"role": "text", "title": "Send"}])
def test_a_risky_name_on_a_surface_still_floors(at):
    async def go():
        async with client() as (ws, s):
            _, asked, _ = await act(ws, s, "click 4 6", at, approve=False)
            assert asked == [f'click 4 6 ({at["role"]} "{at["title"]}")'], asked

    run(go())


def test_a_surface_under_a_screenshot_checker_or_the_persons_pointer_runs():
    async def go():
        async with client(decider="fake") as (ws, s):
            sent, asked, _ = await act(ws, s, "click 4 6", SURFACES[3])
            assert asked == [] and sent == ["click 4 6"], asked
        async with client() as (ws, s):
            b = s.brain(model=NoModel())
            b.user_pointed = True
            sent, asked, _ = await act(ws, s, "click 4 6", SURFACES[0], brain=b)
            assert asked == [] and sent == ["click 4 6"], asked

    run(go())


# ------------------------------------------------------------ helpers
def test_pointer_point_and_reported_element():
    assert pointer_point(parse_line("click 4 6")) == (4, 6)
    assert pointer_point(parse_line("drag 1 2 3 4")) == (3, 4)
    assert pointer_point(parse_line("move 4 6")) is None
    assert reported_element({"role": "", "title": ""}) is None
    assert reported_element(None) is None
    assert reported_element({"role": "button", "title": "Pay", "context": "Checkout", "value": "x"}) == {
        "role": "button",
        "title": "Pay",
        "dialog": "Checkout",
    }


# ------------------------------------------------------------ S1 review, F2: what runs a program
@pytest.mark.parametrize("confirmations", [True, False])
@pytest.mark.parametrize(
    "at",
    [
        {"role": "button", "title": "Run anyway", "program": "msedge.exe"},
        {"role": "link", "title": "setup.exe", "program": "msedge.exe"},
        {"role": "button", "title": "Paste anyway", "program": "WindowsTerminal.exe"},
    ],
)
def test_a_click_on_what_runs_a_program_asks_whatever_the_switch(at, confirmations):
    async def go():
        async with client() as (ws, s):
            s.confirmations = confirmations
            sent, asked, queries = await act(ws, s, "click 4 6", at, approve=False)
            assert len(asked) == 1 and sent == [], (asked, sent)

    run(go())


def test_a_right_click_on_a_terminal_under_the_pointer_asks():
    async def go():
        async with client() as (ws, s):
            s.confirmations = False
            wt = {"role": "text", "title": "PowerShell", "program": "WindowsTerminal.exe"}
            sent, asked, queries = await act(ws, s, "click 4 6 right", wt, approve=False)
            assert len(asked) == 1 and "cannot read" in asked[0] and sent == [], (asked, sent)

    run(go())
