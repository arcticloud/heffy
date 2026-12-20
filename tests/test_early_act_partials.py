"""The partial-transcript ticker: one run at a time, never on silence, bounded."""

import asyncio
import struct

from heffy.audio.partials import PartialTicker

RATE = 16000


def speech(seconds: float) -> bytes:
    return struct.pack("<h", 8000) * int(RATE * seconds)


def silence(seconds: float) -> bytes:
    return bytes(2 * int(RATE * seconds))


def total(seconds: float) -> int:
    return len(speech(seconds))


class FakeClock:
    def __init__(self):
        self.now = 0.0

    def __call__(self):
        return self.now


class FakeSTT:
    """The text depends on the audio length; `gate` holds a run until released."""

    name = "fake"

    def __init__(self, gate: asyncio.Event | None = None, fail: bool = False, swallow_cancel: bool = False):
        self.gate = gate
        self.fail = fail
        self.swallow_cancel = swallow_cancel
        self.calls = 0

    async def transcribe(self, pcm: bytes, rate: int) -> str:
        self.calls += 1
        if self.gate is not None:
            try:
                await self.gate.wait()
            except asyncio.CancelledError:
                if not self.swallow_cancel:
                    raise
        if self.fail:
            raise RuntimeError("speech service down")
        return f"words {len(pcm) // 3200}"


async def settle():
    for _ in range(10):
        await asyncio.sleep(0)


def make(stt, audio, clock, got, **kw):
    async def on_partial(text):
        got.append(text)

    return PartialTicker(stt=stt, rate=RATE, snapshot=lambda: audio[0], on_partial=on_partial, clock=clock, **kw)


def test_ticker_runs_one_transcription_at_a_time_and_never_on_silence():
    async def go():
        clock, got, gate = FakeClock(), [], asyncio.Event()
        stt = FakeSTT(gate)
        audio = [silence(1.0)]
        ticker = make(stt, audio, clock, got)

        ticker.poke(total(1.0))
        await settle()
        assert stt.calls == 0  # silence is never transcribed

        audio[0] = speech(1.0)
        ticker.poke(total(1.0))
        await settle()
        assert stt.calls == 1

        clock.now = 5.0
        audio[0] = speech(2.0)
        ticker.poke(total(2.0))
        await settle()
        assert stt.calls == 1  # one run at a time: the next tick is skipped, not queued
        assert got == []

        gate.set()
        await settle()
        assert got == ["words 10"]

        ticker.poke(total(1.0))  # nothing new since the run began
        await settle()
        assert stt.calls == 1
        clock.now = 6.0
        ticker.poke(total(1.0) + total(0.5))
        await settle()
        assert stt.calls == 2
        assert got == ["words 10", "words 20"]  # the second run transcribed the whole 2 s snapshot
        assert not ticker.closed

    asyncio.run(go())


def test_ticker_respects_every_s_and_min_new_audio():
    async def go():
        clock, got = FakeClock(), []
        stt = FakeSTT()
        audio = [speech(0.5)]
        ticker = make(stt, audio, clock, got)

        ticker.poke(total(0.5))
        await settle()
        assert stt.calls == 1

        clock.now = 0.3  # too soon, although there is plenty of new audio
        audio[0] = speech(1.0)
        ticker.poke(total(1.0))
        await settle()
        assert stt.calls == 1

        clock.now = 0.8  # late enough, but only 0.1 s of new audio
        audio[0] = speech(0.6)
        ticker.poke(total(0.6))
        await settle()
        assert stt.calls == 1

        audio[0] = speech(1.0)  # late enough and 0.5 s of new audio
        ticker.poke(total(1.0))
        await settle()
        assert stt.calls == 2
        assert got == ["words 5", "words 10"]

    asyncio.run(go())


def test_ticker_closes_after_max_audio_and_after_three_failures():
    async def go():
        # past max_audio_s the ticker closes itself and makes no call
        clock, got = FakeClock(), []
        stt = FakeSTT()
        long_ticker = make(stt, [speech(2.5)], clock, got, max_audio_s=2.0)
        long_ticker.poke(total(2.5))
        await settle()
        assert long_ticker.closed and stt.calls == 0

        # three failures in a row close it; the 4th poke makes no call
        failing = FakeSTT(fail=True)
        audio = [speech(1.0)]
        ticker = make(failing, audio, clock, got)
        for n in range(3):
            clock.now = float(n)
            audio[0] = speech(1.0 + n)
            ticker.poke(total(1.0 + n))
            await settle()
            assert failing.calls == n + 1
        assert ticker.closed
        clock.now = 10.0
        audio[0] = speech(8.0)
        ticker.poke(total(8.0))
        await settle()
        assert failing.calls == 3
        assert got == []

    asyncio.run(go())


def test_a_success_resets_the_failure_count():
    async def go():
        clock, got = FakeClock(), []
        stt = FakeSTT(fail=True)
        audio = [speech(1.0)]
        ticker = make(stt, audio, clock, got, max_failures=2)
        for n in range(4):
            stt.fail = n % 2 == 0  # fail, work, fail, work: never two failures in a row
            clock.now = float(n)
            audio[0] = speech(1.0 + n)
            ticker.poke(total(1.0 + n))
            await settle()
        assert not ticker.closed
        assert stt.calls == 4

    asyncio.run(go())


def test_a_closed_ticker_never_delivers_a_late_result():
    async def go():
        for swallow in (False, True):  # a model that cannot be interrupted still delivers nothing
            clock, got, gate = FakeClock(), [], asyncio.Event()
            stt = FakeSTT(gate, swallow_cancel=swallow)
            ticker = make(stt, [speech(1.0)], clock, got)
            ticker.poke(total(1.0))
            await settle()
            assert stt.calls == 1
            ticker.close()
            assert ticker.closed
            gate.set()
            await settle()
            assert got == []
            ticker.poke(total(5.0))  # closed: nothing more starts
            await settle()
            assert stt.calls == 1

    asyncio.run(go())


def test_a_failing_callback_does_not_close_the_ticker():
    async def go():
        clock = FakeClock()
        stt = FakeSTT()
        audio = [speech(1.0)]
        seen = []

        async def broken(text):
            seen.append(text)
            raise ValueError("callback bug")

        ticker = PartialTicker(stt=stt, rate=RATE, snapshot=lambda: audio[0], on_partial=broken, clock=clock)
        for n in range(3):
            clock.now = float(n)
            audio[0] = speech(1.0 + n)
            ticker.poke(total(1.0 + n))
            await settle()
        assert stt.calls == 3 and len(seen) == 3
        assert not ticker.closed

    asyncio.run(go())


def test_the_ticker_delivers_clean_text_and_skips_noise_tags():
    async def go():
        clock, got = FakeClock(), []

        class Noisy(FakeSTT):
            async def transcribe(self, pcm, rate):
                self.calls += 1
                return "[BLANK_AUDIO]" if self.calls == 1 else "(coughs) open Chrome"

        stt = Noisy()
        audio = [speech(1.0)]
        ticker = make(stt, audio, clock, got)
        ticker.poke(total(1.0))
        await settle()
        clock.now = 2.0
        audio[0] = speech(2.0)
        ticker.poke(total(2.0))
        await settle()
        assert got == ["open Chrome"]

    asyncio.run(go())


def test_poke_without_a_running_loop_does_nothing():
    got = []
    stt = FakeSTT()
    ticker = make(stt, [speech(1.0)], FakeClock(), got)
    ticker.poke(total(1.0))
    assert stt.calls == 0 and not ticker.closed
