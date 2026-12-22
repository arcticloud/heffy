"""The per-request voice latency collector (voice_latency.py) and its session
hooks: only eight session-clock timestamps, never a word that was said."""

import asyncio
import json
from types import SimpleNamespace

import pytest

from heffy import voice_latency
from heffy.config import Config
from heffy.server.session import HEADER, Session
from heffy.telemetry import read_run
from heffy.voice_latency import VoiceLatency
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


def run(coro):
    return asyncio.run(coro)


# --------------------------------------------------------------- unit: the API
class FakeTelemetry:
    def __init__(self):
        self.events = []

    def event(self, type_, **fields):
        self.events.append((type_, fields))


class FakeSession:
    """What VoiceLatency needs from a session: a clock and maybe telemetry."""

    def __init__(self, now=100.0, telemetry=True):
        self.clock = SimpleNamespace(now=lambda: now)
        self.telemetry = FakeTelemetry() if telemetry else None


def test_mark_without_a_timestamp_uses_the_session_clock():
    v = VoiceLatency(FakeSession(now=100.0))
    v.mark("speech_end")
    assert v.fields()["speech_end_ts"] == 100.0


def test_first_write_wins_except_speech_end_which_may_update():
    v = VoiceLatency(FakeSession())
    v.mark("endpoint", 1.0)
    v.mark("endpoint", 2.0)
    v.mark("transcript", 3.0)
    v.mark("transcript", 9.0)
    v.mark("speech_end", 1.0)
    v.mark("speech_end", 5.0)
    fields = v.fields()
    assert fields["endpoint_ts"] == 1.0
    assert fields["transcript_ts"] == 3.0
    assert fields["speech_end_ts"] == 5.0  # the detector refined its first guess


@pytest.mark.parametrize("bad", ["now", True, float("nan"), float("inf"), b"12", []])
def test_nonnumeric_timestamps_are_ignored(bad):
    v = VoiceLatency(FakeSession())
    v.mark("transcript", bad)
    assert v.fields()["transcript_ts"] is None
    v.mark("speech_end", 1.0)
    v.mark("speech_end", bad)
    assert v.fields()["speech_end_ts"] == 1.0  # a bad update never clobbers a mark


def test_only_the_eight_marks_exist_and_unknown_keys_are_ignored():
    v = VoiceLatency(FakeSession())
    for bad in ("text", "secret", "request", None, 5, "speech_end_ts2"):
        v.mark(bad, 1.0)
    v.mark("first_token_ts", 7.0)  # the _ts form names the same mark
    assert tuple(v.fields()) == EIGHT
    assert v.fields()["first_token_ts"] == 7.0


def test_each_request_gets_its_own_request_id():
    ids = {VoiceLatency(FakeSession()).request_id for _ in range(20)}
    assert len(ids) == 20
    assert all(i.startswith("vl_") for i in ids)


def test_marks_are_mirrored_best_effort_to_telemetry():
    session = FakeSession()
    v = VoiceLatency(session)
    v.mark("endpoint", 3.0)
    v.mark("action_start", 4.0)
    assert [(t, f) for t, f in session.telemetry.events] == [
        ("voice_latency", {"request_id": v.request_id, **{k: None for k in EIGHT}, "endpoint_ts": 3.0}),
        (
            "voice_latency",
            {
                "request_id": v.request_id,
                **{k: None for k in EIGHT if k not in ("endpoint_ts", "action_start_ts")},
                "endpoint_ts": 3.0,
                "action_start_ts": 4.0,
            },
        ),
    ]


def test_no_telemetry_no_event_and_no_error():
    v = VoiceLatency(FakeSession(telemetry=False))
    v.mark("endpoint", 1.0)  # must not raise
    assert v.fields()["endpoint_ts"] == 1.0

    class Broken:
        def event(self, *a, **k):
            raise OSError("disk full")

    VoiceLatency(SimpleNamespace(clock=FakeSession().clock, telemetry=Broken())).mark("verify", 2.0)


