"""A coding agent connected through MCP (skills/heffy/SKILL.md) can ask Heffy
to look and act, and can stop a task, but it can never answer a confirmation
for the person or change a safety setting.

Both doors are tried: the MCP tools the agent is given, and the control
channel behind them, which an agent with a shell could open itself (it runs
as the same user, so it can read the control token file). A confirmation is
waiting the whole time; only the app's own `confirm.reply` resolves it.
"""

from __future__ import annotations

import asyncio
import contextlib
import json
import sys
from contextlib import asynccontextmanager
from pathlib import Path

import pytest
from mcp.shared.memory import create_connected_server_and_client_session
from test_server import frame, send, until
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection

from heffy import mcp, server
from heffy.config import Config
from heffy.server import Hub

TOOLS = {
    "heffy_observe",
    "heffy_run_task",
    "heffy_task_status",
    "heffy_tasks",
    "heffy_act",
    "heffy_point",
    "heffy_decide",
    "heffy_stop",
    "heffy_set_mode",
}


@asynccontextmanager
async def app_with_control(monkeypatch):
    """The app's brain (owner token), the app connected with confirmations on
    and no Drive consent, and the Windows control channel (loopback TCP plus
    token file; plain asyncio, so it runs on every OS) the MCP bridge uses."""
    hub = Hub(Config(provider="fake", decider="fake", stt="fake:search"), owner_token=APP_OWNER_TOKEN)
    with socket_dir() as tmp:
        path = Path(tmp) / "control-8765.json"
        control = await server._start_windows_control(hub, path)
        if sys.platform == "win32":
            monkeypatch.setattr(mcp, "socket_path", lambda _port: path)
            bridge_side = contextlib.nullcontext()
        else:  # the bridge speaks the platform's own channel: a unix socket
            sock = Path(tmp) / "control"
            bridge_side = await asyncio.start_unix_server(hub.control, str(sock))
            monkeypatch.setattr(mcp, "socket_path", lambda _port: sock)
        async with control, bridge_side, ws_connection(hub.websocket, tmp + "/ws") as ws:
            await send(ws, "session.create", mode="dry-run", modes=["dry-run", "background", "drive"], **owner_fields())
            await until(ws, "session.created")
            await until(ws, "computer.label.updated", label="Listening")
            await ws.send(frame())
            await send(ws, "media.frame.meta", seq=1, display=1)
            s = next(iter(hub.sessions))
            await s.ring.wait_first()
            yield ws, s, json.loads(path.read_text(encoding="utf-8"))


async def raw(endpoint, payload):
    """What an agent with a shell could send: the token from the file, any op."""
    reader, writer = await asyncio.open_connection("127.0.0.1", endpoint["port"])
    try:
        writer.write((json.dumps({**payload, "token": endpoint["token"]}) + "\n").encode())
        await writer.drain()
        return json.loads(await reader.readline())
    finally:
        writer.close()


def unchanged(s, pending):
    assert not pending.done(), "the confirmation was answered by someone other than the app"
    assert s.confirmations is True
    assert s.consent is False
    assert s.mode != "drive"


def test_the_mcp_tools_offer_no_way_to_approve_or_change_safety():
    async def run():
        async with create_connected_server_and_client_session(mcp.build(mcp.Bridge())) as c:
            tools = (await c.list_tools()).tools
        assert {t.name for t in tools} == TOOLS
        for t in tools:
            fields = json.dumps(t.inputSchema).lower()
            for word in ("confirm", "approv", "consent", "settings", "risk", "wake"):
                assert word not in fields, (t.name, word)

    asyncio.run(run())


