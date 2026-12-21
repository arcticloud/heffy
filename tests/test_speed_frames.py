"""Gemini Live tool responses carry a fresh safe post-action screen JPEG.

The picture rides in `functionResponses[].parts[].inlineData` (never as base64
text in the response), does not use the 1 fps video allowance, and is omitted
when no safe frame shown after the last action is available (hold, old
generation, tripped guard, stop, timeout).
"""

import asyncio
import base64
import inspect
import json
from io import BytesIO
from types import SimpleNamespace

from PIL import Image

from heffy.config import Config
from heffy.live import make_backend
from heffy.live import gemini as gemini_mod
from heffy.live.agent import LiveAgent
from heffy.live.agent import TOOL_FRAME_TIMEOUT_S
from heffy.live.base import LiveEvent
from heffy.live.fake import FakeLiveBackend
from heffy.live.gemini import GeminiLiveBackend
from heffy.providers.gemini_live import (
    LiveSessionConfig,
    GeminiLiveSession,
    build_setup_message,
    build_tool_response,
)
from heffy.server.session import Session
from heffy.types import Frame


class FakeClock:
    def __init__(self, t: float = 0.0):
        self.t = t

    def __call__(self) -> float:
        return self.t

    def advance(self, d: float) -> None:
        self.t += d


class Wire:
    def __init__(self):
        self.sent: list[dict] = []

    async def send(self, raw: str) -> None:
        self.sent.append(json.loads(raw))


def jpeg(color: str) -> bytes:
    buf = BytesIO()
    Image.new("RGB", (64, 40), color).save(buf, "JPEG")
    return buf.getvalue()


def frame(color: str, t: float, seq: int, **meta) -> Frame:
    return Frame(jpeg(color), 64, 40, t, seq=seq, meta=dict(meta))


def wire_session(clock: FakeClock | None = None):
    clock = clock or FakeClock()
    sess = GeminiLiveSession(
        model="gemini-4-live",
        api_key="k",
        config=LiveSessionConfig(),
        clock=clock,
    )
    wire = Wire()
    sess._ws = wire
    return sess, wire, clock


def backend_with(sess: GeminiLiveSession) -> GeminiLiveBackend:
    b = GeminiLiveBackend(api_key="k")
    b.session = sess
    return b


def session() -> Session:
    return Session(Config(provider="fake:scripted", decider="local", grounder=""))


def agent_with(sess: Session, backend: GeminiLiveBackend) -> LiveAgent:
    return LiveAgent(sess, backend, None, None)


def last_response(wire: Wire) -> dict:
    return wire.sent[-1]["toolResponse"]["functionResponses"][0]


def test_only_gemini_backend_declares_tool_frames():
    assert GeminiLiveBackend.supports_tool_frames is True
    assert getattr(FakeLiveBackend, "supports_tool_frames", False) is False
    assert GeminiLiveBackend(api_key="k").supports_tool_frames is True


def test_gemini_tool_response_wire_payload_has_inline_jpeg():
    sess, wire, _ = wire_session()
    backend = backend_with(sess)
    pic = frame("red", 1.0, 1)
    result = {"ok": True, "done": ["click 10 10 (ok)"]}

    asyncio.run(backend.send_tool_result("c1", "act", result, frame=pic))

    item = last_response(wire)
    assert item["id"] == "c1" and item["name"] == "act"
    assert item["response"] == result
    assert item["parts"] == [{"inlineData": {"mimeType": "image/jpeg", "data": pic.b64()}}]
    assert base64.b64decode(item["parts"][0]["inlineData"]["data"]) == pic.jpeg
    # No raw base64 JSON text or image field inside the tool's result.
    assert pic.b64() not in json.dumps(item["response"])
    assert "image" not in item["response"] and "parts" not in item["response"]


