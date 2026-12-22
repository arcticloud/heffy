"""DryRunOnly raised while starting a spoken wake request through listen()
is reported as dry_run_only, not as the generic audio error.

The request after the name takes the no-confirmation path (wake_heard_request
-> start), never wake_ask; the error is caught in listen().
"""

import asyncio
import json
from types import SimpleNamespace

from heffy.server import session as session_mod
from heffy.server.dispatch import DryRunOnly
from test_wake import END, QUIET, SPEECH, ScriptedDetector, mic, new_session, settle


def _errors(ws):
    return [e["data"] for e in ws.events if e["type"] == "error"]


def test_wake_request_listen_reports_dry_run_only(monkeypatch):
    heard = []
    started = []

    async def transcribe(pcm, rate):
        heard.append(pcm)
        return "Heffy, scroll down."

    async def run():
        s, ws = await new_session(monkeypatch)
        monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))

        async def start(text, **kw):
            started.append(text)
            raise DryRunOnly()

        async def stop(notify=True):
            pass

        monkeypatch.setattr(s, "start", start)
        monkeypatch.setattr(s, "stop", stop)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        for c in [SPEECH] * 50 + [QUIET] * END:
            await s.receive(mic(c))
        await settle()
        await s.receive(json.dumps({"type": "wake.sound", "data": {"sound": "silent"}}))
        if s.transcription:
            await s.transcription
        await settle()
        assert heard, "the spoken request reached speech-to-text"
        assert started == ["scroll down."], "start ran without a confirmation question"
        assert s.wake_question is None
        assert _errors(ws) == [{"code": "dry_run_only", "message": str(DryRunOnly())}]
        assert _errors(ws)[0]["message"] == DryRunOnly.MESSAGE
        assert s.last_error == str(DryRunOnly())

    asyncio.run(run())