def test_bind_scopes_the_trace_and_restores_the_previous_one():
    outer = VoiceLatency(FakeSession())
    inner = VoiceLatency(FakeSession())
    assert voice_latency.current() is None
    with voice_latency.bind(outer):
        assert voice_latency.current() is outer
        with voice_latency.bind(inner):
            assert voice_latency.current() is inner
            voice_latency.mark("transcript", 4.0)
        assert voice_latency.current() is outer
    assert voice_latency.current() is None
    assert inner.fields()["transcript_ts"] == 4.0
    assert outer.fields()["transcript_ts"] is None
    voice_latency.mark("endpoint", 1.0)  # no trace bound: nothing happens


def test_marks_reach_their_own_request_across_async_tasks():
    async def go():
        one, two = VoiceLatency(FakeSession()), VoiceLatency(FakeSession())

        async def work(trace, key, ts):
            with voice_latency.bind(trace):
                await asyncio.sleep(0.01)  # the other request runs meanwhile
                voice_latency.mark(key, ts)
                await asyncio.sleep(0.01)

        await asyncio.gather(work(one, "endpoint", 1.0), work(two, "first_token", 2.0))
        fields_one, fields_two = one.fields(), two.fields()
        assert fields_one["endpoint_ts"] == 1.0 and fields_one["first_token_ts"] is None
        assert fields_two["first_token_ts"] == 2.0 and fields_two["endpoint_ts"] is None

    run(go())


# ------------------------------------------------ integration: the session hooks
class STT:
    """The configured speech-to-text, patched into the session module."""

    name = "fake:test"

    def __init__(self, text):
        self.text = text

    async def transcribe(self, pcm, rate):
        return self.text


class Client:
    """The app's end of the wire: records events, answers every command, and
    can push the changed frame a scroll waits for."""

    def __init__(self, session):
        self.s = session
        self.events = []
        self.sent = []
        self.ok = True  # False: the client refuses the command
        self.move = False  # push a changed frame after acking (screen_moved)

    def commands(self):
        return [e["data"] for e in self.events if e["type"] == "computer.commands"]

    async def send(self, msg):
        event = json.loads(msg)
        self.events.append(event)
        if event["type"] != "computer.commands":
            return
        cmds = event["data"]["cmds"]
        if self.move and cmds[0]["line"].startswith("scroll"):
            seq = self.s.ring.seq + 1  # the screen the scroll changed
            self.s.media(HEADER.pack(1, 1.0 + seq, seq) + jpeg(color="silver"))
        results = [dict(cmd_id=c["cmd_id"], at=1.0, ok=self.ok) for c in cmds]
        await client_says(self.s, "computer.command.results", self.sent, results=results)


def make_session(tmp_path, monkeypatch, stt_text=None, *, log_sessions=False):
    cfg = dict(
        provider="fake",
        decider="fake",
        data_dir=str(tmp_path),
        stt_early="off",
        stt="fake:test",
    )
    if log_sessions:
        cfg["log_sessions"] = True
        cfg["runs_dir"] = str(tmp_path / "runs")
    client = Client(None)  # wired below: the session must be built as a client one, not local
    session = Session(Config(**cfg), ws=client)
    client.s = session
    session.clock.t0_mono -= 30  # a session that has been running: marks are real clock times
    if stt_text is not None:
        monkeypatch.setattr("heffy.server.session.make_stt", lambda *a, **k: STT(stt_text))
    session.media(HEADER.pack(1, 0.1, 1) + jpeg())  # a frame the instant command can plan on
    return session


async def create(session, mode):
    await session.create(dict(mode=mode, modes=["dry-run", "background"]))
    session.mode = mode


async def settle(session):
    if session.transcription is not None:
        await session.transcription
    if session.job is not None:
        await asyncio.wait_for(session.job, 5)
    if session.scroll_check is not None:  # the screen check of a scroll runs after the task
        await asyncio.wait_for(session.scroll_check, 5)


