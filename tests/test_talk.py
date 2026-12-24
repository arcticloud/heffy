"""The open conversation (server/talk.py): the name once, then talk.

No microphone, no model, no OS input and no real waiting: a scripted detector,
a speaker whose audio carries the number of each word, a speech-to-text that
reads those numbers back (so a partial of half a sentence says half of it),
and a clock that moves with the audio.
"""

import asyncio
import json
import math
import struct
from types import SimpleNamespace

import pytest

from heffy import instant
from heffy.audio.partials import partial_ticker as _partial_ticker
from heffy.server import session as session_mod
from heffy.server import talk as talk_mod
from heffy.server import wake_listen
from heffy.server.session import Session
from heffy.server.talk import request_like
from test_early_act_talk import FakeBrain
from test_wake import Hit, ScriptedDetector, mic, new_session

RATE = 24000
CHUNK = RATE // 50  # samples in 20 ms
CAPS = ("wake", "wake.talk", "open", "open.launch", "open.launch.direct", "voice.mode")
STATE_CAPS = (*CAPS, "wake.talk.state")
LOUD = 8000


class Voice:
    """Turns words into audio and that audio back into the words."""

    name = "fake:voice"

    def __init__(self):
        self.said = [""]  # word number -> the word; numbers are never reused
        self.calls = 0
        self.fail = None

    def word(self, text) -> list[bytes]:
        self.said.append(text)
        level = LOUD + len(self.said) - 1
        chunk = b"".join(struct.pack("<h", level if i % 8 < 4 else -level) for i in range(CHUNK))
        return [chunk] * 12 + [bytes(CHUNK * 2)] * 3  # 240 ms of voice, 60 ms between words

    async def transcribe(self, pcm, rate):
        self.calls += 1
        if self.fail is not None:
            raise self.fail
        heard, last = [], 0
        for v in struct.unpack(f"<{len(pcm) // 2}h", pcm[: len(pcm) // 2 * 2])[::4]:
            n = abs(v) - LOUD
            if 0 < n < len(self.said) and n != last:
                heard.append(self.said[n])
                last = n
        return " ".join(heard)


class Client:
    """The app: records every event and, like the real one, reports the sound right after wake.ended {heard}."""

    def __init__(self):
        self.events, self.session, self.sound = [], None, "silent"
        self.tasks = set()

    async def send(self, raw):
        if not isinstance(raw, str):
            return
        e = json.loads(raw)
        self.events.append(e)
        if e["type"] == "wake.ended" and e["data"]["heard"] and self.sound is not None:
            report = {"type": "wake.sound", "data": {"sound": self.sound}}
            task = asyncio.create_task(self.session.receive(json.dumps(report)))
            self.tasks.add(task)
            task.add_done_callback(self.tasks.discard)

    def of(self, kind):
        return [e["data"] for e in self.events if e["type"] == kind]


class Rig:
    def __init__(self, s, ws, voice, clock):
        self.s, self.ws, self.voice, self.clock = s, ws, voice, clock
        self.ran = []  # what each instant task did, in order
        self.grants, self.titles = [], []  # (open, may use the client's launch grant); the task titles
        self.unseen = []  # (keys or kind, runs without a new picture of the screen)
        self.brains, self.gate, self.gates, self.results = [], None, {}, {}
        self.hold = None  # an Event a running instant task waits for
        self.running = 0
        self.front_after_open = None

    async def feed(self, pcm):
        self.clock[0] += len(pcm) / 2 / RATE
        await self.s.receive(mic(pcm))
        for _ in range(4):
            await asyncio.sleep(0)

    async def name(self):
        await self.feed(ScriptedDetector.NAME)

    async def say(self, text):
        for w in text.split():
            for chunk in self.voice.word(w):
                await self.feed(chunk)

    async def quiet(self, seconds):
        for _ in range(math.ceil(seconds * 50)):
            await self.feed(bytes(CHUNK * 2))

    async def settle(self, n=40):
        for _ in range(n):
            await asyncio.sleep(0.001)

    async def until(self, done, seconds=5.0):
        async with asyncio.timeout(seconds):
            while not done():
                await asyncio.sleep(0.005)

    async def front(self, app):
        await self.s.receive(json.dumps({"type": "client.state", "data": {"frontmost_app": app}}))

    @property
    def opened(self):
        return [t for k, t, _ in self.ran if k == "open"]

    def talk_states(self):
        return [(e["open"], e["reason"]) for e in self.ws.of("talk.state")]


async def make_rig(monkeypatch, *, caps=CAPS, idle=30, mode="drive", front="notepad.exe", early="on"):
    clock = [1000.0]
    monkeypatch.setattr(talk_mod, "_now", lambda: clock[0])
    monkeypatch.setattr(talk_mod, "SETTLE_POLL_S", 0.005)
    monkeypatch.setattr(wake_listen, "WAKE_ASK_S", 1.0)
    s, _ = await new_session(monkeypatch, capabilities=caps)
    ws = Client()
    ws.session, s.ws = s, ws
    s.platform = "windows"
    s.modes, s.consent, s.mode = {"dry-run", "background", "drive"}, True, mode
    s.state["frontmost_app"] = front
    s.cfg.stt_early = early
    voice = Voice()
    rig = Rig(s, ws, voice, clock)
    monkeypatch.setattr(talk_mod, "make_stt", lambda *a, **k: voice)
    monkeypatch.setattr(session_mod, "make_stt", lambda *a, **k: voice)
    monkeypatch.setattr(
        talk_mod, "partial_ticker", lambda cfg, **kw: _partial_ticker(cfg, **{**kw, "clock": lambda: clock[0]})
    )
    monkeypatch.setattr(session_mod, "scripted", lambda *_: False)
    monkeypatch.setattr(s, "require_key", lambda *_: None)

    async def fresh(*, allow_held=False):
        return None

    monkeypatch.setattr(s, "fresh", fresh)

    def brain(provider=None, decider=None, planning=False, model=None, origin="model", request=""):
        b = FakeBrain(rig, origin, request)
        b.gate = SimpleNamespace(origin=origin)
        rig.brains.append(b)
        return b

    monkeypatch.setattr(s, "brain", brain)

    async def run_instant(
        t,
        intent,
        decider=None,
        pointer=None,
        saved=None,
        origin="model",
        request="",
        launch=False,
        granted=True,
        unseen=False,
    ):
        rig.grants.append((intent.text, granted))
        rig.unseen.append(("+".join(intent.keys) or intent.kind, unseen))
        rig.titles.append(t.title)
        rig.running += 1
        assert rig.running == 1, "one request at a time"
        if origin == "wake":
            last = [e for e in ws.events if e["type"].startswith("wake.")][-1]
            assert last["type"] == "wake.ended" and last["data"]["heard"] is True
        rig.ran.append((intent.kind, intent.text or "+".join(intent.keys), origin))
        await s.publish_tasks()
        if rig.hold is not None:
            await rig.hold.wait()
        if intent.kind == "open" and rig.front_after_open:
            s.state["frontmost_app"] = rig.front_after_open
        rig.running -= 1
        s.tasks.done(t.id)
        s.current = None
        await s.label("Listening")

    monkeypatch.setattr(s, "run_instant", run_instant)
    await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"], "talk_idle_s": idle}}))
    return rig


def talk_test(monkeypatch, scenario, **kw):
    async def run():
        rig = await make_rig(monkeypatch, **kw)
        try:
            await scenario(rig)
        finally:
            for gate in (rig.hold, rig.gate, *rig.gates.values()):
                if gate is not None:
                    gate.set()
            await rig.s.close()

    asyncio.run(run())


# ------------------------------------------------------------------ the acceptance scenario
def test_one_name_then_three_commands_and_thirty_seconds_of_silence_close_it(monkeypatch):
    async def scenario(rig):
        rig.front_after_open = "msedge.exe"
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(15)
        assert rig.opened == ["Edge"]
        await rig.say("открой Pinterest")
        await rig.quiet(20)
        assert rig.opened == ["Edge", "https://www.pinterest.com"]
        await rig.say("новая вкладка")
        await rig.quiet(29)
        assert rig.ran[-1] == ("press", "control+t", "wake") and len(rig.ran) == 3
        assert rig.s.talk is not None, "29 s of silence keep it open"
        await rig.quiet(2.5)

        detected = rig.ws.of("wake.detected")
        assert [d.get("follow", False) for d in detected] == [False, True, True], "the name was heard once"
        assert [e["heard"] for e in rig.ws.of("wake.ended")] == [True, True, True]
        assert rig.ws.of("confirm.request") == [] and rig.ws.of("error") == [] and rig.brains == []
        states = rig.ws.of("talk.state")
        assert states[0] == {"open": True, "idle_s": 30, "left_s": 30.0, "reason": "opened"}
        assert states[-1] == {"open": False, "idle_s": 30, "left_s": 0.0, "reason": "silence"}
        assert [r for _, r in rig.talk_states()] == ["opened", "heard", "heard", "heard", "silence"]

        await rig.say("открой Pinterest")
        await rig.quiet(4)
        assert len(rig.ran) == 3, "after the close only the name works"
        await rig.name()
        assert rig.talk_states()[-1] == (True, "opened")

    talk_test(monkeypatch, scenario)


def test_the_silence_is_the_one_the_client_asked_for(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.quiet(11)
        assert rig.talk_states() == [(True, "opened")]
        assert [e["heard"] for e in rig.ws.of("wake.ended")] == [False], "the name alone: the client stops waiting"
        await rig.quiet(1.2)
        assert rig.talk_states()[-1] == (False, "silence")

    talk_test(monkeypatch, scenario, idle=12)


@pytest.mark.parametrize("bad", [-1, 121, 1.5, "30", True, None])
def test_a_wrong_silence_is_refused(monkeypatch, bad):
    async def scenario(rig):
        with pytest.raises(ValueError):
            await rig.s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"], "talk_idle_s": bad}}))

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize(
    ("caps", "idle"), [(tuple(c for c in CAPS if c != "wake.talk"), 30), (CAPS, 0)], ids=["old client", "zero"]
)
def test_without_the_capability_or_with_zero_one_name_is_one_request(monkeypatch, caps, idle):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(4)
        await rig.settle()
        await rig.say("открой Pinterest")
        await rig.quiet(4)
        await rig.settle()
        assert rig.s.talk is None and rig.ws.of("talk.state") == []
        assert rig.opened == ["Edge"]

    talk_test(monkeypatch, scenario, caps=caps, idle=idle)


# ------------------------------------------------------------------ while the sentence is still said
def test_commands_start_during_the_sentence_and_the_final_adds_only_the_rest(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Edge, открой Pinterest,")
        assert rig.opened[:1] == ["Edge"], "the first command runs while the sentence goes on"
        await rig.say("сравни фотографии красивых кошек на осенних листьях")
        assert rig.opened == ["Edge", "https://www.pinterest.com"] and rig.brains == []
        await rig.quiet(4.5)
        assert len(rig.ran) == 2, "nothing runs twice"
        (brain,) = rig.brains
        assert brain.runs == ["сравни фотографии красивых кошек на осенних листьях"]
        (hint,) = brain.private_hints
        assert "открой Edge, открой Pinterest" in hint and "already ran" in hint
        assert rig.ws.of("confirm.request") == []

    talk_test(monkeypatch, scenario)


def test_a_command_said_while_the_partials_are_off_runs_from_the_final(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Edge и Pinterest")
        assert rig.ran == []
        await rig.quiet(4)
        assert rig.opened == ["Edge", "https://www.pinterest.com"]

    talk_test(monkeypatch, scenario, early="off")


def test_the_same_command_twice_in_two_sentences_runs_twice(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("новая вкладка")
        await rig.quiet(3)
        await rig.say("новая вкладка")
        await rig.quiet(3)
        assert len(rig.ran) == 2

    talk_test(monkeypatch, scenario, front="chrome.exe")


def test_a_complete_command_ends_after_half_a_second(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("новая вкладка")
        await rig.quiet(0.6)
        assert len(rig.ran) == 1

    talk_test(monkeypatch, scenario, front="chrome.exe")


def test_an_app_name_that_grows_is_not_opened_half_said(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("open Microsoft")
        await rig.quiet(0.2)
        await rig.say("Edge")
        await rig.quiet(4)
        assert rig.opened == ["Microsoft Edge"]

    talk_test(monkeypatch, scenario)


def test_words_after_a_short_pause_join_the_open_before_them(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(1)
        await rig.say("и Pinterest")
        await rig.quiet(3)
        assert rig.opened == ["Edge", "https://www.pinterest.com"]

    talk_test(monkeypatch, scenario)


def test_a_known_open_starts_at_the_pause_not_at_the_end_of_the_utterance(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(0.14)  # 0.2 s with the pause after the word
        await rig.settle()
        assert rig.opened == ["Edge"]
        assert rig.s.talk.utterance.started_at is not None  # still the same utterance

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize("start", ["He", "Hy", "Хэ", "Ха"])
def test_a_command_runs_when_only_the_start_of_the_name_was_written_down(monkeypatch, start):
    async def scenario(rig):
        await rig.name()
        await rig.say(f"{start} открой Пинтерест")  # "Hy открой Pinterest.", measured
        await rig.quiet(0.14)
        await rig.settle()
        assert rig.opened == ["https://www.pinterest.com"]
        assert rig.brains == []

    talk_test(monkeypatch, scenario)


def test_a_sentence_about_somebody_keeps_its_first_word(monkeypatch):
    async def scenario(rig):
        await rig.name()
        words = rig.s._talk_words(rig.s.talk, SimpleNamespace(stopped=False, looked=False), "He said open Edge")
        assert words == "He said open Edge"

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize(
    ("said", "kind"), [("новая вкладка", "press"), ("прокрути вниз", "scroll"), ("громкость 30", "volume")]
)
def test_a_shortcut_starts_at_the_pause_too(monkeypatch, said, kind):
    async def scenario(rig):
        await rig.name()
        await rig.say(said)
        await rig.quiet(0.14)  # 0.2 s with the pause after the word
        await rig.settle()
        assert [k for k, *_ in rig.ran] == [kind]
        assert rig.s.talk.utterance.started_at is not None, "still the same utterance"
        await rig.quiet(3)
        assert len(rig.ran) == 1, "the final adds nothing"

    talk_test(monkeypatch, scenario, front="chrome.exe")


def test_a_scroll_repeated_during_the_sentence_runs_once(monkeypatch):
    async def scenario(rig):
        run_instant = rig.s.run_instant

        async def scrolled(t, intent, *a, **kw):
            rig.s.last_scroll = rig.s.last_instant_scroll = (rig.s.clock.now(), 0, intent.dy // 2)
            await run_instant(t, intent, *a, **kw)

        monkeypatch.setattr(rig.s, "run_instant", scrolled)
        rig.s.last_scroll = rig.s.last_instant_scroll = (rig.s.clock.now(), 0, 360)
        await rig.name()
        await rig.say("ещё, а потом открой Edge")  # by the final, "again" means the new, shorter scroll
        await rig.quiet(3)
        assert [k for k, *_ in rig.ran] == ["repeat", "open"]

    talk_test(monkeypatch, scenario, front="chrome.exe")


def test_a_shortcut_that_goes_on_after_a_breath_ends_as_it_was_said(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("прокрути вниз")
        await rig.quiet(0.14)
        await rig.settle()
        await rig.say("до конца")
        await rig.quiet(3)
        assert [(k, t) for k, t, _ in rig.ran] == [("scroll", ""), ("press", "control+end")]

    talk_test(monkeypatch, scenario, front="chrome.exe")


@pytest.mark.parametrize("said", ["закрой вкладку", "скопируй", "ещё"])
def test_a_command_that_loses_something_or_repeats_waits_for_the_end(monkeypatch, said):
    async def scenario(rig):
        await rig.name()
        await rig.say("прокрути вниз")
        await rig.quiet(3)
        rig.s.last_scroll = rig.s.last_instant_scroll = (rig.s.clock.now(), 0, 360)
        await rig.say(said)
        await rig.quiet(0.14)
        await rig.settle()
        assert len(rig.ran) == 1, "the person may still go on"
        await rig.quiet(3)
        assert len(rig.ran) == 2

    talk_test(monkeypatch, scenario, front="chrome.exe")


@pytest.mark.parametrize(
    ("said", "caps", "sound", "unseen"),
    [
        ("новая вкладка", STATE_CAPS, "silent", True),
        ("прокрути вниз", STATE_CAPS, "playing", True),
        ("закрой вкладку", STATE_CAPS, "silent", False),  # it closes what the person sees
        ("новая вкладка", CAPS, "silent", False),  # an older app reports no app in front between the commands
        ("новая вкладка", STATE_CAPS, None, False),  # the app never said it took the request
    ],
    ids=["shortcut", "scroll", "closing", "older app", "silent app"],
)
def test_a_shortcut_of_the_conversation_needs_no_new_picture(monkeypatch, said, caps, sound, unseen):
    async def scenario(rig):
        rig.ws.sound = sound
        await rig.name()
        await rig.say(said)
        await rig.quiet(1)
        await rig.until(lambda: rig.unseen)
        assert [u for _, u in rig.unseen] == [unseen]
        assert rig.s.shortcut_ready is False

    talk_test(monkeypatch, scenario, caps=caps, front="chrome.exe")


def nothing_after(rig, monkeypatch, text):
    """The model comes as far as `text` and says it once: every later transcript waits for the event."""
    monkeypatch.setattr(talk_mod, "PARTIAL_EVERY_S", 0.1)
    monkeypatch.setattr(talk_mod, "PARTIAL_MIN_NEW_S", 0.1)
    plain, seen, go = rig.voice.transcribe, [], asyncio.Event()

    async def transcribe(pcm, rate):
        heard = await plain(pcm, rate)
        if heard.startswith(text) and (seen or heard != text):
            await go.wait()
        elif heard == text:
            seen.append(heard)
        return heard

    rig.voice.transcribe = transcribe
    return seen, go


@pytest.mark.parametrize(
    ("said", "does"),
    [("новая вкладка", "control+t"), ("прокрути вниз", "scroll"), ("открой Пинтерест", "https://www.pinterest.com")],
)
def test_a_complete_command_starts_at_the_pause_without_a_second_transcript(monkeypatch, said, does):
    async def scenario(rig):
        await rig.name()
        await rig.quiet(0.5)
        monkeypatch.setattr(talk_mod, "PARTIAL_EVERY_S", 0.1)
        monkeypatch.setattr(talk_mod, "PARTIAL_MIN_NEW_S", 0.1)
        await rig.say(said)
        assert rig.voice.calls and rig.ran == []  # it may still go on
        plain, go = rig.voice.transcribe, asyncio.Event()

        async def slow(pcm, rate):
            await go.wait()
            return await plain(pcm, rate)

        rig.voice.transcribe = slow
        await rig.quiet(0.2)
        await rig.until(lambda: rig.ran)
        assert [t or k for k, t, _ in rig.ran] == [does]
        go.set()
        await rig.quiet(3)
        assert len(rig.ran) == 1 and rig.brains == []

    talk_test(monkeypatch, scenario, front="chrome.exe")


def window(rig, monkeypatch, *names):
    """The app answers that its window shows these buttons, one below the other. Counts the readings."""
    reads = []

    async def ax_query():
        reads.append(1)
        rig.s.ax_frame = [1280, 720]
        return [
            dict(role="button", title=name, x=40, y=40 + 40 * n, w=160, h=28, enabled=True)
            for n, name in enumerate(names)
        ]

    rig.s.capabilities = {*rig.s.capabilities, "ax.query"}
    monkeypatch.setattr(rig.s, "ax_query", ax_query)
    monkeypatch.setattr(rig.s, "typing_secret", lambda brain: False)
    return reads


@pytest.mark.parametrize(
    ("said", "names", "does"),
    [
        ("нажми Сохранить черновик", ("Отмена", "Сохранить черновик"), "Сохранить черновик"),
        ("press the Save draft button", ("Save as", "Save draft"), "Save draft"),
        ("skip the ad", ("Skip ad",), "skip_ad"),
    ],
)
def test_a_button_named_in_full_is_pressed_at_the_pause(monkeypatch, said, names, does):
    async def scenario(rig):
        reads = window(rig, monkeypatch, *names)
        await rig.name()
        await rig.quiet(0.5)
        monkeypatch.setattr(talk_mod, "PARTIAL_EVERY_S", 0.1)
        monkeypatch.setattr(talk_mod, "PARTIAL_MIN_NEW_S", 0.1)
        await rig.say(said)
        assert rig.ran == []  # it may still go on
        plain, go = rig.voice.transcribe, asyncio.Event()

        async def slow(pcm, rate):
            await go.wait()
            return await plain(pcm, rate)

        rig.voice.transcribe = slow
        await rig.quiet(0.2)
        await rig.until(lambda: rig.ran)
        assert [t or k for k, t, _ in rig.ran] == [does]
        go.set()
        await rig.quiet(3)
        assert len(rig.ran) == 1 and len(reads) == 1

    talk_test(monkeypatch, scenario, front="chrome.exe")


@pytest.mark.parametrize(
    ("finally_", "does"),
    [
        ("Press the Save Draft button.", ["Save draft"]),
        ('press the "save draft" button', ["Save draft"]),
        ("press the save graft button", ["Save draft"]),  # misheard at the second hearing
        ("press the save graft button, scroll down", ["Save draft", "scroll"]),
    ],
)
def test_a_button_pressed_at_the_pause_is_not_pressed_again_when_the_words_change(monkeypatch, finally_, does):
    async def scenario(rig):
        window(rig, monkeypatch, "Cancel", "Save draft")
        await rig.name()
        await rig.quiet(0.5)
        monkeypatch.setattr(talk_mod, "PARTIAL_EVERY_S", 0.1)
        monkeypatch.setattr(talk_mod, "PARTIAL_MIN_NEW_S", 0.1)
        await rig.say("press the Save draft button")
        go = asyncio.Event()

        async def again(pcm, rate):
            await go.wait()
            return finally_

        rig.voice.transcribe = again
        await rig.quiet(0.2)
        await rig.until(lambda: rig.ran)
        assert [t for _, t, _ in rig.ran] == ["Save draft"]
        go.set()
        await rig.say("so")  # sound after the pause: the words are heard once more
        await rig.quiet(3)
        await rig.settle()
        assert [t or k for k, t, _ in rig.ran] == does
        assert not any(b.runs for b in rig.brains), "nothing is left for the model"

    talk_test(monkeypatch, scenario, front="chrome.exe")


@pytest.mark.parametrize(
    ("said", "does", "task"),
    [
        ("scroll down, then press the Save draft button", ["scroll", "Save draft"], None),
        ("прокрути вниз и нажми Отмена", ["scroll", "Отмена"], None),
        ("scroll down, press Save and close", ["scroll"], "press Save and close"),  # maybe the name of one button
        ("scroll down, press Save, thanks", ["scroll"], "press Save, thanks"),
        ("press Save draft, then scroll down", [], "press Save draft, then scroll down"),
        # The old page has such a button too. The first command ran while the person still spoke.
        ("go back, then press Save draft", ["alt+left"], "go back, then press Save draft"),
        ("new tab, open the first video", ["control+t"], "new tab, open the first video"),
    ],
)
def test_a_button_after_a_scroll_needs_no_model_and_a_button_after_another_page_does(monkeypatch, said, does, task):
    async def scenario(rig):
        window(rig, monkeypatch, "Save", "Save draft", "Отмена")
        await rig.name()
        await rig.say(said)
        await rig.quiet(3)
        await rig.until(lambda: len(rig.ran) == len(does) and (not task or any(b.runs for b in rig.brains)))
        assert [t or k for k, t, _ in rig.ran] == does
        assert [b.runs for b in rig.brains if b.runs] == ([[task]] if task else [])

    talk_test(monkeypatch, scenario, front="chrome.exe")


@pytest.mark.parametrize("names", [("Save", "Save draft"), ("Save draft",), ("Save", "Cancel", "Save"), ()])
def test_a_button_waits_for_the_end_while_its_name_may_go_on_or_is_not_there_once(monkeypatch, names):
    async def scenario(rig):
        window(rig, monkeypatch, *names)
        await rig.name()
        await rig.quiet(0.5)
        seen, go = nothing_after(rig, monkeypatch, "press Save")
        await rig.say("press Save")
        await rig.quiet(0.3)
        await rig.settle()
        assert seen and rig.ran == []
        go.set()
        await rig.quiet(3)
        await rig.until(lambda: rig.ran)
        assert [t for _, t, _ in rig.ran] == ["Save"]  # as before: the end of the utterance decides

    talk_test(monkeypatch, scenario, front="chrome.exe")


def test_silence_before_the_words_does_not_slow_the_transcripts_down(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.quiet(10)
        before = rig.voice.calls
        await rig.say("слушай ну вот значит такое дело")
        assert rig.voice.calls - before >= 5  # every quarter of a second, not every 0.7 s

    talk_test(monkeypatch, scenario, front="chrome.exe")


@pytest.mark.parametrize("said", ["прокрути вниз до отзывов", "открой Телеграм Веб", "громкость 3 0"])
def test_a_command_that_goes_on_waits_for_the_next_transcript(monkeypatch, said):
    async def scenario(rig):
        await rig.name()
        await rig.quiet(0.5)
        seen, go = nothing_after(rig, monkeypatch, " ".join(said.split()[:2]))
        await rig.say(said)
        await rig.quiet(0.3)
        await rig.settle()
        assert seen and rig.ran == []  # what was heard so far is not all of it
        go.set()

    talk_test(monkeypatch, scenario, front="chrome.exe")


@pytest.mark.parametrize(
    ("said", "ran", "planned"),
    [
        ("сделай потише, уши режет", ["volumedown"], []),
        ("сделай погромче, ничего не слышно", ["volumeup"], []),
        ("zoom in, I can't read this", ["control+="], []),
        ("прокрути вниз, там отзывы", ["scroll"], []),
        ("прокрути вниз, какой там номер телефона?", ["scroll"], ["какой там номер телефона?"]),
        ("сделай потише, напиши маме", ["volumedown"], ["напиши маме"]),
        ("новая вкладка, погода в Лондоне", ["control+t"], ["погода в Лондоне"]),  # something to look for
    ],
)
def test_words_that_only_explain_a_shortcut_are_no_task_for_the_model(monkeypatch, said, ran, planned):
    async def scenario(rig):
        await rig.name()
        await rig.say(said)
        await rig.quiet(4)
        await rig.settle()
        assert [k for k, _ in rig.unseen] == ran
        assert [b.request for b in rig.brains] == planned

    talk_test(monkeypatch, scenario, caps=STATE_CAPS, front="chrome.exe")


def test_a_shortcut_waiting_for_the_app_does_not_run_after_listening_is_off(monkeypatch):
    async def scenario(rig):
        rig.ws.sound = None
        monkeypatch.setattr(talk_mod, "CLIENT_READY_S", 5)
        await rig.name()
        await rig.say("новая вкладка")
        await rig.quiet(1)
        await rig.until(lambda: rig.ws.of("wake.ended"))
        assert rig.ran == []
        await rig.s.receive(json.dumps({"type": "wake.stop", "data": {}}))
        await rig.settle()
        assert rig.ran == [] and rig.brains == []

    talk_test(monkeypatch, scenario, caps=STATE_CAPS, front="chrome.exe")


def test_a_short_second_part_misheard_alone_is_heard_again_with_the_first(monkeypatch):
    async def scenario(rig):
        plain = rig.voice.transcribe

        async def transcribe(pcm, rate):
            text = await plain(pcm, rate)
            return "интерес" if text in ("и", "и Pinterest", "Pinterest") else text

        rig.voice.transcribe = transcribe
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(1)
        await rig.say("и Pinterest")
        await rig.quiet(0.5)  # at the pause, not a second and a half later
        assert rig.opened == ["Edge", "https://www.pinterest.com"]
        await rig.quiet(3)
        assert len(rig.opened) == 2 and not rig.brains  # the final adds nothing
        await rig.say("Pinterest")  # nothing was opened right before it: talk in the room
        await rig.quiet(3)
        assert len(rig.opened) == 2

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize("word", ["интересно", "Vasya", "и Vasya"])
def test_hearing_again_opens_only_what_heffy_knows(monkeypatch, word):
    async def scenario(rig):
        plain = rig.voice.transcribe

        async def transcribe(pcm, rate):
            text = await plain(pcm, rate)
            return "интерес" if text == word else text

        rig.voice.transcribe = transcribe
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(1)
        await rig.say(word)
        await rig.quiet(3)
        assert rig.opened == ["Edge"]

    talk_test(monkeypatch, scenario)


def test_long_pauses_are_squeezed_and_the_speech_is_kept():
    voice = Voice()
    word = b"".join(voice.word("Edge")[:12])
    gap = bytes(RATE * 2)
    out = talk_mod.squeeze(gap + word + gap + word + gap)
    assert out.count(word) == 2
    assert len(out) <= 2 * len(word) + int(0.6 * RATE) * 2
    assert talk_mod.squeeze(b"") == b""


@pytest.mark.parametrize("said", ["Открой, Pinterest.", "Open. Pinterest", "открой Pinterest"])
def test_a_breath_after_the_verb_does_not_break_the_command(monkeypatch, said):
    async def scenario(rig):
        await rig.name()
        await rig.say(said)
        await rig.quiet(3)
        assert rig.opened == ["https://www.pinterest.com"] and not rig.brains

    talk_test(monkeypatch, scenario)


def test_the_word_glued_to_the_name_is_kept(monkeypatch):
    async def scenario(rig):
        glued = b"".join(rig.voice.word("открой"))

        def feed(pcm, real=rig.s.wake.feed):
            hit = real(pcm)
            if hit is not None:
                hit.prefix = glued
            return hit

        monkeypatch.setattr(rig.s.wake, "feed", feed)
        await rig.name()
        await rig.say("Edge")
        await rig.quiet(3)
        assert rig.opened == ["Edge"]

    talk_test(monkeypatch, scenario)


# ------------------------------------------------------------------ a near miss of the name
class NearDetector(ScriptedDetector):
    """The name never reaches the threshold: the first word is given out for a second look."""

    def __init__(self):
        super().__init__("Heffy", "normal")
        self.heard, self.looks, self.looking, self.answers = b"", 0, False, []

    def feed(self, pcm):
        self.fed.append(pcm)
        if self.heard or any(pcm):
            self.heard += pcm
        return None

    def near_miss(self):
        if len(self.heard) < 15 * CHUNK * 2 or self.looking or self.answers:
            return None
        self.looking = True
        return self.heard

    def settle(self, said):
        self.looking = False
        self.answers.append(said)
        word = 15 * CHUNK * 2
        return Hit("Heffy", "speech", 1.0, self.heard[:word], self.heard[word:]) if said else None


def near_rig(monkeypatch, rig, local=True):
    monkeypatch.setattr(
        wake_listen, "local_speech", SimpleNamespace(is_local=lambda spec: local, ready=lambda spec: local)
    )
    rig.s.wake = det = NearDetector()
    return det


@pytest.mark.parametrize("name", ["Effie,", "F.", "Хэфи,", "Чефи,"])
def test_a_name_that_only_came_close_opens_the_conversation_and_the_command_runs(monkeypatch, name):
    async def scenario(rig):
        det = near_rig(monkeypatch, rig)
        rig.front_after_open = "msedge.exe"
        await rig.say(f"{name} открой Edge")
        await rig.quiet(3)
        assert det.answers == [True] and rig.talk_states()[0] == (True, "opened")
        assert rig.opened == ["Edge"] and not rig.brains
        await rig.say("новая вкладка")
        await rig.quiet(3)
        assert rig.ran[-1][:2] == ("press", "control+t"), "the conversation goes on as after any name"

    talk_test(monkeypatch, scenario)


def test_a_command_that_is_over_before_the_second_look_is_done_still_runs(monkeypatch):
    async def scenario(rig):
        near_rig(monkeypatch, rig)
        slow, real = asyncio.Event(), rig.voice.transcribe

        async def transcribe(pcm, rate):
            await slow.wait()
            return await real(pcm, rate)

        monkeypatch.setattr(rig.voice, "transcribe", transcribe)
        await rig.say("Effie, открой Edge")
        await rig.quiet(2)
        assert rig.talk_states() == []
        slow.set()
        await rig.quiet(3)
        assert rig.talk_states()[0] == (True, "opened") and rig.opened == ["Edge"]

    talk_test(monkeypatch, scenario)


def test_a_word_that_only_sounds_like_the_name_starts_nothing(monkeypatch):
    async def scenario(rig):
        det = near_rig(monkeypatch, rig)
        await rig.say("Эфир, открой Edge")
        await rig.quiet(3)
        assert det.answers == [False] and rig.ran == [] and rig.talk_states() == []

    talk_test(monkeypatch, scenario)


def test_an_online_speech_service_never_hears_a_near_miss(monkeypatch):
    async def scenario(rig):
        det = near_rig(monkeypatch, rig, local=False)
        await rig.say("Effie, открой Edge")
        await rig.quiet(3)
        assert det.answers == [False] and rig.voice.calls == 0 and rig.ran == []

    talk_test(monkeypatch, scenario)


def test_a_second_look_that_fails_leaves_the_name_listening(monkeypatch):
    async def scenario(rig):
        det = near_rig(monkeypatch, rig)
        rig.voice.fail = RuntimeError("no model")
        await rig.say("Effie, открой Edge")
        await rig.quiet(1)
        assert det.answers == [False] and rig.s.wake is det and rig.ran == []

    talk_test(monkeypatch, scenario)


# ------------------------------------------------------------------ talk in the room
def test_talk_in_the_room_is_ignored_and_keeps_the_conversation_open(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(6)
        await rig.say("мама сегодня придёт поздно вечером")
        await rig.quiet(5)
        assert len(rig.ran) == 1 and rig.brains == [] and rig.s.talk is not None
        await rig.say("а какая погода в Москве")
        await rig.quiet(5)
        await rig.until(lambda: rig.brains and rig.brains[0].runs)
        assert rig.brains[0].runs == ["какая погода в Москве"]

    talk_test(monkeypatch, scenario)


def test_a_television_does_not_hold_it_open_for_ever(monkeypatch):
    async def scenario(rig):
        monkeypatch.setattr(talk_mod, "IGNORED_S", 40.0)
        await rig.name()
        await rig.quiet(7)  # the first words after the name would be a request
        for _ in range(12):
            if rig.s.talk is None:
                break
            await rig.say("вчера вечером было очень холодно")
            await rig.quiet(4)
        assert rig.talk_states()[-1] == (False, "silence") and rig.brains == []

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize(
    "text",
    ["включи музыку", "сделай окно больше", "what time is it", "сколько времени", "copy this", "а в хроме найди котов"],
)
def test_requests_and_questions_are_told_from_talk(text):
    assert request_like(text)


@pytest.mark.parametrize("text", ["", "мама придёт поздно", "yesterday was cold", "ага понятно спасибо"])
def test_talk_is_not_a_request(text):
    assert not request_like(text)


# ------------------------------------------------------------------ the queue
def test_requests_heard_while_a_task_runs_wait_and_run_in_order(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("найди билеты в Казань")
        await rig.quiet(4.5)
        assert len(rig.brains) == 1
        follows = len(rig.ws.of("wake.detected"))
        await rig.say("открой Edge")
        await rig.quiet(2)
        await rig.say("открой Pinterest")
        await rig.quiet(40)
        assert rig.ran == [] and rig.s.talk is not None, "a running task holds the silence timer"
        assert len(rig.ws.of("wake.detected")) == follows, "announced only right before it runs"
        labels = len(rig.ws.of("computer.label.updated"))
        rig.gate.set()
        await rig.until(lambda: len(rig.ran) == 2)
        await rig.settle()
        assert rig.opened == ["Edge", "https://www.pinterest.com"]
        after = [e["label"] for e in rig.ws.of("computer.label.updated")[labels:]]
        assert after.count("Listening") == 1 and after[-1] == "Listening", "no Listening between queued requests"
        assert rig.ws.of("error") == [], "never busy, never audio_busy"

    talk_test(monkeypatch, scenario)


def test_the_name_said_while_a_task_runs_queues_its_request(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": "find a flight"}}))
        await rig.settle()
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(7)
        assert [e["heard"] for e in rig.ws.of("wake.ended")] == [False], "the client does not wait for minutes"
        assert rig.ran == []
        rig.gate.set()
        await rig.until(lambda: rig.ran)
        assert rig.opened == ["Edge"] and rig.ws.of("wake.detected")[-1]["follow"] is True

    talk_test(monkeypatch, scenario)


def test_typed_and_talk_key_requests_wait_for_their_turn(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": "find a flight"}}))
        await rig.settle()
        await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": "find a hotel"}}))
        await rig.s.listen(b"", transcript="open Edge")
        assert len(rig.brains) == 1 and rig.ran == []
        rig.gate.set()
        await rig.until(lambda: rig.ran)
        assert [b.runs for b in rig.brains] == [["find a flight"], ["find a hotel"]]
        assert rig.ran == [("open", "Edge", "user")]
        assert rig.ws.of("wake.detected") == [], "the person's own requests need no announcement"

    talk_test(monkeypatch, scenario)


PINTEREST = "https://www.pinterest.com"


@pytest.mark.parametrize("voice", [True, False], ids=["talk key", "typed"])
@pytest.mark.parametrize(
    ("said", "opened"),
    [
        ("Открой Microsoft Edge и зайди на Пинтерест.", ["Microsoft Edge", PINTEREST]),
        ("Привет, открой, пожалуйста, Эдж, а потом открой там Пинтерест.", ["Microsoft Edge", PINTEREST]),
        ("Open Edge and then go to Pinterest, please.", ["Edge", PINTEREST]),
        ("Open Edge, open Pinterest and open YouTube", ["Edge", PINTEREST, "https://www.youtube.com"]),
    ],
)
def test_two_steps_said_with_the_key_or_typed_both_run_without_the_planner(monkeypatch, voice, said, opened):
    async def scenario(rig):
        if voice:
            await rig.s.listen(b"", transcript=said)
        else:
            await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": said}}))
        await rig.until(lambda: len(rig.ran) == len(opened))
        await rig.settle()
        assert rig.opened == opened and rig.brains == [] and rig.ws.of("error") == []
        assert {o for *_, o in rig.ran} == {"user"}
        assert [g for _, g in rig.grants] == [voice] + [False] * (len(opened) - 1), "one press is one launch grant"

    talk_test(monkeypatch, scenario)


def test_the_rest_the_brain_cannot_do_itself_goes_to_the_planner_after_the_opens(monkeypatch):
    async def scenario(rig):
        await rig.s.listen(b"", transcript="Открой Edge и сравни цены на билеты в Казань")
        await rig.until(lambda: rig.brains)
        await rig.settle()
        assert rig.opened == ["Edge"]
        assert rig.brains[0].runs == ["сравни цены на билеты в Казань"]
        assert "открой Edge".casefold() in rig.brains[0].private_hints[0].casefold()

    talk_test(monkeypatch, scenario)


def test_a_dangerous_step_keeps_the_whole_request_together(monkeypatch):
    async def scenario(rig):
        await rig.s.listen(b"", transcript="Открой Edge и удали все файлы")
        await rig.until(lambda: rig.brains and rig.brains[0].runs)
        assert rig.ran == [] and rig.brains[0].runs == ["Открой Edge и удали все файлы"]

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize("said", ["Можешь открыть там Пинтерест?", "А теперь открой, пожалуйста, Пинтерест."])
def test_an_everyday_phrase_runs_under_its_plain_words(monkeypatch, said):
    async def scenario(rig):
        await rig.s.listen(b"", transcript=said)
        await rig.until(lambda: rig.ran)
        assert rig.opened == [PINTEREST] and rig.titles == ["открой Пинтерест"]

    talk_test(monkeypatch, scenario)


def test_a_command_for_one_browser_never_runs_in_another(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("закрой вкладку в Файрфоксе")
        await rig.quiet(8)
        await rig.settle()
        assert rig.opened == ["Firefox"] and len(rig.ran) == 1, "Firefox did not come forward: Chrome keeps its tab"

    talk_test(monkeypatch, scenario, front="chrome.exe")


def test_nothing_starts_after_listening_is_turned_off(monkeypatch):
    async def scenario(rig):
        async def sound(text):
            await rig.s.receive(json.dumps({"type": "wake.stop", "data": {}}))
            return "silent"

        monkeypatch.setattr(rig.s, "_windows_open_sound", sound)
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(3)
        await rig.settle()
        assert rig.ran == []

    talk_test(monkeypatch, scenario)


def test_an_old_client_still_hears_busy(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        send = json.dumps({"type": "input.text.append", "data": {"text": "find a flight"}})
        await rig.s.receive(send)
        await rig.settle()
        with pytest.raises(ValueError, match="busy"):
            await rig.s.receive(send)

    talk_test(monkeypatch, scenario, caps=("wake",), idle=0)


@pytest.mark.parametrize("said", ["отмени", "cancel that"])
def test_cancel_stops_the_running_task_and_is_undo_only_without_one(monkeypatch, said):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("найди билеты в Казань")
        await rig.quiet(4.5)
        assert rig.s.work_busy()
        await rig.say(said)
        await rig.quiet(3)
        await rig.settle()
        assert not rig.s.work_busy() and rig.ran == [] and rig.s.talk is not None

    talk_test(monkeypatch, scenario)


def test_the_queue_is_bounded(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        for n in range(1 + talk_mod.WORK_MAX):
            await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": f"find thing {n}"}}))
            await rig.settle(5)
        with pytest.raises(ValueError, match="busy"):
            await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": "find one more"}}))

    talk_test(monkeypatch, scenario)


def test_a_dangerous_request_is_asked_when_its_turn_comes(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("найди билеты в Казань")
        await rig.quiet(4.5)
        await rig.say("удали все файлы на рабочем столе")
        await rig.quiet(4.5)
        assert rig.ws.of("confirm.request") == []
        rig.gate.set()
        await rig.until(lambda: rig.ws.of("confirm.request"))
        (asked,) = rig.ws.of("confirm.request")
        assert asked["summary"] == "Heard: удали все файлы на рабочем столе"
        await rig.settle()
        assert len(rig.brains) == 1, "nothing starts before the yes"

    talk_test(monkeypatch, scenario)


def test_a_key_command_after_an_open_waits_for_the_app_in_front(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Chrome, новая вкладка")
        await rig.quiet(1)
        await rig.until(lambda: rig.opened)
        await rig.front("notepad.exe")
        await rig.settle()
        assert rig.ran == [("open", "Chrome", "wake")]
        await rig.front("chrome.exe")
        await rig.until(lambda: len(rig.ran) == 2)
        assert rig.ran[1] == ("press", "control+t", "wake") and rig.brains == []

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize("kind, runs", [("app", True), ("url", False), ("folder", False)])
def test_a_scroll_after_an_app_that_was_in_front_already_needs_one_report(monkeypatch, kind, runs):
    """The client answers an open of an app once its window is in front; a page or a folder shows up later."""

    async def scenario(rig):
        await rig.name()
        await rig.say("открой Блокнот, прокрути вниз")
        await rig.quiet(1)
        await rig.until(lambda: rig.opened)
        rig.s.note_app_open({"via": "shell", "open": kind})
        await rig.settle()
        assert len(rig.ran) == 1, "what was in front before the answer says nothing"
        await rig.front("notepad.exe")
        await rig.settle()
        assert [k for k, *_ in rig.ran[1:]] == (["scroll"] if runs else [])

    talk_test(monkeypatch, scenario)


def test_the_volume_does_not_wait_for_the_app_that_opens(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Chrome, громкость 30")
        await rig.quiet(1)
        await rig.until(lambda: len(rig.ran) == 2)
        assert [k for k, *_ in rig.ran] == ["open", "volume"]
        assert rig.s.state["frontmost_app"] == "notepad.exe", "nobody said that the browser is in front"

    talk_test(monkeypatch, scenario)


# ------------------------------------------------------------------ stop
def test_a_spoken_stop_ends_the_task_and_the_queue_but_not_the_conversation(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("найди билеты в Казань")
        await rig.quiet(4.5)
        await rig.say("открой Edge")
        await rig.quiet(2)
        await rig.say("стоп")
        await rig.quiet(2)
        assert rig.brains[0].cancelled and rig.ran == [] and not rig.s.work
        assert [e["code"] for e in rig.ws.of("error")] == ["wake_stop"]
        assert rig.s.talk is not None
        await rig.say("открой Pinterest")
        await rig.quiet(2)
        assert rig.opened == ["https://www.pinterest.com"]

    talk_test(monkeypatch, scenario)


def test_a_spoken_stop_with_nothing_running_closes_the_conversation(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(2)
        await rig.say("стоп")
        await rig.quiet(2)
        assert rig.s.talk is None and rig.talk_states()[-1] == (False, "stop")

    talk_test(monkeypatch, scenario)


def test_escape_clears_the_queue_and_the_sentence_being_said(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("найди билеты в Казань")
        await rig.quiet(4.5)
        await rig.say("открой Edge")
        await rig.quiet(2)
        await rig.say("новая")
        await rig.s.receive(json.dumps({"type": "computer.input.nack", "data": {"scope": "escape"}}))
        await rig.quiet(4)
        assert rig.ran == [] and not rig.s.work and rig.brains[0].cancelled and len(rig.brains) == 1
        assert rig.s.talk is not None

    talk_test(monkeypatch, scenario)


def test_turning_listening_off_closes_it_and_forgets_what_waited(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("найди билеты в Казань")
        await rig.quiet(4.5)
        await rig.say("открой Edge")
        await rig.quiet(2)
        await rig.s.receive(json.dumps({"type": "wake.stop", "data": {}}))
        assert rig.talk_states()[-1] == (False, "off") and rig.s.talk is None
        rig.gate.set()
        await rig.settle()
        assert rig.ran == []

    talk_test(monkeypatch, scenario)


def test_a_command_waiting_for_an_app_does_not_run_after_listening_is_off(monkeypatch):
    async def scenario(rig):
        await rig.name()
        await rig.say("открой Chrome, новая вкладка")
        await rig.quiet(1)
        await rig.until(lambda: rig.opened)
        await rig.s.receive(json.dumps({"type": "wake.stop", "data": {}}))
        await rig.front("chrome.exe")
        await rig.settle()
        assert rig.ran == [("open", "Chrome", "wake")]

    talk_test(monkeypatch, scenario)


# ------------------------------------------------------------------ sound, questions, the planner
@pytest.mark.parametrize("sound", ["playing", "unknown"])
def test_music_never_asks_about_an_app_or_a_known_site(monkeypatch, sound):
    async def scenario(rig):
        rig.ws.sound = sound
        await rig.name()
        await rig.say("открой Edge")
        await rig.quiet(2)
        await rig.say("открой Pinterest")
        await rig.quiet(2)
        assert rig.opened == ["Edge", "https://www.pinterest.com"] and rig.ws.of("confirm.request") == []
        await rig.say("open strange-site.example")
        await rig.quiet(3)
        assert len(rig.opened) == 2
        assert [c["summary"] for c in rig.ws.of("confirm.request")] == ["Heard: open strange-site.example"]

    talk_test(monkeypatch, scenario)


def test_the_next_words_answer_a_question_back(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("закажи столик на вечер")
        await rig.quiet(4.5)
        task_id = rig.s.current
        if task_id is None:  # "закажи" is asked first: that is the gate's own list
            await rig.s.receive(
                json.dumps(
                    {
                        "type": "confirm.reply",
                        "data": {"confirm_id": rig.ws.of("confirm.request")[0]["confirm_id"], "approved": True},
                    }
                )
            )
            await rig.until(lambda: rig.brains)
            await rig.settle()
            task_id = rig.s.current
        assert rig.s.followup_begin(task_id, "На сколько человек?", "закажи столик") is None
        rig.gate.set()
        await rig.settle()
        await rig.say("на двоих")
        await rig.quiet(4.5)
        assert len(rig.brains) == 2 and rig.brains[1].origin == "follow_up"
        assert "На сколько человек?" in rig.brains[1].private_hints[0]

    talk_test(monkeypatch, scenario)


def test_words_right_after_a_planner_request_join_it(monkeypatch):
    async def scenario(rig):
        rig.gate = asyncio.Event()
        await rig.name()
        await rig.say("найди рыжих кошек")
        await rig.quiet(1.8)
        assert len(rig.brains) == 1
        await rig.say("только без собак")
        await rig.quiet(4)
        assert len(rig.brains) == 1
        assert rig.brains[0].amends[0][0] == "найди рыжих кошек только без собак"

    talk_test(monkeypatch, scenario)


def test_speech_that_cannot_be_transcribed_does_not_break_the_conversation(monkeypatch):
    async def scenario(rig):
        await rig.name()
        rig.voice.fail = RuntimeError("down")
        await rig.say("открой Edge")
        await rig.quiet(4)
        assert [e["code"] for e in rig.ws.of("error")] == ["audio"] and rig.s.talk is not None
        rig.voice.fail = None
        await rig.say("открой Edge")
        await rig.quiet(4)
        assert rig.opened == ["Edge"]

    talk_test(monkeypatch, scenario)


def test_nothing_said_reaches_the_log(monkeypatch):
    lines = []

    async def scenario(rig):
        monkeypatch.setattr(session_mod, "log", lambda line, *a, **k: lines.append(str(line)))
        await rig.name()
        await rig.say("открой Pinterest, найди секретное слово")
        await rig.quiet(5)
        await rig.say("мама придёт")
        await rig.quiet(5)
        text = "\n".join(lines).lower()
        assert lines and not any(w in text for w in ("pinterest", "секретное", "мама", "открой"))

    talk_test(monkeypatch, scenario)


@pytest.mark.parametrize(
    ("text", "caps", "waits"),
    [("открой Edge", CAPS, False), ("прокрути вниз", CAPS, True), ("прокрути вниз", STATE_CAPS, False)],
)
def test_an_open_and_a_shortcut_do_not_wait_for_a_new_frame(monkeypatch, text, caps, waits):
    async def scenario(rig):
        waited = []

        async def fresh(*, allow_held=False):
            waited.append(True)

        def brain(**kw):
            raise instant.InstantError("reached")

        monkeypatch.setattr(rig.s, "fresh", fresh)
        monkeypatch.setattr(rig.s, "brain", brain)
        monkeypatch.setattr(rig.s, "run_instant", Session.run_instant.__get__(rig.s))
        await rig.name()
        await rig.say(text)
        await rig.quiet(3)
        await rig.until(lambda: rig.ws.of("error"))
        assert rig.ws.of("error")[0]["message"] == "reached" and bool(waited) is waits

    talk_test(monkeypatch, scenario, caps=caps)


def test_the_focus_report_names_the_browser_when_no_front_app_is_sent(monkeypatch):
    # The Windows client with the whole screen shared sends no frontmost_app.
    async def go():
        rig = await make_rig(monkeypatch, front=None)
        focus = {"role": "text", "program": "msedge.exe"}
        await rig.s.receive(json.dumps({"type": "client.state", "data": {"ax_focus": focus}}))
        assert rig.s.front_app() == rig.s.input_app() == "msedge.exe"
        await rig.name()
        await rig.say("следующая вкладка")
        await rig.quiet(1.5)
        await rig.settle()
        assert [k for k, *_ in rig.ran] == ["press"] and rig.brains == []
        rig.s.platform = "macos"
        assert rig.s.front_app() is None
        await rig.s.close()

    asyncio.run(go())


def test_a_command_for_a_named_browser_opens_it_first(monkeypatch):
    async def scenario(rig):
        rig.front_after_open = "chrome.exe"
        await rig.name()
        await rig.say("новая вкладка в хроме")
        await rig.quiet(1.5)
        await rig.until(lambda: len(rig.ran) == 2)
        assert [(k, t) for k, t, _ in rig.ran] == [("open", "Google Chrome"), ("press", "control+t")]
        assert rig.brains == [] and rig.ws.of("confirm.request") == []

    talk_test(monkeypatch, scenario)
