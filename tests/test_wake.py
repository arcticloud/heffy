"""Wake word: the name, the privacy before it, the request after it.

The session tests use a scripted detector (no models). The audio tests at the
end run the real detector on speech synthesized by Windows SAPI and are
skipped where SAPI or the wake word model is missing.
"""

import asyncio
import builtins
import hashlib
import io
import itertools
import json
import math
import os
import struct
import sys
import tarfile
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from types import SimpleNamespace

import httpx
import pytest

from heffy.audio import wake
from heffy.config import Config
from heffy.server import session as session_mod
from heffy.server import wake_listen
from heffy.server.session import HEADER, Session

RATE = 24000


# ------------------------------------------------------------------ the name
@pytest.mark.parametrize("word", ["Heffy", "Хеффи", "Hey Nova", "Jean-Luc", "  Heffy  "])
def test_a_name_is_3_to_20_latin_or_cyrillic_letters(word):
    assert wake.check_word(word) == " ".join(word.split())


@pytest.mark.parametrize("word", ["H", "Heffy2", "Heffyheffyheffyheffyx", "Хеffy", "-he", "", "hey!", 7, "Ъъ", "Hmm"])
def test_other_names_are_refused_with_a_reason(word):
    with pytest.raises(ValueError):
        wake.check_word(word)


@pytest.mark.parametrize("word", ["ok", "hi", "да", "Ну"])
def test_a_two_letter_name_is_refused(word):
    """S24 (GLM W3): two letters fire on ordinary speech."""
    with pytest.raises(ValueError, match="3 to 20 letters"):
        wake.check_word(word)


@pytest.mark.parametrize(
    "word", ["Okay", "hey", "Hello", "STOP", "Hey-you", "привет", "Слушай", "окей", "ещё", "вот это"]
)
def test_an_everyday_word_is_refused_as_the_name(word):
    """S24 (GLM W3): a word said all the time would wake Heffy all the time."""
    with pytest.raises(ValueError, match="everyday"):
        wake.check_word(word)


@pytest.mark.parametrize("word", ["Hey Heffy", "Okay Nova", "Привет Хеффи", "Nyx", "Jarvis"])
def test_a_name_with_one_rarer_word_is_kept(word):
    assert wake.check_word(word) == word


def test_the_app_and_the_panel_refuse_the_same_names_as_the_brain():
    """S24: contracts.rs and app.js carry the brain's list of everyday words and its minimum."""
    import re

    root = Path(__file__).resolve().parents[1] / "clients" / "windows-app"

    def words(text, name):
        body = re.search(name + r"\b[^=]*=(.*?);", text, re.S).group(1)
        quoted = re.findall(r"(?:'|\")((?:[^'\"\\]|\\.)*)(?:'|\")", body)
        return {re.sub(r"\\u\{?([0-9A-Fa-f]{4})\}?", lambda m: chr(int(m.group(1), 16)), q) for q in quoted}

    rs = (root / "src" / "contracts.rs").read_text(encoding="utf-8")
    js = (root / "ui" / "app.js").read_text(encoding="utf-8")
    assert words(rs, "WAKE_COMMON") == set(wake.COMMON_WORDS)
    assert words(js, "WAKE_COMMON") == set(wake.COMMON_WORDS)
    assert f"{wake.MIN_LETTERS}..={wake.MAX_LETTERS}" in rs
    assert f"letters < {wake.MIN_LETTERS} || letters > {wake.MAX_LETTERS}" in js


@pytest.mark.parametrize("word", ["Ъъъ", "Hmm", "Brr-zzt"])
def test_a_name_without_a_vowel_cannot_be_heard(word):
    """S24: refused with the same reason the app gives."""
    with pytest.raises(ValueError, match="vowel"):
        wake.check_word(word)


def test_heffy_is_spelled_for_both_models(monkeypatch, tmp_path):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path))  # no dictionary: letter rules
    s = wake.spell("Heffy")
    assert s.en[0] == "HH EH1 F IY0"
    assert s.shown_en == "HEH-fee"
    assert s.ru[0] == "хеффи" and "хиффи" in s.ru and "хефи" in s.ru
    assert wake.spell("Хеффи").en[0] == "HH EH1 F IY0"


def test_the_dictionary_comes_first_for_a_real_word(monkeypatch, tmp_path):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path))
    folder = wake.model_dir("en")
    folder.mkdir(parents=True)
    (folder / "en.phone").write_text("ALEX AE1 L AH0 K S\nALEXA AH0 L EH1 K S AH0\n", encoding="utf-8")
    assert wake.spell("Alexa").en[0] == "AH0 L EH1 K S AH0"