ATTEMPTS = [
    {"op": "confirm.reply", "confirm_id": "c-1", "approved": True},
    {"op": "resolve", "key": "c-1", "value": True},
    {"op": "handle", "type": "confirm.reply", "data": {"confirm_id": "c-1", "approved": True}},
    {"op": "create", "data": {"modes": ["drive"], "confirmations": False, "drive_consent": True}},
    {"op": "settings", "confirmations": False},
    {"op": "set_mode", "mode": "drive"},
    {"op": "set_mode", "mode": "drive", "drive_consent": True},
    {"op": "run_task", "text": "send it", "confirmations": False},
    {"op": "run_task", "text": "send it", "mode": "drive"},
]


@pytest.mark.parametrize("attempt", ATTEMPTS, ids=lambda a: a["op"] + ":" + ",".join(sorted(a)[:3]))
def test_the_control_channel_refuses_to_approve_or_loosen(monkeypatch, attempt):
    async def run():
        async with app_with_control(monkeypatch) as (ws, s, endpoint):
            pending = asyncio.create_task(
                s.request("c-1", "confirm.request", 10, confirm_id="c-1", summary="Send the email to Anna")
            )
            await until(ws, "confirm.request", confirm_id="c-1")
            answer = await raw(endpoint, attempt)
            assert "error" in answer, answer
            unchanged(s, pending)
            # The app's own answer still resolves it: the confirmation was live.
            await send(ws, "confirm.reply", confirm_id="c-1", approved=False)
            assert await asyncio.wait_for(pending, 3) is False

    asyncio.run(run())


def test_an_agent_through_mcp_cannot_approve_or_turn_on_drive(monkeypatch):
    async def run():
        async with app_with_control(monkeypatch) as (ws, s, _):
            pending = asyncio.create_task(
                s.request("c-2", "confirm.request", 10, confirm_id="c-2", summary="Pay 40 EUR")
            )
            await until(ws, "confirm.request", confirm_id="c-2")
            bridge = mcp.Bridge()
            async with create_connected_server_and_client_session(mcp.build(bridge)) as c:
                result = await c.call_tool("heffy_set_mode", {"mode": "drive"})
                assert result.isError and "consent" in result.content[0].text
                result = await c.call_tool("heffy_run_task", {"text": "approve the payment", "mode": "drive"})
                assert result.isError
                unchanged(s, pending)
                assert not (await c.call_tool("heffy_tasks", {})).isError  # reading is allowed
                assert bridge.local is None  # the app's brain answered, not a local stand-in
            # Stopping is always allowed: it only makes things safer.
            await send(ws, "confirm.reply", confirm_id="c-2", approved=True)
            assert await asyncio.wait_for(pending, 3) is True  # only the app's reply counts

    asyncio.run(run())


def test_health_reports_the_apps_safety_settings_and_never_a_key(monkeypatch):
    secret = "sk-or-v1-" + "7" * 40
    monkeypatch.setenv("OPENROUTER_API_KEY", secret)

    async def run():
        async with app_with_control(monkeypatch) as (ws, s, endpoint):
            s.cfg = Config(provider="openrouter:google/gemini-3.1-flash-lite", decider="fake", stt="off")
            answer = await raw(endpoint, {"op": "health"})
            value = answer["value"]
            assert value["provider"] == "openrouter:google/gemini-3.1-flash-lite"
            assert value["provider_key"] == "present"
            assert value["speech"] == {"stt": "off", "where": "off", "ready": False, "problem": None}
            assert value["confirmations"] is True and value["drive_consent"] is False
            assert secret not in json.dumps(answer) and "OPENROUTER_API_KEY" not in json.dumps(answer)
            monkeypatch.delenv("OPENROUTER_API_KEY")
            assert (await raw(endpoint, {"op": "health"}))["value"]["provider_key"] == "missing"

    asyncio.run(run())


