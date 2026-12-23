"""The open conversation: say the name once, then talk.

With a client that has `wake.talk` and a `wake.start` whose `talk_idle_s` is
above zero, hearing the name opens a conversation instead of recording one
request. The microphone stays with it until the person has been silent for
`talk_idle_s` seconds; then only the name works again, and `talk.state` says
so. Without that, everything here stays unused and one name is one request
(wake_listen.py).

How a sentence becomes work:

- Speech is cut into utterances by the same adaptive endpointer as a request
  after the name. The next utterance starts recording at once: neither a
  transcription nor a running task pauses the microphone.
- While an utterance is still being said, partial transcripts run about every
  quarter of a second. Each complete leading command two partials agree on
  (instant_chain.leading) is queued right away.
- The final transcript adds only what was not queued yet. Words that are no
  local command go to the planner once, with the whole sentence as a private
  hint.
- Later speech that is no command, no request and no question is somebody
  talking in the room: ignored, and the conversation stays open.

The work queue runs one request after another, whoever asked (the
conversation, the talk key, typed text). Danger is judged again when an item
leaves the queue. Every command after the first is announced to the client
(`wake.detected {follow}` then `wake.ended {heard}`) right before it runs, so
the client's one-use launch grant belongs to that command.

Nothing said is ever logged here: only counts and states.
"""

from __future__ import annotations

import asyncio
import re
import time
from collections import Counter, deque
from contextlib import suppress
from dataclasses import dataclass, field

from .. import instant, instant_grammar, instant_tidy, named_control, voice_latency
from ..audio.early import local_stt, partials_are_cloud
from ..audio.early_words import (
    _MULTIWORD_APP_CONTINUATIONS,
    has_quote,
    opposed,
    rest_after,
    trim_connective,
    words,
)
from ..audio.partials import PartialTicker, partial_ticker
from ..audio.stt import MissingSTTKey, SpeechOff, make_stt
from ..audio.local_speech import LocalSpeechError
from ..audio.utterance import _norm, clean_transcript, heard_speech, is_stop
from ..audio.vad import rms_dbfs
from ..audio.wake import after_name, is_filler, name_piece, strip_name
from ..decide.local import imperative
from ..instant_chain import leading
from ..sites import known_url, searching
from ..voice_latency import VoiceLatency
from . import routines
from .early_act import _clauses, _dangerous_anywhere, _launch_key, _only_polite, _stops, web_search
from .wake_listen import (
    CHIME_HOLD_S,
    JOINED_S,
    MAX_REQUEST_S,
    MAX_WAKE_CHUNK,
    RATE,
    REQUEST_HANGOVER_MS,
    REQUEST_PARTIAL_HANGOVER_MS,
    REQUEST_SHORT_HANGOVER_MS,
    WAIT_S,
    WakeRequest,
    log_wake,
    strip_chime,
)

MAX_IDLE_S = 120  # the most `talk_idle_s` may ask for
WATCH_S = 0.25  # the silence timer also runs when no audio comes (the app mutes the stream while Heffy speaks)
# Speech nobody meant for Heffy (a television) restarts the silence timer for
# ever. With nothing asked for this long, the conversation closes by itself.
IGNORED_S = 300.0
WORK_MAX = 8  # requests waiting for their turn
FINALS_MAX = 8  # recorded utterances waiting for their transcript

# Partials of a local model: it costs only CPU, so commands start while the sentence is still said.
PARTIAL_EVERY_S = 0.25
PARTIAL_MIN_NEW_S = 0.2
PARTIAL_IDLE_EVERY_S = 0.7  # nothing to do in what was said so far: no need to hurry
PARTIAL_IDLE_AFTER_S = 4.0  # of speech; the silence before it does not count
PARTIAL_READY_EVERY_S = 0.12  # a command is complete: only its end is missing
COMPLETE_HANGOVER_MS = 400  # the words so far are complete local commands
LAST_OPEN_AGE_S = 0.35  # an app name at the very end of a partial must hold this long, or be followed by a pause
COVER_S = 0.16  # a partial with this much audio after the last voiced sound already is the whole utterance
TAIL_S = 0.12  # a voice this short after a partial is the end of its last word, not one more word

JOIN_S = 4.0  # an utterance this soon after the last one may continue its sentence
JOIN_WORDS = 4  # a longer one is understood on its own
SQUEEZED_PAUSE_S = 0.2  # pauses inside two utterances heard again as one sentence
OPEN_SETTLE_S = 4.0  # the most a command waits for the app opened before it to come to the front
SETTLE_POLL_S = 0.02
CLIENT_READY_S = 0.35  # the client's word that it may act again; without it a shortcut waits for a picture

_now = time.monotonic  # the conversation's clock (tests replace it)

# Joining words a new utterance may start with. "ещё" is not one: "ещё раз" repeats a scroll.
_LEAD_WORDS = frozenset(_norm(w) for w in ("and", "then", "now", "also", "и", "а", "потом", "затем", "теперь"))
_JOINERS = frozenset(_norm(w) for w in ("and", "also", "then", "и", "ещё", "еще", "потом", "затем"))

# A request said without a word decide.local.imperative knows. Looked for among the first words only: later in a
# sentence the same words are usually a story, not a request.
_REQUEST = frozenset(
    _norm(w)
    for w in (
        "включи выключи запусти открой открывай открыть закрой закрыть сделай создай зайди перейди прокрути пролистай "
        "листай листни выбери поставь убери верни сверни разверни переключи скопируй вставь удали отправь скачай "
        "сохрани переименуй посчитай переведи прочитай прочти расскажи объясни подскажи скажи напомни поищи найди ищи "
        "покажи проверь позвони ответь запиши напиши впиши введи нажми кликни щёлкни добавь измени поменяй увеличь "
        "уменьши выдели обнови очисти отмени повтори заполни загрузи установи перемести закажи купи оплати собери "
        "сравни опиши нарисуй исправь "
        "run launch make create turn switch copy paste delete remove download save rename translate read tell explain "
        "remind check call reply add change increase decrease select refresh clear undo repeat fill upload install "
        "drag compare describe draw fix put set pause resume minimize maximize press tap enter visit navigate google "
        "look book order buy pay"
    ).split()
)
_QUESTION = frozenset(
    _norm(w)
    for w in (
        "что как где когда почему зачем кто какой какая какое какие какого какую сколько куда откуда чей чья чьё можешь "
        "можно умеешь what what's how where when why who which whose can could would is are do does did will"
    ).split()
)
_BARE_ADDRESS = re.compile(r"[\w-]+(?:\.[\w-]+)*\.[^\W\d_]{2,}(?:[/:?#]\S*)?")  # "example.com", said without https
# "Undo" is a shortcut, but while a task runs it means that task.
_CANCEL = frozenset(tuple(words(w)) for w in ("отмени", "отмени это", "отменить", "cancel that", "cancel it", "undo"))
_REQUEST_WORDS = 3  # how many first words may hold the verb ("а в хроме найди" is found by imperative())
_BUTTONS = frozenset({"press_named", "skip_ad"})  # found by their names among the controls of the window
# After these shortcuts the next words are often something to type or to look for: "новая вкладка, погода в Лондоне".
_TAKES_WORDS = frozenset(
    tuple(sorted(keys.split("+")))
    for keys in ("control+t", "control+n", "control+shift+n", "control+shift+p", "control+l", "control+f", "cmd+s")
)


