"""Wake word: hearing the owner say the name (audio/wake.py, server/wake_listen.py).

The gate and the diagnostics run on the real WakeDetector with fake spotters
(no models, no microphone, no audio played or recorded). "Test the name" runs
on a scripted detector through the session. The keyword lines for Heffy are
printed from the real models when they are downloaded (HEFFY_MODELS_DIR),
and skipped otherwise.
"""

import asyncio
import json
import math
import re
import struct
from types import SimpleNamespace

import pytest

from heffy.audio import wake
from heffy.server import session as session_mod
from heffy.server import wake_listen

from test_wake import Hit, Recorder, mic, new_session, settle

RATE = 24000
CHUNK = 960  # 40 ms, what the app sends


# ------------------------------------------------------------------ the spelling


def test_a_latin_name_is_also_spelled_the_way_a_russian_speaker_says_it():
    """A Russian speaker says Heffy as «хэфи» / «хэффи» (a hard х and э): the
    Russian model writes what it hears that way, so those spellings are listened for."""
    sp = wake.spell("Heffy")
    for form in ("хеффи", "хефи", "хэффи", "хэфи"):
        assert form in sp.ru, sp.ru
    assert sp.shown_ru == "хеффи"
    # Only "e" after a consonant becomes э; a name that opens with a vowel keeps it.
    assert all("э" not in f for f in wake.spell("Nova").ru)
    # A Cyrillic name is used as it is.
    assert wake.spell("Хеффи").ru[0] == "хеффи"


def test_the_en_model_also_listens_for_the_mandarin_syllables_a_velar_h_gives(monkeypatch):
    """The zh-en model writes a Russian speaker's «хэфи» as "h ēi f ēi" or
    "h ēi x ī" (Mandarin has no "fi"), never as HH EH1 F IY0."""
    assert wake.spell("Heffy").zh == ("h ēi f ēi", "h ēi x ī")
    assert wake.spell("Хеффи").zh == ("h ēi f ēi", "h ēi x ī")
    assert wake.spell("Hey Nova").zh == (), "one word of consonant-vowel syllables only"
    assert wake.spell("Jarvis").zh == ()
    # Only tokens from the table reach the keyword string (S23).
    monkeypatch.setitem(wake._pieces, "ru", {})
    odd = wake.Spelling("Heffy", ("HH EH1 F IY0",), (), "HEH-fee", "", ("h ēi f ēi", "h :9 #0 @X", "zz yy"))
    line = wake.keywords(odd, "normal")["en"]
    assert line.split("/") == ["HH EH1 F IY0 :1.0 #0.12 @W", "h ēi f ēi :1.0 #0.12 @W"]


def test_the_boost_stays_low():
    """A large boosting score let the boosted spellings crowd the right path
    out of the 4-path beam: the same 45 Russian-voice clips were heard 34
    times at 2.5 and 43 at 1.0, with fewer look-alike wakes too."""
    for model in wake.TUNING.values():
        for _threshold, boost in model.values():
            assert boost <= 1.5


def test_print_the_keyword_lines_for_heffy_at_each_sensitivity(capsys):
    """Not in the product: what both models listen for, to read in the test log."""
    if wake.problem():
        pytest.skip("the wake word model is not downloaded here")
    sp = wake.spell("Heffy")
    for sens in wake.SENSITIVITIES:
        lines = wake.keywords(sp, sens)
        print(f"== {sens}")
        for model, line in lines.items():
            for one in line.split("/"):
                print(f"  {model}: {one}")
        assert "▁х э" in lines["ru"], "the Russian pronunciation is listened for"
        assert "HH EH1 F IY0" in lines["en"]
    out = capsys.readouterr().out
    assert out.count("== ") == 3


# ------------------------------------------------------------------ the gate (real detector, fake models)


class FakeStream:
    def __init__(self, line):
        self.line, self.samples, self.result = line, 0, ""


