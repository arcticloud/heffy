"""The default "auto" setting lets the wake request act on bounded cloud partials.

The request after the name is approved audio, so with the default Config()
(the default OpenAI speech model on its own endpoint, stt_early "auto") partial
transcripts run while the person is still speaking. The first call waits ~0.5 s
of request audio, then one every ~0.45 s, never more than one in flight and at
most four calls per request. Push to talk keeps its old `early_enabled` gate.
Only speech-to-text is mocked; the session's mode and `stt_early` setting stay
the real defaults.
"""

import asyncio
import struct

from heffy.audio.early import early_enabled, partials_are_cloud, partials_enabled
from heffy.audio.partials import CLOUD_MAX_AUDIO_S, CLOUD_PARTIAL_BOUNDS, PartialTicker
from heffy.config import Config
from heffy.safety import egress
from test_early_act_wake import LAUNCH, finish, make_rig, run, settle, speak_until_started


def _default_stt():
    cfg = Config()
    assert cfg.stt_early == "auto" and cfg.stt == "openai:gpt-4o-mini-transcribe"
    return cfg


def test_default_auto_wake_partials_start_edge_before_the_final(monkeypatch):
    async def go():
        cfg = _default_stt()
        rig = await make_rig(
            monkeypatch,
            "open Edge",
            final="Heffy open Edge",
            static="Heffy open Edge",
            caps=LAUNCH,
            early=cfg.stt_early,
            stt=cfg.stt,
        )
        assert partials_enabled(rig.s.cfg) is True
        assert early_enabled(rig.s.cfg) is False, "talk early stays on its old gate"
        assert rig.s._early_ok(wake=True) is True
        assert rig.s._early_ok(wake=False) is False
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.final.calls == [], "Edge opens from two stable partials before the final transcript"
        assert rig.instants == [("open", "Edge", "wake", True)]
        assert rig.heard_ends() == [True]
        assert 2 <= len(rig.partial.calls) <= 4
        ticker = rig.s.early_act.ticker
        assert ticker.max_runs == 4 and ticker.initial_audio_s == 0.5 and ticker.max_audio_s == CLOUD_MAX_AUDIO_S
        await rig.speak(20)
        await rig.end()
        await finish(rig)
        assert len(rig.instants) == 1, "the open ran once"
        assert rig.heard_ends().count(True) == 1
        assert len(rig.final.calls) == 1

    run(go())


def test_default_auto_cloud_wake_partials_are_capped_at_four_calls(monkeypatch):
    async def go():
        cfg = _default_stt()
        rig = await make_rig(
            monkeypatch,
            "open Edge",
            final="Heffy um",
            static="Heffy um",  # not a request: the ticker keeps poking
            caps=LAUNCH,
            early=cfg.stt_early,
            stt=cfg.stt,
        )
        await rig.name()
        await rig.speak(160)  # 3.2 s of request audio
        assert len(rig.partial.calls) == 4
        assert rig.starts == [] and rig.instants == []
        assert rig.heard_ends() == []
        await rig.s.close()

    run(go())


class CountingSTT:
    name = "fake:counting"

    def __init__(self):
        self.calls = []

    async def transcribe(self, pcm, rate):
        self.calls.append(len(pcm))
        return "Heffy um"


