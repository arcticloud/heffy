"""Pause grace for real partial-enabled wake requests.

While the request after the name is still being transcribed partially, a
1.1 s pause must not cut an unfinished command or the continuation after an
early launch started. A complete known local command without an early start
still ends at the normal 750 ms short endpoint, and another wake request or a
stopped session keeps that normal endpoint too.
"""

import asyncio
from types import SimpleNamespace

from heffy.server import wake_listen
from test_early_act_wake import LAUNCH, finish, make_rig, settle, speak_until_started
from test_wake import QUIET, SPEECH, new_session


async def wait_raw(rig, raw, limit=100):
    """Speak in 40 ms steps until the partial ticker recorded `raw`."""
    for _ in range(limit):
        act = rig.s.early_act
        if act is not None and act.raw == raw:
            return act
        await rig.speak(2)
        await asyncio.sleep(0.002)
    raise AssertionError("partial was not recorded")


def test_1100_ms_pause_after_incomplete_words_keeps_the_request_open(monkeypatch):
    async def go():
        rig = await make_rig(
            monkeypatch,
            "open the calculator",
            static="Heffy open the",
            final="Heffy open the calculator",
            caps=(),
        )
        await rig.name()
        act = await wait_raw(rig, "Heffy open the")
        assert act.state == "listening"
        await rig.pause(55)  # 1.1 s: longer than 750 ms, inside the partial grace
        await settle()
        assert rig.s.wake_request is not None, "unfinished words are not the end of the request"
        assert rig.final.calls == []
        await rig.speak(30)  # the target continues after the pause
        await rig.end()
        await settle()
        assert rig.final.calls, "the request ended after the target and its pause"
        assert rig.final.calls[0] >= len(SPEECH) * 30, "the target after the pause is in the recording"
        await rig.s.close()

    asyncio.run(go())


def test_continued_phrase_after_early_start_gets_the_pause_grace(monkeypatch):
    async def go():
        rig = await make_rig(
            monkeypatch,
            "open Chrome and go to pinterest",
            final="Heffy open Chrome and go to pinterest",
            caps=LAUNCH,
        )
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.started() == ["open Chrome"]
        assert rig.heard_ends() == [True], "the early action's event is not delayed"
        await rig.pause(55)  # 1.1 s pause after the launch already started
        await settle()
        assert rig.s.wake_request is not None, "the continuation is still being listened for"
        assert rig.final.calls == []
        await rig.speak(30)
        await rig.end()
        await finish(rig)
        assert rig.starts[0][0] == "open Chrome"
        assert rig.starts[1][0] == "go to pinterest", "the continuation after the pause still reaches the task"
        assert rig.final.calls == [] or len(rig.final.calls) == 1
        assert rig.s.early_act is None or rig.s.early_act.state != "listening"

    asyncio.run(go())


def test_complete_local_command_without_early_start_still_ends_at_750_ms(monkeypatch):
    async def go():
        rig = await make_rig(
            monkeypatch,
            "open notepad",
            static="Heffy open notepad",
            final="Heffy open notepad",
            caps=(),
        )
        await rig.name()
        act = await wait_raw(rig, "Heffy open notepad")
        assert act.state == "listening", "no early action started"
        await rig.pause(37)  # 0.74 s: just under the short endpoint
        await settle()
        assert rig.s.wake_request is not None and rig.final.calls == []
        await rig.pause(1)  # 0.76 s: the normal 750 ms endpoint
        await settle()
        for _ in range(20):
            if rig.s.transcription is not None and rig.s.transcription.done():
                break
            await settle()
        assert rig.s.wake_request is None
        assert rig.final.calls, "the complete local command ended at 750 ms"
        await rig.s.close()

    asyncio.run(go())


def test_pause_grace_is_only_for_the_exact_wake_request(monkeypatch):
    async def go():
        s, _ws = await new_session(monkeypatch)
        try:
            req1 = wake_listen.WakeRequest("Heffy", b"")
            req2 = wake_listen.WakeRequest("Heffy", b"")
            s.early_act = SimpleNamespace(kind="wake", request=req1, state="listening", raw="Heffy open the")

            def run(req, speech=20, quiet=38):
                for _ in range(speech):
                    assert s._wake_feed_vad(req, SPEECH) is None
                out = None
                for _ in range(quiet):
                    out = s._wake_feed_vad(req, QUIET)
                    if out is not None:
                        break
                return out

            assert run(req1) is None, "this request's incomplete partial stays open past 750 ms"
            assert run(req2) is not None, "another request with the same words keeps 750 ms"

            req3 = wake_listen.WakeRequest("Heffy", b"")
            s.early_act = SimpleNamespace(kind="wake", request=req3, state="listening", raw="Heffy open the")
            s.stopping = True
            assert run(req3) is not None, "the stopped guard disables the grace"
            s.stopping = False

            req4 = wake_listen.WakeRequest("Heffy", b"")
            s.early_act = SimpleNamespace(kind="wake", request=req4, state="started", raw="Heffy open notepad")
            assert run(req4) is None, "a started early launch keeps the grace for its continuation"
        finally:
            s.early_act = None
            await s.close()

    asyncio.run(go())