class FakeSpotter:
    """Counts what each stream was fed; hears nothing unless told to."""

    def __init__(self):
        self.streams: list[FakeStream] = []
        self.fire_after: int | None = None  # samples fed to a stream before it "hears"
        self.fire_on = "#"  # which lines hear: "#0.12" the full threshold, "#0.06" the probe

    def create_stream(self, line):
        s = FakeStream(line)
        s.accept_waveform = lambda rate, wave, s=s: self._accept(s, rate, wave)
        self.streams.append(s)
        return s

    def _accept(self, s, rate, wave):
        assert rate == RATE
        s.samples += len(wave)
        if self.fire_after is not None and s.samples >= self.fire_after and self.fire_on in s.line:
            s.result = "W"

    def is_ready(self, s):
        return bool(s.result)

    def decode_stream(self, s):
        pass

    def get_result(self, s):
        return s.result

    def reset_stream(self, s):
        s.result = ""


def detector(monkeypatch, probe=True, sens="normal"):
    spotters = {"en": FakeSpotter(), "ru": FakeSpotter()}
    monkeypatch.setattr(wake, "verify", lambda *a: None)
    monkeypatch.setattr(wake, "_spotter", lambda k: spotters[k])
    monkeypatch.setattr(
        wake, "keywords", lambda sp, sens, near=False: dict.fromkeys(spotters, f"A B :2 #{0.06 if near else 0.12} @W")
    )
    det = wake.WakeDetector("Heffy", sens, probe=probe)
    return det, spotters


def tone(db, seconds):
    amp = 32768 * 10 ** (db / 20) * math.sqrt(2)
    n = int(seconds * RATE)
    return b"".join(struct.pack("<h", int(amp * math.sin(i * 0.3))) for i in range(n))


def feed(det, pcm):
    hits = []
    for i in range(0, len(pcm), CHUNK * 2):
        if h := det.feed(pcm[i : i + CHUNK * 2]):
            hits.append(h)
    return hits


def fed(spotter):
    return sum(s.samples for s in spotter.streams if "#0.12" in s.line)


def test_a_steady_noise_does_not_hold_the_gate_open(monkeypatch):
    """Before: the floor was learned only while the gate was shut, so a fan
    above -52 dBFS opened it at once and it never shut again."""
    det, sp = detector(monkeypatch)
    feed(det, tone(-45, 6.0))
    before = fed(sp["en"])
    det.take_hearing()
    feed(det, tone(-45, 3.0))
    assert det.take_hearing().open_s == 0, "the room's noise is the floor now"
    assert fed(sp["en"]) == before
    # A voice 10 dB over that noise opens it.
    feed(det, tone(-35, 0.4))
    assert det.take_hearing().open_s > 0


def test_a_quiet_voice_in_a_quiet_room_opens_the_gate_with_its_first_sounds(monkeypatch):
    det, sp = detector(monkeypatch)
    feed(det, tone(-75, 4.0))
    assert fed(sp["en"]) == 0, "a quiet room keeps the models idle"
    feed(det, tone(-50, 0.08))  # a far, quiet voice: -50 dBFS
    # The models get the pre-roll before the first loud chunk: the "х" of «хэфи».
    assert fed(sp["en"]) >= int(wake.GATE_PREROLL_S * RATE)


def test_the_models_never_hear_the_same_audio_twice(monkeypatch):
    """Before: a gate reopening soon after it shut fed the pre-roll again,
    audio the models already had, so a word said then was heard garbled."""
    det, sp = detector(monkeypatch)
    feed(det, tone(-75, 4.0))
    total = 0
    for _ in range(4):
        feed(det, tone(-30, 0.4))
        feed(det, tone(-75, wake.GATE_HANGOVER_S + 0.2))  # shuts...
        total += int((0.4 + wake.GATE_HANGOVER_S + 0.2) * RATE)
    # ...and reopens within the reset time: one stream, nothing fed twice.
    assert len([s for s in sp["en"].streams if "#0.12" in s.line]) == 2  # the first, and the fresh one at 4 s
    assert fed(sp["en"]) <= total + int(wake.GATE_PREROLL_S * RATE)


def test_a_stream_is_rebuilt_only_before_the_audio_it_hears(monkeypatch):
    """Each gate opening after GATE_RESET_S of quiet starts fresh streams (the
    "Creating a resampler" lines in brain.log), before the pre-roll is fed,
    so a name is never split across two streams."""
    det, sp = detector(monkeypatch)
    feed(det, tone(-75, 4.0))
    feed(det, tone(-30, 1.0))
    first = [s for s in sp["en"].streams if "#0.12" in s.line][-1]
    assert first.samples >= int(1.0 * RATE), "the whole word went to one stream"
    feed(det, tone(-30, 2.0))
    assert [s for s in sp["en"].streams if "#0.12" in s.line][-1] is first, "no rebuild while it speaks"


