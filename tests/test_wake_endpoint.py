"""B4: after the wake name Heffy listens until the person really says a request.

Synthetic PCM, a scripted detector, a scripted speech-to-text service and a
fake clock. No microphone, no model, no network. Checked here: a transcript
that is only the name or only filler words ("Okay.") is not a task: the
recording opens again for the real request, which may follow after a long
pause; the request itself ends on 1.2 s of silence after the last word and
is cut at the hard cap; the filler list is read from its UTF-8 data file.
"""

import asyncio
import importlib.util
import json
import math
import struct
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

from heffy.audio import read_wav, wake
from heffy.audio.sources import resample
from heffy.server import session as session_mod
from heffy.server import wake_listen
from test_wake import END, QUIET, RATE, SPEECH, ScriptedDetector, mic, new_session, settle

ROOT = Path(__file__).resolve().parents[1]
VOICE_BENCH = ROOT / "tests" / "fixtures" / "voice-bench"


def test_fillers_are_loaded_from_a_utf8_data_file():
    raw = wake.FILLERS_PATH.read_text(encoding="utf-8")
    assert raw.strip(), "the filler list is not empty"
    # The words from the task, including the Russian ones (escaped here; the
    # Cyrillic text itself lives only in the data file).
    for word in [
        "okay",
        "ok",
        "so",
        "\u043d\u0443",
        "\u0434\u0430\u0432\u0430\u0439",
        "\u043e\u043a\u0435\u0439",
        "\u0441\u043b\u0443\u0448\u0430\u0439",
        "\u044d\u0439",
    ]:
        assert wake.is_filler(word), word
    assert wake.is_filler("Okay.")
    assert wake.is_filler("\u041e\u043a\u0435\u0439.")
    assert wake.is_filler("okay, so")
    assert not wake.is_filler("open notepad")
    assert not wake.is_filler("open the browser")
    assert not wake.is_filler("")
    # Empty, only the name, or only a filler is not a request; a real one is.
    assert not wake.is_request("", "Heffy")
    assert not wake.is_request("Heffy.", "Heffy")
    assert not wake.is_request("Hey Heffy", "Heffy")
    assert not wake.is_request("Okay.", "Heffy")
    assert not wake.is_request("\u041d\u0443, Heffy.", "Heffy")
    assert wake.is_request("Heffy, open notepad", "Heffy")
    assert wake.is_request("open notepad", "Heffy")


class ScriptedSTT:
    """One scripted transcript per transcribed utterance; records each PCM.
    `hold_first`: an event the first transcript waits for (the person keeps
    talking while it is made)."""

    def __init__(self, lines, hold_first=None):
        self.lines = list(lines)
        self.calls = []
        self.hold_first = hold_first

    async def transcribe(self, pcm, rate):
        self.calls.append(pcm)
        if self.hold_first is not None and len(self.calls) == 1:
            await self.hold_first.wait()
        return self.lines.pop(0) if self.lines else ""


async def harness(monkeypatch, lines, hold_first=None):
    s, ws = await new_session(monkeypatch)
    stt = ScriptedSTT(lines, hold_first=hold_first)
    monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=stt.transcribe))
    started, stops = [], []

    async def start(text, **kw):
        started.append(text)

    async def stop(notify=True):
        stops.append(notify)

    monkeypatch.setattr(s, "start", start)
    monkeypatch.setattr(s, "stop", stop)
    await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
    return s, ws, stt, started, stops


async def feed(s, chunks, clock):
    """Send 20 ms synthetic chunks; the fake clock moves with the audio."""
    for c in chunks:
        clock[0] += 0.02
        await s.receive(mic(c))


async def quiesce():
    for _ in range(10):
        await asyncio.sleep(0)


