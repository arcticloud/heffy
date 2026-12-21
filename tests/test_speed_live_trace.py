"""Live utterance latency trace: one collector per spoken turn, session-clock
timestamps only, no spoken words and no per-audio-chunk logging."""

from __future__ import annotations

import asyncio
import json

from heffy import voice_latency
from heffy.config import Config
from heffy.live.agent import LiveAgent
from heffy.live.base import LiveEvent
from heffy.live.fake import FakeLiveBackend
from heffy.server.session import Session
from heffy.telemetry import read_run
from heffy.types import Frame
from test_protocol_spec import client_says, jpeg

EIGHT = (
    "speech_end_ts",
    "endpoint_ts",
    "transcript_ts",
    "first_token_ts",
    "first_tool_ts",
    "action_start_ts",
    "action_done_ts",
    "verify_ts",
)

VOICED = b"\x00\x10\x00\xf0" * 120  # a square wave: speech, not silence
QUIET = b"\0" * 480


class Clock:
    def __init__(self, t: float = 0.0):
        self.t = t

    def now(self) -> float:
        return self.t


class Telemetry:
    def __init__(self):
        self.events = []

    def event(self, type_, **fields):
        self.events.append((type_, fields))


class FakeSession:
    """What LiveAgent's telemetry hooks touch: clock, telemetry, emit."""

    def __init__(self):
        self.clock = Clock()
        self.telemetry = Telemetry()
        self.emitted = []

    async def emit(self, kind, **data):
        self.emitted.append((kind, data))


class Client:
    """Fake app: answers computer.commands so WireSink marks the dispatch."""

    def __init__(self, session):
        self.s = session
        self.events = []
        self.sent = []

    async def send(self, msg):
        event = json.loads(msg)
        self.events.append(event)
        if event["type"] == "computer.commands":
            results = [dict(cmd_id=c["cmd_id"], at=1.0, ok=True) for c in event["data"]["cmds"]]
            await client_says(self.s, "computer.command.results", self.sent, results=results)


def run(coro):
    return asyncio.run(coro)


def voice_events(session):
    return [fields for kind, fields in session.telemetry.events if kind == "voice_latency"]


def test_live_turn_marks_speech_end_endpoint_transcript_and_first_tool():
    async def go():
        s = FakeSession()
        agent = LiveAgent(s, FakeLiveBackend(), None, None)
        seen = []
        real_say = agent.tool_say

        async def spy_say(text=""):
            seen.append(voice_latency.current())
            return await real_say(text)

        agent.tool_say = spy_say
        s.clock.t = 10.0
        agent.feed_audio(VOICED)
        s.clock.t = 10.01
        await agent._on_event(LiveEvent("activity", active=True))
        for i in range(10):
            s.clock.t = 10.02 + i * 0.01
            agent.feed_audio(VOICED)
        s.clock.t = 10.12
        agent.feed_audio(QUIET)  # silence never moves speech_end
        s.clock.t = 10.50
        await agent._on_event(LiveEvent("activity", active=False))
        s.clock.t = 10.60
        await agent._on_event(LiveEvent("transcript_in", text="secret request words", final=True))
        s.clock.t = 10.70
        await agent._on_event(LiveEvent("tool_call", call_id="c1", name="say", args={"text": "secret reply words"}))
        trace = agent._voice_trace
        await asyncio.gather(*list(agent.tasks))
        s.clock.t = 10.80
        await agent._on_event(LiveEvent("turn_complete"))
        return s, agent, trace, seen

    s, agent, trace, seen = run(go())
    assert trace is not None and trace.fields()["speech_end_ts"] is not None
    fields = trace.fields()
    assert set(fields) == set(EIGHT)
    assert fields["speech_end_ts"] == 10.11  # last voiced chunk, not the silence or endpoint
    assert fields["endpoint_ts"] == 10.50  # activity end, before the final transcript
    assert fields["transcript_ts"] == 10.60
    assert fields["first_tool_ts"] == 10.70
    assert fields["first_token_ts"] is None and fields["verify_ts"] is None
    assert fields["action_start_ts"] is None and fields["action_done_ts"] is None  # say does not dispatch
    assert seen == [trace], "the spawned tool task runs under this utterance's trace"
    assert agent._voice_trace is None and voice_latency.current() is None, "detached on turn end"
    events = voice_events(s)
    assert events and {e["request_id"] for e in events} == {trace.request_id}
    assert all(set(e) == {"request_id", *EIGHT} for e in events)
    assert len(events) <= 6, "many voiced chunks must not write per chunk"
    assert "secret" not in json.dumps(s.telemetry.events)