def test_send_tool_response_forwards_build_tool_response_with_inline_jpeg():
    sess, wire, _ = wire_session()
    a, b = frame("red", 1.0, 1), frame("blue", 2.0, 2)
    params = inspect.signature(GeminiLiveSession.send_tool_response).parameters
    assert not {"frame", "frames", "image"} & set(params)

    async def run():
        await sess.send_tool_response([build_tool_response("c1", "say", {"ok": True}, a)])
        await sess.send_tool_response(
            [
                build_tool_response("c2", "find", {"ok": True}),
                build_tool_response("c3", "act", {"ok": True}, b),
            ]
        )

    asyncio.run(run())
    first = wire.sent[0]["toolResponse"]["functionResponses"][0]
    assert first["parts"] == [{"inlineData": {"mimeType": "image/jpeg", "data": a.b64()}}]
    second = wire.sent[1]["toolResponse"]["functionResponses"]
    assert "parts" not in second[0]
    assert second[1]["parts"] == [{"inlineData": {"mimeType": "image/jpeg", "data": b.b64()}}]
    assert sess.state.tool_frames_sent == 2


def test_inline_tool_frame_respects_the_video_cap_separately():
    clock = FakeClock(10.0)
    sess, wire, _ = wire_session(clock)
    backend = backend_with(sess)
    video = frame("red", 1.0, 1)
    tool_pic = frame("blue", 2.0, 2)

    async def run():
        assert await sess.send_frame(video) is True
        clock.advance(0.1)  # still inside the 1 fps video window
        await backend.send_tool_result("c1", "act", {"ok": True}, frame=tool_pic)
        # Video cap was neither consumed nor reset by the inline tool picture.
        assert await sess.send_frame(video) is False
        clock.advance(0.9)
        assert await sess.send_frame(video) is True

    asyncio.run(run())
    tool_item = wire.sent[1]["toolResponse"]["functionResponses"][0]
    assert base64.b64decode(tool_item["parts"][0]["inlineData"]["data"]) == tool_pic.jpeg
    assert base64.b64decode(wire.sent[-1]["realtimeInput"]["video"]["data"]) == video.jpeg
    assert sess._last_frame_at == 11.0
    assert sess.state.frames_sent == 2
    assert sess.state.tool_frames_sent == 1
    assert sess.state.frames_dropped_rate_limit == 1


def test_reply_does_not_pass_a_frame_to_a_backend_without_the_flag():
    class KwBackend:
        def __init__(self):
            self.calls = []

        async def send_tool_result(self, call_id, name, result, **kwargs):
            self.calls.append((call_id, name, result, kwargs))

    async def run():
        s = session()
        s.ring.push(frame("green", 10.0, 1))
        backend = KwBackend()
        agent = LiveAgent(s, backend, None, None)
        ev = LiveEvent("tool_call", call_id="c1", name="say", args={"text": "hi"})
        await agent._reply(ev, {"ok": True})
        return backend

    backend = asyncio.run(run())
    assert backend.calls == [("c1", "say", {"ok": True}, {})]


def test_act_reply_waits_for_a_frame_shown_after_the_action():
    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        result = {"ok": True, "done": ["press enter (ok)"]}
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": ["press enter"]})
        # Recent screen, then a re-sent old picture whose arrival is newer than
        # the action but whose shown_at (picture_t) predates it.
        s.ring.push(frame("black", 1.0, 1))
        s.ring.push(frame("black", 2.0, 2, picture_t=0.5))
        agent.last_act_t = 1.5
        fresh = frame("green", 2.1, 3, picture_t=2.1)

        async def arrive():
            await asyncio.sleep(0.03)
            s.ring.push(fresh)

        pusher = asyncio.create_task(arrive())
        await agent._reply(ev, result)
        await pusher
        item = last_response(wire)
        assert item["response"] == result
        assert base64.b64decode(item["parts"][0]["inlineData"]["data"]) == fresh.jpeg
        # The image is never in the trace or answered-call cache.
        assert agent._answered["c1"] == result
        assert fresh.b64() not in json.dumps(agent._answered)
        assert fresh.b64() not in json.dumps(agent.trace)
        assert agent.trace == []

    asyncio.run(run())