def test_a_name_only_transcript_keeps_listening_for_the_real_request(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["Heffy.", "open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)  # just the name, transcribed
        await quiesce()
        assert started == [] and len(stt.calls) == 1, "nothing was sent for the name alone"
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [], "not a real request: no terminal event yet"
        assert s.wake_request is not None, "the recording is open again"
        # The real request follows in the same detection.
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)
        await quiesce()
        assert started == ["open notepad"]
        # The client learns of the recording once, when the real request was heard.
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [{"heard": True}]
        assert s.wake_request is None

    asyncio.run(run())


def test_okay_then_a_pause_then_open_notepad_is_one_task(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, stops = await harness(monkeypatch, ["Okay.", "open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        # "Okay." is heard, then a pause long enough to end a real request.
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)
        await quiesce()
        assert started == [] and not stops, "a filler alone is not a task"
        assert len(stt.calls) == 1
        assert [k for k, _ in ws.kinds() if k == "error"] == []
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [], "no terminal event for a filler"
        # A one second pause follows: still listening, not a task.
        await feed(s, [QUIET] * 50, clock)
        await quiesce()
        assert started == [] and s.wake_request is not None
        # Then the real request.
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)
        await quiesce()
        assert started == ["open notepad"] and not stops
        assert len(stt.calls) == 2
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [{"heard": True}]
        assert ws.kinds()[-1][0] == "wake.ended"

    asyncio.run(run())


def test_a_four_second_pause_before_speaking_is_still_captured(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [QUIET] * 200, clock)  # 4 s of silence after the name
        await quiesce()
        assert started == [] and s.wake_request is not None, "still waiting for the request"
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)
        await quiesce()
        assert started == ["open notepad"] and len(stt.calls) == 1
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_a_short_complete_request_ends_about_750_ms_after_the_last_word(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 20, clock)  # 0.4 s of clear speech
        await feed(s, [QUIET] * 37, clock)  # 0.74 s silence: not yet
        await quiesce()
        assert started == [] and stt.calls == [] and s.wake_request is not None
        assert [k for k, _ in ws.kinds() if k == "wake.ended"] == []
        await feed(s, [QUIET] * 1, clock)  # 0.76 s in all: the short endpoint
        await quiesce()
        assert started == ["open notepad"] and len(stt.calls) == 1
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_resumed_speech_after_a_short_pause_is_one_request(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["open notepad and scroll down"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 20, clock)  # "open ..."
        await feed(s, [QUIET] * 35, clock)  # 0.7 s pause: inside the short wait
        await quiesce()
        assert s.wake_request is not None and stt.calls == []
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)  # "... notepad and scroll down"
        await quiesce()
        assert started == ["open notepad and scroll down"] and len(stt.calls) == 1
        assert len(stt.calls[0]) >= len(SPEECH) * 40, "both parts of the request are kept"
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_a_mid_sentence_pause_in_longer_speech_waits_the_long_endpoint(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["open notepad and scroll down"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 40, clock)  # 0.8 s: longer speech is not a short complete phrase
        await feed(s, [QUIET] * 150, clock)  # 3.0 s mid-sentence pause: must stay open
        await quiesce()
        assert s.wake_request is not None and stt.calls == []
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)
        await quiesce()
        assert started == ["open notepad and scroll down"] and len(stt.calls) == 1
        assert len(stt.calls[0]) >= len(SPEECH) * 60
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_quiet_uncertain_speech_keeps_the_long_endpoint(monkeypatch):
    """Soft speech is never cut at the short endpoint: its pause waits up to 3.5 s."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    def soft(ms):
        # A 200 Hz tone at about -35 dBFS RMS: quiet but a real voiced phrase.
        n = RATE * ms // 1000
        return b"".join(
            struct.pack("<h", int(32768 * 0.025 * math.sin(2 * math.pi * 200 * i / RATE))) for i in range(n)
        )

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [soft(400)], clock)
        await feed(s, [QUIET] * 70, clock)  # 1.4 s silence: short endpoint would have closed
        await quiesce()
        assert s.wake_request is not None and stt.calls == []
        await feed(s, [QUIET] * (END - 50), clock)
        await quiesce()
        assert started == ["open notepad"] and len(stt.calls) == 1
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_a_soft_word_after_a_short_pause_stays_in_the_request():
    """A 600 ms pause and a soft last word over the room are not cut off."""
    req = wake_listen.WakeRequest("Heffy", b"")

    def tone(db, seconds):
        amp = 32768 * 10 ** (db / 20) * math.sqrt(2)
        n = int(RATE * seconds)
        return b"".join(struct.pack("<h", int(amp * math.sin(2 * math.pi * 200 * i / RATE))) for i in range(n))

    loud, gap, soft, tail = tone(-15, 0.4), tone(-60, 0.6), tone(-38, 0.3), tone(-60, 4.0)
    events = []
    step = RATE // 50 * 2
    for chunk in (loud, gap, soft, tail):
        for i in range(0, len(chunk), step):
            events += req.vad.feed(chunk[i : i + step])
    ends = [e for e in events if e.kind == "end"]
    assert len(ends) == 1
    assert len(ends[0].pcm) >= len(loud) + len(gap) + len(soft)
    assert ends[0].t >= 0.4 + 0.6 + 0.3 + 3.0, "soft speech waited the long endpoint, not the 750 ms one"


def test_request_endpoint_defaults_are_kept():
    from heffy.audio.vad import EnergyVAD

    plain = EnergyVAD(rate=RATE)
    assert plain.adaptive is False and plain.hangover_ms == 500 and plain.margin_db == 12.0
    req = wake_listen.WakeRequest("Heffy", b"").vad
    assert req.adaptive is True
    assert req.hangover_ms == wake_listen.REQUEST_HANGOVER_MS == 3500
    assert req.short_hangover_ms == wake_listen.REQUEST_SHORT_HANGOVER_MS == 750
    assert req.margin_db == wake_listen.REQUEST_MARGIN_DB == 8.0
    assert req.short_min_speech_ms == wake_listen.REQUEST_SHORT_MIN_SPEECH_MS == 250
    assert req.short_speech_ms == wake_listen.REQUEST_SHORT_SPEECH_MS == 650
    assert req.max_speech_ms == wake_listen.REQUEST_MAX_SPEECH_MS == 2500
    assert req.clear_db == wake_listen.REQUEST_CLEAR_DB == -30.0
    assert req.soft_drop_db == wake_listen.REQUEST_SOFT_DROP_DB == 10.0
    assert req.separated_ms == wake_listen.REQUEST_SEPARATED_MS == 200
    assert req.short_min_speech_ms < req.short_speech_ms < req.max_speech_ms


def test_a_quiet_syllable_inside_speech_does_not_make_it_uncertain():
    """A short dip under the loud level in flowing speech is a syllable, not a
    soft separated tail: after a strong phrase the request still ends at 750 ms."""
    req = wake_listen.WakeRequest("heffy", b"")

    def tone(db, seconds):
        amp = 32768 * 10 ** (db / 20) * math.sqrt(2)
        n = int(RATE * seconds)
        return b"".join(struct.pack("<h", int(amp * math.sin(2 * math.pi * 200 * i / RATE))) for i in range(n))

    chunk_stream = tone(-15, 0.3) + tone(-44, 0.2) + tone(-15, 0.3) + tone(-60, 4.0)
    events = []
    step = RATE // 50 * 2
    for i in range(0, len(chunk_stream), step):
        events += req.vad.feed(chunk_stream[i : i + step])
    ends = [e for e in events if e.kind == "end"]
    assert len(ends) == 1
    assert ends[0].t <= 0.8 + 0.75 + 0.04, "a natural quiet syllable did not force the long endpoint"
    assert len(ends[0].pcm) >= len(tone(-15, 0.6)) + len(tone(-44, 0.2))


@pytest.fixture(scope="module")
def last_voiced_s():
    """scripts.bench_speed.last_voiced_s: the benchmark's end of speech."""
    script = ROOT / "scripts" / "bench_speed.py"
    name = "_wake_endpoint_bench_speed"
    spec = importlib.util.spec_from_file_location(name, script)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    try:
        spec.loader.exec_module(mod)
    finally:
        sys.modules.pop(name, None)
    return mod.last_voiced_s


REAL_CLIPS = sorted(VOICE_BENCH.glob("*.wav"))


def test_real_bundled_windows_scroll_clips_are_present():
    stems = {p.stem for p in REAL_CLIPS}
    assert {"scroll-en-windows", "scroll-ru-windows"} <= stems


@pytest.mark.parametrize("clip", REAL_CLIPS, ids=lambda p: p.stem)
def test_a_real_bundled_request_ends_fast_without_clipping(clip, last_voiced_s):
    """Replay every committed request WAV through the request VAD in 20 ms
    chunks plus 4 s of quiet, like a real microphone: natural varied speech
    with strong peaks ends around 750 ms after the last voiced sample, never
    before it and never at the 3.5 s uncertain endpoint."""
    pcm, rate = read_wav(clip)
    pcm = resample(pcm, rate, RATE)
    speech_end = last_voiced_s(pcm, RATE)
    vad = wake_listen.WakeRequest("heffy", b"").vad
    stream = pcm + b"\0\0" * (RATE * 4)
    step = RATE // 50 * 2  # 20 ms chunks
    end_t = end_pcm = None
    for i in range(0, len(stream), step):
        for ev in vad.feed(stream[i : i + step]):
            if ev.kind == "end":
                end_t = min(len(stream), i + step) / 2 / RATE
                end_pcm = ev.pcm
                break
        if end_t is not None:
            break
    assert end_t is not None, f"{clip.name}: no endpoint within 4 s of quiet"
    assert end_t > speech_end, f"{clip.name}: cut off before the last voiced sample"
    assert end_pcm, f"{clip.name}: empty recording"
    late_ms = (end_t - speech_end) * 1000
    assert wake_listen.REQUEST_SHORT_HANGOVER_MS <= late_ms <= wake_listen.REQUEST_SHORT_HANGOVER_MS + 150, (
        f"{clip.name}: {late_ms:.0f} ms after the last voiced sample"
    )
    assert late_ms < wake_listen.REQUEST_HANGOVER_MS - 2000, f"{clip.name}: waited the uncertain endpoint"


def test_a_long_request_is_cut_at_30_seconds(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["scroll down"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * (31 * 50), clock)  # 31 s without a pause
        await quiesce()
        assert started == ["scroll down"] and len(stt.calls) == 1
        assert len(stt.calls[0]) <= (wake_listen.MAX_REQUEST_S + 0.6) * RATE * 2
        assert any(k == "wake.ended" and d == {"heard": True} for k, d in ws.kinds())

    asyncio.run(run())


def test_the_name_alone_then_silence_ends_with_nothing_heard(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["unused"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [QUIET] * (int(wake_listen.WAIT_S * 50) + 5), clock)
        await quiesce()
        assert stt.calls == [] and started == []
        assert ws.kinds()[-1] == ("wake.ended", {"heard": False})
        assert s.wake_request is None

    asyncio.run(run())


def test_a_filler_with_nothing_real_after_it_ends_quietly(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["Okay."])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)  # "Okay."
        await quiesce()
        assert len(stt.calls) == 1 and s.wake_request is not None
        await feed(s, [QUIET] * (int(wake_listen.WAIT_S * 50) + 5), clock)
        await quiesce()
        assert started == []
        assert ws.kinds()[-1] == ("wake.ended", {"heard": False})
        assert not [e for e in ws.events if e["type"] == "error"], "no error for a filler only"

    asyncio.run(run())


def test_words_said_while_the_filler_is_transcribed_are_kept(monkeypatch):
    """The person may go on talking while the filler's transcript is made:
    those words lead the recording that opens again."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        slow = asyncio.Event()
        s, ws, stt, started, _ = await harness(monkeypatch, ["Okay.", "open notepad"], hold_first=slow)
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)
        await settle()  # the transcript of "Okay." is being made now
        assert s.transcription is not None and not s.transcription.done()
        await feed(s, [SPEECH] * 15, clock)  # "open notepad" starts meanwhile
        slow.set()
        await s.transcription
        await quiesce()
        assert s.wake_request is not None, "listening again with those words kept"
        await feed(s, [SPEECH] * 15 + [QUIET] * END, clock)
        await quiesce()
        assert started == ["open notepad"]
        # The words said during the transcription lead the second recording.
        assert SPEECH * 15 in stt.calls[1]
        assert len(stt.calls[1]) >= 30 * len(SPEECH)

    asyncio.run(run())


def test_fillers_only_end_at_the_shared_cap_and_the_name_listens_again(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        lines = ["Okay."] * 40
        s, ws, stt, started, _ = await harness(monkeypatch, lines)
        await s.receive(mic(ScriptedDetector.NAME))
        # Four filler rounds in a row: more than the old FILLER_ROUNDS cap;
        # the recording keeps opening for the real request in one window.
        for _ in range(4):
            await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)
            await quiesce()
            assert started == [] and s.wake_request is not None
            assert [k for k, _ in ws.kinds() if k == "wake.ended"] == []
        # Filler after filler stays in the same 30 s window until it ends.
        deadline = 1000.0 + wake_listen.MAX_REQUEST_S
        while clock[0] < deadline:
            await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)
            await quiesce()
        assert started == []
        assert s.wake_request is None
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [{"heard": False}]
        # The name listens again after it: no cooldown for a spoken filler.
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)
        await quiesce()
        assert s.wake_request is not None or stt.calls, "still transcribing"

    asyncio.run(run())


# --------------------------------------------------- fix round 1: Sol's review findings


def _chime_pcm() -> bytes:
    """The client's wake chime (clients/windows-app/src/audio/tts.rs chime_samples):
    two notes, 90 ms + 120 ms, 24 kHz mono PCM16."""
    out = bytearray()
    for freq, ms in ((659.25, 90.0), (880.0, 120.0)):
        n = int(RATE * ms / 1000.0)
        edge = int(RATE * 0.012)
        for i in range(n):
            env = min(1.0, min(i, n - 1 - i) / edge)
            out += struct.pack("<h", int(math.sin(math.tau * freq * i / RATE) * env * 3200.0))
    return bytes(out)


def _mixed_chime_and_speech() -> bytes:
    chime = _chime_pcm()
    n = len(chime)
    speech = (SPEECH * (n // len(SPEECH) + 1))[:n]
    ch = struct.unpack(f"<{n // 2}h", chime)
    sp = struct.unpack(f"<{n // 2}h", speech)
    out = bytearray()
    for i in range(len(ch)):
        v = ch[i] + sp[i]
        out += struct.pack("<h", max(-32768, min(32767, v)))
    return bytes(out)


def test_a_real_request_after_a_filler_binds_the_frame_and_sound_to_it(monkeypatch):
    """Finding 1: the filler's completion sends no wake.ended, so the real
    request gets its own fresh frame and sound verdict, not the filler's."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["Okay.", "open notepad"])
        monkeypatch.setattr(s.clock, "now", lambda: clock[0])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)  # "Okay."
        filler_done = clock[0]
        await quiesce()
        assert len(stt.calls) == 1 and started == []
        assert [k for k, _ in ws.kinds() if k == "wake.ended"] == []
        assert s.wake_heard_t is None, "the filler did not set the fresh-frame time"
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)  # "open notepad"
        await quiesce()
        assert started == ["open notepad"]
        ended = [d for k, d in ws.kinds() if k == "wake.ended"]
        assert ended == [{"heard": True}], "one terminal event, for the real request"
        assert s.wake_heard_t is not None and s.wake_heard_t > filler_done
        assert s.wake_heard_t == clock[0]

    asyncio.run(run())


