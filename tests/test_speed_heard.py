"""Speed: a dangerous or legacy-consent wake request asks at once.

The client's wake.sound report is only a log label here. It never grants a
hands-free start, never selects voice or click, and a late or stale report
must not leak into the question. The fake report raises if it is ever awaited,
so a regression fails at once without a wall-clock timeout.
"""

import asyncio
import json
from types import SimpleNamespace

from heffy.server import session as session_mod
from heffy.server import wake_listen
from heffy.server.wake_listen import WakeListening
from test_wake import END, QUIET, SPEECH, ScriptedDetector, mic, new_session, settle


class FakeHost(WakeListening):
    def __init__(self, *, approve=None, launch_direct=True, launch_request=False):
        self.wake_question = None
        self._wake_question_key = None
        self._wake_tail = bytearray(b"kept tail")
        self._wake_relisten = "Heffy"
        self.wake_sound = None
        self._wake_sound_seen = asyncio.Event()
        self._wake_sound_open = True
        self.approve = approve
        self.direct = launch_direct
        self.legacy = launch_request
        self.tripped = False
        self.report_calls = 0
        self.asked = []
        self.starts = []
        self.labels = []

    def guard_tripped(self) -> bool:
        return self.tripped

    def idle(self) -> None:
        pass

    def launch_direct(self) -> bool:
        return self.direct

    def launch_request(self, text) -> bool:
        return self.legacy

    async def withdraw_wake_question(self) -> bool:
        return False

    async def wake_sound_report(self) -> str:
        self.report_calls += 1
        raise AssertionError("wake_heard_request must not await wake.sound")

    async def _start_with_title(self, text, title=None, **kw) -> None:
        self.starts.append((text, kw))

    async def label(self, text: str) -> None:
        self.labels.append(text)

    async def request(self, key, event, timeout, **kw):
        self.asked.append((event, timeout, kw))
        return self.approve

    def turn_busy(self) -> bool:
        return False

    async def wake_failed(self, exc: Exception) -> None:
        raise exc


def test_dangerous_request_asks_immediately_with_pending_report_unknown():
    async def run():
        host = FakeHost(approve=None)
        await host.wake_heard_request("delete the old report")
        assert host.report_calls == 0
        assert host.wake_question is not None
        await host.wake_question
        ((event, timeout, question),) = host.asked
        assert event == "confirm.request"
        assert question["summary"] == "Heard: delete the old report"
        assert question["wake"] is True
        assert question["voice"] is True
        assert host.starts == []

    asyncio.run(run())


def test_legacy_open_launch_consent_asks_immediately_without_report():
    async def run():
        host = FakeHost(approve=None, launch_direct=False, launch_request=True)
        await host.wake_heard_request("open the browser")
        assert host.report_calls == 0
        assert host.wake_question is not None
        await host.wake_question
        ((event, _, question),) = host.asked
        assert event == "confirm.request"
        assert question["summary"] == "Heard: open the browser"
        assert question["wake"] is True and question["voice"] is True
        assert host.starts == [], "even a legacy open waits for the person's yes"

        approved = FakeHost(approve=True, launch_direct=False, launch_request=True)
        await approved.wake_heard_request("open the browser")
        assert approved.report_calls == 0
        await approved.wake_question
        assert approved.starts == [("open the browser", {"origin": "wake"})]

    asyncio.run(run())


def test_long_dangerous_request_keeps_click_only_voice_rule():
    async def run():
        request = "delete " + "the blue button " * 40 + "and the last line"
        host = FakeHost(approve=None)
        await host.wake_heard_request(request)
        await host.wake_question
        ((event, _, question),) = host.asked
        assert event == "confirm.request"
        assert question["summary"].endswith("and the last line")
        assert question["detail"] == request
        assert question["voice"] is False, "a question with whole text for reading needs a click"
        assert question["wake"] is True
        assert host.starts == []

    asyncio.run(run())


def test_guard_trip_still_blocks_before_any_question():
    async def run():
        host = FakeHost()
        host.tripped = True
        await host.wake_heard_request("delete the old report")
        assert host.asked == [] and host.wake_question is None and host.starts == []

    asyncio.run(run())


