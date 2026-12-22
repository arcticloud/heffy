"""Voice latency trace hooks in the planner loop and the wire sink.

The planner marks the first real model token, the first parsed command and the
verification result on the session clock. The wire sink marks the start of a
real client command dispatch just before the request and its completion on the
acknowledgement. Dry-run previews and denied lines must not add action marks;
a direct launch in the launch step does, even when the session mode is dry-run.
"""

from __future__ import annotations

import asyncio
import math
from types import SimpleNamespace

from heffy import voice_latency
from heffy.act.executor import Executor
from heffy.act.quartz import DryRunBackend
from heffy.brain import Brain, BrainConfig
from heffy.capture.ring import FrameRing
from heffy.clock import ActionTiming, SessionClock
from heffy.commands import parse_line
from heffy.decide.fake import FakeDecider
from heffy.providers.fake import FakeProvider
from heffy.safety.gate import SafetyGate
from heffy.safety.killswitch import KillSwitch
from heffy.server.dispatch import WireSink
from heffy.types import Frame
from heffy.voice_latency import VoiceLatency


UNSET = object()


class ManualClock:
    def __init__(self, t: float = 10.0):
        self.t = t

    def now(self) -> float:
        return self.t


def trace_for(clock):
    return VoiceLatency(SimpleNamespace(clock=clock, telemetry=None))


def frame_at(t: float = 0.0) -> Frame:
    return Frame(b"\xff\xd8jpeg", 1280, 831, t)


class RecordingSession:
    """The parts of Session that WireSink.execute uses, recording requests."""

    def __init__(self, clock, ring, mode="background", reply=UNSET, advance=2.5):
        self.clock, self.ring, self.mode = clock, ring, mode
        self.modes = {mode, "dry-run", "background", "drive", "guide"}
        self.local = False
        self.cmd_id = "c_000000000001"
        self.serial = 0
        self.state = {}
        self.acted = []
        self.action_times = []
        self.sent_cmd_id = None
        self.last_scroll = None
        self.reply = {"ok": True, "at": 1} if reply is UNSET else reply
        self.advance = advance
        self.requests = []
        self.emitted = []

    def validate_mode(self, mode):
        assert mode in self.modes

    def frame_hold(self, frame=None):
        return None

    async def label(self, value):
        pass

    async def emit(self, kind, **data):
        self.emitted.append((kind, data))

    async def request(self, key, kind, timeout, **data):
        self.requests.append((kind, data, self.clock.now()))
        if self.reply is None:
            return None
        self.clock.t += self.advance
        return self.reply


def build_sink(mode="background", reply=UNSET, advance=2.5, launch=False):
    clock = ManualClock()
    ring = FrameRing()
    frame = frame_at(clock.now())
    frame.seq = 17
    ring.push(frame)
    session = RecordingSession(clock, ring, mode=mode, reply=reply, advance=advance)
    sink = WireSink(session)
    sink.launch = launch
    trace = trace_for(clock)
    return sink, session, trace, frame


def test_real_dispatch_marks_action_start_before_request_and_done_after_ack():
    sink, session, trace, frame = build_sink(mode="background")
    cmd = parse_line("click 10 10")

    async def go():
        with voice_latency.bind(trace):
            return await sink.execute(cmd, frame)

    res = asyncio.run(go())
    assert res.error is None
    assert len(session.requests) == 1
    kind, data, at_request = session.requests[0]
    assert kind == "computer.commands" and data["cmds"][0]["line"] == "click 10 10"
    fields = trace.fields()
    assert fields["action_start_ts"] == at_request == 10.0
    assert fields["action_done_ts"] == at_request + 2.5 == 12.5
    assert fields["first_token_ts"] is None and fields["verify_ts"] is None


def test_dry_run_preview_dispatch_has_no_action_timings():
    sink, session, trace, frame = build_sink(mode="dry-run")
    cmd = parse_line("click 10 10")

    async def go():
        with voice_latency.bind(trace):
            return await sink.execute(cmd, frame)

    res = asyncio.run(go())
    assert res.error is None
    assert len(session.requests) == 1
    assert session.requests[0][1]["cmds"][0]["mode"] == "dry-run"
    assert trace.fields()["action_start_ts"] is None
    assert trace.fields()["action_done_ts"] is None


