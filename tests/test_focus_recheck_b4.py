"""B2 review, N7 (S14e): what changed while the person answered.

A keyboard line the person approved acts on whatever has focus when it goes
out. Every focus report that arrives while the question is open counts, not
only the last one: a readable report of another control refuses the line,
also when a report Heffy cannot read came after it (its own panel, which
the person clicked to answer, gives exactly that, so an unreadable report
alone changes nothing). A question asked because the focus was unknown is
asked again, naming the control, when a report names it during the wait.
An approved pointer line asks the client again what is under the point, on
the newest frame, and is refused when that changed. No real input: a
scripted websocket client."""

from __future__ import annotations

import asyncio
import json

import pytest
from test_pointer_target import client
from test_server import send

from brain_host import as_brain_host

MSG = {"role": "field", "title": "Message", "program": "Teams.exe"}
DEL = {"role": "button", "title": "Delete account", "program": "Teams.exe"}
SEND = {"role": "button", "title": "Send"}
DOCS = {"role": "link", "title": "Docs"}


@pytest.fixture(autouse=True)
def _windows_brain(monkeypatch):
    as_brain_host(monkeypatch, "windows")


async def act(ws, s, line, *, before=None, during=(), at=None, answers=(True, True)):
    """Run one owner line. `before`: the focus reported first; `during`: the
    client.state reports sent while the first question is open; `at`: what
    the client names for each point query in turn. Returns (sent, asked,
    queries)."""
    state = {"held": []}
    if before is not None:
        state["ax_focus"] = before
    await send(ws, "client.state", **state)
    await asyncio.sleep(0.05)
    work = asyncio.create_task(s.call("act", lines=[line]))
    sent, asked, queries = [], [], []
    names = list(at or [])
    async with asyncio.timeout(8):
        while not work.done():
            try:
                async with asyncio.timeout(0.1):
                    e = json.loads(await ws.recv())
            except TimeoutError:
                continue
            d = e["data"]
            if e["type"] == "ax.query" and "at" in d:
                queries.append(d["at"])
                reply = {"query_id": d["query_id"], "app": None, "elements": []}
                name = names.pop(0) if names else None
                if name is not None:
                    reply["at"] = name
                await send(ws, "ax.result", **reply)
            elif e["type"] == "confirm.request":
                if not asked:
                    for report in during:
                        await send(ws, "client.state", **report)
                        await asyncio.sleep(0.05)
                asked.append(d["summary"])
                approved = answers[len(asked) - 1] if len(asked) <= len(answers) else False
                await send(ws, "confirm.reply", confirm_id=d["confirm_id"], approved=approved)
            elif e["type"] == "computer.commands":
                for c in d["cmds"]:
                    sent.append(c["line"])
                    await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
        await work
    return sent, asked, queries


def run(coro):
    asyncio.run(coro)


def held(ax=None):
    out = {"held": []}
    if ax is not None:
        out["ax_focus"] = ax
    return out


@pytest.mark.parametrize(
    "during",
    [
        [held(DEL)],
        [held(DEL), held()],  # another control, then a report Heffy cannot read
        [held(DEL), held({"role": "", "title": "x"})],
        [held(DEL), held(MSG)],  # it went back: still not what was approved
        [held({**MSG, "program": "Slack.exe"})],
        [held({**MSG, "context": "Delete your account? This cannot be undone."})],
    ],
)
def test_another_control_during_the_wait_refuses_the_line(during):
    async def go():
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "press return", before=MSG, during=during)
            assert len(asked) == 1 and sent == [], (asked, sent)

    run(go())


@pytest.mark.parametrize("during", [[], [held()], [held({"role": "", "title": "x"})], [held(MSG)]])
def test_nothing_readable_changed_sends_the_line(during):
    async def go():
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "press return", before=MSG, during=during)
            assert len(asked) == 1 and sent == ["press return"], (asked, sent)

    run(go())


def test_an_unknown_focus_that_becomes_known_is_asked_again():
    async def go():
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "press return", during=[held(DEL)])
            assert len(asked) == 2 and 'button "Delete account"' in asked[1], asked
            assert sent == ["press return"]
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "press return", during=[held(DEL)], answers=(True, False))
            assert len(asked) == 2 and sent == [], (asked, sent)

    run(go())


def test_an_approved_click_is_checked_again_on_the_newest_frame():
    async def go():
        async with client() as (ws, s):
            sent, asked, queries = await act(ws, s, "click 4 6", at=[SEND, DOCS])
            assert len(asked) == 1 and len(queries) == 2 and sent == [], (asked, queries, sent)
        async with client() as (ws, s):
            sent, asked, queries = await act(ws, s, "click 4 6", at=[SEND, SEND])
            assert len(queries) == 2 and sent == ["click 4 6"], (queries, sent)
        async with client() as (ws, s):
            # Nothing named before (it asked as unknown), a Send button now.
            sent, asked, queries = await act(ws, s, "click 4 6", at=[None, SEND])
            assert len(queries) == 2 and sent == [], (queries, sent)

    run(go())


def test_a_paste_into_a_password_field_asks():
    async def go():
        async with client() as (ws, s):
            box = {"role": "password", "title": "Password", "program": "chrome.exe"}
            sent, asked, _ = await act(ws, s, "press control+v", before=box, answers=(False,))
            assert len(asked) == 1 and sent == [], (asked, sent)
        async with client() as (ws, s):
            sent, asked, _ = await act(ws, s, "press control+v", before={**MSG, "program": "chrome.exe"})
            assert asked == [] and sent == ["press control+v"], (asked, sent)

    run(go())