def test_a_command_spoken_while_the_filler_transcript_is_pending_is_not_lost(monkeypatch):
    """Finding 2: the words said while the filler's transcript is made are
    replayed through the new VAD; only silence follows the transcript."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        slow = asyncio.Event()
        s, ws, stt, started, _ = await harness(monkeypatch, ["Okay.", "open notepad"], hold_first=slow)
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)
        await settle()
        assert s.transcription is not None and not s.transcription.done()
        # The whole command and its silence arrive while the filler is transcribed.
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)
        slow.set()
        # Only silence after the transcription returns.
        await feed(s, [QUIET] * 10, clock)
        await s.transcription
        await quiesce()
        assert started == ["open notepad"], "the buffered command was replayed and heard"
        assert len(stt.calls) == 2
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [{"heard": True}]
        assert s.wake_request is None

    asyncio.run(run())


@pytest.mark.parametrize(
    "said",
    ["Okay...", "Okay\u2026", "\u201cOkay.\u201d", "Hefi.", "Heffy, Heffy.", "\u201cHefi\u2026\u201d"],
)
def test_unicode_punctuation_and_name_variants_are_not_requests(monkeypatch, said):
    """Finding 6: through Session.listen, normal STT punctuation and a name
    spelled another way keep the recording open, not become a task."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, [said, "open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)
        await quiesce()
        assert len(stt.calls) == 1 and started == []
        assert not [e for e in ws.events if e["type"] == "error"]
        assert s.wake_request is not None, "listening again for the real request"
        await feed(s, [SPEECH] * 20 + [QUIET] * END, clock)
        await quiesce()
        assert started == ["open notepad"]

    asyncio.run(run())