def request_like(text: str) -> bool:
    """The words ask for something or ask a question: a later utterance of a
    conversation that does neither is talk in the room."""
    spoken = words(text)
    if not spoken:
        return False
    if imperative(text) or text.rstrip(" \"'»”").endswith(("?", "？")):
        return True
    return spoken[0] in _QUESTION or any(w in _REQUEST for w in spoken[:_REQUEST_WORDS])


def known_site(url: str) -> bool:
    """`url` is one of Heffy's own sites or a search on one of them."""
    if not instant.SCHEME.match(url):
        url = f"https://{url}"
    return known_url(url)


def warm_words() -> None:
    """Load the phrase tables. The first match builds them (a quarter of a second and more), and that must not
    happen while somebody waits for the first command."""
    for said in ("open Edge", "открой Edge", "новая вкладка"):
        instant_grammar.split_target(said)
        leading(said, lambda one: instant.match(one, platform="windows", app="chrome.exe"))


def squeeze(pcm: bytes, rate: int = RATE) -> bytes:
    """The sound with its long pauses cut short and the silence around it taken off. A speech model hears a lone
    "and Pinterest" badly; next to the words it belongs to, without the gap, it hears the sentence."""
    step = rate // 50 * 2
    frames = [pcm[i : i + step] for i in range(0, len(pcm) - step + 1, step)]
    levels = [rms_dbfs(f) for f in frames]
    if not levels:
        return b""
    gate = max(levels) - 32.0
    keep = max(1, round(SQUEEZED_PAUSE_S * 50 / 2))  # frames kept on each side of a pause
    voiced = [i for i, level in enumerate(levels) if level > gate]
    near = {j for i in voiced for j in range(i - keep, i + keep + 1)}
    return b"".join(f for i, f in enumerate(frames) if i in near)


def intent_key(intent) -> tuple:
    """What an instant command does, however it was spelled."""
    if intent.kind == "open":
        return ("open", _launch_key(intent.text))
    if intent.kind == "repeat":
        return ("repeat", intent.scale)  # it may have run since: how far it goes says nothing
    if intent.kind in _BUTTONS:
        return (intent.kind, *words(intent.text))  # "Save Draft" is the "save draft" that was pressed
    return (intent.kind, intent.text, intent.keys, intent.dx, intent.dy, intent.count, intent.pages)


# What the program in front may be called when a browser said by name is there.
_BROWSER_PROGRAMS = {
    "yandex": ("browser", "yandex"),
    "яндекс браузер": ("browser", "yandex"),
    "хром": ("chrome",),
    "эдж": ("edge",),
    "файрфокс": ("firefox",),
    "опера": ("opera",),
    "брейв": ("brave",),
}


@dataclass
class Command:
    text: str
    intent: object
    where: str = ""  # the browser it was said for ("a new tab in Chrome"): it runs nowhere else

    @property
    def key(self) -> tuple:
        return intent_key(self.intent)


@dataclass
class Split:
    """A sentence as local commands and the words after them."""

    commands: list[Command]
    rest: str


@dataclass
class Work:
    """One request waiting for its turn."""

    text: str
    trace: VoiceLatency = field(repr=False)
    kind: str = "wake"  # "wake" (the conversation) | "answer" (to a question back) | "user" (typed, talk key)
    intent: object | None = None  # the instant command it was heard as; None: for the planner
    hint: str = field(default="", repr=False)  # private: the whole sentence
    ended_at: float = 0.0  # when its utterance ended (the conversation's clock)
    context: dict | None = field(default=None, repr=False)  # kind "answer": the question
    user: bool = True  # kind "user": Session.start's own arguments
    voice: bool = False
    origin: str | None = None
    pointer: dict | None = None
    granted: bool = True  # kind "user": the client's launch grant may be used by this open
    where: str = ""  # the browser this command is for
    dropped: bool = False  # listening was turned off before it started


@dataclass
class Utterance(WakeRequest):
    """One stretch of speech in the conversation."""

    chime: bool = False  # the client's chime may be in its first moments (only the first after the name)
    looked: bool = False  # a second look found the name: all of it is in the recording, in any spelling
    voiced_at: int = 0  # bytes fed when the last voiced chunk ended
    began_at: float = 0.0
    ended_at: float = 0.0
    ticker: PartialTicker | None = field(default=None, repr=False)
    snap_fed: int = 0  # bytes fed when the newest partial's audio was copied
    partial_fed: int = -1  # the same, for the newest partial with a text
    raw: str = field(default="", repr=False)
    said: str | None = field(default=None, repr=False)  # the newest partial's words, name off
    complete: bool = False  # those words are complete local commands
    split: "Split" = field(default_factory=lambda: Split([], ""), repr=False)  # the same words as commands and rest
    last_open: tuple | None = field(default=None, repr=False)  # (key, bytes fed) of an app name at the very end
    ready: tuple | None = field(default=None, repr=False)  # (commands, bytes fed): they start as soon as a pause comes
    look: asyncio.Task | None = field(default=None, repr=False)  # reads the controls once a button is named
    controls: tuple | None = field(default=None, repr=False)  # what it read: (elements, frame size)
    done: list = field(default_factory=list, repr=False)  # keys of the commands already queued
    done_said: list = field(default_factory=list, repr=False)
    traced: bool = False
    stopped: bool = False  # a "stop" at its start was carried out already
    again: int = 0  # bytes fed when it was last heard again together with the utterance before it
    joined: bool = False  # that found the open its few words meant
    ended: bool = False
    dropped: bool = False
    pcm: bytes = field(default=b"", repr=False)

    def covered(self, fed: int) -> bool:
        return fed >= self.voiced_at + int(COVER_S * RATE) * 2

    def lead(self, pcm: bytes) -> bytes:
        """Speech that ran on from the name keeps the words said with it."""
        joined = self.started_at is not None and self.started_at <= JOINED_S * RATE * 2
        return (self.prefix if joined else b"") + pcm

    def drop(self) -> None:
        self.dropped = True
        self.pcm = b""
        if self.ticker is not None:
            self.ticker.close()


@dataclass
class Talk:
    """One open conversation."""

    word: str
    idle_s: int
    opened_at: float
    utterance: Utterance | None = None
    idle_since: float | None = None  # silence since; None while somebody speaks or something runs
    useful_at: float = 0.0  # the last time anything was asked for
    name_pending: bool = True  # the name's own wake.detected still waits for its wake.ended
    finals: deque = field(default_factory=deque)
    worker: asyncio.Task | None = None
    watch: asyncio.Task | None = None
    question: dict | None = None  # a question back the next utterance answers
    last_open: tuple | None = None  # (verb, when, key, audio) of an utterance that ended on an open
    planned: tuple | None = None  # (task id, Work) of the last planner request

    def hearing(self) -> bool:
        u = self.utterance
        return bool(self.finals) or self.worker is not None or (u is not None and u.started_at is not None)