def test_the_probe_says_close_and_never_wakes(monkeypatch):
    det, sp = detector(monkeypatch)
    for s in sp.values():
        s.fire_after, s.fire_on = int(0.5 * RATE), "#0.06"  # only the probes reach their threshold
    feed(det, tone(-75, 4.0))
    hits = feed(det, tone(-30, 1.5))
    h = det.take_hearing()
    assert hits == []
    assert h.best == {"en": wake.NEAR, "ru": wake.NEAR}


def test_a_detection_counts_as_heard(monkeypatch):
    det, sp = detector(monkeypatch, probe=False)
    sp["en"].fire_after = int(0.6 * RATE)
    feed(det, tone(-75, 4.0))
    hits = feed(det, tone(-30, 0.5))
    assert [h.model for h in hits] == ["en"]
    assert det.take_hearing().best["en"] == wake.HEARD


# ------------------------------------------------------------------ a second look at a near miss


def came_close(det, sp, seconds=1.5):
    """A voice in a quiet room, and after half a second of it only the looser streams find something."""
    for s in sp.values():
        s.fire_after, s.fire_on = int(0.5 * RATE), "#0.06"
    feed(det, tone(-75, 4.0))
    out = []
    pcm = tone(-30, seconds)
    for i in range(0, len(pcm), CHUNK * 2):
        assert det.feed(pcm[i : i + CHUNK * 2]) is None
        for s in sp.values():
            if any(x.samples >= s.fire_after for x in s.streams if s.fire_on in x.line):
                s.fire_after = 10**9  # once
        out.append(det.near_miss())
    return tone(-75, 4.0) + pcm, out


def test_a_near_miss_is_given_out_once_with_the_whole_name_in_it(monkeypatch):
    det, sp = detector(monkeypatch)
    said, out = came_close(det, sp)
    (sound,) = [x for x in out if x]
    assert len(sound) / 2 / RATE == pytest.approx(wake.NEAR_BACK_S + wake.NEAR_LOOKS_S[0], abs=0.05)
    hit = det.settle(True)
    assert (hit.word, hit.model) == ("Heffy", "speech")
    assert len(hit.prefix) == int(wake.NEAR_BACK_S * RATE) * 2
    assert sound.startswith(hit.prefix), "what the speech model heard the name in"
    assert said.endswith(hit.prefix + hit.since), "and everything said since, no gap"
    assert det.near_miss() is None and det.settle(True) is None, "the detector started over"
    assert len(det.ring) <= det.ring_limit == int(wake.RING_S * RATE) * 2


def test_a_near_miss_that_was_not_the_name_is_looked_at_once_more_and_forgotten(monkeypatch):
    det, sp = detector(monkeypatch)
    came_close(det, sp, 1.0)
    assert det.settle(False) is None
    looks = []
    for _ in range(40):
        det.feed(tone(-30, 0.04))
        if sound := det.near_miss():
            looks.append(len(sound) / 2 / RATE)
            assert det.settle(False) is None
    assert looks == [pytest.approx(wake.NEAR_BACK_S + wake.NEAR_LOOKS_S[1], abs=0.25)]
    assert len(det.ring) <= int(wake.RING_S * RATE) * 2 == det.ring_limit


def test_the_name_heard_while_somebody_looks_counts_at_once(monkeypatch):
    det, sp = detector(monkeypatch)
    came_close(det, sp, 1.0)
    sp["ru"].fire_after, sp["ru"].fire_on = 0, "#0.12"
    hits = feed(det, tone(-30, 0.2))
    assert hits[0].model == "ru" and hits[0].since == b""
    sp["ru"].fire_after = None
    assert det.settle(True) is None, "the late answer wakes nobody a second time"


def test_another_near_miss_during_a_look_gets_its_own(monkeypatch):
    det, sp = detector(monkeypatch)
    came_close(det, sp, 1.0)
    sp["en"].fire_after, sp["en"].fire_on = 0, "#0.06"
    feed(det, tone(-30, 0.1))
    sp["en"].fire_after = None
    first = det.near
    assert det.settle(False) is None and det.near > first
    feed(det, tone(-30, 0.3))
    assert det.near_miss()