def test_chime_echo_alone_is_not_speech(monkeypatch):
    """Finding 5: the client's chime picked up by the microphone alone must
    not open the request VAD (or become a request)."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["unused"])
        await s.receive(mic(ScriptedDetector.NAME))
        chime = _chime_pcm()
        await feed(s, [chime[i : i + 960] for i in range(0, len(chime), 960)] + [QUIET] * 320, clock)
        await quiesce()
        assert stt.calls == [] and started == [], "the chime alone is not a request"
        assert ws.kinds()[-1] == ("wake.ended", {"heard": False})
        assert s.wake_request is None

    asyncio.run(run())


def test_words_spoken_over_the_chime_are_kept(monkeypatch):
    """Finding 5: speech overlapping the chime still opens the VAD and keeps
    the request."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        mixed = _mixed_chime_and_speech()
        chunks = [mixed[i : i + 960] for i in range(0, len(mixed), 960)]
        await feed(s, chunks + [SPEECH] * 10 + [QUIET] * END, clock)
        await quiesce()
        assert started == ["open notepad"]
        assert len(stt.calls) == 1
        assert any(stt.calls[0]), "speech audio reached transcription"
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_continuous_speech_stays_open_at_29_seconds_and_ends_at_30(monkeypatch):
    """Finding 4: one detection lasts at most 30 seconds."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["scroll down"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * (29 * 50), clock)
        await quiesce()
        assert s.wake_request is not None and stt.calls == [] and started == [], "still open at 29 s"
        await feed(s, [SPEECH] * 50, clock)  # to 30 s
        await quiesce()
        assert started == ["scroll down"] and len(stt.calls) == 1
        assert len(stt.calls[0]) <= 30 * RATE * 2 + 480 + 960
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_the_30_second_deadline_is_shared_across_filler_retries(monkeypatch):
    """Finding 4: a filler retry does not get a fresh 30 seconds; the shared
    deadline counts the buffered audio and the retried speech."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["Okay.", "scroll down"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * END, clock)  # "Okay." and the silence after it
        await quiesce()
        assert len(stt.calls) == 1 and started == [] and s.wake_request is not None
        await feed(s, [SPEECH] * (1500 - (10 + END) - 5), clock)  # 29.9 s in all
        await quiesce()
        assert len(stt.calls) == 1, "not cut before the shared deadline"
        assert s.wake_request is not None and started == []
        await feed(s, [SPEECH] * 5, clock)  # reaches 30 s in all
        await quiesce()
        assert started == ["scroll down"] and len(stt.calls) == 2
        assert clock[0] <= 1000.0 + wake_listen.MAX_REQUEST_S + 1e-6
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


