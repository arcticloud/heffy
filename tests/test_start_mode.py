"""026-B2: the brain session starts in the mode the app chose, and a notice
for a mode that is not the current one is never sent."""

import asyncio
import json

from test_server import send
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection

from heffy.config import Config
from heffy.server import Hub
from heffy.server.session import ONLY_IN_MODE

BACKGROUND_NOTICE = (
    "Background works inside one app you pick in Settings (Private mode). Until then Heffy opens the apps, "
    "folders and links you ask for and only shows the other steps."
)
DRY_RUN_ONLY = (
    "The Demo model is scripted and runs in dry-run only. "
    "Switch to Dry-run, or pick a real model for Background or Drive."
)
GUIDE_MODE = "Guide mode never acts; switch to Background or Drive to run it"


async def _recv(ws, wait=0.05):
    """Every event that arrives within `wait`, in order - nothing is
    dropped, so a warning sent at startup cannot hide between the lines."""
    events = []
    try:
        async with asyncio.timeout(wait):
            while True:
                events.append(json.loads(await ws.recv()))
    except TimeoutError:
        pass
    return events


async def _collect_until(ws, kind, **fields):
    """Like test_server.until, but keeps every event it reads on the way, so
    the assertions can cover what arrived before the awaited event too."""
    events = []
    async with asyncio.timeout(3):
        while True:
            event = json.loads(await ws.recv())
            assert event["session"] and event["id"] and event["ts"] >= 0
            events.append(event)
            if event["type"] == kind and fields.items() <= event["data"].items():
                return events
            assert event["type"] != "computer.commands", event


def _notice_events(events):
    return [e for e in events if e["type"] in ("say", "error")]


def test_session_started_in_drive_never_emits_the_background_notice():
    async def run():
        hub = Hub(Config(provider="fake:demo", decider="local"), owner_token=APP_OWNER_TOKEN)
        with socket_dir() as tmp:
            async with ws_connection(hub.websocket, tmp + "/ws") as ws:
                await send(
                    ws,
                    "session.create",
                    mode="drive",
                    modes=["dry-run", "background", "drive", "guide"],
                    drive_consent=True,
                    **owner_fields(),
                )
                # Every startup event is kept: a Background/Private warning
                # sent before `session.created` must not be drained away.
                startup = await _collect_until(ws, "session.created")
                assert not any("Background works" in json.dumps(e["data"]) for e in _notice_events(startup)), [
                    e["data"] for e in _notice_events(startup)
                ]
                created = startup[-1]["data"]
                assert created["session"]
                s = next(iter(hub.sessions))
                assert s.mode == "drive", "the session starts in the chosen mode, not dry-run"
                assert not _notice_events(await _recv(ws)), "no notice at connect"

                # A brain-side notice tagged with another mode is never sent.
                await s.emit("say", text=BACKGROUND_NOTICE, local=True, mode="background")
                await s.emit("error", code="mode", message=BACKGROUND_NOTICE, mode="dry-run")
                assert not _notice_events(await _recv(ws)), "no notice for another mode"

                # The same notice for the current mode goes out, without the tag.
                await s.emit("say", text="Drive notice.", local=True, mode="drive")
                ev = json.loads(await asyncio.wait_for(ws.recv(), 1))
                assert ev["type"] == "say" and ev["data"]["text"] == "Drive notice."
                assert "mode" not in ev["data"], "the mode tag is internal"

                # After the mode changes, the old mode's notice is dropped too.
                assert await s.call("set_mode", mode="dry-run") == {"mode": "dry-run"}
                await s.emit("say", text=BACKGROUND_NOTICE, local=True, mode="drive")
                assert not _notice_events(await _recv(ws))
                await s.emit("say", text="Dry-run notice.", local=True, mode="dry-run")
                ev = json.loads(await asyncio.wait_for(ws.recv(), 1))
                assert ev["type"] == "say" and ev["data"]["text"] == "Dry-run notice."

    asyncio.run(run())


def test_the_guide_error_is_true_only_in_guide():
    async def run():
        assert ONLY_IN_MODE == {"guide_mode": "guide"}
        hub = Hub(Config(provider="fake:demo", decider="local"), owner_token=APP_OWNER_TOKEN)
        with socket_dir() as tmp:
            async with ws_connection(hub.websocket, tmp + "/ws") as ws:
                await send(
                    ws,
                    "session.create",
                    mode="drive",
                    modes=["dry-run", "background", "drive", "guide"],
                    drive_consent=True,
                    **owner_fields(),
                )
                await _collect_until(ws, "session.created")
                s = next(iter(hub.sessions))

                # The real producers: a Guide step refused to act. In Drive
                # that notice is not true, so it does not go out.
                await s.emit("error", code="guide_mode", message=GUIDE_MODE)
                await s.emit("error", code="instant", message=f"“open Edge” did not run: {GUIDE_MODE}")
                assert not _notice_events(await _recv(ws)), "no Guide-only error reaches Drive"

                # The scripted Demo model's refusal is not mode-bound: it is
                # the message that asks the person to switch, so it goes out
                # in Drive untagged (the owner bug 1 path).
                await s.emit("error", code="dry_run_only", message=DRY_RUN_ONLY)
                events = _notice_events(await _recv(ws))
                assert len(events) == 1 and events[0]["type"] == "error", events
                ev = events[0]
                assert ev["data"]["code"] == "dry_run_only" and "mode" not in ev["data"], ev["data"]

                # In Guide the Guide error is true: it goes out untagged.
                assert await s.call("set_mode", mode="guide") == {"mode": "guide"}
                await s.emit("error", code="guide_mode", message=GUIDE_MODE)
                await s.emit("error", code="instant", message=f"“open Edge” did not run: {GUIDE_MODE}")
                events = _notice_events(await _recv(ws))
                assert len(events) == 2, events
                assert all(GUIDE_MODE in e["data"].get("message", "") for e in events), events
                assert all("mode" not in e["data"] for e in events), events

    asyncio.run(run())