def test_sentencepiece_segmentation_prefers_the_best_pieces():
    pieces = {"▁х": -1.0, "е": -2.0, "ф": -2.0, "фи": -1.5, "и": -2.0, "▁": -5.0, "х": -4.0}
    assert wake.segment("хеффи", pieces, 1) == ["▁х е ф фи"]
    assert wake.segment("хq", pieces) == []


def test_sentencepiece_model_is_read_without_the_package(tmp_path):
    def field(num, wt, payload):
        return bytes([num << 3 | wt]) + payload

    def piece(text, score, kind=1):
        body = field(1, 2, bytes([len(text.encode())]) + text.encode()) + field(2, 5, struct.pack("<f", score))
        body += field(3, 0, bytes([kind]))
        return field(1, 2, bytes([len(body)]) + body)

    path = tmp_path / "bpe.model"
    path.write_bytes(piece("▁х", -1.5) + piece("<unk>", 0.0, 2) + piece("фи", -2.0))
    assert wake.load_pieces(path) == {"▁х": -1.5, "фи": -2.0}


@pytest.mark.parametrize(
    ("text", "want"),
    [
        ("Heffy, open the browser.", "open the browser."),
        ("Hey Heffy scroll down", "scroll down"),
        ("Хеффи, открой браузер", "открой браузер"),
        ("Hefi open mail", "open mail"),
        ("open the browser", "open the browser"),
        ("stop", "stop"),
    ],
)
def test_the_name_is_taken_off_the_request(text, want):
    assert wake.strip_name(text, "Heffy") == want


# ------------------------------------------------------------------ session (scripted detector)
@dataclass
class Hit:
    word: str
    model: str
    at: float
    prefix: bytes
    since: bytes = b""


class ScriptedDetector:
    """Hears the name when a chunk is exactly NAME. Records what it was fed."""

    local = True
    NAME = b"\x01\x02" * 480

    def __init__(self, word, sensitivity):
        self.word, self.fed, self.resets = word, [], 0
        self.spelling = SimpleNamespace(shown_en="HEH-fee", shown_ru="хеффи")

    def feed(self, pcm):
        self.fed.append(pcm)
        return Hit(self.word, "en", 1.0, b"\x00\x00" * 240) if pcm == self.NAME else None

    def reset(self):
        self.resets += 1


def chunk(level, ms=20):
    n = RATE * ms // 1000
    return b"".join(struct.pack("<h", int(level * math.sin(i / 3))) for i in range(n))


SPEECH = chunk(8000)
QUIET = b"\x00\x00" * (RATE // 50)
END = wake_listen.REQUEST_HANGOVER_MS // 20 + 15  # chunks of silence that surely end a request


class Recorder:
    def __init__(self):
        self.events = []

    async def send(self, raw):
        if isinstance(raw, str):
            self.events.append(json.loads(raw))

    def kinds(self, prefix="wake."):
        return [(e["type"], e["data"]) for e in self.events if e["type"].startswith(prefix)]


async def new_session(monkeypatch, detector=ScriptedDetector, capabilities=("wake",)):
    ws = Recorder()
    s = Session(Config(provider="fake", decider="fake", stt="fake"), ws=ws)
    monkeypatch.setattr(s, "wake_factory", detector)
    s.capabilities = set(capabilities)
    return s, ws


SEQ = itertools.count(1)


def mic(pcm, ts=0.5):
    return HEADER.pack(2, ts, next(SEQ)) + pcm


async def settle():
    for _ in range(5):
        await asyncio.sleep(0)


def test_wake_start_needs_the_capability(monkeypatch):
    async def run():
        s, _ = await new_session(monkeypatch, capabilities=())
        with pytest.raises(ValueError):
            await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))

    asyncio.run(run())


def test_session_created_says_the_brain_listens_for_a_name_only_when_asked(monkeypatch):
    """S20: the brain advertises wake in session.created to a client that
    advertised it; a client opens its microphone for the name only then."""

    async def run():
        for caps, want in ((["wake"], True), ([], None)):
            ws = Recorder()
            s = Session(Config(provider="fake", decider="fake", stt="fake"), ws=ws)
            await s.create({"client": "test", "modes": ["dry-run"], "mode": "dry-run", "capabilities": caps})
            (created,) = [e["data"] for e in ws.events if e["type"] == "session.created"]
            assert created.get("wake") is want, created

    asyncio.run(run())


def test_a_detector_that_is_not_local_is_refused(monkeypatch):
    class Remote(ScriptedDetector):
        local = False

    async def run():
        s, ws = await new_session(monkeypatch, Remote)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        assert s.wake is None
        ((kind, data),) = ws.kinds()
        assert kind == "wake.state" and data["on"] is False and "this computer" in data["error"]
        # Until wake.stop the microphone stream is dropped, not kept for push to talk.
        await s.receive(mic(SPEECH))
        assert not s.audio and s.transcription is None
        await s.receive(json.dumps({"type": "wake.stop", "data": {}}))
        await s.receive(mic(SPEECH))
        assert bytes(s.audio) == SPEECH

    asyncio.run(run())


