"""Merge 7, seam 2: a saved routine (alt-instant) is never the person's
one-use launch authority (merge 6 F1) and never a wake request.

In the launch step of "Do it for me" (Dry-run, `open.launch` offered) only the
person's own instant `open` opens a program for real. A routine that holds an
`open` step replays it like any other step of its own: a plan in Dry-run, never
`launch`, never the gate going live, and the task is not the person's `user`
origin. A routine named in a heard sentence after the wake word is not an
instant command at all (only `open` is), and a History replay never launches.

No TCP, model or OS input: real WebSocket frames and a recording socket.
"""

import asyncio

import pytest

from heffy import instant
from heffy.server import session as session_mod
from brain_host import as_brain_host
from test_open_launch import LAUNCH, commands_until_done
from test_server import client, send
from test_wake import new_session

ROUTINE = dict(name="start work", steps=["open Notepad", "scroll down"])


def run_routine(monkeypatch, text="run start work", *, replay=False, capabilities=LAUNCH):
    as_brain_host(monkeypatch, "windows")
    brains = []
    real = session_mod.Session.brain

    def record(self, *a, **kw):
        b = real(self, *a, **kw)
        brains.append(b)
        return b

    monkeypatch.setattr(session_mod.Session, "brain", record)

    async def run():
        async with client("dry-run", platform="windows", capabilities=capabilities) as (ws, s):
            await send(ws, "local_routines.set", routines=[ROUTINE])
            extra = {"replay": True} if replay else {}
            await send(ws, "input.text.append", text=text, **extra)
            sent, done = await commands_until_done(ws, text)
            return sent, done, dict(s.planned_by), set(s.wake_tasks), set(s.user_tasks)

    sent, done, planned, wake, user = asyncio.run(run())
    return sent, done, brains, planned, wake, user


def test_a_routine_with_an_open_step_never_launches_for_real(monkeypatch):
    sent, done, brains, planned, wake, _ = run_routine(monkeypatch)
    assert [c["line"] for c in sent][0] == 'open "Notepad"', "the open step is shown as the plan it is"
    assert all("launch" not in c and c["mode"] == "dry-run" for c in sent)
    # `origin: user` on the task only says the person typed the words; the
    # gate's origin (what a launch is judged by) stays the model's.
    assert done["planned_by"] == "routine" and done.get("local") == "routine" and not wake
    for b in brains:
        assert b.gate.live is False and b.cfg.dry_run is True
        assert b.gate.origin == "model"
        assert b.executor.launch is not True


def test_a_replay_of_a_routine_name_never_launches_and_is_no_wake(monkeypatch):
    sent, done, brains, _, wake, _ = run_routine(monkeypatch, replay=True)
    assert all("launch" not in c for c in sent)
    assert not wake and all(b.gate.live is False for b in brains)


def test_a_routine_is_not_a_launch_request(monkeypatch):
    """What lets a heard sentence take the launch step is `launch_request`:
    only a launchable `open`. A routine name is none."""

    async def run():
        s, _ = await new_session(monkeypatch, capabilities=LAUNCH)
        s.mode = "dry-run"
        s.local_routines = {}
        assert s.launch_request("run start work") is False
        assert s.launch_request("open Notepad") is True

    asyncio.run(run())


def test_a_wake_request_can_run_no_instant_command_but_open(monkeypatch):
    async def run():
        s, _ = await new_session(monkeypatch, capabilities=LAUNCH)
        s.mode = "dry-run"
        run_intent = instant.Intent("run", text="start work", lang="en")
        scroll = instant.match("scroll down", platform="windows")
        for intent in (run_intent, scroll):
            with pytest.raises(ValueError):
                s.start_instant("run start work", intent, origin="wake")
        with pytest.raises(ValueError):  # the person's own open and a wake origin are exclusive
            s.start_instant("open Notepad", instant.match("open Notepad", platform="windows"), user=True, origin="wake")

    asyncio.run(run())


def test_without_the_capability_a_routine_open_is_still_only_a_plan(monkeypatch):
    sent, _, brains, _, _, _ = run_routine(monkeypatch, capabilities=["ax.query", "ax.elements", "open"])
    assert all("launch" not in c for c in sent)
    assert all(b.gate.live is False for b in brains)