def test_low_sensitivity_takes_no_second_look(monkeypatch):
    det, sp = detector(monkeypatch, sens="low")
    _, out = came_close(det, sp)
    assert not any(out) and det.near is None


def test_a_look_that_never_ends_holds_no_sound(monkeypatch):
    det, sp = detector(monkeypatch)
    came_close(det, sp, 1.0)
    feed(det, tone(-30, wake.HOLD_S + 1))
    assert det.near is None and det.settle(True) is None
    assert len(det.ring) <= int(wake.RING_S * RATE) * 2


def test_the_looser_streams_listen_for_a_name_without_its_breathy_first_letter(monkeypatch):
    monkeypatch.setitem(wake._pieces, "ru", {c: -1.0 for c in ("▁х", "▁э", "▁е", "э", "е", "ф", "и")})
    sp = wake.Spelling("Heffy", ("HH EH1 F IY0",), ("хэфи",), "HEH-fee", "", ("h ēi f ēi",))
    lines = wake.keywords(sp, "normal", near=True)
    assert lines["en"].split("/") == [
        f"{t} :2.0 #0.02 @W" for t in ("HH EH1 F IY0", "EH1 F IY0", "h ēi f ēi", "ēi f ēi")
    ]
    assert lines["ru"].split("/") == ["▁х э ф и :2.0 #0.03 @W", "▁э ф и :2.0 #0.03 @W"]
    assert not any(t.startswith(("EH1", "ēi")) for t in wake.keywords(sp, "high")["en"].split("/")), (
        "they alone would wake too often"
    )


@pytest.mark.parametrize(
    "said",
    ["Heffy, open Pinterest.", "Hefey, scroll", "Хэфи, открой", "Effie. Open", "Et FI, OpenPinterest.", "E f open", "F.", "Hey Fi",
     "Чефи, сделай громче", "Сеффи. Открой", "and Heffy, stop",
     "Hey, открой вкладку", "Hey, mach lauter.", "He, открой"],
)  # fmt: skip
def test_the_spellings_a_speech_model_gives_the_name(said):
    assert wake.says_name(said, "Heffy")


@pytest.mark.parametrize(
    "said",
    ["If he calls, tell me", "If you", "Hey Phil, look", "Hey, Phil, look", "Hey Felix, come here", "Hey, have you seen it?", "He feels tired.", "Hey there", "Hey.", "Jeffy, come here", "Jefe, ven", "Chefe, cheguei", "Happy birthday",
     "a hefty price", "F5", "Efe, buraya gel", "Et fille", "coffee", "Sophie", "Эфир идёт", "Ефим, привет", "Её фильм", "Шеф, готово", "Кофе", ""],
)  # fmt: skip
def test_the_words_that_only_come_close_to_it(said):
    assert not wake.says_name(said, "Heffy")


def test_a_real_word_for_the_name_counts_only_alone_and_after_a_pause():
    assert not wake.says_name("Heavy.", "Heffy") and wake.says_name("Heavy.", "Heffy", over=True)
    assert not wake.says_name("Heavy rain", "Heffy", over=True)
    assert not wake.says_name("Hey.", "Heffy") and wake.says_name("Hey.", "Heffy", over=True)
    assert not wake.says_name("Hello.", "Heffy", over=True)


def test_another_name_gets_no_loose_spelling():
    assert wake.says_name("Anna, open mail", "Hanna")
    assert not wake.says_name("Не надо", "Hanna"), "a short everyday word is not what is left of a name"
    assert not wake.says_name("Me too", "Homer")


@pytest.mark.parametrize(
    ("said", "rest"),
    [
        ("Effie, open Pinterest.", "open Pinterest."),
        ("Et FI, open Pinterest.", "open Pinterest."),
        ("F. I want a new tab", "I want a new tab"),
        ("Effie I want a new tab", "I want a new tab"),
        ("now Heffy, stop", "stop"),
        ("Hey, open Pinterest.", "open Pinterest."),
        ("F.", ""),
        ("open Pinterest", "open Pinterest"),
        ("open the page of my friend Effie", "open the page of my friend Effie"),
    ],
)
def test_the_name_in_any_spelling_is_taken_off_the_request(said, rest):
    assert wake.after_name(said, "Heffy") == rest