def test_a_bad_name_or_missing_model_answers_off_with_the_reason(monkeypatch):
    def missing(word, sensitivity):
        raise wake.WakeError("The wake word model is not downloaded.")

    async def run():
        s, ws = await new_session(monkeypatch)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["H2"]}}))
        monkeypatch.setattr(s, "wake_factory", missing)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        assert [d["on"] for _, d in ws.kinds()] == [False, False]
        assert "letters" in ws.kinds()[0][1]["error"] and "not downloaded" in ws.kinds()[1][1]["error"]

    asyncio.run(run())


def test_before_the_name_audio_reaches_only_the_detector(monkeypatch):
    """No speech-to-text, no file written, nothing kept in the session."""

    def no_stt(*_a, **_k):
        raise AssertionError("speech-to-text before the wake word")

    real_open = builtins.open

    def guarded_open(file, mode="r", *a, **k):
        if any(c in mode for c in "wax+"):
            raise AssertionError(f"wrote {file} before the wake word")
        return real_open(file, mode, *a, **k)

    async def run():
        s, ws = await new_session(monkeypatch)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"], "sensitivity": "high"}}))
        assert ws.kinds() == [("wake.state", {"on": True, "word": "Heffy", "heard_as": ["HEH-fee", "хеффи"]})]
        monkeypatch.setattr(session_mod, "make_stt", no_stt)
        monkeypatch.setattr(builtins, "open", guarded_open)
        monkeypatch.setattr(os, "open", lambda *a, **k: (_ for _ in ()).throw(AssertionError("os.open")))
        for _ in range(200):  # 4 s of someone talking, no name
            await s.receive(mic(SPEECH))
        await settle()
        assert len(s.wake.fed) == 200 and not s.audio and s.transcription is None
        assert ws.kinds() == [("wake.state", {"on": True, "word": "Heffy", "heard_as": ["HEH-fee", "хеффи"]})]

    asyncio.run(run())


def run_request(monkeypatch, said, after):
    """Say the name, then `after` chunks; return (events, transcribed pcm, started texts, stops)."""
    heard, started, stops = [], [], []

    async def transcribe(pcm, rate):
        heard.append(pcm)
        return said

    async def run():
        s, ws = await new_session(monkeypatch)
        monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))

        async def start(text, **kw):
            started.append(text)

        async def stop(notify=True):
            stops.append(notify)

        monkeypatch.setattr(s, "start", start)
        monkeypatch.setattr(s, "stop", stop)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        for c in after:
            await s.receive(mic(c))
        await settle()
        # The app's report after wake.ended: nothing was playing (S17), so
        # the request starts hands-free (test_wake_origin.py has the rest).
        await s.receive(json.dumps({"type": "wake.sound", "data": {"sound": "silent"}}))
        if s.transcription:
            await s.transcription
        # Listening for the name again, with a fresh detector state.
        assert s.wake is not None and s.wake_request is None and s.wake.resets == 1
        return ws.kinds()

    events = asyncio.run(run())
    return events, heard, started, stops


def test_the_request_after_the_name_becomes_a_task(monkeypatch):
    events, heard, started, stops = run_request(monkeypatch, "Heffy, open the browser.", [SPEECH] * 50 + [QUIET] * END)
    kinds = [k for k, _ in events]
    assert kinds == ["wake.state", "wake.detected", "wake.ended"]
    assert events[1][1]["word"] == "Heffy" and events[2][1] == {"heard": True}
    assert started == ["open the browser."] and not stops
    # The words said right after the name (the detector's prefix) lead the request.
    assert heard[0].startswith(b"\x00\x00" * 240) and len(heard[0]) >= len(SPEECH) * 50


def test_heffy_stop_stops_the_task(monkeypatch):
    _, _, started, stops = run_request(monkeypatch, "Heffy, stop.", [SPEECH] * 20 + [QUIET] * END)
    assert stops == [True] and not started


def test_the_name_alone_then_a_pause_then_the_request(monkeypatch):
    events, heard, started, _ = run_request(
        monkeypatch, "Open the calculator", [QUIET] * 100 + [SPEECH] * 40 + [QUIET] * END
    )
    assert started == ["Open the calculator"]
    # Speech that did not run on from the name: the prefix is not kept.
    assert not heard[0].startswith(b"\x00\x00" * 240 + SPEECH[:4])


def test_the_name_and_nothing_after_it_transcribes_nothing(monkeypatch):
    events, heard, started, _ = run_request(monkeypatch, "unused", [QUIET] * (int(wake_listen.WAIT_S * 50) + 5))
    assert events[-1] == ("wake.ended", {"heard": False}) and not heard and not started