def voiced(ms):
    return b"\x00\x10\x00\xf0" * (24000 * ms // 1000 // 2)  # a square wave: speech, not silence


def quiet(ms):
    return b"\x00\x00" * (24000 * ms // 1000)  # digital silence: the trailing quiet


def test_talk_release_derives_speech_end_from_the_trailing_quiet(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch, stt_text="open Notes")
        s.media(HEADER.pack(2, 0, 2) + voiced(600))
        s.media(HEADER.pack(2, 0, 3) + quiet(300))  # the person stopped talking before the release
        await client_says(s, "input.audio.end", [])
        await settle(s)
        fields = s.voice_latency.fields()
        for key in ("endpoint_ts", "transcript_ts", "speech_end_ts"):
            assert fields[key] is not None, f"{key} was never marked"
        assert fields["speech_end_ts"] <= fields["endpoint_ts"]
        # speech ended when the 300 ms of quiet began, not at the release
        assert 0.2 <= fields["endpoint_ts"] - fields["speech_end_ts"] <= 0.4

    run(go())


def test_a_silent_recording_keeps_speech_end_unknown(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch, stt_text="open Notes")
        s.media(HEADER.pack(2, 0, 2) + quiet(400))
        await client_says(s, "input.audio.end", [])
        await settle(s)
        fields = s.voice_latency.fields()
        assert fields["endpoint_ts"] is not None
        assert fields["speech_end_ts"] is None  # nothing was ever spoken: no guess

    run(go())


def test_dry_run_is_not_a_real_dispatch(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch, stt_text="open Notes")
        s.media(HEADER.pack(2, 0, 2) + voiced(300))
        await client_says(s, "input.audio.end", [])
        await settle(s)
        fields = s.voice_latency.fields()
        assert fields["action_start_ts"] is None and fields["action_done_ts"] is None
        assert fields["verify_ts"] is None  # a dry-run scroll is never checked against the screen

    run(go())


def test_a_gate_denied_command_is_never_dispatched(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch)
        await create(s, "background")
        await client_says(s, "input.text.append", [], text="open javascript:alert(1)")
        await settle(s)
        assert not s.ws.commands(), "the safety gate refused the line before it left"
        fields = s.voice_latency.fields()
        assert fields["action_start_ts"] is None and fields["action_done_ts"] is None

    run(go())


def test_a_real_dispatch_marks_the_action_on_the_request_trace(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch)
        await create(s, "background")
        await client_says(s, "input.text.append", [], text="open Notes")
        await settle(s)
        assert s.ws.commands(), "the open was dispatched"
        fields = s.voice_latency.fields()
        assert fields["action_start_ts"] is not None and fields["action_done_ts"] is not None
        assert fields["action_start_ts"] <= fields["action_done_ts"]

    run(go())


def test_a_checked_scroll_marks_verify(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch)
        await create(s, "background")
        s.ws.move = True
        await client_says(s, "input.text.append", [], text="scroll down")
        await settle(s)
        fields = s.voice_latency.fields()
        assert fields["verify_ts"] is not None, "the screen itself answered the scroll"

    run(go())


def test_an_unchecked_scroll_keeps_verify_unknown(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch)
        await create(s, "background")
        await client_says(s, "input.text.append", [], text="scroll down")
        await settle(s)
        fields = s.voice_latency.fields()
        assert fields["verify_ts"] is None  # no changed frame came: nothing was verified

    run(go())


def test_the_apps_fallback_transcript_gets_a_fresh_trace(tmp_path, monkeypatch):
    async def go():
        s = make_session(tmp_path, monkeypatch)
        old = s.voice_latency
        await s.heard("open Safari")
        await settle(s)
        trace = s.voice_latency
        assert trace is not None and trace is not old
        assert trace.fields()["transcript_ts"] is not None

    run(go())


def test_voice_latency_events_land_in_the_run_log_only_when_logging_is_on(tmp_path, monkeypatch):
    async def go(log):
        s = make_session(tmp_path, monkeypatch, log_sessions=log)
        await create(s, "background")
        await client_says(s, "input.text.append", [], text="open Notes")
        await settle(s)
        if not log:
            return None, s
        records = [r for r in read_run(s.telemetry.path) if r["type"] == "voice_latency"]
        assert records, "each mark mirrors to the run log"
        for r in records:
            assert set(r) == {"t", "type", "request_id", *EIGHT}
            assert "Notes" not in json.dumps(r), "no request text ever reaches a latency event"
        return records, s

    records, s = run(go(True))
    ids = {r["request_id"] for r in records}
    assert ids == {s.voice_latency.request_id}, "one request id for the whole request"
    assert records == sorted(records, key=lambda r: r["t"])
    last = records[-1]
    assert last["action_start_ts"] is not None and last["action_done_ts"] is not None

    run(go(False))  # log_sessions off: the marks stay in memory, nothing is written