class Talking:
    """Mixed into Session (server/session.py)."""

    warm_words = staticmethod(warm_words)

    def init_talk(self) -> None:
        self.talk: Talk | None = None
        self.talk_idle_s = 0  # from wake.start; 0: one request per name
        self.work: deque[Work] = deque()
        self._work_item: Work | None = None  # taken from the queue, not started yet
        self._work_task: asyncio.Task | None = None
        self._talk_stop_by: Utterance | None = None  # the utterance whose words are stopping the task now
        self._talk_opened: tuple | None = None  # (front app before, state reports before, when) of the last open
        self.state_reports = 0  # client.state messages so far
        self.app_open: int | None = None  # state_reports when the client said that the app it opened is in front
        self.shortcut_ready = False  # the request being started is a shortcut that needs no picture (_client_ready)

    def talk_client(self) -> bool:
        return "wake.talk" in self.capabilities

    async def _talk_state(self, talk: Talk, open_: bool, reason: str) -> None:
        await self.emit(
            "talk.state",
            open=open_,
            idle_s=talk.idle_s,
            left_s=float(talk.idle_s) if open_ else 0.0,
            reason=reason,
        )

    # ------------------------------------------------------------ open and close
    def talk_open(self, hit) -> None:
        """The name was heard: open the conversation. What is said with or right after the name is its first
        utterance."""
        now = _now()
        talk = Talk(hit.word, self.talk_idle_s, now, idle_since=now, useful_at=now)
        self.talk = talk
        talk.utterance = self._talk_utterance(talk, prefix=bytes(hit.prefix), chime=True)
        self.audio.clear()
        self._wake_terminal = True  # the old one-request path has nothing to end
        self.wake_sound = None
        self._wake_sound_seen.clear()
        self._wake_sound_open = False
        talk.watch = asyncio.create_task(self._talk_watch(talk))
        if hit.since:  # said during the second look, before the client's chime
            talk.utterance.looked = talk.utterance.chime_done = True
            step = int(0.02 * RATE) * 2
            for at in range(0, len(hit.since), step):
                self._talk_feed(talk, hit.since[at : at + step])
            talk.utterance.chime, talk.utterance.chime_done = True, False
        log_wake(f"conversation open ({talk.idle_s} s of silence close it)")
        self._wake_spawn(self.emit("wake.detected", word=hit.word, at=self.clock.now()))
        self._wake_spawn(self._talk_state(talk, True, "opened"))

    def talk_drop(self) -> Talk | None:
        """Forget the conversation and what it still wanted (sync, nothing is sent). Requests of the person's own
        (typed, talk key) keep their place in the queue; a running task goes on."""
        talk, self.talk = self.talk, None
        if talk is None:
            return None
        if talk.utterance is not None:
            talk.utterance.drop()
        for u in talk.finals:
            u.drop()
        talk.finals.clear()
        for task in (talk.watch, talk.worker):
            if task is not None and not task.done() and task is not asyncio.current_task():
                task.cancel()
        if self._work_item is not None and self._work_item.kind != "user":
            self._work_item.dropped = True
        kept = [w for w in self.work if w.kind == "user"]
        self.work.clear()
        self.work.extend(kept)
        self._voice_reset_pending = True  # the detector starts clean with the next chunk
        return talk

    async def talk_close(self, reason: str) -> None:
        talk = self.talk_drop()
        if talk is None:
            return
        log_wake(f"conversation closed ({reason})")
        if talk.name_pending:
            talk.name_pending = False
            await self.emit("wake.ended", heard=False)
        await self._talk_state(talk, False, reason)

    # ------------------------------------------------------------ the silence timer
    async def _talk_watch(self, talk: Talk) -> None:
        while self.talk is talk:
            await asyncio.sleep(WATCH_S)
            try:
                await self.talk_tick()
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # the client went away: closing drops the conversation
                log_wake(f"conversation timer: {type(exc).__name__}")

    async def talk_tick(self) -> None:
        """Silence closes the conversation. The timer holds while somebody speaks, a transcript is made or
        anything runs, and starts again after it."""
        talk = self.talk
        if talk is None:
            return
        now = _now()
        busy = self.work_busy()
        if busy:
            talk.useful_at = now
        elif now - talk.useful_at >= max(IGNORED_S, talk.idle_s):
            await self.talk_close("silence")
            return
        if talk.name_pending and now - talk.opened_at >= WAIT_S and not talk.hearing():
            # Nothing was asked with the name, or it waits behind a running task: the client's "heard" ends, the
            # conversation does not.
            await self._talk_name_over(False)
            if self.talk is not talk:
                return
        if busy or talk.hearing():
            talk.idle_since = None
            return
        if talk.idle_since is None:
            talk.idle_since = now
            await self._talk_state(talk, True, "heard")
        elif now - talk.idle_since >= talk.idle_s:
            await self.talk_close("silence")
            return

    async def _talk_name_over(self, heard: bool) -> None:
        """The one wake.ended the name's own wake.detected still waits for."""
        talk = self.talk
        if talk is None or not talk.name_pending:
            return
        talk.name_pending = False
        if heard:
            self._wake_terminal = False
            await self.wake_request_heard()
        else:
            await self.emit("wake.ended", heard=False)

    # ------------------------------------------------------------ the microphone
    def _talk_utterance(self, talk: Talk, *, prefix: bytes = b"", chime: bool = False) -> Utterance:
        u = Utterance(talk.word, prefix, chime=chime, chime_done=not chime)
        if talk.utterance is not None:
            u.vad.noise_db = talk.utterance.vad.noise_db  # the room did not change
        u.trace = VoiceLatency(self)
        return u

    async def talk_audio(self, payload: bytes, ts: float = 0.0) -> None:
        """Every microphone chunk while the conversation is open."""
        talk = self.talk
        u = talk.utterance
        if u.started_at is None and self.voice_answer_audio(payload, ts):
            await self.talk_tick()
            return  # a spoken yes or no to an open question (wake_listen.py)
        if not payload or len(payload) > MAX_WAKE_CHUNK:
            self._wake_dropped += 1
            if self._wake_dropped == 1:
                log_wake("audio over the bounds, dropped")
            return
        chunks = [payload]
        if not u.chime_done:
            u.pending.append(payload)
            u.pending_bytes += len(payload)
            if u.pending_bytes < int(CHIME_HOLD_S * RATE) * 2:
                return
            u.chime_done = True
            held, u.pending = u.pending, []
            clean = strip_chime(b"".join(held))
            chunks, at = [], 0
            for c in held:
                chunks.append(clean[at : at + len(c)])
                at += len(c)
        for chunk in chunks:
            self._talk_feed(talk, chunk)
        await self.talk_tick()

    def _talk_feed(self, talk: Talk, chunk: bytes) -> None:
        u = talk.utterance
        u.vad.hangover_ms, u.vad.short_hangover_ms = self._talk_hangover(u)
        u.fed += len(chunk)
        for ev in u.vad.feed(chunk, emit_speech=False):
            if ev.kind == "start" and u.started_at is None:
                u.started_at = u.fed
                u.began_at = _now()
                self._talk_listen_in(talk, u)
            elif ev.kind == "end":
                self._wake_mark_endpoint(u)
                self._talk_utterance_over(talk, u, ev.pcm)
                return
        if u.started_at is None:
            return
        if not u.vad._silent_samples:
            u.voiced_at = u.fed
        if u.ready is not None and u.covered(u.fed):
            self._talk_run_ready(talk, u)
        if u.ticker is not None and not u.covered(u.snap_fed):
            # A pause: hear the words so far now, not at the next tick. Once per pause (the copy moves snap_fed): there
            # is nothing more to hear in it, and the final would wait for one more transcript of the same words.
            u.ticker.poke(u.fed, hurry=u.covered(u.fed) and not partials_are_cloud(self.cfg))

    def _talk_hangover(self, u: Utterance) -> tuple[int, int]:
        """The pause that ends the utterance: short when the words so far are complete local commands and nothing
        was said since, else the request endpointer's own adaptive values."""
        if u.complete and u.partial_fed >= u.voiced_at:
            return COMPLETE_HANGOVER_MS, COMPLETE_HANGOVER_MS
        unfinished = u.ticker is not None and not u.ticker.closed
        return REQUEST_HANGOVER_MS, REQUEST_PARTIAL_HANGOVER_MS if unfinished else REQUEST_SHORT_HANGOVER_MS

    def _talk_utterance_over(self, talk: Talk, u: Utterance, pcm: bytes) -> None:
        """The pause came: the next utterance records at once, this one waits for its transcript."""
        u.ended, u.ended_at, u.pcm = True, _now(), u.lead(pcm)
        talk.utterance = self._talk_utterance(talk)
        if len(talk.finals) >= FINALS_MAX:
            talk.finals.popleft().drop()
            log_wake("transcripts fall behind: the oldest recording is dropped")
        self._talk_transcribe(talk, u)

    def _talk_transcribe(self, talk: Talk, u: Utterance) -> None:
        talk.finals.append(u)
        if talk.worker is None:
            talk.worker = asyncio.create_task(self._talk_finals(talk))

    def talk_overheard(self, text: str) -> None:
        """Words said while a yes or no was asked for that are neither: a new request, or "stop"."""
        talk = self.talk
        if talk is None:
            return
        u = self._talk_utterance(talk)
        u.ended, u.began_at, u.ended_at = True, _now(), _now()
        u.raw, u.partial_fed = text, int(COVER_S * RATE) * 2
        self._talk_transcribe(talk, u)

    # ------------------------------------------------------------ partial transcripts
    def _talk_listen_in(self, talk: Talk, u: Utterance) -> None:
        """Transcribe the utterance while it is still said, when the settings allow it."""

        def snapshot():
            if u.ended or u.dropped:
                return None
            pcm = u.vad.utterance()
            if not pcm:
                return None
            u.snap_fed = u.fed
            return u.lead(pcm)

        async def heard(raw):
            await self._talk_partial(talk, u, raw)

        try:
            fast = (
                {}
                if partials_are_cloud(self.cfg)  # a hosted model keeps its own bounds (cost)
                else {"every_s": PARTIAL_EVERY_S, "min_new_s": PARTIAL_MIN_NEW_S, "max_audio_s": MAX_REQUEST_S}
            )
            u.ticker = partial_ticker(
                self.cfg,
                stt=make_stt(self.cfg.stt, self.cfg),
                rate=RATE,
                snapshot=snapshot,
                on_partial=heard,
                ticker=PartialTicker,
                **fast,
            )
        except Exception as exc:
            u.ticker = None  # the final transcript still comes
            log_wake(f"no partial transcripts: {type(exc).__name__}")

    async def _talk_partial(self, talk: Talk, u: Utterance, raw: str) -> None:
        if self.talk is not talk or u.dropped:
            return
        fed = u.snap_fed
        before, u.said = u.said, self._talk_words(talk, u, raw)
        u.raw, u.partial_fed = raw, fed
        if u.ended:
            return  # the final takes it from here
        earlier, u.split = u.split, self._talk_split(u.said, self._talk_pressed(u.done))
        now = u.split
        u.complete = is_stop(u.said) or bool(now.commands) and not now.rest
        if u.ticker is not None and not partials_are_cloud(self.cfg):
            slow = not now.commands and fed - (u.started_at or fed) > PARTIAL_IDLE_AFTER_S * RATE * 2
            u.ticker.every_s, u.ticker.min_new_s = PARTIAL_IDLE_EVERY_S if slow else PARTIAL_EVERY_S, PARTIAL_MIN_NEW_S
        paused = u.covered(fed)  # said to the end of a pause: as good as a second partial that agrees
        u.ready = None
        if not paused:
            self._talk_get_ready(talk, u)
        if now.commands and now.commands[-1].intent.kind in _BUTTONS and self._talk_early_ok():
            self._talk_look(talk, u)
        if not u.said or (before is None and not paused):
            return
        if paused and not now.commands and not u.done and not u.covered(u.again) and self._talk_early_ok():
            u.again = fed
            joined = await self._talk_heard_again(talk, u, u.said, u.lead(u.vad.utterance()))
            if joined is not None and not u.ended and not u.dropped:
                u.joined = u.complete = True
                self._talk_queue(talk, u, [joined])
                return
        if is_stop(u.said) and (paused or is_stop(before)):
            if self.work_busy():
                await self._talk_spoken_stop(talk, u)
            return
        if not self._talk_early_ok():
            return
        ready: list[Command] = []
        for i, command in enumerate(now.commands):
            agreed = i < len(earlier.commands) and earlier.commands[i].key == command.key  # at the same place
            easy = paused and (self._talk_easy(command.intent) or self._talk_button(u, command))
            if not agreed and not easy and not (paused and self._talk_known_open(command)):
                break
            last = i == len(now.commands) - 1 and not now.rest
            if last and not easy and not self._talk_last_open(u, command, fed, paused):
                break
            ready.append(command)
        if not any(f is not u and self._talk_owes(f) for f in talk.finals):
            self._talk_queue(talk, u, ready)

    def _talk_easy(self, intent) -> bool:
        """It may start at the first pause. "Again" waits for the end: "again" is also how "again, but louder" begins."""
        return intent.kind != "repeat" and instant_grammar.easy(intent, self.platform)

    def _talk_look(self, talk: Talk, u: Utterance) -> None:
        """A button is named: read the controls of the window while the person still speaks, once per utterance. The
        click reads them again; this only tells whether more of the name can follow."""
        if u.look is not None or self.local or "ax.query" not in self.capabilities:
            return

        async def look():
            try:
                elements = await self.ax_query()
            except Exception as exc:  # the click looks for the button itself, at the end of the utterance
                log_wake(f"the controls of the window were not read: {type(exc).__name__}")
                return
            if self.talk is not talk or u.ended or u.dropped or not elements or len(elements) >= named_control.CUT_AT:
                return
            size = self.ax_frame
            u.controls = elements, tuple(size) if isinstance(size, list) and len(size) == 2 else None
            self._talk_get_ready(talk, u)

        u.look = asyncio.create_task(look())

    def _talk_button(self, u: Utterance, command: Command) -> bool:
        """The button is in the window under exactly this name, and no other name there goes on with the same words."""
        if u.controls is None or command.intent.kind not in _BUTTONS:
            return False
        elements, size = u.controls
        if command.intent.kind == "skip_ad":
            return named_control.skip_ad(elements, frame=size) is not None
        return named_control.complete(command.intent.text, elements, frame=size)

    def _talk_get_ready(self, talk: Talk, u: Utterance) -> None:
        """The newest partial holds complete commands and nothing else: they start as soon as a pause comes."""
        now, fed, u.ready = u.split, u.partial_fed, None
        if not now.commands or now.rest or not self._talk_early_ok():
            return
        if not all(self._talk_sure(u, c) for c in self._talk_new(u, now.commands)):
            return
        u.ready = now.commands, fed
        if u.covered(u.fed):
            self._talk_run_ready(talk, u)
        elif u.ticker is not None and not partials_are_cloud(self.cfg):
            u.ticker.every_s = u.ticker.min_new_s = PARTIAL_READY_EVERY_S

    def _talk_sure(self, u: Utterance, command: Command) -> bool:
        """A shortcut that loses nothing, a button whose whole name is in the window, or an open of something known by
        name: when a pause follows, it needs no second transcript. A number may still grow ("volume 3" is the
        beginning of "volume 30")."""
        intent = command.intent
        if intent.kind == "volume" or any(c.isdigit() for c in command.text):
            return False
        if self._talk_easy(intent) or self._talk_button(u, command):
            return True
        return (
            self._talk_known_open(command)
            and not searching(intent.text)
            and instant.clear_target(intent, command.text)
            and words(command.text)[-1] not in _MULTIWORD_APP_CONTINUATIONS
        )

    def _talk_run_ready(self, talk: Talk, u: Utterance) -> None:
        """The pause is here, and since the last partial there was hardly a sound: its commands are all that was said.
        Transcribing the pause once more would cost a fifth of a second."""
        (commands, fed), u.ready = u.ready, None
        if u.voiced_at - fed > int(TAIL_S * RATE) * 2 or any(f is not u and self._talk_owes(f) for f in talk.finals):
            return
        self._talk_queue(talk, u, commands)

    @staticmethod
    def _talk_owes(f: Utterance) -> bool:
        """An earlier utterance still waits for its final transcript and may ask for more: what was said after it
        waits too."""
        now = f.split
        return not now.commands or bool(now.rest) or len(f.done) < len(now.commands)

    @staticmethod
    def _talk_known_open(command: Command) -> bool:
        """An open of a site or an app Heffy knows by name: a misheard word is hardly ever one of those."""
        t = command.intent.text or ""
        if command.intent.kind != "open":
            return False
        if instant.SCHEME.match(t):
            return known_site(t)
        return instant.is_browser(t) or " ".join(t.casefold().split()) in instant._KNOWN_APPS

    def _talk_last_open(self, u: Utterance, command: Command, fed: int, paused: bool) -> bool:
        """The newest words may start already: an open of one clear thing, and only once its name stopped growing (or,
        at a pause, a shortcut that loses nothing: `easy`). Anything else that may still go on waits for the next
        words or the final."""
        if command.intent.kind != "open" or searching(command.intent.text):
            return False  # words to search for go on until the sentence is over
        first = u.last_open if u.last_open is not None and u.last_open[0] == command.key else (command.key, fed)
        u.last_open = first
        clear = instant.clear_target(command.intent, command.text)
        settled = paused or fed - first[1] >= LAST_OPEN_AGE_S * RATE * 2
        return clear and settled and words(command.text)[-1] not in _MULTIWORD_APP_CONTINUATIONS

    def _talk_early_ok(self) -> bool:
        """A partial may start something (a "Heard: ..." question in the way only makes it wait in the queue)."""
        return self.mode in ("background", "drive") and self.live is None and not self.guard_tripped()

    # ------------------------------------------------------------ what the words ask for
    def _talk_words(self, talk: Talk, u: Utterance, raw: str) -> str:
        """The words of a transcript: noise tags, the name, fillers and joining words before them taken off."""
        said = clean_transcript(raw)
        text = strip_name(after_name(said, talk.word) if u.looked else said, talk.word)
        if text != said and instant.open_head(said) and not instant.open_head(text):
            text = said  # "Open Chrome" is no "Owen, Chrome": the verb of a command is not the name
        text = instant_tidy.without_please(text)
        pieces = text.split()
        while len(pieces) > 1 and (
            is_filler(pieces[0])
            or _norm(pieces[0]) in _LEAD_WORDS
            or not _norm(pieces[0])
            or (u.stopped and is_stop(pieces[0]))
        ):
            pieces.pop(0)
        if len(pieces) > 1 and name_piece(pieces[0], talk.word):
            if leading(" ".join(pieces[1:]), self._talk_matcher())[0]:
                pieces.pop(0)  # "He open Edge", "Hy открой Pinterest": just the start of the name was written down
        if u.stopped and pieces and is_stop(" ".join(pieces)):
            return ""  # that stop was carried out while it was said
        if len(pieces) > 1 and (verb := pieces[0].rstrip(",.:;…")) != pieces[0] and instant.open_head(f"{verb} Edge"):
            pieces[0] = verb  # a breath after the verb ("Open, Pinterest.") is no end of the sentence
        return " ".join(pieces)

    @staticmethod
    def _talk_pressed(done) -> int:
        """How many buttons are among the commands of these keys."""
        return sum(key[0] in _BUTTONS for key in done)

    def _talk_split(self, text: str, pressed: int = 0) -> Split:
        """`text` as the local commands it starts with and the rest. `pressed`: buttons this sentence pressed already."""
        if not text:
            return Split([], "")
        match = self._talk_matcher()
        if named := instant_grammar.split_target(text):  # "a new tab in Chrome": open Chrome, then the tab
            steps = [Command(one, match(one), at) for one, at in ((f"открой {named[0]}", ""), (named[1], named[0]))]
            if all(c.intent is not None for c in steps):
                return Split(steps, "")
        said, rest = leading(text, match)
        commands = []
        for i, one in enumerate(said):
            intent = match(one)
            if intent is None:  # never expected; the planner takes it from here
                return Split(commands, " ".join([*said[i:], rest]).strip())
            commands.append(Command(one, intent))
        return Split(commands, rest)

    def _talk_matcher(self):
        """instant.match with exactly the limits Session.start puts on a request after the name. A browser that
        opens earlier in the same sentence, or is about to, counts as the app in front."""
        app = self.input_app()
        waiting = [w.intent for w in (*self.work, *([self._work_item] if self._work_item else [])) if w.intent]
        coming = any(map(self._opens_browser, waiting)) or (
            self._talk_opened is not None and _now() - self._talk_opened[2] < OPEN_SETTLE_S and self._talk_opened[3]
        )

        def match(said: str):
            nonlocal coming
            for where in (app, "chrome.exe") if coming else (app,):
                intent = instant.match(
                    said,
                    last_scroll=self.instant_scroll(),
                    now=self.clock.now(),
                    platform=self.platform,
                    app=where,
                    page=None if coming else self.input_page(),
                )
                if intent is None:
                    continue
                if intent.kind == "open":
                    if self.launch_direct() and instant.launchable(intent.text):
                        coming = coming or self._opens_browser(intent)
                        return intent
                elif self.wake_nav_intent(intent, said, where, self.mode):
                    return intent
            return None

        return match

    @staticmethod
    def _opens_browser(intent) -> bool:
        return intent.kind == "open" and bool(instant.SCHEME.match(intent.text) or instant.is_browser(intent.text))

    @staticmethod
    def _talk_new(u: Utterance, commands: list[Command]) -> list[Command]:
        """The commands of this utterance that were not queued yet."""
        done = Counter(u.done)
        new = []
        for c in commands:
            if done[c.key] > 0:
                done[c.key] -= 1
            else:
                new.append(c)
        # A button is pressed early only under its whole name, so another name at its place is a misheard one:
        # it must not be pressed twice.
        for c in [c for c in new if c.intent.kind in _BUTTONS][: Talking._talk_pressed(done.elements())]:
            new.remove(c)
        return new

    def _talk_queue(self, talk: Talk, u: Utterance, commands: list[Command]) -> None:
        for c in self._talk_new(u, commands):
            talk.question = None  # a new command: the words after it are no answer to an older question
            u.done.append(c.key)
            u.done_said.append(c.text)
            self._talk_put(talk, u, Work(c.text, self._talk_trace(u), intent=c.intent, where=c.where))

    def _talk_put(self, talk: Talk, u: Utterance, item: Work) -> None:
        item.ended_at = u.ended_at or _now()
        talk.useful_at = _now()
        log_wake(f"conversation: queued ({'command' if item.intent else item.kind}, {len(item.text)} characters)")
        self.work_put(item)

    def _talk_trace(self, u: Utterance) -> VoiceLatency:
        """The utterance's own marks belong to its first request; the others get fresh ones."""
        if u.traced or u.trace is None:
            return VoiceLatency(self)
        u.traced = True
        return u.trace

    # ------------------------------------------------------------ final transcripts, in order
    async def _talk_finals(self, talk: Talk) -> None:
        while talk.finals and self.talk is talk:
            u = talk.finals[0]
            try:
                with voice_latency.bind(u.trace):
                    await self._talk_finish(talk, u)
            except Exception as exc:
                log_wake(f"conversation: a transcript was not used ({type(exc).__name__})")
                with suppress(Exception):
                    await self.wake_failed(exc)
            if talk.finals and talk.finals[0] is u:
                talk.finals.popleft()
            u.pcm = b""
        talk.worker = None

    async def _talk_finish(self, talk: Talk, u: Utterance) -> None:
        text = None
        if u.ticker is not None:
            if u.covered(u.snap_fed):
                await u.ticker.settle()  # a partial of the whole utterance is on its way
            u.ticker.close()
        if u.partial_fed >= 0 and u.covered(u.partial_fed):
            text = u.raw
        if text is None:
            if not heard_speech(u.pcm, RATE):
                return
            try:
                text = await self.transcribe(u.pcm)
            except (MissingSTTKey, SpeechOff, LocalSpeechError) as exc:
                # Nothing said can be understood until the settings change: listening on would only repeat this.
                if self.talk is talk:
                    await self.listen_failed(exc, fallback=False)
                    await self.talk_close("off")
                return
            except Exception as exc:
                await self.listen_failed(exc, fallback=False)
                return
        if self.talk is not talk or u.dropped:
            return
        await self._talk_heard(talk, u, text)

    async def _talk_heard(self, talk: Talk, u: Utterance, raw: str) -> None:
        """What a finished utterance still asks for."""
        text = self._talk_words(talk, u, raw)
        if not text or is_filler(text):
            log_wake("conversation: nothing was asked")
            return
        voice_latency.mark("transcript")
        if is_stop(text) or _stops(text) or (self.planning is not None and tuple(words(text)) in _CANCEL):
            await self._talk_spoken_stop(talk, u)
            return
        clauses = _clauses(text)
        if len(clauses) > 1 and is_stop(clauses[0]) and (after := rest_after(clauses[0], text)):
            await self._talk_spoken_stop(talk, u, more=True)
            if self.talk is not talk:
                return
            text = after
        if u.joined and len(words(text)) <= JOIN_WORDS:
            talk.last_open = None
            pieces = text.split()  # those few words were the site or app already opened, and maybe one more command
            for i in range(1, len(pieces)):
                more = self._talk_split(" ".join(pieces[i:]))
                if more.commands and not more.rest:
                    self._talk_queue(talk, u, more.commands)
                    break
            return
        split = self._talk_split(text, self._talk_pressed(u.done))
        rest = "" if split.rest and (_only_polite(split.rest) or is_filler(split.rest)) else split.rest
        if not split.commands and not u.done:
            joined = self._talk_joined_open(talk, u, raw, text) or await self._talk_heard_again(talk, u, text, u.pcm)
            if self.talk is not talk or u.dropped:
                return
            if joined is not None:
                split, rest = Split([joined], ""), ""
            elif self.act_now_request(text):
                talk.useful_at = _now()
                await self._talk_name_over(True)
                await self.emit("voice.mode", text=text, origin="wake")
                return
            elif self._talk_answer(talk, u, text):
                return
            elif not talk.name_pending and not request_like(text):
                if not self._talk_amend(talk, u, text):
                    log_wake("conversation: talk in the room, ignored")
                return
        if rest and split.commands and self._explains(split.commands[-1].intent, rest):
            log_wake("conversation: the rest of the sentence only explains the command")
            rest = ""
        self._talk_queue(talk, u, split.commands)
        last = split.commands[-1] if split.commands and not rest else None
        verb = instant.open_head(last.text) if last is not None and last.intent.kind == "open" else None
        talk.last_open = (verb, u.ended_at, last.key, u.pcm) if verb else None
        if rest:
            self._talk_put(talk, u, Work(rest, self._talk_trace(u), hint=self._talk_hint(u, text, rest)))

    def _explains(self, intent, rest: str) -> bool:
        """ "Сделай потише, уши режет": words after a shortcut that ask for nothing are no task for the model."""
        if not instant_grammar.easy(intent, self.platform) and intent.kind != "system":
            return False
        return tuple(sorted(intent.keys)) not in _TAKES_WORDS and not request_like(rest)

    @staticmethod
    def _talk_hint(u: Utterance, text: str, rest: str) -> str:
        """What the planner is told about the rest of a sentence. Private: it holds the person's words."""
        return Talking._parts_hint(u.done_said, text, rest)

    @staticmethod
    def _parts_hint(done: list[str], text: str, rest: str) -> str:
        if not done:
            return ""
        return (
            f"The person's complete spoken request was {text!r}. These parts of it already ran, in this order: "
            f"{done!r}. The remaining words are {rest!r}: do what they ask for, use what is already open, "
            "and do not repeat those parts."
        )

    def _talk_joined_open(self, talk: Talk, u: Utterance, raw: str, text: str) -> Command | None:
        """ "open Edge" (a pause) "and Pinterest": the verb of the sentence before still holds. Only right after it,
        and only for a joining word or a site Heffy knows: a bare name said in the room opens nothing."""
        if talk.last_open is None or u.began_at - talk.last_open[1] > JOIN_S or has_quote(text) or opposed(text):
            return None
        first = words(strip_name(clean_transcript(raw), talk.word))[:1]
        name = trim_connective(text)
        said = f"{talk.last_open[0]} {name}"
        intent = self._talk_matcher()(said)
        if intent is None or intent.kind != "open" or not instant.clear_target(intent, name):
            return None
        if not (first and first[0] in _JOINERS) and not (instant.SCHEME.match(intent.text) and known_site(intent.text)):
            return None
        return Command(said, intent)

    async def _talk_heard_again(self, talk: Talk, u: Utterance, text: str, mine: bytes) -> Command | None:
        """ "open Edge" (a pause) "and Pinterest", where the short second part alone came out as other words
        ("interesting"): hear both parts again as one sentence. Only a site or an app Heffy knows counts."""
        opened = talk.last_open
        if opened is None or not opened[3] or not mine or not local_stt(self.cfg):
            return None
        if u.began_at - opened[1] > JOIN_S or len(words(text)) > JOIN_WORDS or request_like(text) or is_stop(text):
            return None
        try:
            both = clean_transcript(await self.transcribe(squeeze(opened[3]) + squeeze(mine)))
        except Exception:
            return None  # what was heard the first time stands
        if self.talk is not talk or has_quote(both) or opposed(both):
            return None
        split = self._talk_split(self._talk_words(talk, u, both))
        if split.rest or len(split.commands) < 2:
            return None
        last = split.commands[-1]
        return last if last.key != opened[2] and self._talk_known_open(last) else None

    def _talk_answer(self, talk: Talk, u: Utterance, text: str) -> bool:
        """The planner asked something back: the next words are the answer, whatever they are."""
        from .dispatch import FOLLOWUP_TTL_S

        question, talk.question = talk.question, None
        if question is None or self.mode != question["mode"] or self.clock.now() - question["when"] > FOLLOWUP_TTL_S:
            return False
        self._talk_put(talk, u, Work(text, self._talk_trace(u), kind="answer", context=question))
        return True

    def _talk_amend(self, talk: Talk, u: Utterance, text: str) -> bool:
        """ "find cats" (a pause) "on Pinterest": words right after a planner request that is not over belong to
        it. Never dangerous ones."""
        if talk.planned is None or len(words(text)) > 8 or _dangerous_anywhere(text):
            return False
        task_id, item = talk.planned
        if u.began_at - item.ended_at > JOIN_S:
            return False
        whole = f"{item.text} {text}"
        if task_id is None:
            if item not in self.work:
                return False
            item.text = whole  # still waiting for its turn
        elif self.planning is not None and self.current == task_id:
            self.planning.amend_request(
                whole, f"The person went on after a pause. The complete request is now: {whole!r}. Do not repeat steps."
            )
            item.text = whole
        else:
            return False
        item.ended_at = u.ended_at
        talk.useful_at = _now()
        log_wake("conversation: joined to the running request")
        return True

    def talk_question(self, task_id, question: str, earlier: str) -> bool:
        """The planner asks something back. In an open conversation the microphone already listens: the client opens
        no answer window of its own, the next utterance is the answer."""
        talk = self.talk
        if talk is None:
            return False
        talk.question = {
            "question_id": f"talk_{task_id}",
            "task_id": task_id,
            "question": str(question or ""),
            "earlier": str(earlier or ""),
            "when": self.clock.now(),
            "mode": self.mode,
        }
        return True

    # ------------------------------------------------------------ stop
    async def _talk_spoken_stop(self, talk: Talk, u: Utterance, more: bool = False) -> None:
        """ "stop": the task and everything waiting go. With nothing running it ends the conversation instead.
        `more`: the same sentence goes on with a request."""
        busy = self.work_busy()
        u.stopped = True
        talk.useful_at = _now()
        await self._talk_name_over(True)
        self._wake_sound_open = False
        if busy:
            self._talk_stop_by = u
            try:
                await self.stop()
            finally:
                self._talk_stop_by = None
            await self.wake_stop_heard("silent")
        elif not more:
            await self.talk_close("stop")

    def talk_stopping(self) -> bool:
        """Session.stop() begins: the queue goes, and what was said before the stop. True when the conversation
        ends with it (nothing was running)."""
        idle = self.talk is not None and not self.work_busy()
        self.work.clear()
        task, self._work_task = self._work_task, None
        if task is not None and task is not asyncio.current_task():
            task.cancel()
        self._work_item = None
        talk = self.talk
        if talk is None:
            return False
        talk.question = talk.planned = talk.last_open = None
        spoken = self._talk_stop_by
        if spoken is not None and talk.finals and talk.finals[0] is spoken:
            return False  # words said after that stop are new requests: their recordings stay
        for f in talk.finals:
            f.drop()
        talk.finals.clear()
        if talk.worker is not None and talk.worker is not asyncio.current_task():
            talk.worker.cancel()
            talk.worker = None
        if spoken is None and talk.utterance is not None:
            talk.utterance.drop()  # Esc: the sentence being said goes too
            talk.utterance = self._talk_utterance(talk)
        return idle

    # ------------------------------------------------------------ the work queue
    def work_busy(self) -> bool:
        """Something runs, waits for its turn or waits for the person's yes."""
        asked = self.wake_question
        return bool(
            self.turn_busy() or self.work or self._work_item is not None or (asked is not None and not asked.done())
        )

    def work_put(self, item: Work) -> None:
        if len(self.work) >= WORK_MAX:
            raise ValueError("busy: too many requests are waiting, stop them or try again in a moment")
        self.work.append(item)
        if item.intent is None and item.kind == "wake" and self.talk is not None:
            self.talk.planned = (None, item)
        if self._work_task is None or self._work_task.done():
            self._work_task = asyncio.create_task(self._work_run())

    async def person_start(self, text: str, *, user: bool = True, voice: bool = False, origin: str | None = None):
        """A typed or talk-key request. While something runs, a client with `wake.talk` has it wait for its turn
        instead of being refused."""
        if user and origin is None and (parts := self._person_parts(text)) is not None:
            self._person_queue(parts, text, voice=voice)
            return None
        waits = self.turn_busy() or bool(self.work) or self._work_item is not None
        if not self.talk_client() or not waits or self.stopping or not text.strip():
            more = {"voice": True} if voice else {}
            return await self.start(text, user=user, **more, **({"origin": origin} if origin else {}))
        pointer, self.request_pointer = self.request_pointer, None
        trace = voice_latency.current() or VoiceLatency(self)
        # The client's one launch grant belongs to its newest request, not to the one that waited longest.
        granted = not (user and origin is None and self._opens_ungranted())
        self.work_put(
            Work(text, trace, kind="user", user=user, voice=voice, origin=origin, pointer=pointer, granted=granted)
        )
        log_wake("a request of the person's own waits for its turn")
        return None

    def _opens_ungranted(self) -> bool:
        """An open may go out as an ordinary line of this mode, without the client's launch grant."""
        return self.mode in ("background", "drive") and not self.target_app and self.launch_direct()

    def _person_parts(self, text: str) -> Split | None:
        """A typed or talk-key request as local commands and the rest, None when it runs as it is: one plain
        command, a task for the planner, or anything dangerous."""
        if (
            not self.talk_client()
            or not self._opens_ungranted()
            or self.live is not None
            or self.stopping
            or _dangerous_anywhere(text)
            or self.act_now_request(text)
            or routines.match(self.routines, text)
        ):
            return None
        split = self._talk_split(text)
        if not split.commands or (len(split.commands) == 1 and not split.rest and instant.spoken_command(text) == text):
            return None
        return split

    def _person_queue(self, split: Split, text: str, *, voice: bool, done: tuple[str, ...] = ()) -> None:
        """Every part of the person's own request in order. A talk key gives the client one launch grant: the first
        open has it, the others go out as ordinary lines."""
        trace = voice_latency.current() or VoiceLatency(self)
        self.request_pointer = None
        free = not self.work_busy()
        said = list(done)
        for i, c in enumerate(split.commands):
            granted = voice and free and i == 0 and c.intent.kind == "open"
            short = instant.spoken_command(c.text, self.platform)
            self.work_put(Work(short, trace, kind="user", voice=voice, intent=c.intent, granted=granted, where=c.where))
            said.append(c.text)
            trace = VoiceLatency(self)
        if split.rest and not (_only_polite(split.rest) or is_filler(split.rest)):
            hint = self._parts_hint(said, text, split.rest)
            self.work_put(Work(split.rest, trace, kind="user", voice=voice, hint=hint))
        log_wake(f"a request of the person's own: {len(split.commands)} commands{', and a task' if split.rest else ''}")

    def person_rest(self, started: str, text: str) -> bool:
        """The final words of a talk-key request whose first open already ran (early_act.py): the other local
        commands of the sentence follow at once. False when today's path takes the rest."""
        first = instant.match(started, platform=self.platform)
        split = self._person_parts(text)
        if split is None or first is None or first.kind != "open":
            return False
        now = split.commands[0].intent
        if now.kind != "open":
            return False
        if intent_key(now) == intent_key(first):
            split = Split(split.commands[1:], split.rest)
        elif not (searching(now.text) and now.text.startswith(first.text)):
            return False  # another name than the one that opened
        if not split.commands:
            return False
        self._person_queue(split, text, voice=True, done=(started,))
        return True

    async def _work_run(self) -> None:
        """One request after another, until none waits."""
        me = asyncio.current_task()
        try:
            while self.work:
                await self._work_turn()
                if not self.work:
                    break
                item = self._work_item = self.work.popleft()
                try:
                    with voice_latency.bind(item.trace):
                        self.voice_latency = item.trace
                        await self._work_start(item)
                except Exception as exc:
                    if isinstance(exc, ValueError) and self.turn_busy():
                        self.work.appendleft(item)  # somebody else took the turn meanwhile (an MCP client)
                    else:
                        await self._work_failed(item, exc)
                finally:
                    if self._work_task is me:
                        self._work_item = None
        finally:
            if self._work_task is me:
                self._work_task = None
        if not self.work_busy() and self.status not in ("", "Listening", "Paused"):
            await self.label("Listening")  # held back while requests waited (label())

    async def _work_turn(self) -> None:
        """Wait until nothing runs and no "Heard: ..." waits for its answer."""
        while True:
            for task in (self.job, self.wake_question):
                if task is not None and not task.done():
                    await asyncio.wait({task})
                    break
            else:
                if not self.turn_busy():
                    return
                await asyncio.sleep(0.02)  # a Live act, or a stop on its way

    async def _work_failed(self, item: Work, exc: Exception) -> None:
        from .dispatch import DryRunOnly, MissingKey

        log_wake(f"a waiting request did not start ({type(exc).__name__})")
        if item.kind != "user" or item.voice or isinstance(exc, (MissingKey, DryRunOnly)):
            await self.wake_failed(exc)
            return
        self.last_error = f"{type(exc).__name__}: {exc}"[:300]
        await self.emit("error", code="task", message=str(exc)[:300])

    async def _work_start(self, item: Work) -> None:
        if item.kind == "user":
            more = {} if item.granted else {"granted": False}
            if item.hint:
                more["private_hints"] = (item.hint,)
            if item.intent is not None and item.intent.kind == "open":
                self._talk_opened = (self.front_app(), self.state_reports, _now(), self._opens_browser(item.intent))
            elif item.intent is not None:
                await self._work_front(item)
                if not self._work_in_place(item):
                    return
            self.request_pointer = item.pointer
            await self.start(item.text, user=item.user, voice=item.voice, origin=item.origin, **more)
            return
        talk = self.talk
        if talk is None or self.live is not None or self.guard_tripped():
            return
        opens = item.intent is not None and item.intent.kind == "open"
        if not opens:
            await self._work_front(item)
            if not self._work_in_place(item):
                return
        if self.talk is not talk:
            return  # listening was turned off meanwhile
        self.idle()
        await self._talk_announce(talk)
        ready = (
            item.kind != "answer"
            and item.intent is not None
            and (
                instant_grammar.easy(item.intent, self.platform)
                # A button is looked for among the controls of the window, not in the picture.
                or (item.intent.kind in instant.CONTROL_CLICKS and "ax.at" in self.capabilities)
            )
            and await self._client_ready()
        )
        if self.talk is not talk or self.guard_tripped():
            return
        origin, more = "wake", {}
        if item.kind == "answer":
            # The question's own context, claimed by start() like a recorded answer.
            origin = "follow_up"
            self.followup_answer = {
                "context": item.context,
                "task_id": item.context["task_id"],
                "question_id": item.context["question_id"],
                "recording_id": "talk",
            }
        elif item.hint:
            more["private_hints"] = (item.hint,)
        if opens:
            front = self.front_app()
            self._talk_opened = (front, self.state_reports, _now(), self._opens_browser(item.intent))
        before = self.current
        self.shortcut_ready = ready
        try:
            # Judged now, not when it was heard: the words decide whether it is asked first.
            await self.wake_heard_request(item.text, origin=origin, ask=_dangerous_anywhere(item.text), **more)
        finally:
            self.shortcut_ready = False
        if item.intent is None and self.current is not None and self.current != before:
            talk.planned = (self.current, item)

    async def _talk_announce(self, talk: Talk) -> None:
        """Right before a command runs: the client takes a fresh frame, reports the sound and gives this one
        command its launch grant."""
        self.wake_sound = None
        self._wake_sound_seen.clear()
        self._wake_sound_open = True
        if talk.name_pending:
            await self._talk_name_over(True)
            return
        self._wake_terminal = True
        await self.emit("wake.detected", word=talk.word, at=self.clock.now(), follow=True)
        self.wake_heard_t = self.clock.now()
        await self.emit("wake.ended", heard=True)

    async def _client_ready(self) -> bool:
        """The client took the request, so a stop before it is over, and its state has followed the app in front all
        through the conversation (capability wake.talk.state): a shortcut needs no picture of the screen then."""
        if "wake.talk.state" not in self.capabilities:
            return False
        if self.wake_sound is None:
            try:
                async with asyncio.timeout(CLIENT_READY_S):
                    await self._wake_sound_seen.wait()
            except TimeoutError:
                return False
        return True

    def note_app_open(self, observed) -> None:
        """The client answers an open of an app once its window is in front; a page or a folder comes later."""
        opened = isinstance(observed, dict) and observed.get("open") == "app"
        self.app_open = self.state_reports if opened else None

    async def _work_front(self, item: Work) -> None:
        """A command right after an open is for what opens: wait until the client reports it in front."""
        opened = self._talk_opened
        if opened is None or (item.intent is not None and instant_grammar.anywhere(item.intent)):
            return
        front, reports, at, _ = opened
        while _now() - at < OPEN_SETTLE_S:
            now = self.front_app()
            settled = (
                (isinstance(now, str) and now != front)
                or (self.app_open is not None and self.state_reports > self.app_open)
                or self.state_reports >= reports + 2
            )
            if settled and (item.intent is None or self._front_takes(item, now)):
                break
            await asyncio.sleep(SETTLE_POLL_S)
        if self._talk_opened is opened:
            self._talk_opened = None

    def _work_in_place(self, item: Work) -> bool:
        """ "Close this tab in Firefox" closes nothing in another browser when Firefox did not come forward."""
        if not item.where:
            return True
        front = str(self.input_app() or "").casefold()
        if any(name in front for name in _BROWSER_PROGRAMS.get(item.where.casefold(), (item.where.casefold(),))):
            return True
        log_wake("a command for one browser was not run: another program is in front")
        return False

    def _front_takes(self, item: Work, front) -> bool:
        app = self.target_app or (front if isinstance(front, str) else None)
        intent = instant.match(
            item.text,
            last_scroll=self.instant_scroll(),
            now=self.clock.now(),
            platform=self.platform,
            app=app,
            page=self.input_page(),
        )
        return self.wake_nav_intent(intent, item.text, app, self.mode)

    def plain_search(self, text: str) -> bool:
        """A web search whose words only sound dangerous ("google how to delete a file")."""
        return web_search(text) and not _dangerous_anywhere(text)

    def known_launch(self, text: str) -> bool:
        """An app or folder by its name, or a site Heffy knows: it opens whatever this computer is playing (rule
        zero). Any other web address keeps the question."""
        intent = instant.match(text, platform=self.platform)
        if intent is None or intent.kind != "open" or not instant.launchable(intent.text):
            return False
        address = instant.SCHEME.match(intent.text) or _BARE_ADDRESS.fullmatch(intent.text.strip())
        return not address or known_site(intent.text)
