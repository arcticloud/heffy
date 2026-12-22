"""`open "Name"` for clients other than the macOS app.

The Windows client opens apps, folders and links (its Input::open) and says
so with the `open` capability in session.create. Only then does the planner
prompt list the open lines on Windows (and Linux) and stop suggesting the
Start menu, and a refused system shortcut in Background mode points to
`open "App Name"`. A client without the capability keeps the old prompt.

No TCP, model or OS input: real WebSocket frames against a fake planner.
"""

import asyncio
import json

import pytest

from heffy.brain.prompt import CLIENT_OPEN_COMMAND_LINE, OPEN_COMMAND_LINE, system_prompt
from brain_host import as_brain_host
from test_background_recovery import planner
from test_server import ack, client, send


def test_the_prompt_lists_open_only_for_clients_that_can_open():
    for platform in ("windows", "linux"):
        plain = system_prompt(platform=platform, app_client=True)
        assert system_prompt(platform=platform, app_client=True, client_open=False) == plain
        opening = system_prompt(platform=platform, app_client=True, client_open=True)
        assert CLIENT_OPEN_COMMAND_LINE in opening and 'write open "Name"' in opening
        assert "alt+tab to switch apps" not in opening and "alt+tab to switch apps" in plain
        # macOS's copy line is not a Windows or Linux command.
        assert "copy X Y W H" not in opening
        # The terminal runner (no app client) and Guide never get it.
        assert system_prompt(platform=platform, client_open=True) == system_prompt(platform=platform)
        assert system_prompt(platform=platform, app_client=True, client_open=True, guide=True) == system_prompt(
            platform=platform, guide=True
        )
    windows = system_prompt(platform="windows", app_client=True, client_open=True)
    assert "Press win to open Start" not in windows and 'open "Calculator"' in windows
    # macOS app clients always could; the capability changes nothing there.
    mac = system_prompt(platform="macos", app_client=True)
    assert system_prompt(platform="macos", app_client=True, client_open=True) == mac
    assert OPEN_COMMAND_LINE in mac


@pytest.mark.parametrize("capable", [True, False])
def test_a_windows_session_plans_open_only_with_the_capability(monkeypatch, capable):
    as_brain_host(monkeypatch, "windows")
    seen = []
    # A system shortcut first: Background mode refuses it in the brain, and
    # the feedback says how to switch apps on this client.
    planner(monkeypatch, [["press win"], ['done "x"']], seen)
    capabilities = ["ax.query", "ax.elements"] + (["open"] if capable else [])

    async def run():
        async with client("background", platform="windows", target_app="notepad", capabilities=capabilities) as (
            ws,
            s,
        ):
            s.cfg.provider = "openrouter:test/planner"
            await send(ws, "input.text.append", text="work in Calculator")
            while True:
                event = json.loads(await asyncio.wait_for(ws.recv(), 3))
                if event["type"] == "computer.commands":
                    sent.extend(c["line"] for c in event["data"]["cmds"])
                    for c in event["data"]["cmds"]:
                        await ack(ws, c)
                if event["type"] == "task.updated" and event["data"]["state"] in ("done", "stopped"):
                    return event["data"]["state"]

    sent = []
    assert asyncio.run(run()) == "done"
    assert "press win" not in sent, "refused in the brain, never sent"
    system, _ = seen[0]
    feedback = seen[1][1]
    assert (CLIENT_OPEN_COMMAND_LINE in system) is capable
    assert ('write open "App Name"' in feedback) is capable
    assert ("Press win to open Start" in system) is not capable