def test_live_consecutive_turns_get_fresh_traces_and_do_not_flood_the_log():
    async def go():
        s = FakeSession()
        agent = LiveAgent(s, FakeLiveBackend(), None, None)
        traces = []

        # Turn 1: endpoint comes from activity end.
        s.clock.t = 20.0
        agent.feed_audio(VOICED)
        s.clock.t = 20.01
        await agent._on_event(LiveEvent("activity", active=True))
        for i in range(100):
            s.clock.t = 20.02 + i * 0.01
            agent.feed_audio(VOICED)
        last_voiced = s.clock.t
        s.clock.t = 20.30
        await agent._on_event(LiveEvent("activity", active=False))
        s.clock.t = 20.31
        await agent._on_event(LiveEvent("transcript_in", text="first private words", final=True))
        s.clock.t = 20.32
        await agent._on_event(LiveEvent("tool_call", call_id="c1", name="say", args={"text": "ok"}))
        traces.append(agent._voice_trace)
        await asyncio.gather(*list(agent.tasks))
        s.clock.t = 20.40
        await agent._on_event(LiveEvent("turn_complete"))
        assert agent._voice_trace is None
        first_fields = traces[0].fields()

        # Turn 2: no activity end; the final transcript closes the utterance.
        s.clock.t = 30.0
        agent.feed_audio(VOICED)
        s.clock.t = 30.01
        await agent._on_event(LiveEvent("activity", active=True))
        for i in range(50):
            s.clock.t = 30.02 + i * 0.01
            agent.feed_audio(VOICED)
        last_voiced_2 = s.clock.t
        s.clock.t = 30.80
        await agent._on_event(LiveEvent("transcript_in", text="second private words", final=True))
        traces.append(agent._voice_trace)
        s.clock.t = 30.90
        await agent._on_event(LiveEvent("turn_complete"))
        return s, agent, traces, first_fields, last_voiced, last_voiced_2

    s, agent, traces, first_fields, last_voiced, last_voiced_2 = run(go())
    one, two = traces
    assert one.request_id != two.request_id
    assert first_fields["speech_end_ts"] == last_voiced
    assert first_fields["endpoint_ts"] == 20.30
    assert first_fields["transcript_ts"] == 20.31
    assert first_fields["first_tool_ts"] == 20.32
    fields = two.fields()
    assert fields["speech_end_ts"] == last_voiced_2
    assert fields["endpoint_ts"] == 30.80 and fields["transcript_ts"] == 30.80
    assert fields["first_tool_ts"] is None
    assert one.fields() == first_fields, "turn 2 never touches turn 1's trace"
    assert agent._voice_trace is None and voice_latency.current() is None
    events = voice_events(s)
    counts = {}
    for event in events:
        counts[event["request_id"]] = counts.get(event["request_id"], 0) + 1
    assert set(counts) == {one.request_id, two.request_id}
    assert max(counts.values()) <= 6, "no per-chunk log flood"
    assert "private" not in json.dumps(s.telemetry.events)


def test_live_act_dispatches_under_the_same_trace_and_run_log_has_only_marks(tmp_path, monkeypatch):
    async def go():
        cfg = Config(
            provider="fake",
            decider="fake",
            data_dir=str(tmp_path),
            live_provider="fake:fixture",
            log_sessions=True,
            runs_dir=str(tmp_path / "runs"),
        )
        s = Session(cfg)
        s.ws = Client(s)
        s.local = False
        s.capabilities = {"ax.query"}
        s.modes = {"dry-run", "background"}
        s.mode = "background"
        s.target_app = "FixtureApp"
        clock = Clock(40.0)
        monkeypatch.setattr(s.clock, "now", clock.now)
        s.ring.push(Frame(jpeg(), 1280, 831, clock.now()))
        agent = LiveAgent(s, FakeLiveBackend(), None, None)
        s.live = agent
        try:
            agent.feed_audio(VOICED)
            clock.t = 40.01
            await agent._on_event(LiveEvent("activity", active=True))
            clock.t = 40.05
            agent.feed_audio(VOICED)
            clock.t = 40.20
            await agent._on_event(LiveEvent("activity", active=False))
            clock.t = 40.21
            await agent._on_event(LiveEvent("transcript_in", text="secret live words", final=True))
            s.ring.push(Frame(jpeg(), 1280, 831, clock.now()))
            clock.t = 40.30
            await agent._on_event(LiveEvent("tool_call", call_id="c1", name="act", args={"lines": ["press escape"]}))
            trace = agent._voice_trace
            await asyncio.gather(*list(agent.tasks))
            clock.t = 40.40
            await agent._on_event(LiveEvent("turn_complete"))
            return s, trace
        finally:
            await s.close()

    s, trace = run(go())
    fields = trace.fields()
    assert fields["speech_end_ts"] == 40.05
    assert fields["endpoint_ts"] == 40.20
    assert fields["transcript_ts"] == 40.21
    assert fields["first_tool_ts"] == 40.30
    assert fields["action_start_ts"] is not None and fields["action_done_ts"] is not None
    assert fields["first_tool_ts"] <= fields["action_start_ts"] <= fields["action_done_ts"]
    path = s.telemetry.path
    s.telemetry.close()
    records = [r for r in read_run(path) if r["type"] == "voice_latency"]
    assert records and {r["request_id"] for r in records} == {trace.request_id}
    assert len(records) <= 6
    assert all(set(r) == {"t", "type", "request_id", *EIGHT} for r in records)
    assert "secret" not in json.dumps(records)