def test_follow_up_non_act_reply_also_requires_a_frame_after_the_last_action(monkeypatch):
    monkeypatch.setattr("heffy.live.agent.TOOL_FRAME_TIMEOUT_S", 0.05)

    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        ev = LiveEvent("tool_call", call_id="c1", name="find", args={"target": "Save"})
        s.ring.push(frame("black", 1.0, 1))
        agent.last_act_t = 1.5
        await agent._reply(ev, {"ok": True, "found": True})
        assert "parts" not in last_response(wire)

        fresh = frame("green", 2.0, 2)
        s.ring.push(fresh)
        await agent._reply(ev, {"ok": True, "found": True})
        item = last_response(wire)
        assert base64.b64decode(item["parts"][0]["inlineData"]["data"]) == fresh.jpeg

    asyncio.run(run())


def test_act_reply_never_falls_back_to_a_pre_action_frame(monkeypatch):
    monkeypatch.setattr("heffy.live.agent.TOOL_FRAME_TIMEOUT_S", 0.05)
    assert 0 < TOOL_FRAME_TIMEOUT_S <= 0.35

    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        result = {"ok": True, "done": ["press enter (ok)"]}
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": ["press enter"]})
        s.ring.push(frame("black", 1.0, 1))
        s.ring.push(frame("black", 2.0, 2, picture_t=1.0))
        agent.last_act_t = 1.5
        loop = asyncio.get_running_loop()
        t0 = loop.time()
        await agent._reply(ev, result)
        elapsed = loop.time() - t0
        item = last_response(wire)
        assert item["response"] == result
        assert "parts" not in item
        assert elapsed < 0.5

    asyncio.run(run())


def test_act_reply_is_sent_without_parts_when_no_frame_exists(monkeypatch):
    monkeypatch.setattr("heffy.live.agent.TOOL_FRAME_TIMEOUT_S", 0.05)

    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        result = {"ok": True}
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": []})
        await agent._reply(ev, result)
        item = last_response(wire)
        assert item["id"] == "c1" and item["response"] == result
        assert "parts" not in item

    asyncio.run(run())


def test_held_frames_are_not_sent_and_recovery_uses_the_new_generation(monkeypatch):
    monkeypatch.setattr("heffy.live.agent.TOOL_FRAME_TIMEOUT_S", 0.05)

    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": ["press enter"]})
        agent.last_act_t = 9.0
        s.ring.push(frame("red", 10.0, 1))
        s.note_frames_held("focused password field has no bounds")

        await agent._reply(ev, {"ok": True})
        assert "parts" not in last_response(wire)

        # Hold cleared: the pre-hold frame must still not be reused.
        s.note_frames_held(None)
        await agent._reply(ev, {"ok": True})
        assert "parts" not in last_response(wire)

        recovery = frame("green", 11.0, 2, hold_generation=s._frame_generation)
        s.ring.push(recovery)
        await agent._reply(ev, {"ok": True})
        item = last_response(wire)
        assert base64.b64decode(item["parts"][0]["inlineData"]["data"]) == recovery.jpeg

    asyncio.run(run())


def test_hold_during_wait_rejects_old_generation_then_accepts_recovery(monkeypatch):
    monkeypatch.setattr("heffy.live.agent.TOOL_FRAME_TIMEOUT_S", 0.08)

    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": []})
        agent.last_act_t = 1.0
        old = frame("green", 2.0, 1)  # no hold_generation: pre-hold picture

        async def hold_then_release():
            await asyncio.sleep(0.01)
            s.note_frames_held("password field")
            s.note_frames_held(None)
            s.ring.push(old)

        task = asyncio.create_task(hold_then_release())
        await agent._reply(ev, {"ok": True})
        await task
        assert "parts" not in last_response(wire)

        recovery = frame("green", 3.0, 2, hold_generation=s._frame_generation)
        s.ring.push(recovery)
        await agent._reply(ev, {"ok": True})
        item = last_response(wire)
        assert base64.b64decode(item["parts"][0]["inlineData"]["data"]) == recovery.jpeg

    asyncio.run(run())