def test_default_config_cloud_bounds_cap_a_real_non_monkeypatched_ticker():
    cfg = Config()
    assert cfg.stt_early == "auto" and cfg.stt == "openai:gpt-4o-mini-transcribe"
    assert partials_enabled(cfg) is True and partials_are_cloud(cfg) is True
    assert CLOUD_PARTIAL_BOUNDS == {
        "every_s": 0.45,
        "min_new_s": 0.45,
        "initial_audio_s": 0.5,
        "max_runs": 4,
        "max_audio_s": 12.0,
    }
    rate = 24000

    def at(seconds):
        return int(round(seconds * rate * 2))

    async def go():
        clock = [0.0]
        pcm = struct.pack("<h", 8000) * (rate * 3)
        stt = CountingSTT()
        got = []

        async def on_partial(text):
            got.append(text)

        ticker = PartialTicker(
            stt=stt,
            rate=rate,
            snapshot=lambda: pcm,
            on_partial=on_partial,
            clock=lambda: clock[0],
            **CLOUD_PARTIAL_BOUNDS,
        )
        assert ticker.max_runs == 4 and ticker.max_audio_s == CLOUD_MAX_AUDIO_S

        async def poke(seconds):
            ticker.poke(at(seconds))
            for _ in range(5):
                await asyncio.sleep(0)

        await poke(0.49)
        assert stt.calls == [], "nothing before ~0.5 s of request audio"
        clock[0] = 0.1
        await poke(0.5)
        assert len(stt.calls) == 1
        clock[0] = 0.54
        await poke(0.96)
        assert len(stt.calls) == 1, "less than ~0.45 s wall since the last call"
        clock[0] = 0.56
        await poke(0.96)
        assert len(stt.calls) == 2
        clock[0] = 1.02
        await poke(1.42)
        assert len(stt.calls) == 3
        clock[0] = 1.48
        await poke(1.88)
        assert len(stt.calls) == 4
        clock[0] = 1.94
        await poke(2.34)
        assert len(stt.calls) == 4, "at most 4 calls for one request"
        assert got == ["Heffy um"] * 4
        ticker.close()

    asyncio.run(go())


def test_early_action_off_never_starts_wake_partials(monkeypatch):
    async def go():
        cfg = _default_stt()
        rig = await make_rig(
            monkeypatch,
            "open Edge",
            final="Heffy open Edge",
            static="Heffy open Edge",
            caps=LAUNCH,
            early="off",
            stt=cfg.stt,
        )
        assert partials_enabled(rig.s.cfg) is False
        await rig.name()
        await rig.speak(80)
        assert rig.partial.calls == [] and rig.s.early_act is None
        assert rig.starts == [] and rig.instants == [] and rig.final.calls == []
        await rig.end()
        await finish(rig)
        assert len(rig.final.calls) == 1

    run(go())


def test_unknown_early_setting_is_denied(monkeypatch):
    async def go():
        cfg = _default_stt()
        rig = await make_rig(
            monkeypatch,
            "open Edge",
            final="Heffy open Edge",
            static="Heffy open Edge",
            caps=LAUNCH,
            early="sometimes",
            stt=cfg.stt,
        )
        assert rig.s._early_ok(wake=True) is False
        assert rig.s._early_ok() is False
        await rig.name()
        await rig.speak(80)
        assert rig.partial.calls == [] and rig.s.early_act is None
        assert rig.instants == [] and rig.heard_ends() == []
        await rig.s.close()

    run(go())


def test_strict_offline_never_sends_cloud_wake_partials(monkeypatch):
    async def go():
        cfg = _default_stt()
        rig = await make_rig(
            monkeypatch,
            "open Edge",
            final="Heffy open Edge",
            static="Heffy open Edge",
            caps=LAUNCH,
            early=cfg.stt_early,
            stt=cfg.stt,
        )
        rig.s.cfg.provider = "local:qwen"  # "Keep it on this PC"
        assert egress.strict_offline(rig.s.cfg) is True
        assert partials_enabled(rig.s.cfg) is False and rig.s._early_ok(wake=True) is False
        await rig.name()
        await rig.speak(80)
        assert rig.partial.calls == [] and rig.s.early_act is None
        assert rig.instants == [] and rig.heard_ends() == []
        await rig.s.close()

    run(go())


def test_a_dangerous_partial_never_starts_a_wake_task_early(monkeypatch):
    async def go():
        cfg = _default_stt()
        rig = await make_rig(
            monkeypatch,
            "delete all my files",
            final="Heffy delete all my files",
            static="Heffy delete all my files",
            early=cfg.stt_early,
            stt=cfg.stt,
        )
        await rig.name()
        await rig.speak(80)
        assert rig.starts == [] and rig.instants == []
        assert rig.s.early_act is not None and rig.s.early_act.state == "listening"
        assert rig.heard_ends() == []
        await rig.s.close()

    run(go())