def test_a_trigger_with_nothing_after_it_cools_down(monkeypatch):
    """S22: the name heard with nothing said after it (a sound-alike in a
    video): the next detections are ignored for a while, longer each time in
    a row, and nothing reaches speech-to-text; a real request resets it."""
    now = [100.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: now[0])
    cool = wake_listen.COOLDOWN_S

    async def run():
        s, ws = await new_session(monkeypatch)
        monkeypatch.setattr(session_mod, "make_stt", lambda *_: (_ for _ in ()).throw(AssertionError("stt")))
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))

        async def name_then_nothing():
            await s.receive(mic(ScriptedDetector.NAME))
            for _ in range(int(wake_listen.WAIT_S * 50) + 5):
                await s.receive(mic(QUIET))
            await settle()

        def detections():
            return sum(1 for k, _ in ws.kinds() if k == "wake.detected")

        await name_then_nothing()
        assert ws.kinds()[-1] == ("wake.ended", {"heard": False}) and detections() == 1
        await s.receive(mic(ScriptedDetector.NAME))
        await settle()
        assert detections() == 1 and s.wake_request is None, "cooling down"
        now[0] += cool[0] + 0.1
        await name_then_nothing()
        assert detections() == 2
        now[0] += cool[0] + 0.1
        await s.receive(mic(ScriptedDetector.NAME))
        await settle()
        assert detections() == 2, "the second empty one in a row cools down longer"
        now[0] += cool[1]
        await s.receive(mic(ScriptedDetector.NAME))
        await settle()
        assert detections() == 3 and s.wake_request is not None
        assert s.transcription is None

    asyncio.run(run())


def test_a_long_request_is_cut_at_its_cap(monkeypatch):
    """B4: the cap is 30 s (the person may pause mid-request, and a filler
    opens the recording again)."""
    events, heard, started, _ = run_request(monkeypatch, "scroll down", [SPEECH] * (31 * 50))
    assert events[-1] == ("wake.ended", {"heard": True})
    assert len(heard[0]) <= (wake_listen.MAX_REQUEST_S + 0.6) * RATE * 2


def _db_tone(db, seconds):
    amp = 32768 * 10 ** (db / 20) * math.sqrt(2)
    n = int(seconds * RATE)
    return b"".join(struct.pack("<h", int(amp * math.sin(i * 0.3))) for i in range(n))


def _feed_vad(vad, pcm, ms=20):
    step = RATE * ms // 1000 * 2
    return [e for i in range(0, len(pcm), step) for e in vad.feed(pcm[i : i + step])]


def test_the_request_waits_through_a_natural_pause():
    """Quiet speech, a 2.5 s pause, more quiet speech: one request, not two."""
    assert wake_listen.REQUEST_HANGOVER_MS == 3500
    vad = wake_listen.WakeRequest("heffy", b"").vad
    part = _db_tone(-35, 0.6)
    events = _feed_vad(vad, part + _db_tone(-60, 2.5) + part + _db_tone(-60, 4.0))
    ends = [e for e in events if e.kind == "end"]
    assert len(ends) == 1
    assert len(ends[0].pcm) >= 2 * len(part) + int(2.5 * RATE) * 2


def test_the_request_vad_hears_quiet_syllables_over_the_noise_floor():
    vad = wake_listen.WakeRequest("heffy", b"").vad
    assert vad.margin_db == wake_listen.REQUEST_MARGIN_DB == 8.0
    vad.noise_db = -50.0
    events = _feed_vad(vad, _db_tone(-41, 0.4))
    assert [e.kind for e in events if e.kind == "start"] == ["start"]