def test_tripped_guard_and_stop_after_never_send_a_frame(monkeypatch):
    monkeypatch.setattr("heffy.live.agent.TOOL_FRAME_TIMEOUT_S", 0.05)

    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": []})
        s.ring.push(frame("green", 10.0, 1))

        s.frame_guard = SimpleNamespace(tripped="frame leaked outside target")
        await agent._reply(ev, {"ok": True})
        assert "parts" not in last_response(wire)

        s.frame_guard = None
        s.fresh_after = 11.0  # a Stop after the picture: never send pre-stop screen
        await agent._reply(ev, {"ok": True})
        assert "parts" not in last_response(wire)

    asyncio.run(run())


def test_stopping_skips_the_frame_wait_and_still_answers():
    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": []})
        s.ring.push(frame("green", 10.0, 1))
        s.stopping = True
        loop = asyncio.get_running_loop()
        t0 = loop.time()
        await agent._reply(ev, {"ok": True})
        elapsed = loop.time() - t0
        item = last_response(wire)
        assert "parts" not in item and item["response"] == {"ok": True}
        assert elapsed < 0.2

    asyncio.run(run())


def test_stop_while_waiting_does_not_block_stop_or_send_a_late_reply():
    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        s.live = agent
        agent.last_act_t = 5.0
        s.ring.push(frame("black", 1.0, 1))  # older than the action: wait for a fresh one
        await agent._on_event(LiveEvent("tool_call", call_id="c1", name="say", args={"text": "hi"}))
        (task,) = agent.tasks
        await asyncio.sleep(0.01)
        loop = asyncio.get_running_loop()
        t0 = loop.time()
        await s.stop()
        elapsed = loop.time() - t0
        await asyncio.gather(task, return_exceptions=True)
        assert elapsed < 0.3
        assert wire.sent == []

    asyncio.run(run())


def test_provider_cancel_while_waiting_sends_no_late_reply():
    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        agent.last_act_t = 5.0
        s.ring.push(frame("black", 1.0, 1))
        await agent._on_event(LiveEvent("tool_call", call_id="c1", name="say", args={"text": "hi"}))
        (task,) = agent.tasks
        await asyncio.sleep(0.01)
        await agent._on_event(LiveEvent("tool_cancel", args={"ids": ["c1"]}))
        await asyncio.gather(task, return_exceptions=True)
        assert wire.sent == []

    asyncio.run(run())


def test_frame_helper_errors_do_not_leak_into_reply_or_metrics():
    async def run():
        s = session()
        sess, wire, _ = wire_session()
        agent = agent_with(s, backend_with(sess))
        ev = LiveEvent("tool_call", call_id="c1", name="act", args={"lines": []})

        async def boom(_ev):
            raise RuntimeError("secret-frame-token")

        agent._tool_frame = boom
        await agent._reply(ev, {"ok": True})
        item = last_response(wire)
        assert item["response"] == {"ok": True} and "parts" not in item
        assert "secret-frame-token" not in json.dumps(agent.metrics.errors)
        assert agent.metrics.errors == []

    asyncio.run(run())


def test_gemini_silence_default_is_700_and_wired_through_create(monkeypatch):
    monkeypatch.setenv("GEMINI_API_KEY", "test-gemini-key")
    b = GeminiLiveBackend(api_key="k")
    assert b.config.silence_duration_ms == 700
    setup = build_setup_message("gemini-4-live", b.config)["setup"]
    assert setup["realtimeInputConfig"]["automaticActivityDetection"]["silenceDurationMs"] == 700

    direct = make_backend("gemini-live:gemini-4-live", Config())
    assert direct.config.silence_duration_ms == 700
    custom = make_backend("gemini-live:gemini-4-live", Config(), silence_ms=850)
    assert custom.config.silence_duration_ms == 850
    created = gemini_mod.create("gemini-4-live", Config())
    assert created.config.silence_duration_ms == 700
