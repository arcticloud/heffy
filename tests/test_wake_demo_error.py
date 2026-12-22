"""DryRunOnly from a spoken request is reported as dry_run_only, like typed tasks.

The Demo model refusing to act outside Dry-run used to be caught by the wake
error path and shown as the generic "Speech recognized. Task did not start."
Other failures keep the audio error and its redacted detail.
"""

import asyncio
import json

from heffy.server import early_act as early_mod
from heffy.server.dispatch import DryRunOnly, MissingKey
from test_wake import new_session, settle


def _errors(ws):
    return [e["data"] for e in ws.events if e["type"] == "error"]


def test_wake_failed_reports_dry_run_only(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await s.wake_failed(DryRunOnly())
        assert _errors(ws) == [{"code": "dry_run_only", "message": DryRunOnly.MESSAGE}]
        assert s.last_error == DryRunOnly.MESSAGE

    asyncio.run(run())


def test_wake_failed_keeps_missing_key(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await s.wake_failed(MissingKey("OpenAI", "OPENAI_API_KEY"))
        assert _errors(ws) == [
            {"code": "missing_key", "message": "Heffy has no OpenAI key yet. Add it in Settings > Models."}
        ]

    asyncio.run(run())


def test_wake_failed_keeps_other_errors_redacted(monkeypatch, capsys):
    secret = "vck_AbCdEf0123456789xyz"

    async def run():
        s, ws = await new_session(monkeypatch)
        await s.wake_failed(RuntimeError(f"bad key {secret} refused"))
        assert _errors(ws) == [{"code": "audio", "message": "Speech recognized. Task did not start."}]
        assert secret not in json.dumps(ws.events)
        assert secret not in capsys.readouterr().err

    asyncio.run(run())


def test_a_heard_wake_request_refused_by_demo_says_so(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)

        async def request(key, event, timeout, **kw):
            return True

        monkeypatch.setattr(s, "request", request)

        async def start(text, **kw):
            raise DryRunOnly()

        monkeypatch.setattr(s, "start", start)
        await s.wake_ask("open the browser", "silent", origin="wake")
        await settle()
        assert _errors(ws) == [{"code": "dry_run_only", "message": DryRunOnly.MESSAGE}]
        assert s.last_error == DryRunOnly.MESSAGE

    asyncio.run(run())


def test_early_late_final_reports_dry_run_only_and_redacts_others(monkeypatch, capsys):
    secret = "vck_AbCdEf0123456789xyz"

    async def run():
        s, ws = await new_session(monkeypatch)
        monkeypatch.setattr(early_mod, "log_early", lambda line: None)

        async def demo_rest(text, **kw):
            raise DryRunOnly()

        monkeypatch.setattr(s, "_early_rest_task", demo_rest)
        await s._early_late_final("open Chrome", kind="wake")
        assert _errors(ws) == [{"code": "dry_run_only", "message": DryRunOnly.MESSAGE}]
        assert s.last_error == DryRunOnly.MESSAGE

        async def secret_rest(text, **kw):
            raise RuntimeError(f"bad key {secret} refused")

        monkeypatch.setattr(s, "_early_rest_task", secret_rest)
        await s._early_late_final("open Chrome", kind="wake")
        assert _errors(ws)[-1] == {"code": "audio", "message": "Speech recognized. Task did not start."}
        assert secret not in json.dumps(ws.events)

    asyncio.run(run())