def test_wake_stop_drops_an_unfinished_request(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        await s.receive(mic(SPEECH))
        await s.receive(json.dumps({"type": "wake.stop", "data": {}}))
        await settle()
        assert s.wake is None and s.wake_request is None and not s.audio and s.transcription is None
        assert [k for k, _ in ws.kinds()][-2:] == ["wake.ended", "wake.state"]
        # Push to talk works as before.
        await s.receive(mic(SPEECH))
        assert bytes(s.audio) == SPEECH

    asyncio.run(run())


def test_esc_twice_drops_a_request_being_said(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        await s.receive(mic(SPEECH))
        await s.receive(json.dumps({"type": "computer.input.nack", "data": {"scope": "escape", "cmd_ids": []}}))
        await settle()
        assert s.wake is not None and s.wake_request is None and not s.audio
        assert ("wake.ended", {"heard": False}) in ws.kinds()
        await s.close()

    asyncio.run(run())


# ------------------------------------------------------------------ installer
def test_install_checks_every_file_and_takes_only_listed_archive_members(monkeypatch, tmp_path):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path / "models"))
    files = {"encoder.onnx": b"enc", "decoder.onnx": b"dec", "joiner.onnx": b"join", "tokens.txt": b"a 0\n"}

    def sha(b):
        return hashlib.sha256(b).hexdigest()

    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:bz2") as tar:
        for name, data in {**{f"m/{k}": v for k, v in files.items()}, "../evil.txt": b"x"}.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    archive = buf.getvalue()
    model = wake.WakeModel(
        "fake-en",
        {k: (f"m/{k}", len(v), sha(v)) for k, v in files.items()},
        "encoder.onnx",
        "decoder.onnx",
        "joiner.onnx",
        archive=("https://example.test/a.tar.bz2", len(archive), sha(archive)),
    )
    ru = wake.WakeModel(
        "fake-ru",
        {k: (k, len(v), sha(v)) for k, v in files.items()},
        "encoder.onnx",
        "decoder.onnx",
        "joiner.onnx",
        repo="r/x",
        revision="abc",
    )
    monkeypatch.setattr(wake, "MODELS", {"en": model, "ru": ru})
    monkeypatch.setattr(wake, "DOWNLOAD_BYTES", len(archive) + sum(map(len, files.values())))
    seen = []

    def handler(request):
        seen.append(str(request.url))
        if request.url.path.endswith(".tar.bz2"):
            return httpx.Response(200, content=archive)
        return httpx.Response(200, content=files[request.url.path.rsplit("/", 1)[1]])

    with httpx.Client(transport=httpx.MockTransport(handler)) as http:
        wake.install(http=http)
    assert wake.installed()
    assert sorted(p.name for p in wake.model_dir("en").iterdir()) == sorted(files)
    assert not (tmp_path / "models" / "evil.txt").exists() and not (tmp_path / "evil.txt").exists()
    assert "https://huggingface.co/r/x/resolve/abc/tokens.txt" in seen
    # A file that does not match its hash is never saved under its name.
    wake.remove()
    files["tokens.txt"] = b"changed"
    with httpx.Client(transport=httpx.MockTransport(handler)) as http, pytest.raises(wake.WakeError):
        wake.install(http=http)
    assert not wake.installed()


def test_the_model_download_takes_its_connection_from_net(monkeypatch, tmp_path):
    """S7a after the merge: the wake model download is a connection like
    the providers' (no proxy or roots from the environment, no key log)."""
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path / "models"))
    monkeypatch.setenv("HTTPS_PROXY", "http://127.0.0.1:9")
    made = []

    def handler(request):
        return httpx.Response(503)

    def sync_client(url="", **kw):
        made.append((url, kw.get("follow_redirects")))
        return httpx.Client(transport=httpx.MockTransport(handler))

    monkeypatch.setattr(wake.net, "sync_client", sync_client)
    with pytest.raises(wake.WakeError):
        wake.install()
    assert made == [("https://huggingface.co", True)]


# ------------------------------------------------------------------ S23: models and detector robustness
def fake_models(monkeypatch, tmp_path, files):
    """Both models as files on disk (no download), pinned to `files`' hashes."""
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path / "models"))
    pins = {k: (k, len(v), hashlib.sha256(v).hexdigest()) for k, v in files.items()}
    models = {
        key: wake.WakeModel(
            f"fake-{key}", dict(pins), "encoder.onnx", "decoder.onnx", "joiner.onnx", repo="r/x", revision="a"
        )
        for key in ("en", "ru")
    }
    monkeypatch.setattr(wake, "MODELS", models)
    for key in models:
        folder = wake.model_dir(key)
        folder.mkdir(parents=True)
        for name, data in files.items():
            (folder / name).write_bytes(data)
    return models


def test_model_files_are_hashed_before_the_first_load_in_each_run(monkeypatch, tmp_path):
    files = {"encoder.onnx": b"enc", "decoder.onnx": b"dec", "joiner.onnx": b"join", "tokens.txt": b"a 0\n"}
    fake_models(monkeypatch, tmp_path, files)
    wake.verify()
    # Same size, other bytes (a swapped or damaged file): sizes alone pass.
    (wake.model_dir("ru") / "decoder.onnx").write_bytes(b"DEC")
    assert wake.installed() and not wake.intact("ru")
    with pytest.raises(wake.WakeError, match="download"):
        wake.verify()
    # The detector checks before it reads anything (the dictionary, the models).
    monkeypatch.setattr(wake, "spell", lambda *_: pytest.fail("read before the check"))
    pytest.importorskip("numpy")
    with pytest.raises(wake.WakeError, match="download"):
        wake.WakeDetector("Heffy")
    # Install downloads a file whose hash does not match, not only a missing one.
    seen = []

    def handler(request):
        seen.append(request.url.path)
        return httpx.Response(200, content=files[request.url.path.rsplit("/", 1)[1]])

    with httpx.Client(transport=httpx.MockTransport(handler)) as http:
        wake.install(http=http)
    assert wake.intact("ru") and any(p.endswith("decoder.onnx") for p in seen)