# ------------------------------------------------------------------ the diagnostic line

# Everything the line may hold: numbers, the gate, and per model a step of
# closeness. No audio, no words, no partial transcript.
DIAG = re.compile(
    r"^(?:first audio after the start: )?level peak -?\d+ dBFS, floor -?\d+, gate at -?\d+, open \d+\.\d of \d+\.\d s; "
    r"best match: (?:(?:en|ru) (?:not close|close|heard) \(threshold [0-9.]+\)(?:, )?)+$"
)


def test_the_diagnostic_line_holds_levels_and_closeness_only(monkeypatch):
    det, sp = detector(monkeypatch)
    feed(det, tone(-75, 4.0))
    feed(det, tone(-32, 1.0))
    line = det.take_hearing().line(det.thresholds)
    assert DIAG.match(line), line
    assert "dBFS" in line and "en not close (threshold 0.12)" in line


def test_the_diagnostic_line_is_logged_at_most_every_few_seconds_and_only_while_listening(monkeypatch):
    lines = []
    monkeypatch.setattr(wake_listen, "log_wake", lines.append)
    now = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: now[0])
    det, _ = detector(monkeypatch)
    host = SimpleNamespace(_wake_diag_t=0.0, _wake_first=False)
    diag = lambda hit=None: wake_listen.WakeListening.wake_diag(host, det, hit)  # noqa: E731
    feed(det, tone(-75, 4.0))
    diag()
    assert lines == [], "the gate never opened: nothing to say"
    feed(det, tone(-30, 0.5))
    now[0] += 1
    diag()
    assert lines == [], "under DIAG_S since the last look"
    now[0] += wake_listen.DIAG_S
    diag()
    assert len(lines) == 1 and DIAG.match(lines[0])
    diag(Hit("Heffy", "ru", 1.0, b""))
    assert "heard the name (ru model)" in lines
    for line in lines:
        assert DIAG.match(line) or line == "heard the name (ru model)", line


# ------------------------------------------------------------------ test the name (session, scripted detector)


class NameDetector:
    """Hears the name on a NAME chunk; reports levels like the real one."""

    local = True
    NAME = b"\x01\x02" * 480
    db = -30.0
    near = False

    def __init__(self, word, sensitivity):
        self.word, self.fed, self.resets = word, [], 0
        self.spelling = SimpleNamespace(shown_en="HEH-fee", shown_ru="хеффи")
        self.thresholds = {"en": 0.12, "ru": 0.15}
        self._h = wake.Hearing()

    def feed(self, pcm):
        self.fed.append(pcm)
        self._h.seconds += len(pcm) / 2 / RATE
        self._h.peak_db = max(self._h.peak_db, self.db)
        if self.db > -55:
            self._h.open_s += len(pcm) / 2 / RATE
        if self.near:
            self._h.best["ru"] = wake.NEAR
        return Hit(self.word, "ru", 1.0, b"") if pcm == self.NAME else None

    def take_hearing(self):
        h, self._h = self._h, wake.Hearing()
        return h

    def reset(self):
        self.resets += 1


SPEECH = b"\x10\x00" * CHUNK


def start_test(**data):
    return json.dumps({"type": "wake.test.start", "data": {"words": ["Heffy"], **data}})


def results(ws):
    return [d for k, d in ws.kinds("wake.test.") if k == "wake.test.result"]


def test_the_name_heard_in_the_test(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch, NameDetector)
        await s.receive(start_test())
        assert ws.kinds("wake.test.") == [("wake.test.state", {"on": True, "word": "Heffy", "seconds": 10.0})]
        await s.receive(mic(SPEECH))
        await s.receive(mic(NameDetector.NAME))
        await settle()
        (r,) = results(ws)
        assert r == {"heard": True, "hint": "none", "message": "Heard you.", "level_db": -30}
        assert s.wake_test is None
        # Nothing was started, transcribed or kept.
        assert s.transcription is None and not s.audio and s.wake_request is None
        assert not [k for k, _ in ws.kinds() if k in ("wake.detected", "wake.ended")]

    asyncio.run(run())