def test_the_stt_tail_rejects_oversized_chunks_and_stays_bounded(monkeypatch):
    """Finding 7: audio over the chunk bounds never reaches the tail or the
    transcription, and the tail append never holds more than TAIL_S."""

    monkeypatch.setattr(wake_listen, "REQUEST_HANGOVER_MS", 1200)  # the tail holds only TAIL_S of audio

    async def run():
        slow = asyncio.Event()
        s, ws, stt, started, _ = await harness(monkeypatch, ["Okay.", "open notepad"], hold_first=slow)
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * 65, [1000.0])  # no fake clock: rate budget is real
        await settle()
        assert s.wake_request is None and s.transcription is not None and not s.transcription.done()
        before = bytes(s._wake_tail)
        dropped = s._wake_dropped
        oversized = b"\x7f\x7f" * (wake_listen.MAX_WAKE_CHUNK // 2 + 1)
        await s.receive(mic(oversized))
        assert bytes(s._wake_tail) == before, "an oversized chunk is not kept for transcription"
        assert s._wake_dropped > dropped
        # Big valid chunks fill the tail to its cap; an over-budget chunk is dropped.
        cap = int(wake_listen.TAIL_S * RATE) * 2
        for _ in range(6):
            await s.receive(mic(b"\x11\x11" * (wake_listen.MAX_WAKE_CHUNK // 2)))
            assert len(s._wake_tail) <= cap
        filled = bytes(s._wake_tail)
        dropped = s._wake_dropped
        await s.receive(mic(b"\x22\x22" * (wake_listen.MAX_WAKE_CHUNK // 2)))
        assert s._wake_dropped > dropped
        assert bytes(s._wake_tail) == filled
        assert len(s._wake_tail) == cap
        slow.set()
        await s.transcription

    asyncio.run(run())


# ------------------------------------------- fix round 2: replay through any buffered fillers


@pytest.mark.parametrize("fillers", [1, 2, 3])
def test_buffered_fillers_before_the_command_all_reach_the_command(monkeypatch, fillers):
    """Fix round 2: the replayed buffered audio keeps going through one, two
    or three fillers until the real command; audio after a filler is kept."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])
    monkeypatch.setattr(wake_listen, "REQUEST_HANGOVER_MS", 1200)  # the tail holds only TAIL_S of audio

    async def run():
        slow = asyncio.Event()
        lines = ["Okay."] + ["So."] * (fillers - 1) + ["open notepad"]
        s, ws, stt, started, _ = await harness(monkeypatch, lines, hold_first=slow)
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * 65, clock)  # first filler
        await settle()
        assert len(stt.calls) == 1 and not s.transcription.done()
        # While that filler is transcribed, the person says the remaining
        # fillers and then the full command, with silence after each.
        for _ in range(fillers - 1):
            await feed(s, [SPEECH] * 10 + [QUIET] * 65, clock)
        await feed(s, [SPEECH] * 20 + [QUIET] * 65, clock)
        slow.set()
        await s.transcription
        await quiesce()
        assert started == ["open notepad"]
        assert len(stt.calls) == fillers + 1
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [{"heard": True}]

    asyncio.run(run())


def test_buffered_fillers_only_end_with_one_heard_false(monkeypatch):
    """Fix round 2: fillers only (more than one, all buffered) are all
    transcribed, then the episode ends once with heard:false."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])
    monkeypatch.setattr(wake_listen, "REQUEST_HANGOVER_MS", 1200)  # the tail holds only TAIL_S of audio

    async def run():
        slow = asyncio.Event()
        s, ws, stt, started, _ = await harness(monkeypatch, ["Okay.", "So.", "Okay."], hold_first=slow)
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * 65, clock)
        await settle()
        assert len(stt.calls) == 1 and not s.transcription.done()
        await feed(s, [SPEECH] * 10 + [QUIET] * 65 + [SPEECH] * 10 + [QUIET] * 65, clock)
        slow.set()
        await s.transcription
        await quiesce()
        assert len(stt.calls) == 3, "every buffered filler was replayed, none dropped"
        assert [k for k, _ in ws.kinds() if k == "wake.ended"] == []
        await feed(s, [QUIET] * (int(wake_listen.WAIT_S * 50) + 20), clock)
        await quiesce()
        assert started == []
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [{"heard": False}]
        assert not [e for e in ws.events if e["type"] == "error"], "no error for fillers only"
        assert s.wake_request is None

    asyncio.run(run())


def test_a_buffered_filler_after_the_command_does_not_win(monkeypatch):
    """Fix round 2: with a filler before and another after the command in
    the buffered audio, the command wins and the trailing filler is ignored."""
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])
    monkeypatch.setattr(wake_listen, "REQUEST_HANGOVER_MS", 1200)  # the tail holds only TAIL_S of audio

    async def run():
        slow = asyncio.Event()
        lines = ["Okay.", "So.", "open notepad", "Okay."]
        s, ws, stt, started, _ = await harness(monkeypatch, lines, hold_first=slow)
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 10 + [QUIET] * 65, clock)
        await settle()
        assert len(stt.calls) == 1 and not s.transcription.done()
        await feed(
            s,
            [SPEECH] * 10 + [QUIET] * 65 + [SPEECH] * 20 + [QUIET] * 65 + [SPEECH] * 10 + [QUIET] * 65,
            clock,
        )
        slow.set()
        await s.transcription
        await quiesce()
        assert started == ["open notepad"]
        assert len(stt.calls) == 3
        assert [d for k, d in ws.kinds() if k == "wake.ended"] == [{"heard": True}]
        assert s.wake_request is None

    asyncio.run(run())