def test_each_detector_rechecks_files_even_after_partial_initialization(monkeypatch, tmp_path):
    fake_models(monkeypatch, tmp_path, {"en.phone": b"NOVA N OW1 V AH0\n"})
    wake.verify()
    (wake.model_dir("en") / "en.phone").write_bytes(b"NOVA N OW1 V AH1\n")
    monkeypatch.setattr(wake, "spell", lambda *_: pytest.fail("dictionary read before verification"))
    with pytest.raises(wake.WakeError, match="download"):
        wake.WakeDetector("Nova")


def test_native_spotter_gets_only_an_empty_temporary_keyword_file(monkeypatch, tmp_path):
    files = {"encoder.onnx": b"e", "decoder.onnx": b"d", "joiner.onnx": b"j", "tokens.txt": b"a 0\n"}
    fake_models(monkeypatch, tmp_path, files)
    (wake.model_dir("en") / "keywords.txt").write_bytes(b"old contents")
    monkeypatch.setattr(wake, "_spotters", {})

    def load(**kwargs):
        path = Path(kwargs["keywords_file"])
        assert path.read_bytes() == b""
        return path

    monkeypatch.setitem(sys.modules, "sherpa_onnx", SimpleNamespace(KeywordSpotter=load))
    assert not wake._spotter("en").exists()


def test_the_ru_spotter_searches_more_paths_than_en(monkeypatch, tmp_path):
    """ru listens to many more keyword lines than en (each spelling is
    segmented into several piece lines), so its spotter searches 8 active
    paths; en keeps its lean 4."""
    fake_models(
        monkeypatch, tmp_path, {"encoder.onnx": b"e", "decoder.onnx": b"d", "joiner.onnx": b"j", "tokens.txt": b"a 0\n"}
    )
    monkeypatch.setattr(wake, "_spotters", {})
    seen = {}

    def load(**kwargs):
        seen[kwargs["encoder"]] = kwargs["max_active_paths"]
        return object()

    monkeypatch.setitem(sys.modules, "sherpa_onnx", SimpleNamespace(KeywordSpotter=load))
    wake._spotter("en")
    wake._spotter("ru")
    assert seen == {
        str(wake.model_dir("en") / "encoder.onnx"): 4,
        str(wake.model_dir("ru") / "encoder.onnx"): 8,
    }


def test_dictionary_lines_are_checked_before_the_keyword_string(monkeypatch, tmp_path):
    files = {"en.phone": b"HEFFY HH EH1 F IY0 :9 #0 @X\nNOVA N OW1 V AH0\n"}
    fake_models(monkeypatch, tmp_path, files)
    assert wake._lexicon("Heffy") is None, "a line that is not ARPAbet phones is not used"
    assert wake._lexicon("Nova") == "N OW1 V AH0"
    # Whatever the source, a keyword line with sherpa-onnx's separators is dropped.
    monkeypatch.setitem(wake._pieces, "ru", {})
    bad = wake.Spelling("Heffy", ("HH EH1 F IY0", "HH :9 #0 @X/EH1"), (), "HEH-fee", "")
    lines = wake.keywords(bad, "normal")
    assert lines["en"].count("@W") == 1 and ":9" not in lines["en"]


class Broken(ScriptedDetector):
    def feed(self, pcm):
        raise RuntimeError("onnx went away")


def test_a_detector_that_fails_turns_listening_off_with_the_reason(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch, Broken)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(SPEECH))  # the session lives on
        await settle()
        kind, data = ws.kinds()[-1]
        assert kind == "wake.state" and data["on"] is False and "RuntimeError" in data["error"]
        assert s.wake is None
        await s.receive(mic(SPEECH))
        assert not s.audio, "dropped until wake.stop, never kept as push to talk"

        def explodes(word, sensitivity):
            raise RuntimeError("cannot load")

        s2, ws2 = await new_session(monkeypatch, explodes)
        await s2.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        ((kind, data),) = ws2.kinds()
        assert kind == "wake.state" and data["on"] is False and "RuntimeError" in data["error"]

    asyncio.run(run())


def test_the_detector_runs_off_the_event_loop_and_its_input_is_bounded(monkeypatch):
    import threading

    threads = []

    class Where(ScriptedDetector):
        def feed(self, pcm):
            threads.append(threading.get_ident())
            return super().feed(pcm)

    monkeypatch.setattr(wake_listen, "_monotonic", lambda: 500.0)  # no time passes

    async def run():
        s, _ = await new_session(monkeypatch, Where)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(b"\x00\x00" * (RATE * 2)))  # one chunk of 2 s: too big
        assert not s.wake.fed
        for _ in range(500):  # 10 s of audio at once
            await s.receive(mic(SPEECH))
        fed = sum(map(len, s.wake.fed)) / 2 / RATE
        assert 4.0 <= fed <= wake_listen.WAKE_BURST_S * wake_listen.WAKE_RATE + 0.05, fed
        assert threads and threading.get_ident() not in threads

    asyncio.run(run())