def test_stale_and_late_sound_reports_grant_nothing_and_never_leak(monkeypatch):
    logs = []
    monkeypatch.setattr(wake_listen, "log_wake", logs.append)

    async def run():
        host = FakeHost(approve=None)
        host.wake_sound = "silent"  # stale: reported for an earlier utterance
        secret = "delete the private report for Alice"
        await host.wake_heard_request(secret)
        assert host.report_calls == 0
        assert host.wake_question is not None
        assert host.wake_sound is None, "the stale report must not survive"
        assert host._wake_sound_open is False
        # A late silent report for this utterance cannot bless the question.
        host.wake_sound_reported({"sound": "silent"})
        assert host.wake_sound is None
        await host.wake_question
        ((event, _, question),) = host.asked
        assert event == "confirm.request"
        assert question["wake"] is True and question["voice"] is True
        assert host.starts == []
        assert logs and all(secret not in line and "delete" not in line for line in logs)
        assert any("unknown" in line for line in logs)
        assert not any("silent" in line for line in logs)

    asyncio.run(run())


def test_approved_question_starts_once_and_never_logs_the_utterance(monkeypatch):
    logs = []
    monkeypatch.setattr(wake_listen, "log_wake", logs.append)

    async def run():
        secret = "delete the private file for Alice"
        host = FakeHost(approve=True)
        await host.wake_heard_request(secret)
        await host.wake_question
        assert host.starts == [(secret, {"origin": "wake"})]
        assert any("approved" in line and "unknown" in line for line in logs)
        assert all(secret not in line and "private" not in line for line in logs)
        assert host.report_calls == 0

    asyncio.run(run())


def test_session_shows_confirm_request_without_waiting_for_sound_report(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        secret = "delete the old report for Alice"

        async def transcribe(pcm, rate):
            return secret

        monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))

        async def no_report():
            raise AssertionError("the session waited for wake.sound before asking")

        monkeypatch.setattr(s, "wake_sound_report", no_report)
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        for c in [SPEECH] * 20 + [QUIET] * END:
            await s.receive(mic(c))
        await settle()
        if s.transcription is not None:
            await s.transcription
        await settle()
        asks = [e["data"] for e in ws.events if e["type"] == "confirm.request"]
        assert asks and asks[0]["summary"] == f"Heard: {secret}"
        assert asks[0]["wake"] is True and asks[0]["voice"] is True
        assert started == []
        assert not [e for e in ws.events if e["type"] == "error" and e["data"].get("code") == "audio"]
        # A silent report arriving after the question is shown changes nothing.
        await s.receive(json.dumps({"type": "wake.sound", "data": {"sound": "silent"}}))
        await settle()
        assert len([e for e in ws.events if e["type"] == "confirm.request"]) == 1
        assert started == [] and s.wake_sound is None
        if s.wake_question is not None:
            s.wake_question.cancel()
            await asyncio.gather(s.wake_question, return_exceptions=True)
        await s.close()

    asyncio.run(run())


def test_heffy_stop_stops_before_any_sound_report_and_reports_unknown(monkeypatch):
    logs = []
    monkeypatch.setattr(session_mod, "log", logs.append)

    async def run():
        s, ws = await new_session(monkeypatch)
        said = "Heffy, stop."

        async def transcribe(pcm, rate):
            return said

        monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))
        gate = asyncio.Event()

        async def slow_report():
            await gate.wait()
            return "unknown"

        monkeypatch.setattr(s, "wake_sound_report", slow_report)
        stops = []

        async def stop(notify=True):
            stops.append(notify)

        monkeypatch.setattr(s, "stop", stop)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        for c in [SPEECH] * 20 + [QUIET] * END:
            await s.receive(mic(c))
        await settle()
        assert stops == [True], "the actual stop never waits for the sound report"
        gate.set()
        if s.transcription is not None:
            await s.transcription
        await settle()
        (err,) = [e["data"] for e in ws.events if e["type"] == "error" and e["data"]["code"] == "wake_stop"]
        assert "stop" in err["message"].lower() and "heard" in err["message"].lower()
        assert "could not tell" in err["message"]
        assert all(said not in line for line in logs)
        await s.close()

    asyncio.run(run())