def test_the_test_hears_a_near_miss_the_speech_model_confirms(monkeypatch):
    class Close(NameDetector):
        looks = 0

        def feed(self, pcm):
            super().feed(pcm)

        def near_miss(self):
            return SPEECH if len(self.fed) == 1 else None

        def settle(self, said):
            return Hit(self.word, "speech", 1.0, b"") if said else None

    async def transcribe(pcm, rate):
        assert SPEECH in pcm
        return "Effie."

    async def run():
        s, ws = await new_session(monkeypatch, Close)
        local = SimpleNamespace(is_local=lambda spec: True, ready=lambda spec: True)
        monkeypatch.setattr(wake_listen, "local_speech", local)
        monkeypatch.setattr(session_mod, "make_stt", lambda *a: SimpleNamespace(transcribe=transcribe))
        await s.receive(start_test())
        for _ in range(3):
            await s.receive(mic(SPEECH))
            await settle()
        (r,) = results(ws)
        assert r["heard"] is True and s.wake_test is None

    asyncio.run(run())


@pytest.mark.parametrize(
    ("db", "near", "sens", "hint"),
    [
        (-60.0, False, "normal", "quiet"),
        (-30.0, True, "normal", "close"),
        (-30.0, True, "high", "close_high"),
        (-30.0, False, "normal", "higher"),
        (-30.0, False, "high", "say"),
    ],
)
def test_the_test_gives_one_hint_when_it_did_not_hear(monkeypatch, db, near, sens, hint):
    class D(NameDetector):
        pass

    D.db, D.near = db, near

    async def run():
        s, ws = await new_session(monkeypatch, D)
        await s.receive(start_test(sensitivity=sens))
        for _ in range(int(wake_listen.TEST_S / 0.04) + 1):
            await s.receive(mic(SPEECH))
        await settle()
        (r,) = results(ws)
        assert r["heard"] is False and r["hint"] == hint and r["message"] == "Did not hear the name."
        assert r["hint_text"] == wake_listen.TEST_HINTS[hint]
        levels = [d for k, d in ws.kinds("wake.test.") if k == "wake.test.level"]
        assert levels and all(set(d) == {"db", "open"} for d in levels)

    monkeypatch.setattr(wake_listen, "_monotonic", iter(range(0, 10**6, 1)).__next__)
    asyncio.run(run())


def test_no_audio_ends_the_test_with_its_hint(monkeypatch):
    monkeypatch.setattr(wake_listen, "TEST_S", 0.01)
    monkeypatch.setattr(wake_listen, "TEST_WAIT_S", 0.01)

    async def run():
        s, ws = await new_session(monkeypatch, NameDetector)
        await s.receive(start_test())
        await asyncio.sleep(0.1)
        (r,) = results(ws)
        assert r["hint"] == "no_audio" and r["heard"] is False
        await s.receive(mic(SPEECH))
        assert not s.audio, "chunks still on their way are dropped, never kept for push to talk"
        await s.receive(json.dumps({"type": "wake.test.stop", "data": {}}))
        await s.receive(mic(SPEECH))
        assert bytes(s.audio) == SPEECH, "the microphone closed: push to talk again"

    asyncio.run(run())


def test_the_test_does_not_reach_wake_listening_and_it_starts_fresh_after(monkeypatch):
    made = []

    def factory(word, sens):
        made.append(NameDetector(word, sens))
        return made[-1]

    async def run():
        s, ws = await new_session(monkeypatch, factory)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        listening = s.wake
        await s.receive(start_test())
        test = made[-1]
        await s.receive(mic(NameDetector.NAME))
        await settle()
        assert listening.fed == [] and test.fed == [NameDetector.NAME]
        assert listening.resets == 1, "wake listening starts fresh"
        assert results(ws)[0]["heard"] is True
        assert not [k for k, _ in ws.kinds() if k == "wake.detected"]
        await s.receive(mic(SPEECH))
        assert listening.fed == [SPEECH], "then the stream is the name's again"

    asyncio.run(run())


def test_the_test_is_stopped_without_a_result_and_refused_during_live(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch, NameDetector)
        await s.receive(start_test())
        await s.receive(json.dumps({"type": "wake.test.stop", "data": {}}))
        assert s.wake_test is None and results(ws) == []
        s.live = object()
        await s.receive(start_test())
        assert ws.kinds("wake.test.")[-1] == (
            "wake.test.state",
            {"on": False, "error": "Stop Live before testing the name."},
        )
        s.live = None

    asyncio.run(run())