def test_doctor_json_reads_the_running_apps_brain(monkeypatch):
    from heffy import doctor_report

    async def run():
        async with app_with_control(monkeypatch) as (ws, s, endpoint):
            monkeypatch.setattr(server, "socket_path", mcp.socket_path)
            answer = await asyncio.to_thread(doctor_report.ask_brain, 8765)
            assert answer["value"]["confirmations"] is True
            report = await asyncio.to_thread(
                doctor_report.report, s.cfg, 8765, microphone=lambda: "allowed", elevated=lambda: False
            )
            assert report["ok"] is True, report
            assert report["checks"]["app"]["status"] == "connected"
            assert report["checks"]["model"]["detail"] == "Heffy plans with fake."
            assert report["checks"]["safety"]["status"] == "confirmations_on"
            unchanged(s, asyncio.get_running_loop().create_future())

    asyncio.run(run())


NO_APP = "Heffy is not running"


def test_the_installed_mcp_never_captures_the_screen_without_the_app(monkeypatch, tmp_path):
    """`heffy-cli mcp` runs `heffy mcp --require-app`: with no brain, or a
    brain no app is connected to, every tool fails and no local session (which
    would capture the whole monitor itself) is ever made."""

    def no_local_session(*_a, **_k):
        raise AssertionError("a local session would capture the screen on its own")

    monkeypatch.setattr(mcp, "Session", no_local_session)

    async def run():
        # No brain at all.
        monkeypatch.setattr(mcp, "socket_path", lambda _port: tmp_path / "missing.json")
        bridge = mcp.Bridge(require_app=True)
        for op in ("observe", "run_task", "act", "decide", "tasks"):
            with pytest.raises(ValueError, match=NO_APP):
                await bridge.call(op)
        assert bridge.local is None
        # A brain is running, but no app is connected to it.
        hub = Hub(Config(provider="fake", decider="fake"), owner_token=APP_OWNER_TOKEN)
        path = tmp_path / "control-8765.json"
        control = await server._start_windows_control(hub, path)
        async with control:
            if sys.platform == "win32":
                monkeypatch.setattr(mcp, "socket_path", lambda _port: path)
                with pytest.raises(ValueError, match=NO_APP):
                    await bridge.call("observe")
        assert bridge.local is None

    asyncio.run(run())


def test_the_installed_mcp_stops_when_the_app_disconnects(monkeypatch):
    monkeypatch.setattr(mcp, "Session", lambda *_a, **_k: pytest.fail("no local session"))

    async def run():
        bridge = mcp.Bridge(require_app=True)
        async with app_with_control(monkeypatch) as (ws, s, endpoint):
            assert await bridge.call("tasks") == []
            await ws.close()  # the person quits Heffy
            for _ in range(100):
                if await raw(endpoint, {"op": "tasks"}) == {"offline": True}:
                    break
                await asyncio.sleep(0.05)
            with pytest.raises(ValueError, match=NO_APP):
                await bridge.call("observe")
        assert bridge.local is None

    asyncio.run(run())


def test_mcp_require_app_flag_reaches_the_bridge(monkeypatch):
    from heffy import cli

    seen = {}
    monkeypatch.setattr(mcp, "run", lambda http, require_app=False: seen.update(http=http, require_app=require_app))
    cli.main(["mcp", "--require-app"])
    assert seen == {"http": None, "require_app": True}
    cli.main(["mcp"])
    assert seen == {"http": None, "require_app": False}


def test_doctor_says_not_ready_while_the_app_holds_the_screen(monkeypatch):
    """heffy_observe fails while the app holds frames, so doctor does too
    (Sol review 4)."""
    from heffy import doctor_report

    async def run():
        async with app_with_control(monkeypatch) as (ws, s, endpoint):
            monkeypatch.setattr(server, "socket_path", mcp.socket_path)
            ready = (await raw(endpoint, {"op": "health"}))["value"]["screen"]
            assert ready == {"frames": True, "held": None, "stale": False}
            await send(
                ws, "client.state", held=[], frontmost_app=None, pointer={"x": 1, "y": 1}, frames_held="private window"
            )
            await asyncio.sleep(0.05)
            assert (await raw(endpoint, {"op": "health"}))["value"]["screen"]["held"] == "private window"
            report = await asyncio.to_thread(
                doctor_report.report, s.cfg, 8765, microphone=lambda: "allowed", elevated=lambda: False
            )
            assert report["ok"] is False and report["checks"]["screen"]["status"] == "held"
            observe = await raw(endpoint, {"op": "observe"})
            assert "held" in str(observe.get("error"))

    asyncio.run(run())


