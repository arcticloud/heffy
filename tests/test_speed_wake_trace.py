"""Skip-free checks that a wake request and a follow-up answer each carry one
voice latency collector through early partials, the final transcript and
dispatch marks: one request id per request, accurate marks, no spoken words.
"""

from __future__ import annotations

import asyncio
import json
import struct

import pytest

from heffy import voice_latency
from heffy.audio.partials import PartialTicker
from heffy.config import Config
from heffy.server import early_act as early_mod
from heffy.server import session as session_mod
from heffy.server import wake_listen
from heffy.server.session import HEADER, Session
from heffy.voice_latency import VoiceLatency
from test_protocol_spec import client_says, jpeg
from test_wake import QUIET, RATE, ScriptedDetector, mic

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
WORD = RATE * 2 * 3 // 10  # 300 ms of PCM: one partial word in PartialSTT


def chunk(level, ms=20):
    n = RATE * ms // 1000
    return b"".join(struct.pack("<h", int(level * (i % 7 - 3))) for i in range(n))


VOICED = chunk(8000)


class Telemetry:
    def __init__(self):
        self.events = []

    def event(self, type_, **fields):
        self.events.append((type_, fields))


class Client:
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


class PartialSTT:
    name = "fake:partial"

    def __init__(self, sentence):
        self.words = sentence.split()

    async def transcribe(self, pcm, rate):
        return "Heffy " + " ".join(self.words[: max(1, len(pcm) // WORD)])


class FinalSTT:
    name = "fake:final"

    def __init__(self, text):
        self.text = text

    async def transcribe(self, pcm, rate):
        return self.text


async def settle(n=20):
    for _ in range(n):
        await asyncio.sleep(0)


def make_session(tmp_path, monkeypatch, *, capabilities):
    cfg = Config(
        provider="fake",
        decider="fake",
        data_dir=str(tmp_path),
        stt="fake:test",
        stt_early="on",
    )
    s = Session(cfg)
    s.ws = Client(s)
    s.local = False  # a connected client: launch capabilities are available
    s.capabilities = set(capabilities)
    s.modes = {"dry-run", "background", "drive"}
    s.mode = "drive"
    s.consent = True
    telemetry = Telemetry()
    s.telemetry = telemetry
    monkeypatch.setattr(s, "wake_factory", ScriptedDetector)
    monkeypatch.setattr(session_mod, "scripted", lambda *_: False)
    monkeypatch.setattr(s, "require_key", lambda *_: None)

    async def fresh(*, allow_held=False):
        return None

    monkeypatch.setattr(s, "fresh", fresh)
    monkeypatch.setattr(
        early_mod, "PartialTicker", lambda **kw: PartialTicker(**{**kw, "every_s": 0.0, "min_new_s": 0.1})
    )
    s.media(HEADER.pack(1, 0.1, 1) + jpeg())
    return s, telemetry


def test_wake_early_and_final_share_one_request_id_and_accurate_marks(tmp_path, monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, telemetry = make_session(
            tmp_path, monkeypatch, capabilities=("wake", "open", "open.launch", "open.launch.direct")
        )
        monkeypatch.setattr(s.clock, "now", lambda: clock[0])
        partial = PartialSTT("open Chrome")
        final = FinalSTT("Heffy open Chrome")
        monkeypatch.setattr(early_mod, "make_stt", lambda *a, **k: partial)
        monkeypatch.setattr(session_mod, "make_stt", lambda *a, **k: final)

        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        trace = s.voice_latency
        assert trace is not None and trace.request_id.startswith("vl_")

        speech_chunks = 90  # 1.8 s: early direct open starts during this, then the full pause ends it
        fresh_sent = False
        for _ in range(speech_chunks):
            clock[0] += 0.02
            await s.receive(mic(VOICED))
            await settle(3)
            if (
                not fresh_sent
                and s.early_act is not None
                and s.early_act.state not in ("listening", "closed")
                and s.wake_heard_t is not None
                and clock[0] > s.wake_heard_t
            ):
                # The client sends a fresh frame right after the early wake.ended.
                s.media(HEADER.pack(1, clock[0], 2) + jpeg())
                fresh_sent = True
                # Let the early open pass its frame wait while speech is still going.
                if s.job is not None and not s.job.done():
                    await asyncio.wait_for(s.job, 5)
                await settle(20)
        assert s.early_act is not None and s.early_act.state not in ("listening", "closed"), "the open ran early"
        assert s.job is None or s.job.done(), (fresh_sent, s.wake_heard_t, s.fresh_after, s.ring.newest().t, clock[0])
        speech_end = clock[0]
        # A short wait is not enough to end a request this long: the full 3.5 s pause does.
        for _ in range(175):
            clock[0] += 0.02
            await s.receive(mic(QUIET))
            await settle(2)
        endpoint = clock[0]
        await settle(20)
        if s.transcription is not None and not s.transcription.done():
            await asyncio.wait_for(s.transcription, 5)
        if s.job is not None and not s.job.done():
            await asyncio.wait_for(s.job, 5)
        await settle(10)

        fields = trace.fields()
        assert set(fields) == set(EIGHT)
        assert fields["speech_end_ts"] == pytest.approx(speech_end, abs=1e-3)
        assert fields["endpoint_ts"] == pytest.approx(endpoint, abs=1e-3)
        assert fields["endpoint_ts"] <= fields["transcript_ts"]
        assert fields["action_start_ts"] is not None and fields["action_done_ts"] is not None
        assert fields["action_start_ts"] <= fields["action_done_ts"]
        # The early direct open acted while the person was still speaking.
        assert fields["action_start_ts"] < fields["speech_end_ts"]

        latency_events = [data for event_type, data in telemetry.events if event_type == "voice_latency"]
        assert latency_events, "marks must reach telemetry"
        assert {data["request_id"] for data in latency_events} == {trace.request_id}
        for data in latency_events:
            assert set(data) == {"request_id", *EIGHT}
        dumped = json.dumps(latency_events)
        assert "Heffy" not in dumped and "Chrome" not in dumped, "no spoken words in latency events"

    asyncio.run(run())


def test_filler_then_the_real_request_share_one_trace_with_late_marks(tmp_path, monkeypatch):
    """A filler round and the real request that follows in the same detection
    are one request: one collector, whose endpoint and speech_end are the real
    audio's (the tail replayed after the filler), and whose transcript mark
    comes only after that endpoint, not at the filler's own transcription."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, telemetry = make_session(
            tmp_path, monkeypatch, capabilities=("wake", "open", "open.launch", "open.launch.direct")
        )
        monkeypatch.setattr(s.clock, "now", lambda: clock[0])
        s.cfg.stt_early = "off"  # no partial transcript consuming scripted answers
        # No early partials here (the filler's own recording never starts one):
        # only the final transcriptions of the filler, then the real request.
        final = FinalSTT("Heffy open notepad")
        replies = ["Okay.", "open notepad"]

        async def transcribe(pcm, rate):
            final.calls = getattr(final, "calls", []) + [pcm]
            return replies.pop(0)

        final.transcribe = transcribe
        monkeypatch.setattr(early_mod, "make_stt", lambda *a, **k: final)
        monkeypatch.setattr(session_mod, "make_stt", lambda *a, **k: final)

        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        trace = s.voice_latency
        assert trace is not None and trace.request_id.startswith("vl_")

        # "Okay." — a filler, not a request: the episode stays open.
        for _ in range(10):  # 0.2 s of speech
            clock[0] += 0.02
            await s.receive(mic(VOICED))
            await settle(2)
        before = s.wake_request
        for _ in range(200):  # the pause that ends the filler's try
            clock[0] += 0.02
            await s.receive(mic(QUIET))
            await settle(2)
            if s.wake_request is not before:
                break
        assert s.wake_request is not before, "the recording opened again for the real request"
        filler_endpoint = clock[0]
        await settle(20)
        if s.transcription is not None and not s.transcription.done():
            await asyncio.wait_for(s.transcription, 5)
        await settle(10)
        assert s.wake_request is not None, "the recording opened again for the real request"
        assert trace is s.voice_latency, "the filler round kept the same collector"
        fields = trace.fields()
        assert fields["endpoint_ts"] is None, "the filler's endpoint was cleared"
        assert fields["transcript_ts"] is None, "the filler's transcript was cleared"

        # The real request, in the same detection.
        for _ in range(40):  # 0.8 s of speech
            clock[0] += 0.02
            await s.receive(mic(VOICED))
            await settle(2)
        speech_end = clock[0]
        before = s.wake_request
        for _ in range(200):
            clock[0] += 0.02
            await s.receive(mic(QUIET))
            await settle(2)
            if s.wake_request is not before:
                break
        assert s.wake_request is not before, "the real request ended its recording"
        endpoint = clock[0]
        await settle(20)
        if s.transcription is not None and not s.transcription.done():
            await asyncio.wait_for(s.transcription, 5)
        assert s.wake_heard_t is not None
        clock[0] += 0.02
        s.media(HEADER.pack(1, clock[0], 2) + jpeg())
        await settle(20)
        if s.job is not None and not s.job.done():
            await asyncio.wait_for(s.job, 5)
        await settle(10)

        fields = trace.fields()
        assert set(fields) == set(EIGHT)
        # One request id from the name to the task it started.
        assert s.voice_latency is trace
        assert fields["speech_end_ts"] == pytest.approx(speech_end, abs=1e-3)
        assert fields["endpoint_ts"] == pytest.approx(endpoint, abs=1e-3)
        assert fields["endpoint_ts"] > filler_endpoint
        assert fields["endpoint_ts"] <= fields["transcript_ts"]
        assert fields["action_start_ts"] is not None and fields["action_done_ts"] is not None
        latency_events = [data for event_type, data in telemetry.events if event_type == "voice_latency"]
        assert latency_events, "marks must reach telemetry"
        assert {data["request_id"] for data in latency_events} == {trace.request_id}
        for data in latency_events:
            assert set(data) == {"request_id", *EIGHT}
        dumped = json.dumps(latency_events)
        assert "Okay" not in dumped and "notepad" not in dumped, "no spoken words in latency events"

    asyncio.run(run())


def test_followup_gets_its_own_trace_keyed_to_its_audio(tmp_path, monkeypatch):
    clock = [50.0]

    async def run():
        s, telemetry = make_session(tmp_path, monkeypatch, capabilities=("wake",))
        monkeypatch.setattr(s.clock, "now", lambda: clock[0])
        old = VoiceLatency(s)
        s.voice_latency = old
        token = "q1"
        context = {
            "question_id": token,
            "task_id": 1,
            "question": "Which?",
            "earlier": "open it",
            "when": 0.0,
            "mode": "drive",
        }
        s.followup_answer = {
            "context": context,
            "task_id": 1,
            "question_id": token,
            "recording_id": "rec-1",
        }
        s.mode = "drive"
        s.modes = {"drive", "dry-run"}
        final = FinalSTT("blue")
        monkeypatch.setattr(session_mod, "make_stt", lambda *a, **k: final)
        seen = []

        async def wake_heard_request(text, *, origin="wake", **kw):
            seen.append((text, origin, voice_latency.current()))
            voice_latency.mark("action_start")
            await asyncio.sleep(0)
            voice_latency.mark("action_done")

        monkeypatch.setattr(s, "wake_heard_request", wake_heard_request)
        pcm = VOICED * 25 + QUIET * 10  # 0.5 s speech and 0.2 s trailing silence
        await s.followup_listen(pcm, None, context, "rec-1")

        trace = s.voice_latency
        assert trace is not None and trace is not old
        assert seen and seen[0][1] == "follow_up" and seen[0][2] is trace, "dispatch runs under this answer's trace"
        fields = trace.fields()
        assert fields["speech_end_ts"] == pytest.approx(50.0 - 0.2, abs=0.03)
        assert fields["endpoint_ts"] == pytest.approx(50.0, abs=0.001)
        assert fields["transcript_ts"] == pytest.approx(fields["endpoint_ts"], abs=0.001)
        assert fields["action_start_ts"] == pytest.approx(50.0, abs=0.001)
        assert fields["action_done_ts"] == pytest.approx(50.0, abs=0.001)
        assert all(value is None for value in old.fields().values()), "the previous request is not touched"
        latency_events = [data for event_type, data in telemetry.events if event_type == "voice_latency"]
        assert {data["request_id"] for data in latency_events} == {trace.request_id}
        assert "blue" not in json.dumps(latency_events)

    asyncio.run(run())
