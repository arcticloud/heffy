"""B4: the everyday path, end to end, as a person meets it.

No microphone, no speech service, no model and no real app start: audio is
scripted PCM (test_wake.py), speech-to-text is a scripted transcript list,
the model is the fake provider/decider, and the app is a real WebSocket test
client that acknowledges commands (the "fake launch"). The brain runs every
step the person would: wake name, request, sound report, confirmation, a
spoken "yes", the one-use open command and the honest task result.
"""

import asyncio
import json
from types import SimpleNamespace

from brain_host import as_brain_host
from heffy.providers.fake import FakeProvider
from heffy.server import session as session_mod
from test_server import ack, client, frame, send
from test_wake import END, QUIET, SPEECH, ScriptedDetector, mic


LAUNCH = ["wake", "open", "open.launch", "open.launch.direct", "voice.mode"]
OLD_LAUNCH = ["wake", "open", "open.launch"]
NAME = "Хеффи"
PHRASE = "Хеффи, открой Edge"
HEARD = "открой Edge"
PREVIEW_RU = "Я только показал, ничего не делал."


class Wire:
    """Collects the real server's events while looking for the next one."""

    def __init__(self, ws):
        self.ws = ws
        self.events = []

    async def until(self, predicate, what, timeout=20):
        async with asyncio.timeout(timeout):
            while True:
                raw = await self.ws.recv()
                assert isinstance(raw, str), raw[:20]
                event = json.loads(raw)
                assert event["session"] and event["id"]
                self.events.append(event)
                if predicate(event):
                    return event

    def of(self, kind):
        return [e["data"] for e in self.events if e["type"] == kind]


def scripted_stt(monkeypatch, lines):
    """The fake speech service: one scripted transcript per utterance."""
    left = list(lines)

    def make(*_):
        async def transcribe(pcm, rate):
            assert left, "the brain transcribed an utterance nobody said"
            return left.pop(0)

        return SimpleNamespace(transcribe=transcribe)

    monkeypatch.setattr(session_mod, "make_stt", make)
    return left


async def say_name_and_request(ws, wire):
    """Wake name, request audio, the client's fresh frame and its sound report."""
    await send(ws, "wake.start", words=[NAME])
    await wire.until(
        lambda e: e["type"] == "wake.state" and e["data"].get("on") is True,
        "wake.state on",
    )
    await ws.send(mic(ScriptedDetector.NAME))
    # B4: a request ends on 1.2 s of silence, so the quiet tail is long enough.
    for chunk in [SPEECH] * 20 + [QUIET] * END:
        await ws.send(mic(chunk))
    await wire.until(
        lambda e: e["type"] == "wake.ended" and e["data"] == {"heard": True},
        "wake.ended heard",
    )
    # As the app does right after wake.ended: a new screen for the request.
    await ws.send(frame(seq=18, color="white"))
    await send(ws, "media.frame.meta", seq=18, display=7)
    return wire


async def finish_launch(ws, wire, *, ok=True, title=PHRASE):
    """The client acknowledges the one-use open (the fake launch) and returns
    the task's final event and every command it saw."""
    command = await wire.until(lambda e: e["type"] == "computer.commands", "computer.commands")
    cmd = command["data"]["cmds"][0]
    if ok:
        await ack(ws, cmd)
    else:
        # Windows refused the launch (an app that is not found goes to the planner instead; not `stale_target`, which
        # makes the brain wait for a fresh screen before it ends the task).
        await send(
            ws,
            "computer.command.results",
            results=[dict(cmd_id=cmd["cmd_id"], at=1, ok=False, error="open_launch_refused")],
        )
    if not ok:
        await wire.until(lambda e: e["type"] == "error" and e["data"].get("code") == "instant", "instant error")
    final = await wire.until(
        lambda e: (
            e["type"] == "task.updated" and e["data"]["title"] == title and e["data"]["state"] in ("done", "stopped")
        ),
        "task finished",
    )
    return cmd, final["data"]