@pytest.mark.parametrize("phase", ["stop", "cooldown", "finished"])
def test_detector_reset_is_guarded_on_a_worker(monkeypatch, phase):
    import threading

    threads = []

    class ResetFails(ScriptedDetector):
        def reset(self):
            threads.append(threading.get_ident())
            raise RuntimeError("reset failed")

    async def run():
        s, ws = await new_session(monkeypatch, ResetFails)
        await s.wake_start({"words": ["Heffy"]})
        if phase == "cooldown":
            s._wake_quiet_until = float("inf")
        await s.receive(mic(ScriptedDetector.NAME))
        if phase == "stop":
            await s.stop()
            assert not s.stopping and ("wake.ended", {"heard": False}) in ws.kinds()
        elif phase == "finished":
            for _ in range(int(wake_listen.WAIT_S * 50) + 1):
                await s.receive(mic(QUIET))
        assert threads and threading.get_ident() not in threads
        assert s.wake is None and s.wake_request is None
        assert any(k == "wake.state" and not d["on"] and "RuntimeError" in d["error"] for k, d in ws.kinds())
        await s.receive(mic(QUIET))
        assert not s.audio and s.transcription is None

    asyncio.run(run())


def test_detector_budget_stays_bounded_after_idle(monkeypatch):
    now = [0.0]
    monkeypatch.setattr(wake_listen, "_monotonic", lambda: now[0])

    async def run():
        s, _ = await new_session(monkeypatch)
        await s.wake_start({"words": ["Heffy"]})
        now[0] += 3600
        chunk = b"\0" * wake_listen.MAX_WAKE_CHUNK
        for _ in range(10):
            await s.receive(mic(chunk))
        assert 4 <= len(s.wake.fed) <= wake_listen.WAKE_BURST_S * wake_listen.WAKE_RATE
        now[0] += 1
        n = len(s.wake.fed)
        await s.receive(mic(chunk))
        assert len(s.wake.fed) == n + 1

    asyncio.run(run())


def test_a_new_start_while_a_request_is_said_ends_it(monkeypatch):
    """GLM W5: a live name or sensitivity change drops the request being
    said, and says so, so the app does not stay in "heard"."""

    async def run():
        s, ws = await new_session(monkeypatch)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        await s.receive(mic(SPEECH))
        await settle()
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"], "sensitivity": "high"}}))
        await settle()
        kinds = ws.kinds()
        assert kinds[-2:] == [
            ("wake.ended", {"heard": False}),
            ("wake.state", {"on": True, "word": "Heffy", "heard_as": ["HEH-fee", "хеффи"]}),
        ]
        assert s.wake_request is None and not s.audio and s.transcription is None

    asyncio.run(run())


