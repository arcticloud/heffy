"""A mid-sentence breath must not end the Live turn (0.2.7 raised the gap to 700 ms).

`live_silence_ms` (config.py) is the end-of-speech gap every live backend gets
(server/session.py: make_backend(..., silence_ms=cfg.live_silence_ms)). The fake
backend ends an utterance after that much quiet in the audio stream, the same
rule the real backends hand to their server-side VAD, so a 0.5 s breath between
two words must leave the turn open: no transcript, no tool call, no answer.
Only quiet past the gap answers, once, with both words in the same turn.
"""

import array
import asyncio

from heffy.config import Config
from heffy.live import make_backend
from heffy.live.base import LiveEvent
from heffy.providers.gemini_live import build_setup_message


def pcm(seconds: float, value: int = 0, rate: int = 24_000) -> bytes:
    """`seconds` of mono PCM16 at `rate`; value 0 is silence, 4000 is speech."""
    return array.array("h", [value] * int(seconds * rate)).tobytes()


def drained(backend) -> list[LiveEvent]:
    """Everything the backend has queued so far, without waiting for more."""
    out = []
    while True:
        try:
            out.append(backend.q.get_nowait())
        except asyncio.QueueEmpty:
            return out


async def settle():
    # The scripted answer runs as a create_task: let the loop run it.
    await asyncio.sleep(0.05)


def test_a_half_second_breath_between_words_answers_nothing():
    cfg = Config()
    assert cfg.live_silence_ms == 700  # 0.2.7: 300 was too eager
    # The wiring live_start uses (server/session.py), default script included.
    backend = make_backend("fake:pause", cfg, silence_ms=cfg.live_silence_ms)
    assert backend.silence_s == 0.7

    async def run():
        await backend.connect("be brief", [])
        # "Open" — 0.4 s of speech, then a 0.5 s breath, then "Safari" — 0.4 s.
        await backend.send_audio(pcm(0.4, value=4000), 24_000)
        for _ in range(5):  # the breath: 0.5 s of quiet, under the 0.7 s gap
            await backend.send_audio(pcm(0.1), 24_000)
        await settle()
        # The turn is still open: no transcript went out, nothing answered.
        assert backend._speaking is True and backend._utterance == 0
        assert drained(backend) == [LiveEvent("activity", active=True)]
        await backend.send_audio(pcm(0.4, value=4000), 24_000)  # "...Safari"
        await settle()
        assert backend._speaking is True and backend._utterance == 0
        assert drained(backend) == []
        # A real end of speech: 0.8 s of quiet, past the gap.
        for _ in range(8):
            await backend.send_audio(pcm(0.1), 24_000)
        await settle()
        assert backend._speaking is False and backend._utterance == 1

        final = drained(backend)
        kinds = [ev.kind for ev in final]
        # One turn ended once: both words share it, and one answer came back.
        assert kinds[0] == "activity" and final[0].active is False
        assert kinds.count("transcript_in") == 1 and final[1].final is True
        assert kinds.count("turn_complete") == 1
        await backend.close()

    asyncio.run(run())


def test_the_real_gemini_live_setup_carries_the_700_ms_gap(monkeypatch):
    """The gap the fake backend honours locally is the one the Gemini Live
    setup message sends to Google's server-side VAD."""
    monkeypatch.setenv("GEMINI_API_KEY", "test-gemini-key")
    cfg = Config()
    backend = make_backend("gemini-live:gemini-4-live", cfg, silence_ms=cfg.live_silence_ms)
    assert backend.config.silence_duration_ms == 700
    setup = build_setup_message("gemini-4-live", backend.config)["setup"]
    aad = setup["realtimeInputConfig"]["automaticActivityDetection"]
    assert aad["silenceDurationMs"] == 700
