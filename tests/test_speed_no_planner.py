"""Owner Windows wake: an Edge open launches once, silently and without a planner.

The session is the real owner setup (Windows, Drive, consent on, fake provider,
local decider) with a fake websocket and no input or microphone. Only the
instant launcher is observed, so no real app is opened.
"""

from __future__ import annotations

import asyncio

import pytest

from heffy import instant
from heffy.server import dispatch
from heffy.server import session as session_mod
from test_speed_wake_trace import make_session


@pytest.mark.parametrize(
    "text",
    [
        "Открой Эдж, открой Эдж.",
        "Открой Edge.",
        "Open Microsoft Edge.",
    ],
    ids=["ru-repeated", "ru-edge", "en-microsoft-edge"],
)
def test_owner_windows_wake_opens_edge_once_without_asking_or_planner(tmp_path, monkeypatch, text):
    async def run():
        s, _telemetry = make_session(
            tmp_path,
            monkeypatch,
            capabilities=("wake", "open", "open.launch", "open.launch.direct"),
        )
        # The owner's Windows direct client: Drive, consent on, fake provider,
        # local decider. Keep the real scripted check (make_session stubs it).
        s.platform = "windows"
        s.cfg.decider = "local"
        monkeypatch.setattr(session_mod, "scripted", dispatch.scripted)
        assert s.local is False and s.launch_direct() is True
        assert s.cfg.provider == "fake" and s.cfg.decider == "local"
        assert s.mode == "drive" and s.consent is True

        planner_calls = []

        def fail_require_key(*args, **kwargs):
            planner_calls.append(("require_key", args, kwargs))
            raise AssertionError("a wake open must not need or create a planner")

        def fail_get_provider(*args, **kwargs):
            planner_calls.append(("get_provider", args, kwargs))
            raise AssertionError("a wake open must not create a planner")

        monkeypatch.setattr(s, "require_key", fail_require_key)
        monkeypatch.setattr(session_mod, "get_provider", fail_get_provider)

        launches = []

        async def observe_instant(
            task,
            intent,
            decider=None,
            pointer=None,
            saved=None,
            origin="model",
            request="",
            launch=False,
            granted=True,
        ):
            launches.append(
                {
                    "task": task,
                    "intent": intent,
                    "origin": origin,
                    "request": request,
                    "launch": launch,
                    "mode": s.mode,
                }
            )

        monkeypatch.setattr(s, "run_instant", observe_instant)

        await s.wake_heard_request(text)
        for _ in range(50):
            await asyncio.sleep(0)
        if s.job is not None and not s.job.done():
            await asyncio.wait_for(s.job, 2)
        for _ in range(20):
            await asyncio.sleep(0)

        assert planner_calls == [], "the request never reached the planner path"
        assert s.wake_question is None, "the owner is not asked before the direct launch"
        confirms = [e for e in s.ws.events if e.get("type") == "confirm.request"]
        assert confirms == [], "no confirmation is sent"
        errors = [e for e in s.ws.events if e.get("type") == "error"]
        assert errors == []
        assert len(launches) == 1, "exactly one instant launch runs"

        call = launches[0]
        intent = call["intent"]
        assert intent.kind == "open"
        assert instant.launchable(intent.text)
        assert intent.text.strip().casefold() in {"edge", "microsoft edge"}
        assert call["origin"] == "wake"
        assert call["request"] == text
        assert call["launch"] is True, "the launch step authorizes the real open"
        assert call["mode"] == "drive"

    asyncio.run(run())