def test_direct_launch_is_traced_even_in_dry_run_mode():
    sink, session, trace, frame = build_sink(mode="dry-run", launch=True)
    cmd = parse_line('open "Notepad"')

    async def go():
        with voice_latency.bind(trace):
            return await sink.execute(cmd, frame)

    res = asyncio.run(go())
    assert res.error is None
    (kind, data, at_request) = session.requests[0]
    assert kind == "computer.commands"
    assert data["cmds"][0]["launch"] is True
    fields = trace.fields()
    assert fields["action_start_ts"] == at_request == 10.0
    assert fields["action_done_ts"] == 12.5


def test_no_action_done_when_the_ack_times_out():
    sink, session, trace, frame = build_sink(mode="background", reply=None)
    cmd = parse_line("click 10 10")

    async def go():
        with voice_latency.bind(trace):
            return await sink.execute(cmd, frame)

    res = asyncio.run(go())
    assert res.error
    assert trace.fields()["action_start_ts"] == 10.0
    assert trace.fields()["action_done_ts"] is None


def test_denied_line_records_no_action_timings_or_dispatch():
    clock = ManualClock()
    ring = FrameRing()
    frame = frame_at(clock.now())
    ring.push(frame)
    session = RecordingSession(clock, ring, mode="background")
    sink = WireSink(session)
    sink.stopping = lambda: False
    sink.releasing = lambda: False
    decider = FakeDecider({"risk": 4, "step_done": 0.9})
    gate = SafetyGate(decider)  # live and with no confirm callback: risky line is denied
    gate.live = True
    brain = Brain(
        provider=FakeProvider(script='done "x"\n'),
        decider=decider,
        ring=ring,
        executor=sink,
        gate=gate,
        clock=clock,
        killswitch=KillSwitch(),
        config=BrainConfig(max_turns=1, dry_run=False),
        printer=lambda _: None,
    )
    brain.task = "test"
    trace = trace_for(clock)
    cmd = parse_line("click 10 10")
    timing = ActionTiming(1, 1, cmd.raw, frame.t, frame.t, frame.t, frame.t, frame.t)

    async def go():
        with voice_latency.bind(trace):
            return await brain._dispatch(cmd, timing, frame)

    asyncio.run(go())
    assert timing.extra["verdict"] == "deny"
    assert session.requests == []
    assert trace.fields()["action_start_ts"] is None
    assert trace.fields()["action_done_ts"] is None


def test_loop_marks_first_token_first_tool_and_verify_after_each_other():
    clock = SessionClock()
    ring = FrameRing()
    ring.push(Frame(b"\xff\xd8jpeg", 1280, 831, clock.now()))
    ks = KillSwitch()
    decider = FakeDecider({"risk": 0, "step_done": 0.9}, delay_s=0.02)
    provider = FakeProvider(script='click 10 10\ndone "ok"\n', chunk=1, delay_s=0.01)
    brain = Brain(
        provider=provider,
        decider=decider,
        ring=ring,
        executor=Executor(DryRunBackend(), clock, ks),
        gate=SafetyGate(decider),
        clock=clock,
        killswitch=ks,
        config=BrainConfig(max_turns=2, dry_run=True, verify_done=True),
        printer=lambda _: None,
    )
    trace = trace_for(clock)

    async def go():
        with voice_latency.bind(trace):
            return await brain.run("test")

    result = asyncio.run(go())
    assert result.status == "done"
    fields = trace.fields()
    marks = [fields["first_token_ts"], fields["first_tool_ts"], fields["verify_ts"]]
    assert all(isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) for v in marks)
    assert marks[0] < marks[1] < marks[2]
    # Action marks are the wire sink's job; the local dry-run executor never sets them.
    assert fields["action_start_ts"] is None and fields["action_done_ts"] is None
