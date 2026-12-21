"""End-to-end speed and safety: direct open and instant scroll emit their
commands with zero remote risk calls and zero confirmations; a dangerous open
and explicit credential entry still ask first."""

import asyncio
import json

from brain_host import as_brain_host
from heffy.decide.fake import FakeDecider
from heffy.server import session as session_mod
from test_background_recovery import planner
from test_instant import frame as page_frame
from test_open_launch import DIRECT
from test_server import ack, client, send

MODES = ["dry-run", "background", "drive", "guide"]


async def drive(ws, s, text, *, approve=True, move_after_scroll=False):
    """Send one typed request and collect commands, confirmations and task end."""
    sent, confirmations = [], []
    await send(ws, "input.text.append", text=text)
    async with asyncio.timeout(5):
        while True:
            event = json.loads(await ws.recv())
            kind, data = event["type"], event["data"]
            if kind == "computer.commands":
                for cmd in data["cmds"]:
                    sent.append(cmd)
                    await ack(ws, cmd)
                    if move_after_scroll and cmd["line"].startswith("scroll "):
                        await asyncio.sleep(0.05)
                        seq = s.ring.seq + 1
                        await ws.send(page_frame(seq, "gray"))
                        await send(ws, "media.frame.meta", seq=seq, display=7)
            elif kind == "confirm.request":
                confirmations.append(data)
                await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=approve)
            elif (
                kind == "task.updated"
                and data.get("title") == text
                and data.get("state")
                in (
                    "done",
                    "stopped",
                    "failed",
                    "cancelled",
                )
            ):
                return sent, confirmations, data


def test_direct_open_emits_command_with_zero_remote_risk_and_no_confirmation(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client(
            "background",
            platform="windows",
            capabilities=DIRECT,
            modes=MODES,
            drive_consent=True,
        ) as (ws, s):
            return await drive(ws, s, "open Microsoft Edge")

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ['open "Microsoft Edge"']
    assert sent[0]["launch"] is True and sent[0]["mode"] == "background"
    assert confirmations == [] and decider.calls == []
    assert done["state"] == "done"


def test_instant_scroll_emits_command_with_zero_remote_risk_and_no_confirmation(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client(
            "background",
            platform="windows",
            capabilities=DIRECT,
            modes=MODES,
            drive_consent=True,
        ) as (ws, s):
            return await drive(ws, s, "scroll down", move_after_scroll=True)

    sent, confirmations, done = asyncio.run(run())
    assert [c["line"] for c in sent] == ["scroll 64 48 0 360"]
    assert confirmations == [] and decider.calls == []
    assert done["state"] == "done"


def test_dangerous_direct_open_still_asks_before_emitting_its_command(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 0})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client(
            "background",
            platform="windows",
            capabilities=DIRECT,
            modes=MODES,
            drive_consent=True,
        ) as (ws, s):
            return await drive(ws, s, "open powershell")

    sent, confirmations, done = asyncio.run(run())
    assert len(confirmations) == 1 and "powershell" in confirmations[0]["summary"].lower()
    assert [c["line"] for c in sent] == ['open "powershell"'] and sent[0]["launch"] is True
    assert done["state"] == "done"


def test_explicit_credential_entry_still_asks_and_is_click_only(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 0})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)
    seen = []
    planner(monkeypatch, [['type "hunter2"', 'done "typed"']], seen)
    text = "type my password into the form"

    async def run():
        async with client(
            "background",
            platform="windows",
            capabilities=DIRECT,
            modes=MODES,
            drive_consent=True,
        ) as (ws, s):
            s.cfg.provider = "openrouter:test/planner"
            return await drive(ws, s, text)

    sent, confirmations, done = asyncio.run(run())
    assert len(confirmations) == 1
    assert confirmations[0]["voice"] is False
    assert confirmations[0]["summary"].startswith("type:")
    assert sent and sent[0]["line"] == 'type "hunter2"'
    assert done["state"] == "done"