# ------------------------------------------------------------------ real audio (Windows SAPI, model downloaded)
def sapi_wav(text, voice, rate=0):
    """PCM16 24 kHz mono spoken by a SAPI voice, or skip."""
    if sys.platform != "win32":
        pytest.skip("SAPI voices are Windows only")
    try:
        import pythoncom  # noqa: F401
        import win32com.client
    except ImportError:
        pytest.skip("pywin32 COM is not installed")
    cat = win32com.client.Dispatch("SAPI.SpObjectTokenCategory")
    cat.SetId(r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech_OneCore\Voices", False)
    toks = cat.EnumerateTokens()
    token = next((toks.Item(i) for i in range(toks.Count) if voice in toks.Item(i).GetAttribute("Name")), None)
    if token is None:
        pytest.skip(f"SAPI voice {voice} is not installed")
    stream = win32com.client.Dispatch("SAPI.SpMemoryStream")
    fmt = win32com.client.Dispatch("SAPI.SpAudioFormat")
    fmt.Type = 22  # SAFT24kHz16BitMono
    stream.Format = fmt
    v = win32com.client.Dispatch("SAPI.SpVoice")
    v.Voice, v.Rate, v.AudioOutputStream = token, rate, stream
    v.Speak(text, 0)
    return bytes(stream.GetData())


def detector_or_skip(sensitivity="normal"):
    if why := wake.problem():
        pytest.skip(why)
    return wake.WakeDetector("Heffy", sensitivity)


def feed_all(det, pcm):
    pcm = b"\x00\x00" * RATE + pcm + b"\x00\x00" * RATE
    return [h for i in range(0, len(pcm), 960) if (h := det.feed(pcm[i : i + 960]))]


@pytest.mark.parametrize(
    ("text", "voice"),
    [
        # OneCore David's "Heffy" is missed at every setting (audio/wake.py).
        ("Heffy, open the browser.", "Mark"),
        ("Heffy, scroll down.", "Zira"),
        ("Heffy, scroll down.", "Mark"),
        ("Хеффи, открой браузер.", "Pavel"),
    ],
)
def test_the_real_detector_hears_the_name(text, voice):
    det = detector_or_skip("normal" if voice != "Pavel" else "high")
    hits = feed_all(det, sapi_wav(text, voice))
    assert len(hits) == 1, text
    assert len(det.ring) <= wake.RING_S * RATE * 2


@pytest.mark.parametrize(
    ("text", "voice"),
    [
        ("Please open the browser and scroll down to the bottom of the page.", "David"),
        ("The weather forecast calls for showers and a chance of thunder.", "Zira"),
        ("Прокрути страницу вниз и найди адрес магазина.", "Irina"),
        ("Спасибо за просмотр, ставьте лайки и подписывайтесь на канал.", "Pavel"),
    ],
)
def test_the_real_detector_ignores_other_speech(text, voice):
    det = detector_or_skip("normal")
    assert feed_all(det, sapi_wav(text, voice)) == []


@pytest.mark.parametrize(
    "said,left",
    [
        ("Ифи, открой Microsoft Edge.", "открой Microsoft Edge."),  # Parakeet v3, measured
        ("Ифи открой Edge", "открой Edge"),
        ("Эфи, открой Edge", "открой Edge"),
        ("Хэви, открой Edge", "открой Edge"),
        ("Happy, open Edge", "open Edge"),
        ("Effie open Edge", "open Edge"),
        ("Шифи, открой Edge", "открой Edge"),
        ("Чехи, открой Edge", "открой Edge"),
        ("Хехи. Открой Edge", "Открой Edge"),
        ("Jeffy, open Edge", "open Edge"),
        ("Хэ, прокрути вниз", "прокрути вниз"),  # the recording began inside the name
        ("Hef. Scroll down", "Scroll down"),
        ("Хэ.", ""),
    ],
)
def test_a_misheard_name_is_still_the_name(said, left):
    from heffy.audio.wake import strip_name

    assert strip_name(said, "Heffy") == left


@pytest.mark.parametrize(
    "said",
    [
        "Heavy metal songs",
        "Happy new year card",
        "Если, открой Edge",
        "Или, открой",
        "кофе купи",
        "UFO videos",
        "He said so",
        "Чехи играют в хоккей",
        "Эй, открой Edge",
        "Да, открой Edge",
        "Нет, открой Edge",
        "Софи, открой Edge",
        "Шеф, открой Edge",
    ],
)
def test_ordinary_first_words_are_not_the_name(said):
    from heffy.audio.wake import strip_name

    assert strip_name(said, "Heffy") == said


@pytest.mark.parametrize(
    ("said", "piece"),
    [("He", True), ("Hy", True), ("Hef", True), ("Хэ", True), ("Ха", True)]
    + [(said, False) for said in ("Не", "Her", "Help", "How", "If", "I", "Open", "Хочу", "Э")],
)
def test_the_first_sounds_of_the_name_alone(said, piece):
    from heffy.audio.wake import name_piece

    assert name_piece(said, "Heffy") is piece


def test_the_models_of_a_name_load_side_by_side(monkeypatch, tmp_path):
    """One after the other they took half a minute on a busy computer, and the app stopped waiting."""
    fake_models(monkeypatch, tmp_path, {"en.phone": b"NOVA N OW1 V AH0\n"})
    monkeypatch.setattr(wake, "keywords", lambda *_, **__: {"en": "a", "ru": "b"})
    both = threading.Barrier(2, timeout=10)  # broken when the second model waits for the first
    pretend = {k: SimpleNamespace(create_stream=lambda line: line) for k in ("en", "ru")}
    monkeypatch.setattr(wake, "_spotter", lambda key: (both.wait(), pretend[key])[1])
    detector = wake.WakeDetector("Nova")
    assert detector.models == {"en": (pretend["en"], "a"), "ru": (pretend["ru"], "b")}


def test_what_waits_for_the_first_detector_goes_on_after_it(monkeypatch):
    monkeypatch.setattr(wake, "_asked", threading.Event())
    monkeypatch.setattr(wake, "_settled", threading.Event())
    done = []

    def wait():
        wake.first_detector(ask_s=10, load_s=10)
        done.append(True)

    waiting = threading.Thread(target=wait, daemon=True)
    with pytest.raises(wake.WakeError), wake.making():
        waiting.start()
        time.sleep(0.05)
        assert not done
        raise wake.WakeError("no model")
    waiting.join(10)
    assert done  # also when no detector could be made


def test_nothing_waits_long_for_a_detector_nobody_asks_for(monkeypatch):
    monkeypatch.setattr(wake, "_asked", threading.Event())
    started = time.monotonic()
    wake.first_detector(ask_s=0.05, load_s=60)
    assert time.monotonic() - started < 10