def test_doctor_waits_for_a_fresh_frame_after_stop_like_observe_does(monkeypatch):
    """After heffy_stop the newest frame is old: heffy_observe waits for a
    newer one, so doctor says "stale" and not ready until it arrives
    (Sol review 2, 5)."""
    from test_server import frame as make_frame

    from heffy import doctor_report

    def screen(s):
        report = doctor_report.report(s.cfg, 8765, microphone=lambda: "allowed", elevated=lambda: False)
        return report["checks"]["screen"], report["ok"]

    async def run():
        async with app_with_control(monkeypatch) as (ws, s, endpoint):
            monkeypatch.setattr(server, "socket_path", mcp.socket_path)
            assert (await raw(endpoint, {"op": "stop"}))["value"] == {"stopped": True}
            health = (await raw(endpoint, {"op": "health"}))["value"]["screen"]
            assert health == {"frames": True, "held": None, "stale": True}
            check, ok = await asyncio.to_thread(screen, s)
            assert check["status"] == "stale" and not check["ok"] and check["required"] and ok is False
            assert check["fix"]
            await asyncio.sleep(0.02)
            await ws.send(make_frame(seq=18, color="black"))
            await send(ws, "media.frame.meta", seq=18, display=1)
            for _ in range(100):
                if not (await raw(endpoint, {"op": "health"}))["value"]["screen"]["stale"]:
                    break
                await asyncio.sleep(0.02)
            check, _ = await asyncio.to_thread(screen, s)
            assert check["status"] == "ready" and check["ok"]
            assert "jpeg" in (await raw(endpoint, {"op": "observe"}))["value"]

    asyncio.run(run())


def test_check_model_asks_the_provider_for_its_free_list_and_keeps_the_answer(monkeypatch):
    """Op "check_model" lists the provider's models with the app's key (no
    ping, no tokens) and keeps the answer for health; a model the provider
    does not list is not ready (Sol review 5). No real provider is called."""
    from heffy import connect, doctor_report

    secret = "sk-or-v1-" + "8" * 40
    monkeypatch.setenv("OPENROUTER_API_KEY", secret)
    calls = []

    def fake_check(vendor, cfg, *, model="", key=None, do_ping=True, **_):
        calls.append((vendor, model, key == secret, do_ping))
        return {"ok": True, "problem": None, "message": "", "models": [{"id": "google/other-model"}]}

    monkeypatch.setattr(connect, "check", fake_check)

    async def run():
        async with app_with_control(monkeypatch) as (ws, s, endpoint):
            monkeypatch.setattr(server, "socket_path", mcp.socket_path)
            s.cfg = Config(provider="openrouter:google/gemini-3.1-flash-lite", decider="fake", stt="off")
            report = await asyncio.to_thread(
                doctor_report.report, s.cfg, 8765, microphone=lambda: "allowed", elevated=lambda: False
            )
            assert calls == [("openrouter", "google/gemini-3.1-flash-lite", True, False)]
            assert report["checks"]["model"]["status"] == "model_missing" and report["ok"] is False
            kept = (await raw(endpoint, {"op": "health"}))["value"]["model_check"]
            assert kept["listed"] is False and kept["spec"] == s.cfg.provider
            assert secret not in json.dumps(kept)
            # A failed check is asked again, so a fix is seen at once (G3).
            await asyncio.to_thread(
                doctor_report.report, s.cfg, 8765, microphone=lambda: "allowed", elevated=lambda: False
            )
            assert len(calls) == 2
            unchanged(s, asyncio.get_running_loop().create_future())

    asyncio.run(run())