def test_wake_name_open_edge_without_sound_launches_at_once_and_reports_it(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    left = scripted_stt(monkeypatch, [PHRASE])
    # If anything accidentally needed a model, this fake planner answers.
    model = FakeProvider(script=['done "should not be used"'])
    monkeypatch.setattr(session_mod, "get_provider", lambda *_: model)

    async def run():
        async with client(
            "dry-run",
            platform="windows",
            capabilities=LAUNCH,
            modes=["dry-run", "background", "guide", "drive"],
            drive_consent=True,
        ) as (ws, s):
            s.wake_factory = ScriptedDetector
            wire = Wire(ws)
            await say_name_and_request(ws, wire)
            await send(ws, "wake.sound", sound="silent")
            cmd, task = await finish_launch(ws, wire)
            return cmd, task, wire

    cmd, task, wire = asyncio.run(run())
    assert left == []
    # No question and no model: the simple safe open ran immediately.
    assert not wire.of("confirm.request")
    assert not wire.of("confirm.voice")
    assert not wire.of("say")
    assert cmd["line"] == 'open "Edge"' and cmd["launch"] is True
    assert task["state"] == "done" and task["origin"] == "wake"
    assert task["planned_by"] == "builtin" and task["local"] == "command"
    # Honest result: it really ran (the fake launch acknowledged it), so it
    # must not claim it only showed a plan.
    assert any('open "Edge" (ok)' in note for note in task["notes"]), task["notes"]
    assert not any(PREVIEW_RU in note for note in task["notes"]), task["notes"]
    assert not any(e["type"] == "error" for e in wire.events)


def test_wake_name_open_edge_with_sound_playing_still_launches_at_once_and_reports_it(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    left = scripted_stt(monkeypatch, [PHRASE])
    # If anything accidentally needed a model, this fake planner answers.
    model = FakeProvider(script=['done "should not be used"'])
    monkeypatch.setattr(session_mod, "get_provider", lambda *_: model)

    async def run():
        async with client(
            "dry-run",
            platform="windows",
            capabilities=LAUNCH,
            modes=["dry-run", "background", "guide", "drive"],
            drive_consent=True,
        ) as (ws, s):
            s.wake_factory = ScriptedDetector
            wire = Wire(ws)
            await say_name_and_request(ws, wire)
            await send(ws, "wake.sound", sound="playing")
            cmd, task = await finish_launch(ws, wire)
            return cmd, task, wire

    cmd, task, wire = asyncio.run(run())
    assert left == []
    # No question and no model: the simple safe open ran immediately.
    assert not wire.of("confirm.request")
    assert not wire.of("confirm.voice")
    assert not wire.of("say")
    assert cmd["line"] == 'open "Edge"' and cmd["launch"] is True
    assert task["state"] == "done" and task["origin"] == "wake"
    assert task["planned_by"] == "builtin" and task["local"] == "command"
    # Honest result: it really ran (the fake launch acknowledged it), so it
    # must not claim it only showed a plan.
    assert any('open "Edge" (ok)' in note for note in task["notes"]), task["notes"]
    assert not any(PREVIEW_RU in note for note in task["notes"]), task["notes"]
    assert not any(e["type"] == "error" for e in wire.events)


def test_a_refused_fake_launch_is_reported_as_not_run(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    scripted_stt(monkeypatch, [PHRASE])

    async def run():
        async with client(
            "dry-run",
            platform="windows",
            capabilities=LAUNCH,
            modes=["dry-run", "background", "guide", "drive"],
            drive_consent=True,
        ) as (ws, s):
            s.wake_factory = ScriptedDetector
            wire = Wire(ws)
            await say_name_and_request(ws, wire)
            await send(ws, "wake.sound", sound="silent")
            cmd, task = await finish_launch(ws, wire, ok=False)
            return cmd, task, wire

    cmd, task, wire = asyncio.run(run())
    assert cmd["launch"] is True
    assert task["state"] == "stopped"
    (err,) = wire.of("error")
    assert err["code"] == "instant" and "did not run" in err["message"]
    assert not any("(ok)" in note for note in task["notes"]), task["notes"]


def test_russian_edge_with_microsoft_comma_is_one_edge_launch(monkeypatch):
    """B3's owner phrase, through the same human path: one command, Edge."""
    as_brain_host(monkeypatch, "windows")
    scripted_stt(monkeypatch, ["Хеффи, Открой Эдж, Майкрософт"])

    async def run():
        async with client(
            "dry-run",
            platform="windows",
            capabilities=LAUNCH,
            modes=["dry-run", "background", "guide", "drive"],
            drive_consent=True,
        ) as (ws, s):
            s.wake_factory = ScriptedDetector
            wire = Wire(ws)
            await send(ws, "wake.start", words=[NAME])
            await wire.until(lambda e: e["type"] == "wake.state" and e["data"].get("on") is True, "wake.state on")
            await ws.send(mic(ScriptedDetector.NAME))
            # B4: a request ends on 1.2 s of silence, so the quiet tail is long enough.
            for chunk in [SPEECH] * 20 + [QUIET] * END:
                await ws.send(mic(chunk))
            await wire.until(
                lambda e: e["type"] == "wake.ended" and e["data"] == {"heard": True},
                "wake.ended heard",
            )
            await ws.send(frame(seq=18, color="white"))
            await send(ws, "media.frame.meta", seq=18, display=7)
            await send(ws, "wake.sound", sound="silent")
            command = await wire.until(lambda e: e["type"] == "computer.commands", "computer.commands")
            cmds = command["data"]["cmds"]
            assert len(cmds) == 1
            await ack(ws, cmds[0])
            final = await wire.until(
                lambda e: e["type"] == "task.updated" and e["data"]["state"] == "done",
                "task done",
            )
            return cmds, final["data"]

    cmds, task = asyncio.run(run())
    assert [c["line"] for c in cmds] == ['open "Microsoft Edge"']
    assert cmds[0]["launch"] is True
    assert task["title"] == "Хеффи, Открой Эдж, Майкрософт"
    assert task["origin"] == "wake"


def test_an_older_client_gets_the_confirmed_launch_and_the_stripped_task_title(monkeypatch):
    """A 0.2.3 client offers only `open.launch`: the brain asks before the
    silent wake open and uses the heard words without the name as the exact
    task title its launcher compares against."""
    as_brain_host(monkeypatch, "windows")
    left = scripted_stt(monkeypatch, [PHRASE])
    model = FakeProvider(script=['done "should not be used"'])
    monkeypatch.setattr(session_mod, "get_provider", lambda *_: model)

    async def run():
        async with client(
            "dry-run",
            platform="windows",
            capabilities=OLD_LAUNCH,
            modes=["dry-run", "background", "guide", "drive"],
            drive_consent=True,
        ) as (ws, s):
            s.wake_factory = ScriptedDetector
            wire = Wire(ws)
            await say_name_and_request(ws, wire)
            await send(ws, "wake.sound", sound="silent")
            question = await wire.until(lambda e: e["type"] == "confirm.request", "confirm.request")
            assert question["data"]["summary"] == f"Heard: {HEARD}"
            assert question["data"]["wake"] is True
            await send(ws, "confirm.reply", confirm_id=question["data"]["confirm_id"], approved=True)
            cmd, task = await finish_launch(ws, wire, title=HEARD)
            return cmd, task, wire

    cmd, task, wire = asyncio.run(run())
    assert left == []
    assert cmd["line"] == 'open "Edge"' and cmd["launch"] is True
    assert task["title"] == HEARD and task["state"] == "done" and task["origin"] == "wake"
    assert not any(e["type"] == "error" for e in wire.events)