def test_the_test_needs_the_capability_and_a_valid_name(monkeypatch):
    async def run():
        s, _ = await new_session(monkeypatch, NameDetector, capabilities=())
        with pytest.raises(ValueError):
            await s.receive(start_test())
        s, ws = await new_session(monkeypatch, NameDetector)
        await s.receive(json.dumps({"type": "wake.test.start", "data": {"words": ["ok"]}}))
        ((kind, data),) = ws.kinds("wake.test.")
        assert kind == "wake.test.state" and data["on"] is False and "letters" in data["error"]

    asyncio.run(run())


def test_session_created_says_the_brain_can_test_the_name(monkeypatch):
    from heffy.config import Config
    from heffy.server.session import Session

    async def run():
        for caps, want in ((["wake"], True), ([], None)):
            ws = Recorder()
            s = Session(Config(provider="fake", decider="fake", stt="fake"), ws=ws)
            await s.create({"client": "test", "modes": ["dry-run"], "mode": "dry-run", "capabilities": caps})
            (created,) = [e["data"] for e in ws.events if e["type"] == "session.created"]
            assert created.get("wake_test") is want, created

    asyncio.run(run())


def test_the_log_shows_whether_audio_arrives_after_each_start(monkeypatch):
    # The app mutes the wake stream while Heffy speaks and says nothing about
    # it; these lines tell "no audio came" from "the gate never opened".
    lines = []
    monkeypatch.setattr(wake_listen, "log_wake", lines.append)
    now = [1000.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: now[0])

    class Quiet(NameDetector):
        db = -70.0  # the gate stays shut

    async def run():
        s, ws = await new_session(monkeypatch, Quiet)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await settle()
        for _ in range(int(wake_listen.DIAG_S / 0.04) + 2):
            now[0] += 0.04
            await s.receive(mic(SPEECH))
        first = [line for line in lines if line.startswith("first audio after the start: ")]
        assert len(first) == 1 and DIAG.match(first[0]) and "open 0.0 of" in first[0]
        # A shut gate after that: nothing more, however long.
        for _ in range(200):
            now[0] += 0.04
            await s.receive(mic(SPEECH))
        assert len(lines) == 1
        now[0] += 7.0  # muted for Heffy's voice, or stuck
        await s.receive(mic(SPEECH))
        assert lines[-1] == "no microphone audio for 7 s, now it comes again"
        # A new start says it again.
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await settle()
        for _ in range(int(wake_listen.DIAG_S / 0.04) + 2):
            now[0] += 0.04
            await s.receive(mic(SPEECH))
        assert len([line for line in lines if line.startswith("first audio")]) == 2
        for line in lines:
            assert DIAG.match(line) or line.startswith("no microphone audio for "), line

    asyncio.run(run())


def test_a_name_heard_while_cooling_down_is_logged_as_ignored(monkeypatch):
    lines = []
    monkeypatch.setattr(wake_listen, "log_wake", lines.append)

    async def run():
        s, ws = await new_session(monkeypatch, NameDetector)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await settle()
        s._wake_quiet_until = wake_listen._monotonic() + 60
        await s.receive(mic(NameDetector.NAME))
        await settle()
        assert "heard the name (ru model)" in lines
        assert "the name was heard while cooling down after one with no request: ignored" in lines
        assert s.wake_request is None and not [k for k, _ in ws.kinds() if k == "wake.detected"]

    asyncio.run(run())


def test_the_hints_and_the_page_agree_that_high_is_the_last_resort():
    """The bench found High adds almost nothing over Normal (REPORT-WAKE-HEAR),
    so no hint sends a person to High first, and the Sensitivity line on the
    page does not argue with the hints (merge 6)."""
    from pathlib import Path

    for code in ("close", "higher"):
        text = wake_listen.TEST_HINTS[code]
        assert "on its own" in text and "Only if that does not help, try the High sensitivity." in text, text
        assert text.index("on its own") < text.index("High"), text
    assert "slower" in wake_listen.TEST_HINTS["close"]
    js = (Path(__file__).resolve().parents[1] / "clients/windows-app/ui/app.js").read_text(encoding="utf-8")
    assert "row('Sensitivity', 'Normal is right for most rooms.'," in js
    assert "High adds little" not in js
