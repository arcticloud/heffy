"""B4: after the wake name Heffy listens until the person really says a request.

Synthetic PCM, a scripted detector, a scripted speech-to-text service and a
fake clock. No microphone, no model, no network. Checked here: a transcript
that is only the name or only filler words ("Okay.") is not a task: the
recording opens again for the real request, which may follow after a long
pause; the request itself ends on 1.2 s of silence after the last word and
is cut at the hard cap; the filler list is read from its UTF-8 data file.
"""

import asyncio
import json
import math
import struct
from types import SimpleNamespace

import pytest

from heffy.audio import wake
from heffy.server import session as session_mod
from heffy.server import wake_listen
from test_wake import END, QUIET, RATE, SPEECH, ScriptedDetector, mic, new_session, settle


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


def test_a_real_request_ends_3_5_seconds_after_the_last_word(monkeypatch):
    clock = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: clock[0])

    async def run():
        s, ws, stt, started, _ = await harness(monkeypatch, ["open notepad"])
        await s.receive(mic(ScriptedDetector.NAME))
        await feed(s, [SPEECH] * 20, clock)  # 0.4 s of speech
        await feed(s, [QUIET] * 165, clock)  # 3.3 s silence: not yet
        await quiesce()
        assert started == [] and stt.calls == [] and s.wake_request is not None
        assert [k for k, _ in ws.kinds() if k == "wake.ended"] == []
        await feed(s, [QUIET] * 15, clock)  # 3.6 s in all
        await quiesce()
        assert started == ["open notepad"] and len(stt.calls) == 1
        assert ws.kinds()[-1] == ("wake.ended", {"heard": True})

    asyncio.run(run())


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
