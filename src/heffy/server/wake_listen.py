"""Wake word in a session: `wake.start`, `wake.stop` and the audio between them.

Before the name is heard, microphone audio (media kind 2) goes to the local
detector (audio/wake.py) and stays on this computer. The detector's `local`
must be True or `wake.start` is refused. A sound that comes close to the name
is shown once more to the speech model, when that one runs here too
(`_wake_second_look`). Once the name is heard, what follows is
recorded like push to talk until the speaker pauses (EnergyVAD, at most
MAX_REQUEST_S), then transcribed. "Heffy, stop" stops the running task like
the Stop button, and the client is told a spoken stop was heard.

Any other request is not one the person made with a key (S17): any voice the
microphone picks up, a video or a call included, can say the name. It becomes
a task with origin "wake" (no instant command, confirmations always on, never
in Memory), and only hands-free when the client says this computer was not
playing sound meanwhile (`wake.sound` "silent"). Playing, unknown, or no
report at all (an older client): the brain asks first ("Heard: ...",
`confirm.request` with `wake: true`) and only a yes starts it.
"""

from __future__ import annotations

import asyncio
import math
import struct
import time
import re
import uuid
from dataclasses import dataclass, field

from .. import instant, voice_latency
from ..audio import local_speech, wake
from ..audio.utterance import SILENCE_DBFS
from ..audio.vad import EnergyVAD, rms_dbfs
from ..voice_latency import VoiceLatency

RATE = 24000
MAX_REQUEST_S = 30.0  # one shared deadline for a whole detection, retries included
WAIT_S = 6.0  # the name alone, then nothing this long: no request
# B4: after the name Heffy listens until the person really says the request.
# A transcript that is only the name or filler words ("Okay.") is not a
# request: the recording opens again, all within the same MAX_REQUEST_S
# deadline of the detection, and the words said while the last transcript was
# made are replayed through the VAD. The replay keeps going through any
# number of filler transcripts until it reaches real speech or the buffer /
# 30 s cap ends; nothing buffered after a filler is dropped. A try that hears
# nothing real ends quietly, and the name listens again.
TAIL_S = 6.0  # audio kept while a possible filler's transcript is made
# The silence that ends a request (B4: people pause between words; MAX_REQUEST_S still bounds the whole request).
# Adaptive endpoint: a short, clear request ends after REQUEST_SHORT_HANGOVER_MS,
# while a paused / longer / soft or uncertain one keeps the full wait so the
# rest of the sentence and soft last words are not cut off.
REQUEST_HANGOVER_MS = 3500
REQUEST_SHORT_HANGOVER_MS = 750
REQUEST_PARTIAL_HANGOVER_MS = 1600  # pause grace while a partial command may still be unfinished
REQUEST_SHORT_MIN_SPEECH_MS = 250
REQUEST_SHORT_SPEECH_MS = 650
REQUEST_MAX_SPEECH_MS = 2500
REQUEST_CLEAR_DB = -30.0
REQUEST_SOFT_DROP_DB = 10.0
REQUEST_SEPARATED_MS = 200
REQUEST_MARGIN_DB = 8.0  # above the noise floor: quiet syllables keep the request open (the VAD default is 12)
HANGOVER_MS = 700  # the pause that ends a spoken yes/no answer (push to talk ends on release instead)
JOINED_S = 0.3  # speech this soon after the name runs on from it: keep the words said with it
# The client plays its own short chime right after wake.detected; the
# microphone hears it. Its known waveform is stripped from the start of the
# request before the VAD, so the echo alone never starts speech while words
# over it still do (tts.rs chime_samples: two notes, 90 ms + 120 ms at 24 kHz).
CHIME_HOLD_S = 0.5  # the start of a request held this long to find and strip the chime
LOOK_QUIET_S = 0.3  # around a short sound: the speech model finds a name in 91 of 120 such sounds instead of 80
CHIME_MATCH = 0.35  # normalized correlation from which the waveform counts as the echo
CHIME_GAIN = (0.05, 4.0)  # an echo can be much quieter or louder than the played samples
_chime_wave: list[int] | None = None
_np = None
WAKE_SOUND_WAIT_S = 3.0  # the client's wake.sound after the transcript; none by then: "unknown"
WAKE_ASK_S = 30.0  # "Heard: ..." waits this long for a yes, then it is dropped
# 026-B5: the answer window after a question back. The client listens about
# 8 s and ends the recording itself; this bound only closes the window if a
# client never does (so the microphone is never held for the answer alone).
FOLLOWUP_WINDOW_S = 20.0
# B2: a spoken yes or no for a confirmation counts only this long after the
# question was heard, and only while the computer itself is silent.
WAKE_ANSWER_S = 6.0
# B2 re-review: after the answer audio and its transcription, wait this long
# for a fresh silent report whose measured interval covers the answer's audio
# timestamps. An older client without coverage times out and needs a click.
VOICE_COVER_WAIT_S = 1.0
VOICE_YES = frozenset({"да", "давай", "yes"})
VOICE_NO = frozenset({"нет", "отмена", "no"})
_WORD = re.compile(r"[a-zа-яё]+", re.I)
SOUNDS = ("silent", "playing", "unknown")
MAX_HEARD_CHARS = 500  # the most of a heard request the question shows
# S22: after the name with nothing said after it (a sound-alike in a video),
# further detections are ignored this long; longer for each such one in a row.
COOLDOWN_S = (5.0, 15.0, 30.0, 60.0)
_monotonic = time.monotonic
# S23: the detector runs on a worker thread, and what it is fed is bounded: no
# chunk over a second, and no faster than WAKE_RATE x real time after a
# WAKE_BURST_S head start (a client that floods audio cannot spin the CPU).
MAX_WAKE_CHUNK = RATE * 2
WAKE_RATE = 1.25
WAKE_BURST_S = 5.0
# What the log may say about how the detector hears (and nothing else): at
# most one line every DIAG_S, only after the gate was open, with the input
# level, the gate and how close each model came to its threshold. No audio,
# no words, no partial transcript (tests/test_wake_hear.py holds it to that).
DIAG_S = 5.0
# Two more lines say whether audio arrives at all (the app mutes the stream
# while Heffy speaks, and nothing else would show a stream that stays muted):
# once after each start, the first DIAG_S of audio even with the gate shut,
# and a gap of WAKE_GAP_S or more between chunks when audio comes back.
WAKE_GAP_S = 3.0
# "Test the name" (wake.test.start): the detector listens for TEST_S of audio
# and says whether it heard the name; nothing is kept, transcribed or started.
TEST_S = 10.0
TEST_WAIT_S = 5.0  # extra wall time for the microphone to open and deliver
TEST_LEVEL_S = 0.2  # wake.test.level at most this often
TEST_TAIL_S = 2.0  # after the result, the stream is dropped this long (or until wake.test.stop)
QUIET_DB = -45.0  # a test whose loudest moment stays under this: too quiet
TEST_HINTS = {
    "quiet": "The microphone hears you very quietly. Move closer to it or turn its level up in Windows sound settings.",
    "close": "The name was close but under the threshold. Say it a little slower, on its own. Only if that does not help, try the High sensitivity.",
    "close_high": "The name was close but under the threshold. Say it once more, a little slower.",
    "higher": "Say the name on its own, stressing its first syllable. Only if that does not help, try the High sensitivity.",
    "say": "Say the name on its own, stressing its first syllable.",
    "no_audio": "No sound came from the microphone. Check the microphone in Settings > Voice.",
}


def voice_answer(text: str) -> str | None:
    """The answer a short spoken reply gives: "yes", "no", or None (not an
    answer, or too ambiguous). Russian and English, whole words only: "да",
    "давай", "yes" / "нет", "отмена", "no"."""
    words = _WORD.findall(text.casefold())
    yes = any(w in VOICE_YES for w in words)
    no = any(w in VOICE_NO for w in words)
    if yes and not no:
        return "yes"
    if no and not yes:
        return "no"
    return None


def default_detector(word: str, sensitivity: str):
    """The detector on this computer; WakeError when it cannot listen."""
    with wake.making():
        if why := wake.problem():
            raise wake.WakeError(why)
        return wake.WakeDetector(word, sensitivity)


def chime_pcm() -> bytes:
    """The client's wake chime waveform (tts.rs chime_samples), 24 kHz mono PCM16."""
    global _chime_wave
    if _chime_wave is None:
        samples: list[int] = []
        for freq, ms in ((659.25, 90.0), (880.0, 120.0)):
            n = int(RATE * ms / 1000.0)
            edge = int(RATE * 0.012)
            for i in range(n):
                env = min(1.0, min(i, n - 1 - i) / edge)
                samples.append(int(math.sin(math.tau * freq * i / RATE) * env * 3200.0))
        _chime_wave = samples
    return struct.pack(f"<{len(_chime_wave)}h", *_chime_wave)


def trailing_silence_s(pcm: bytes, rate: int = RATE) -> float:
    """Seconds of quiet audio at the end of a finished recording (20 ms
    frames below the same silence floor heard_speech uses)."""
    step = max(2, rate // 50 * 2)
    end = len(pcm) // 2 * 2
    silent = 0
    while end > 0:
        start = max(0, end - step)
        if rms_dbfs(pcm[start:end]) > SILENCE_DBFS:
            break
        silent += end - start
        end = start
    return silent / 2 / rate


def strip_chime(pcm: bytes) -> bytes:
    """Remove the client's own chime echo from the start of request audio.
    Finds the played waveform wherever it starts in the held window and
    subtracts the best-fitting copy of it: chime alone becomes silence, words
    spoken over it stay. Audio without the chime is returned unchanged."""
    global _np
    template = chime_pcm()
    if len(pcm) < len(template) or len(pcm) % 2:
        return pcm
    if _np is None:
        import numpy as np

        _np = np
    np = _np
    x = np.frombuffer(pcm, dtype="<i2").astype(np.float64)
    t = np.frombuffer(template, dtype="<i2").astype(np.float64)
    length = len(t)
    energy = float(np.dot(t, t))
    if energy <= 0:
        return pcm
    corr = np.correlate(x, t, mode="valid")
    prefix = np.concatenate((np.zeros(1), np.cumsum(x * x)))
    win = prefix[length:] - prefix[:-length]
    norm = corr / np.sqrt(np.maximum(win, 1e-9) * energy)
    at = int(np.argmax(norm))
    if float(norm[at]) < CHIME_MATCH:
        return pcm
    gain = float(corr[at]) / energy
    if not CHIME_GAIN[0] <= gain <= CHIME_GAIN[1]:
        return pcm
    x[at : at + length] -= gain * t
    return np.clip(np.rint(x), -32768, 32767).astype("<i2").tobytes()


@dataclass
class WakeRequest:
    word: str
    prefix: bytes  # what the detector heard right after the name
    vad: EnergyVAD = field(
        default_factory=lambda: EnergyVAD(
            rate=RATE,
            margin_db=REQUEST_MARGIN_DB,
            hangover_ms=REQUEST_HANGOVER_MS,
            max_utterance_s=MAX_REQUEST_S,
            adaptive=True,
            short_hangover_ms=REQUEST_SHORT_HANGOVER_MS,
            short_min_speech_ms=REQUEST_SHORT_MIN_SPEECH_MS,
            short_speech_ms=REQUEST_SHORT_SPEECH_MS,
            max_speech_ms=REQUEST_MAX_SPEECH_MS,
            clear_db=REQUEST_CLEAR_DB,
            soft_drop_db=REQUEST_SOFT_DROP_DB,
            separated_ms=REQUEST_SEPARATED_MS,
        )
    )
    heard: int = 0  # bytes since the start of this try
    started_at: int | None = None  # bytes fed to this VAD when speech started
    attempt: int = 0  # B4: which try this recording is (0: the first after the name)
    fed: int = 0  # bytes fed to the VAD so far (held chime audio and replayed tail included)
    pending: list[bytes] = field(default_factory=list)  # first audio of try 0, held for strip_chime
    pending_bytes: int = 0
    chime_done: bool = False
    trace: VoiceLatency | None = field(default=None, repr=False)  # this try's latency marks (voice_latency.py)


@dataclass
class VoiceAsk:
    """One open confirm.request the client allowed a spoken answer for."""

    key: str
    ready: bool = False
    sound: str = "unknown"
    phase: str = "waiting"  # waiting | ready | answering | done
    vad: EnergyVAD = field(
        default_factory=lambda: EnergyVAD(rate=RATE, hangover_ms=HANGOVER_MS, max_utterance_s=WAKE_ANSWER_S)
    )
    watch: asyncio.Task | None = None
    run: asyncio.Task | None = None
    deadline_set: bool = False
    # B2: measurements belong to one answer audio attempt. Any report that
    # loses ready/silent while that attempt is being transcribed taints it
    # for good; a later silent report cannot bless the old audio. The
    # measured peak intervals must also cover this attempt's media timestamps:
    # a silent report sent before the answer audio ended is not enough.
    attempt: int = 0
    tainted: bool = False
    audio_from: float | None = None  # media clock of chunks fed to the VAD
    audio_to: float | None = None
    answer_from: float | None = None  # the finished attempt's audio interval
    answer_to: float | None = None
    silent_covers: list[tuple[float, float]] = field(default_factory=list)
    cover: asyncio.Event = field(default_factory=asyncio.Event)


class WakeListening:
    """Mixed into Session (server/session.py)."""

    wake_factory = staticmethod(default_detector)
    # 026-B5: follow-up state defaults for tests and partial hosts that use
    # this mixin without Session.__init__/init_wake (FakeWake).
    followup_window: dict | None = None
    followup_recording: dict | None = None
    followup_answer: dict | None = None
    followup_task: asyncio.Task | None = None
    followup_until: float = 0.0
    # The open conversation (talk.py); None: one name is one request.
    talk = None
    talk_idle_s = 0

    # ------------------------------------------------- answer to a question back
    # 026-B5 review round 2: after the model asks the person a question in an
    # acting mode, Heffy listens for the answer without the wake word. The
    # recording has its own origin "follow_up": the client names the task,
    # question and recording in input.followup.start and sends its PCM as
    # media kind 4 (followup_audio), never as push-to-talk (kind 2). Only a
    # matching input.followup.end submits it, once, and the answer reaches the
    # gate with origin "follow_up" (confirmations on, like wake audio). A
    # cancel (Stop, timeout, lock, closed microphone) discards everything:
    # buffered PCM, the early transcription and the continuation token.

    def followup_begin(self, task_id, question: str, earlier: str = "") -> str | None:
        """Open the one answer window for a question back the model just
        emitted. Returns its question_id, or None outside an acting mode."""
        if self.mode not in ("drive", "background") or type(task_id) is not int:
            return None
        # A new question replaces any unfinished follow-up from before.
        self.followup_cancel_all("a new question")
        if self.talk is not None and self.talk_question(task_id, question, earlier):
            return None  # the microphone is open already: the next words are the answer (talk.py)
        token = uuid.uuid4().hex
        self.followup_window = {
            "question_id": token,
            "task_id": task_id,
            "question": str(question or ""),
            "earlier": str(earlier or ""),
            "when": self.clock.now(),
            "mode": self.mode,
        }
        self.followup_until = _monotonic() + FOLLOWUP_WINDOW_S
        self.audio.clear()  # anything half-heard never joins the answer
        if self.early is not None:
            self.early.cancel()
            self.early = None
        log_wake("followup: the answer window is open")
        return token

    def followup_start(self, task_id, question_id, recording_id) -> bool:
        """`input.followup.start`: bind one recording to the open question."""
        from .dispatch import FOLLOWUP_TTL_S

        window = self.followup_window
        if (
            window is None
            or type(task_id) is not int
            or window["task_id"] != task_id
            or window["question_id"] != question_id
            or window["mode"] != self.mode
            or self.mode not in ("drive", "background")
            or self.clock.now() - window["when"] > FOLLOWUP_TTL_S
            or _monotonic() > self.followup_until
        ):
            log_wake("followup: recording rejected (no matching open question)")
            return False
        if self.followup_recording is not None:
            log_wake("followup: recording rejected (another recording is active)")
            return False
        self.followup_recording = {
            "recording_id": recording_id,
            "task_id": task_id,
            "question_id": question_id,
            "pcm": bytearray(),
            "early": None,
        }
        log_wake("followup: recording started")
        return True

    def followup_feed(self, payload: bytes, ts: float) -> None:
        """One media kind 4 (followup_audio) chunk. Never push to talk: with
        no matching active recording it is dropped."""
        rec = self.followup_recording
        if rec is None:
            return
        from .dispatch import FOLLOWUP_TTL_S

        window = self.followup_window
        if window is None or _monotonic() > self.followup_until or self.clock.now() - window["when"] > FOLLOWUP_TTL_S:
            self.followup_cancel_all("the window ended")
            return
        if len(rec["pcm"]) + len(payload) > RATE * 2 * MAX_REQUEST_S:
            return  # over the bounds: dropped, like any recording
        rec["pcm"].extend(payload)
        if rec["early"] is None:
            try:
                from ..audio.early import EarlyTranscriber, early_enabled
                from .session import make_stt

                if early_enabled(self.cfg):
                    rec["early"] = EarlyTranscriber(make_stt(self.cfg.stt, self.cfg), RATE)
            except Exception:
                rec["early"] = None
        if rec["early"] is not None:
            try:
                rec["early"].feed(payload, rec["pcm"])
            except Exception as exc:
                log_wake(f"followup: early transcription stopped: {type(exc).__name__}")
                rec["early"].cancel()
                rec["early"] = None

    def followup_discard_recording(self) -> None:
        rec, self.followup_recording = self.followup_recording, None
        if rec is not None:
            if rec["early"] is not None:
                rec["early"].cancel()
                rec["early"] = None
            rec["pcm"].clear()

    def followup_invalidate(self) -> None:
        """The conversation does not continue: forget the question, the
        recording (its PCM and early transcription), the pending answer and
        the transcription task of that answer."""
        self.followup_window = None
        self.followup_answer = None
        self.followup_discard_recording()
        task, self.followup_task = self.followup_task, None
        if task is not None and not task.done() and task is not asyncio.current_task():
            task.cancel()

    def followup_cancel_all(self, why: str) -> None:
        """Close everything (Stop, a new task, a new question)."""
        had = (
            self.followup_window is not None or self.followup_recording is not None or self.followup_answer is not None
        )
        self.followup_invalidate()
        if had:
            log_wake(f"followup: window closed ({why})")

    def followup_cancel(self, task_id=None, question_id=None, recording_id=None, why: str = "") -> bool:
        """`input.followup.cancel`: discard the recording and invalidate the
        continuation if the binding names the open question or recording, or
        unconditionally for Stop (`task_id` None). Never submits anything."""
        if task_id is None and question_id is None and recording_id is None:
            self.followup_cancel_all(why or "cancelled")
            return True
        rec, ans, window = self.followup_recording, self.followup_answer, self.followup_window
        if rec is not None:
            matches = (
                rec["task_id"] == task_id and rec["question_id"] == question_id and rec["recording_id"] == recording_id
            )
        elif ans is not None:
            matches = (
                ans["task_id"] == task_id and ans["question_id"] == question_id and ans["recording_id"] == recording_id
            )
        elif window is not None:
            # A cancel before the microphone opened (timeout, Stop while the
            # question still speaks): the question binding identifies it.
            matches = window["task_id"] == task_id and window["question_id"] == question_id
        else:
            matches = False
        if not matches:
            log_wake("followup: cancel ignored (stale binding)")
            return False
        self.followup_cancel_all(why or "cancelled")
        return True

    def followup_claim_answer(self) -> dict | None:
        """The question context an internal origin follow_up start continues,
        or None. Consumed: the continuation is single-use."""
        ans, self.followup_answer = self.followup_answer, None
        if ans is None:
            return None
        from .dispatch import FOLLOWUP_TTL_S

        context = ans["context"]
        if self.clock.now() - context["when"] > FOLLOWUP_TTL_S or self.mode != context["mode"]:
            return None
        if not isinstance(context.get("task_id"), int) or not isinstance(context.get("question_id"), str):
            return None
        return context

    def followup_hint(self, context: dict, text: str) -> str:
        """The private hint that carries the original task and question into
        the continued planner run."""
        return (
            "The person is answering your earlier question, so this continues the same task. "
            f"Their original request was: {context['earlier']!r}. You asked: {context['question']!r}. "
            f"Their answer is: {' '.join(str(text).split())[:400]!r}. "
            "Carry out the original request with that answer."
        )

    async def followup_end(self, task_id, question_id, recording_id) -> None:
        """`input.followup.end`: the one recording bound to the open question
        ended on silence. Validated against task, question and recording; the
        question is consumed at once (single use) and nothing is submitted
        without a match."""
        from .dispatch import FOLLOWUP_TTL_S

        rec = self.followup_recording
        window = self.followup_window
        if rec is None:
            log_wake("followup: end ignored (no recording)")
            return
        if rec["task_id"] != task_id or rec["question_id"] != question_id or rec["recording_id"] != recording_id:
            log_wake("followup: end rejected (binding does not match the recording)")
            self.followup_cancel_all("binding mismatch")
            return
        if (
            window is None
            or window["task_id"] != task_id
            or window["question_id"] != question_id
            or window["mode"] != self.mode
            or _monotonic() > self.followup_until
            or self.clock.now() - window["when"] > FOLLOWUP_TTL_S
        ):
            log_wake("followup: end rejected (the question is not open)")
            self.followup_cancel_all("the question is not open")
            return
        self.followup_recording = None
        self.followup_window = None
        context = dict(window)
        self.followup_answer = {
            "context": context,
            "task_id": task_id,
            "question_id": question_id,
            "recording_id": recording_id,
        }
        pcm = bytes(rec["pcm"])
        rec["pcm"].clear()
        early, rec["early"] = rec["early"], None
        from ..audio.utterance import heard_speech

        if not pcm or not heard_speech(pcm, RATE):
            log_wake("followup: the window closed without an answer")
            if early is not None:
                early.cancel()
            self.followup_invalidate()
            return
        if self.followup_task is not None and not self.followup_task.done():
            log_wake("followup: still transcribing; the answer is dropped")
            if early is not None:
                early.cancel()
            self.followup_invalidate()
            return
        self.followup_task = asyncio.create_task(self.followup_listen(pcm, early, context, recording_id))

    async def followup_listen(self, pcm: bytes, early, context: dict, recording_id: str) -> None:
        """Transcribe the answer and continue the same task with origin
        follow_up. It is heard like a request after the name (dangerous
        requests are asked first) and never claims a token that was
        invalidated meanwhile (Stop, timeout, a new task)."""
        from ..audio.utterance import clean_transcript, heard_speech, is_stop
        from .session import make_stt

        question_id = context["question_id"]
        # A fresh collector per answer, keyed to this answer's audio: its own
        # request id, never the wake request's or an earlier answer's.
        trace = VoiceLatency(self)
        self.voice_latency = trace
        endpoint = self.clock.now()
        trace.mark("speech_end", endpoint - trailing_silence_s(pcm))
        trace.mark("endpoint", endpoint)
        with voice_latency.bind(trace):
            text = ""
            try:
                if early is not None:
                    text = await early.take() or ""
                if not text and heard_speech(pcm, RATE):
                    text = await make_stt(self.cfg.stt, self.cfg).transcribe(pcm, RATE)
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                log_wake(f"followup: speech failed: {type(exc).__name__}")
                self.followup_invalidate()
                return
            ans = self.followup_answer
            if ans is None or ans["recording_id"] != recording_id or ans["question_id"] != question_id:
                log_wake("followup: the answer arrived after its question was invalidated")
                return
            if not text:
                log_wake("followup: no speech recognized in the answer")
                self.followup_invalidate()
                return
            text = clean_transcript(text)
            if not text:
                self.followup_invalidate()
                return
            trace.mark("transcript")
            if is_stop(text):
                log_wake("followup: the answer was stop")
                self.followup_invalidate()
                await self.stop()
                return
            log_wake(f"followup: the answer continues the task ({len(text)} characters)")
            try:
                # Bound to this answer's collector through start and dispatch,
                # so action marks are this request's own.
                await self.wake_heard_request(text, origin="follow_up")
            except Exception as exc:
                log_wake(f"followup: the answer could not start a task: {type(exc).__name__}")
                self.followup_invalidate()
            else:
                if self.followup_answer is ans and self.wake_question is None and not self.guard_tripped():
                    # Nothing started and no confirmation waits: do not leave the
                    # token behind for another request to claim.
                    self.followup_invalidate()
            finally:
                if self.followup_task is asyncio.current_task():
                    self.followup_task = None

    def init_wake(self) -> None:
        self.wake = None  # the detector while listening for the name
        self.wake_asked = False  # from wake.start to wake.stop: mic audio is the wake stream, kept nowhere
        self.wake_request: WakeRequest | None = None  # recording the request after it
        self._wake_gen = 0  # a newer wake.start or wake.stop wins over a slow one
        self._wake_out: list = []  # what the last audio chunk has to tell, sent in order by wake_flush
        self.wake_sound: str | None = None  # the client's wake.sound for the last request heard
        self._wake_sound_seen = asyncio.Event()
        self.wake_question: asyncio.Task | None = None  # "Heard: ..." waiting for the person
        self._wake_question_key: str | None = None
        # Brain time the last request after the name ended (wake.ended heard).
        # A task it starts plans only on a frame shown after it: the client
        # takes one right after wake.ended (driver.rs try_fresh).
        self.wake_heard_t: float | None = None
        self.wake_tasks: set = set()  # task ids heard after the wake word (origin "wake")
        self._wake_empty = 0  # triggers in a row with nothing said after the name (S22)
        self._wake_quiet_until = 0.0  # detections before this are ignored (S22)
        self._wake_look: asyncio.Task | None = None  # the speech model listens to a near miss of the name again
        self._wake_in: bytes | None = None  # the chunk media() took for the wake stream
        self._wake_ts = 0.0  # that chunk's client-clock media timestamp
        self._wake_t0 = 0.0  # last refill of the detector's input budget
        self._wake_credit = 0.0  # seconds of real time, capped even after a long pause
        self._wake_dropped = 0  # chunks over the bounds since
        self._wake_diag_t = 0.0  # the last diagnostic line (DIAG_S apart)
        self._wake_first = False  # the first line after a start is still due
        self._wake_last_in = 0.0  # when the last chunk of the wake stream came
        self.wake_test: NameTest | None = None  # "Test the name" while it runs
        self._wake_test_gen = 0
        # After a test, chunks still on their way are dropped (never kept for
        # push to talk) until the client says its microphone closed.
        self._wake_test_tail_until = 0.0
        self._voice_confirm: VoiceAsk | None = None  # spoken yes/no for an open question (B2)
        self._voice_reset_pending = False  # reset the detector after a spoken answer
        # 026-B5: the answer window after a question back to the person.
        # followup_window: the open question {question_id, task_id, question,
        # earlier, when, mode}; followup_recording: the one active recording
        # {recording_id, task_id, question_id, pcm, early}; followup_answer:
        # the pending continuation bound to one question and recording.
        self.followup_window: dict | None = None
        self.followup_recording: dict | None = None
        self.followup_answer: dict | None = None
        self.followup_task: asyncio.Task | None = None
        self.followup_until = 0.0
        # B4: the wake word whose last recording was not a request yet (the
        # name alone, or only filler words), the audio heard while its
        # transcript was being made, the tries of one detection so far, and
        # the one shared window of that detection.
        self._wake_relisten: str | None = None
        self._wake_tail = bytearray()
        self._wake_rounds = 0  # tries after the first recording (filler rounds)
        self._wake_active = False  # a detection waits for its one terminal wake.ended
        self._wake_terminal = False  # that terminal wake.ended was sent
        self._wake_deadline = math.inf  # monotonic end of the detection's shared window
        self._wake_heard_bytes = 0  # request audio bytes counted toward MAX_REQUEST_S
        self._wake_sound_open = False  # a wake.sound may arrive for this request

    async def wake_start(self, d: dict) -> None:
        if "wake" not in self.capabilities:
            raise ValueError("wake unavailable")
        if self.live is not None:
            await self.emit("wake.state", on=False, error="Stop Live before listening for the wake word.")
            return
        words, sensitivity = d.get("words"), d.get("sensitivity", "normal")
        if not (isinstance(words, list) and len(words) == 1 and isinstance(words[0], str) and len(words[0]) <= 41):
            raise ValueError("invalid wake words")
        if sensitivity not in wake.SENSITIVITIES:
            raise ValueError("invalid wake sensitivity")
        idle = d.get("talk_idle_s", 0)
        if type(idle) is not int or not 0 <= idle <= 120:
            raise ValueError("invalid conversation silence")
        self.wake_asked = True
        if self.talk is not None:
            await self.talk_close("off")
        self.talk_idle_s = idle
        if idle and self.talk_client():
            asyncio.get_running_loop().run_in_executor(None, self.warm_words)
        self._wake_gen += 1
        gen = self._wake_gen
        if self.wake_request is not None or self._wake_active:
            # GLM W5: a new name or sensitivity drops the request being said,
            # and says so, so the client does not stay "heard".
            self.wake_request = None
            self.audio.clear()
            self._wake_clear_episode()
            self._wake_terminal = True
            await self.emit("wake.ended", heard=False)
        try:
            word = wake.check_word(words[0])
            detector = await asyncio.to_thread(self.wake_factory, word, sensitivity)
            if getattr(detector, "local", False) is not True:
                raise wake.WakeError("The wake word detector does not run on this computer.")
            spelled = getattr(detector, "spelling", None)
            heard_as = [s for s in (getattr(spelled, "shown_en", ""), getattr(spelled, "shown_ru", "")) if s]
        except Exception as exc:  # S23: any failure answers off with the reason, the session lives on
            if gen == self._wake_gen:
                self.wake_drop()
                await self.emit("wake.state", on=False, error=wake_error(exc))
            return
        if gen != self._wake_gen:
            return
        self.wake_drop()
        self.wake = detector
        self._wake_t0, self._wake_credit, self._wake_dropped = _monotonic(), WAKE_BURST_S, 0
        self._wake_first, self._wake_last_in = True, 0.0
        await self.emit("wake.state", on=True, word=word, heard_as=heard_as)

    async def wake_stop(self) -> None:
        self.wake_asked = False
        self._wake_gen += 1
        if self.talk is not None:
            await self.talk_close("off")
        pending = self.wake_request is not None or self._wake_active
        if pending:
            self.wake_drop()
            self._wake_terminal = True
            await self.emit("wake.ended", heard=False)
        self.wake_drop()
        await self.emit("wake.state", on=False)

    # ------------------------------------------------------------ test the name

    async def wake_test_start(self, d: dict) -> None:
        """`wake.test.start {words, sensitivity}`: listen for the name for
        TEST_S and say whether it was heard (Settings > Voice). The same local
        detector and the same bounds as wake listening (S23); the client
        opens the microphone, with its red dot, on `wake.test.state {on:
        true}`. A detection here starts nothing and nothing is kept."""
        if "wake" not in self.capabilities:
            raise ValueError("wake unavailable")
        words, sensitivity = d.get("words"), d.get("sensitivity", "normal")
        if not (isinstance(words, list) and len(words) == 1 and isinstance(words[0], str) and len(words[0]) <= 41):
            raise ValueError("invalid wake words")
        if sensitivity not in wake.SENSITIVITIES:
            raise ValueError("invalid wake sensitivity")
        await self.wake_test_end(None)
        self._wake_test_gen += 1
        gen = self._wake_test_gen
        if self.live is not None:
            await self.emit("wake.test.state", on=False, error="Stop Live before testing the name.")
            return
        if self.wake_request is not None:
            await self.emit("wake.test.state", on=False, error="Heffy is hearing a request. Try again in a moment.")
            return
        try:
            word = wake.check_word(words[0])
            detector = await asyncio.to_thread(self.wake_factory, word, sensitivity)
            if getattr(detector, "local", False) is not True:
                raise wake.WakeError("The wake word detector does not run on this computer.")
        except Exception as exc:  # S23: answered with the reason, the session lives on
            if gen == self._wake_test_gen:
                await self.emit("wake.test.state", on=False, error=wake_error(exc))
            return
        if gen != self._wake_test_gen:
            return
        test = NameTest(detector, word, sensitivity)
        self.wake_test, self._wake_look = test, None
        if self.wake is None:
            self._wake_t0, self._wake_credit, self._wake_dropped = _monotonic(), WAKE_BURST_S, 0
        test.watchdog = asyncio.create_task(self._wake_test_watchdog(test))
        log_wake(f"test the name: started ({sensitivity})")
        await self.emit("wake.test.state", on=True, word=word, seconds=TEST_S)

    async def _wake_test_watchdog(self, test: "NameTest") -> None:
        await asyncio.sleep(TEST_S + TEST_WAIT_S)
        if self.wake_test is test:
            test.watchdog = None  # this task is ending: nothing to cancel
            await self.wake_test_end(test.result())

    async def wake_test_stop(self) -> None:
        """`wake.test.stop`: the person closed the test (no result follows),
        or the client closed its microphone after the result."""
        await self.wake_test_end(None)
        self._wake_test_tail_until = 0.0
        self._voice_confirm: VoiceAsk | None = None  # spoken yes/no for an open question (B2)
        self._voice_reset_pending = False  # reset the detector after a spoken answer

    def wake_test_stream(self) -> bool:
        """Microphone audio belongs to the test: while it runs, and its tail."""
        return self.wake_test is not None or _monotonic() < self._wake_test_tail_until

    async def wake_test_audio(self, payload: bytes) -> None:
        test = self.wake_test
        if not payload or len(payload) > MAX_WAKE_CHUNK or not self._wake_budget(len(payload)):
            self._wake_dropped += 1
            if self._wake_dropped == 1:
                log_wake("wake: audio over the bounds, dropped")
            return
        try:
            hit = await asyncio.to_thread(test.detector.feed, payload)
            if self.wake_test is test:
                hit = self._wake_second_look(test.detector, hit)
        except Exception as exc:
            if self.wake_test is test:
                log_wake(f"test the name: detector failed: {type(exc).__name__}")
                await self.wake_test_end(None)
                await self.emit("wake.test.state", on=False, error=wake_error(exc))
            return
        if self.wake_test is not test:
            return
        test.add(test.detector.take_hearing(), hit)
        now = _monotonic()
        if hit is None and test.seconds < TEST_S:
            if now - test.level_t >= TEST_LEVEL_S:
                test.level_t = now
                await self.emit("wake.test.level", db=round(test.last_db), open=test.last_open)
            return
        await self.wake_test_end(test.result())

    def wake_test_drop(self) -> None:
        """Closing: the test goes without a word (nothing of it is kept)."""
        test, self.wake_test = self.wake_test, None
        if test is not None and test.watchdog is not None:
            test.watchdog.cancel()

    async def wake_test_end(self, result: dict | None) -> None:
        """End the running test: send its result (None: ended without one)."""
        test, self.wake_test = self.wake_test, None
        if test is None:
            return
        self._wake_look = None
        self._wake_test_tail_until = _monotonic() + TEST_TAIL_S
        if test.watchdog is not None and test.watchdog is not asyncio.current_task():
            test.watchdog.cancel()
        if self.wake is not None:
            # Wake listening resumes from fresh: what was said to the test
            # never reaches it, nor starts a request.
            await asyncio.to_thread(self.wake.reset)
        if result is not None:
            log_wake(
                f"test the name: {'heard' if result['heard'] else 'not heard'}"
                f" ({result['hint']}, peak {result['level_db']} dBFS)"
            )
            await self.emit("wake.test.result", **result)
        else:
            log_wake("test the name: stopped")

    def wake_drop(self) -> None:
        """Forget the detector and any unfinished request: nothing of it is kept."""
        self.voice_answer_cancel()
        if self.talk is not None:
            self.talk_drop()
        # 026-B5 review round 2: turning the wake stream off (also the
        # handoff when follow-up listening opens the microphone) must not
        # touch the answer window, its recording or its continuation. Media
        # kind 4 is never push to talk, so nothing of it can become one.
        while self._wake_out:
            self._wake_out.pop().close()
        if self.wake_request is not None:
            self.wake_request = None
            self.audio.clear()
        self.early_act_drop("wake off", kind="wake")  # no final will come: a plan() holding for one ends
        self.wake = None
        self._wake_look = None
        self._wake_clear_episode()
        self._wake_sound_open = False

    def _wake_clear_episode(self) -> None:
        """Forget everything of a detection's recording and its retries."""
        self._wake_relisten = None
        self._wake_tail.clear()
        self._wake_rounds = 0
        self._wake_active = False
        self._wake_heard_bytes = 0
        self._wake_sound_open = False

    def wake_episode_dropped(self) -> None:
        """Stop() dropped the request after the name itself (it sends the
        terminal wake.ended): nothing of the episode is kept."""
        self.wake_request = None
        self.early_act_drop("stop", kind="wake")
        self._wake_clear_episode()
        self._wake_terminal = True

    def wake_episode_active(self) -> bool:
        return self._wake_active or self._wake_relisten is not None

    async def wake_audio(self, payload: bytes, ts: float = 0.0) -> None:
        """One microphone chunk while wake listening is on. Before the name the
        detector hears it on a worker thread, within the bounds (S23); any
        failure turns listening off with the reason instead of ending the
        session."""
        if self.wake_test is not None and self.wake_request is None:
            await self.wake_test_audio(payload)
            return
        if self.talk is not None:
            try:
                await self.talk_audio(payload, ts)
            except Exception as exc:
                await self.wake_broke(exc)
            return
        if self.wake_request is None and self.voice_answer_audio(payload, ts):
            return
        # The wire has one unnumbered sound report per utterance. Leave the
        # report and the frame timestamp with the pending transcription.
        now = _monotonic()
        if self.wake_request is None and self.wake is not None:
            if self._wake_first and not self._wake_last_in:
                self._wake_diag_t = now  # the first line comes DIAG_S after the first chunk
            elif self._wake_last_in and now - self._wake_last_in >= WAKE_GAP_S:
                log_wake(f"no microphone audio for {now - self._wake_last_in:.0f} s, now it comes again")
            self._wake_last_in = now
        # B4: the request window is shared, and every chunk of it (tailed or
        # recorded) is validated before anything keeps it. Chunks over the
        # bounds never reach the tail or the transcription.
        if (
            not payload
            or len(payload) > MAX_WAKE_CHUNK
            or (self.wake_request is None and not self._wake_budget(len(payload)))
        ):
            self._wake_dropped += 1
            if self._wake_dropped == 1:
                log_wake("audio over the bounds, dropped")
            return
        if self.wake_request is None and self.transcription and not self.transcription.done():
            # B4: the transcript may turn out not to be a request (the name
            # alone, only filler words): keep what is said meanwhile to lead
            # the recording that then opens again, bounded like every other
            # request recording (a transcript that never ends loses nothing
            # but this tail).
            if self._wake_relisten is not None:
                self._wake_keep_tail(payload)
            return
        det = self.wake
        try:
            if self.wake_request is not None:
                req = self.wake_request
                pcm = self.wake_request_audio(payload)
                if pcm is not None:
                    await asyncio.to_thread(det.reset)
                    if self.wake is det and self.wake_request is req:
                        self.wake_finish(pcm)
                else:
                    # early_act.py: the request may start while it is still said.
                    # The partial ticker tasks it spawns inherit this request's
                    # collector, so their marks carry the same request id.
                    trace = req.trace
                    if trace is None:
                        self.early_act_feed_wake(req)
                    else:
                        with voice_latency.bind(trace):
                            self.early_act_feed_wake(req)
                return
            if self._voice_reset_pending:
                self._voice_reset_pending = False
                await asyncio.to_thread(det.reset)
            hit = await asyncio.to_thread(det.feed, payload)
            if self.wake is det:
                hit = self._wake_second_look(det, hit)
                self.wake_diag(det, hit)
            if hit is None or self.wake is not det or self.wake_request is not None:
                return
            if _monotonic() < self._wake_quiet_until:
                # S22: cooling down after a trigger with nothing after it.
                log_wake("the name was heard while cooling down after one with no request: ignored")
                await asyncio.to_thread(det.reset)
                return
            self.wake_heard(hit)
        except Exception as exc:
            if self.wake is det:
                await self.wake_broke(exc)

    # ------------------------------------------------------------ spoken yes / no

    def voice_answer_begin(self, key: str) -> None:
        """A confirm.request with `voice: true` went out: open a slot for the
        client's confirm.voice and a spoken yes/no. The window starts only
        when the client says it is ready (after Heffy's question ended), so a
        client that only clicks keeps its 60 s and an old client is untouched."""
        if self._voice_confirm is not None and self._voice_confirm.phase != "done":
            self._voice_answer_stop(self._voice_confirm)
        self._voice_confirm = VoiceAsk(key)

    def voice_answer_done(self, key: str) -> None:
        """The request ended (click, spoken answer, timeout or withdrawal):
        stop listening for this question's spoken answer."""
        q = self._voice_confirm
        if q is None or q.key != key:
            return
        q.phase = "done"
        if q.watch is not None and q.watch is not asyncio.current_task() and not q.watch.done():
            q.watch.cancel()
        if q.run is not None and q.run is not asyncio.current_task() and not q.run.done():
            q.run.cancel()
        self._voice_confirm = None
        self._voice_reset_pending = True

    def _voice_answer_stop(self, q: VoiceAsk) -> None:
        """Stop listening without ending the question: a click may still answer it."""
        q.phase = "done"
        if q.watch is not None and q.watch is not asyncio.current_task() and not q.watch.done():
            q.watch.cancel()
        if q.run is not None and q.run is not asyncio.current_task() and not q.run.done():
            q.run.cancel()
        q.run = None
        self._voice_reset_pending = True

    def voice_answer_cancel(self) -> None:
        """The wake stream is going or listening broke: stop listening for a
        spoken answer (the panel still waits for a click)."""
        q = self._voice_confirm
        if q is not None:
            self._voice_answer_stop(q)

    async def _voice_answer_watch(self, q: VoiceAsk) -> None:
        try:
            await asyncio.sleep(WAKE_ANSWER_S)
        except asyncio.CancelledError:
            return
        if q is not self._voice_confirm or q.phase == "done":
            return
        self._voice_answer_stop(q)
        # The question itself stays open for a click; only the spoken window ended.
        log_wake("spoken answer window ended; waiting for a click")

    def _voice_answer_ready_window(self, q: VoiceAsk) -> None:
        if not q.deadline_set:
            q.deadline_set = True
            q.watch = asyncio.create_task(self._voice_answer_watch(q))

    def confirm_voice_reported(self, d: dict) -> None:
        """`confirm.voice` from the client: ready means it is listening for a
        spoken yes/no now; sound is the real peak-meter verdict (silent,
        playing, unknown) over the optional client-clock interval
        `sound_from..sound_to`. A spoken answer counts only while ready and
        silent within a few seconds after the question, and only once a
        silent interval covers the answer audio's own media timestamps."""
        allowed = {"confirm_id", "ready", "sound", "sound_from", "sound_to"}
        if not {"confirm_id", "ready", "sound"} <= set(d) <= allowed:
            raise ValueError("invalid confirm voice")
        if not isinstance(d["confirm_id"], str) or not isinstance(d["ready"], bool) or d["sound"] not in SOUNDS:
            raise ValueError("invalid confirm voice")
        has_from, has_to = "sound_from" in d, "sound_to" in d
        if has_from != has_to:
            raise ValueError("invalid confirm voice coverage")
        cover = None
        if has_from:
            a, b = d["sound_from"], d["sound_to"]
            if (
                type(a) not in (int, float)
                or type(b) not in (int, float)
                or not (math.isfinite(a) and math.isfinite(b))
                or a < 0
                or b < 0
                or a > b
            ):
                raise ValueError("invalid confirm voice coverage")
            cover = (float(a), float(b))
        q = self._voice_confirm
        if q is None or q.key != d["confirm_id"] or q.phase == "done":
            return
        ok = d["ready"] and d["sound"] == "silent"
        q.ready, q.sound = d["ready"], d["sound"]
        q.cover.set()
        if ok:
            if cover is not None:
                q.silent_covers.append(cover)
                if len(q.silent_covers) > 64:
                    q.silent_covers = q.silent_covers[-64:]
            self._voice_answer_ready_window(q)
            if q.run is None and q.phase != "answering":
                q.phase = "ready"
        elif q.phase == "answering":
            # B2: silence was lost during this answer's audio or its STT.
            # Irreversible for this attempt, even if a later report is silent
            # again before transcription finishes.
            if not q.tainted:
                log_wake("answer: lost ready/silent while transcribing; this attempt is dropped")
            q.tainted = True
            q.silent_covers.clear()
        else:
            # Not listening now (or this computer is playing sound): drop any
            # half-heard answer so a later silent ready starts clean.
            if q.run is None:
                q.phase = "waiting"
                if q.ready:
                    self._voice_answer_ready_window(q)
            q.vad = VoiceAsk(q.key).vad
            q.tainted = False
            q.audio_from = q.audio_to = None
            q.silent_covers.clear()

    def _voice_answer_covered(self, q: VoiceAsk) -> bool:
        if q.answer_from is None or q.answer_to is None:
            return False
        return any(a <= q.answer_from and b >= q.answer_to for a, b in q.silent_covers)

    def voice_answer_audio(self, payload: bytes, ts: float = 0.0) -> bool:
        """Feed microphone audio to the open question's answer VAD while it is
        ready and silent. Returns True when this audio belonged to the answer
        (so the wake detector does not hear it)."""
        q = self._voice_confirm
        if q is None or q.phase not in ("ready", "answering") or not q.ready or q.sound != "silent":
            return False
        if q.phase == "answering" or q.run is not None:
            return True  # still transcribing this short answer: ignore the tail
        if not payload or len(payload) > MAX_WAKE_CHUNK:
            return True
        # Remember the client-clock span of the actual captured PCM. Media
        # `ts` is when the chunk's first sample was captured (the client's
        # media header no longer carries its later send time); the payload
        # length gives the end of its last sample at 24 kHz mono PCM16. A
        # later silent report must cover that whole span, not merely be the
        # latest state.
        end = ts + (len(payload) // 2) / RATE
        if q.audio_from is None or ts < q.audio_from:
            q.audio_from = ts
        if q.audio_to is None or end > q.audio_to:
            q.audio_to = end
        try:
            events = q.vad.feed(payload, emit_speech=False)
        except Exception as exc:
            log_wake(f"answer: vad failed: {type(exc).__name__}")
            q.vad = VoiceAsk(q.key).vad
            q.audio_from = q.audio_to = None
            q.silent_covers.clear()
            return True
        for ev in events:
            if ev.kind == "end":
                q.attempt += 1
                q.tainted = False
                q.phase = "answering"
                q.answer_from, q.answer_to = q.audio_from, q.audio_to
                q.audio_from = q.audio_to = None
                q.run = asyncio.create_task(self._voice_answer_finish(q, q.attempt, ev.pcm))
                break
        return True

    async def _voice_answer_finish(self, q: VoiceAsk, attempt: int, pcm: bytes) -> None:
        from ..audio.utterance import clean_transcript, heard_speech
        from .session import make_stt

        text = ""
        try:
            if heard_speech(pcm, RATE):
                text = clean_transcript(await make_stt(self.cfg.stt, self.cfg).transcribe(pcm, RATE))
        except Exception as exc:
            log_wake(f"answer: speech failed: {type(exc).__name__}")
        if self._voice_confirm is not q or q.phase == "done" or q.attempt != attempt:
            return
        if q.tainted or q.sound != "silent" or not q.ready:
            # Silence (or readiness) was lost during this answer's audio or
            # transcription: not counted, even if silent again now. A retry
            # within the window starts from fresh silence and fresh audio.
            lost = q.tainted
            q.run = None
            q.vad = VoiceAsk(q.key).vad
            q.tainted = False
            q.silent_covers.clear()
            q.answer_from = q.answer_to = None
            if q.ready and q.sound == "silent":
                q.phase = "ready"
            else:
                q.phase = "waiting"
            log_wake(
                "answer: not counted, "
                + ("sound was lost while transcribing" if lost else "sound played or listening stopped")
            )
            return
        answer = voice_answer(text)
        if answer is None:
            # Not a yes/no: stay ready for another short try in the window.
            q.run = None
            q.phase = "ready"
            q.vad = VoiceAsk(q.key).vad
            q.tainted = False
            q.silent_covers.clear()
            q.answer_from = q.answer_to = None
            if text:
                log_wake("answer: heard, but not a yes or no")
                if self.talk is not None:
                    self.talk_overheard(text)
            return
        # B2 re-review: a stale silent from before this audio ended is not
        # enough. Wait for a silent report whose measured interval covers the
        # answer's media timestamps; without coverage (an older client) this
        # times out and leaves the question click-only.
        q.cover.clear()
        if not self._voice_answer_covered(q) and not q.tainted and q.ready and q.sound == "silent":
            try:
                async with asyncio.timeout(VOICE_COVER_WAIT_S):
                    while not self._voice_answer_covered(q) and not q.tainted and q.ready and q.sound == "silent":
                        await q.cover.wait()
                        q.cover.clear()
            except TimeoutError:
                pass
        if self._voice_confirm is not q or q.phase == "done" or q.attempt != attempt:
            return
        if q.tainted or q.sound != "silent" or not q.ready or not self._voice_answer_covered(q):
            q.run = None
            lost = q.tainted or q.sound != "silent" or not q.ready
            q.vad = VoiceAsk(q.key).vad
            q.tainted = False
            q.silent_covers.clear()
            q.answer_from = q.answer_to = None
            if q.ready and q.sound == "silent":
                q.phase = "ready"
            else:
                q.phase = "waiting"
            log_wake(
                "answer: not counted, "
                + ("sound was lost while transcribing" if lost else "silence was not confirmed for this answer")
            )
            return
        q.run = None
        q.phase = "done"
        if q.watch is not None and q.watch is not asyncio.current_task() and not q.watch.done():
            q.watch.cancel()
        log_wake(f"spoken answer: {answer}")
        approved = answer == "yes"
        self.resolve(q.key, approved)
        await self.emit("confirm.done", confirm_id=q.key, approved=approved)

    def _wake_second_look(self, det, hit):
        """`hit`, or a detection from a sound that only came close to the name: the speech model that runs here listens
        to that second and a half once more. Every eighth "Heffy" of the recorded voices was such a near miss.
        Nothing is sent, kept or written down. Without a loaded model of our own, everything stays as it was."""
        if getattr(det, "near_miss", None) is None:
            return hit
        look = self._wake_look
        if hit is not None:
            self._wake_look = None  # the threshold was reached after all
        elif look is not None:
            if not look.done():
                return None
            self._wake_look = None
            hit = det.settle(not look.cancelled() and look.exception() is None and look.result())
        elif (sound := det.near_miss()) is not None:
            if local_speech.is_local(self.cfg.stt) and local_speech.ready(self.cfg.stt):
                self._wake_look = asyncio.create_task(self._wake_says_name(sound, det.word, det.looks > 0))
            else:
                det.settle(False)
        return hit

    async def _wake_says_name(self, sound: bytes, word: str, over: bool) -> bool:
        from .session import make_stt

        quiet = bytes(int(LOOK_QUIET_S * RATE) * 2)
        said = await make_stt(self.cfg.stt, self.cfg).transcribe(quiet + sound + quiet, RATE)
        return wake.says_name(said, word, over)

    def wake_diag(self, det, hit) -> None:
        """The diagnostic line (DIAG_S apart, only after the gate was open):
        level, gate, and per model how close the best match came. After a
        start, the first one comes even with the gate shut ("first 5 s"), so
        the log shows that audio arrives and how loud the room is."""
        if hit is not None:
            log_wake(f"heard the name ({hit.model} model)")
        now = _monotonic()
        take = getattr(det, "take_hearing", None)
        if take is None or (hit is None and now - self._wake_diag_t < DIAG_S):
            return
        heard = take()
        self._wake_diag_t = now
        first, self._wake_first = self._wake_first, False
        if heard.open_s > 0 or first:
            log_wake(("first audio after the start: " if first else "") + heard.line(det.thresholds))

    def _wake_budget(self, n: int) -> bool:
        now = _monotonic()
        self._wake_credit = min(WAKE_BURST_S, self._wake_credit + max(0, now - self._wake_t0))
        self._wake_t0 = now
        cost = n / (WAKE_RATE * RATE * 2)
        if cost > self._wake_credit:
            return False
        self._wake_credit -= cost
        return True

    async def wake_broke(self, exc: Exception) -> None:
        log_wake(f"wake: detector failed: {type(exc).__name__}")
        if self.talk is not None:
            await self.talk_close("off")
        self.wake_drop()
        await self.emit(
            "wake.state",
            on=False,
            error=f"The wake word detector stopped ({type(exc).__name__}). Turn the wake word off and on to try again.",
        )

    def _wake_audio_cap(self) -> int:
        return int(MAX_REQUEST_S * RATE) * 2

    def _wake_remaining_audio(self) -> int:
        return max(0, self._wake_audio_cap() - self._wake_heard_bytes)

    def _wake_keep_tail(self, payload: bytes) -> None:
        """Keep what was said while a transcript was made, within TAIL_S and
        the rest of the detection's shared MAX_REQUEST_S window. The append
        is bounded before anything is copied, never after."""
        remain = self._wake_remaining_audio()
        if remain <= 0:
            return
        if len(payload) > remain:
            payload = payload[: remain - (remain & 1)]
        if not payload:
            return
        self._wake_heard_bytes += len(payload)
        cap = int(TAIL_S * RATE) * 2
        if len(payload) >= cap:
            self._wake_tail[:] = payload[-cap:]
            return
        keep = cap - len(payload)
        if len(self._wake_tail) > keep:
            del self._wake_tail[: len(self._wake_tail) - keep]
        self._wake_tail += payload

    def _wake_mark_endpoint(self, req: WakeRequest) -> None:
        """At the endpointer: speech_end is the last voiced audio, the session
        clock now minus the trailing silence samples the VAD counted, and
        endpoint is now. Called once per try, never for every chunk."""
        trace = req.trace
        if trace is None or trace.fields().get("endpoint_ts") is not None:
            return
        now = self.clock.now()
        silence_s = getattr(req.vad, "_silent_samples", 0) / RATE
        trace.mark("speech_end", now - silence_s)
        trace.mark("endpoint", now)

    def _wake_new_trace(self, req: WakeRequest) -> VoiceLatency:
        """One collector for this try: current on the session and carried by
        the request, so early partials, the final listen task and the task it
        starts all mark the same request id."""
        trace = VoiceLatency(self)
        req.trace = trace
        self.voice_latency = trace
        return trace

    def _wake_partial_needs_grace(self, req: WakeRequest, act, state: str) -> bool:
        """Whether the short pause may cut a request that is still being said:
        its early action already started, or the partial so far is not yet a
        clear complete instant command (no words, a dangling connective, or
        anything the instant parser does not take whole)."""
        if state in ("starting", "started", "instant"):
            return True
        if state == "closed":
            return False
        raw = getattr(act, "raw", "") or ""
        stripped = wake.strip_name(raw, req.word) if raw else ""
        if not stripped.strip():
            return True
        from ..audio.early_words import trim_connective, words

        spoken = words(stripped)
        if not spoken:
            return True
        trimmed = trim_connective(stripped)
        left = words(trimmed)
        if not left or left[-1] != spoken[-1]:
            return True  # ends with a dangling conjunction
        try:
            from .. import instant

            app = self.input_app()
            intent = instant.match(
                stripped,
                last_scroll=self.instant_scroll(),
                now=self.clock.now(),
                platform=self.platform,
                app=app,
                page=self.input_page(),
            )
        except Exception:
            intent = None
        return intent is None

    def _wake_short_hangover_ms(self, req: WakeRequest) -> int:
        """The short endpoint for this chunk: 1600 ms while an active partial
        of this exact wake request may still be unfinished, else the normal
        750 ms. The classification is cached per raw partial and act state."""
        default = REQUEST_SHORT_HANGOVER_MS
        act = getattr(self, "early_act", None)
        if act is None or getattr(act, "kind", None) != "wake" or getattr(act, "request", None) is not req:
            return default
        if getattr(self, "stopping", False):
            return default
        try:
            if self.guard_tripped():
                return default
        except Exception:
            pass
        state = getattr(act, "state", "")
        if state == "closed":
            return default
        key = (getattr(act, "raw", "") or "", state)
        if getattr(req, "_wake_grace_key", None) != key:
            req._wake_grace_key = key
            req._wake_grace_ms = (
                REQUEST_PARTIAL_HANGOVER_MS if self._wake_partial_needs_grace(req, act, state) else default
            )
        return req._wake_grace_ms

    def _wake_feed_vad(self, req: WakeRequest, chunk: bytes) -> bytes | None:
        """Feed one PCM chunk to the request VAD; the finished utterance when
        it ended."""
        if not chunk:
            return None
        req.vad.short_hangover_ms = self._wake_short_hangover_ms(req)
        req.fed += len(chunk)
        for ev in req.vad.feed(chunk, emit_speech=False):
            if ev.kind == "start" and req.started_at is None:
                req.started_at = req.fed
            elif ev.kind == "end":
                self._wake_mark_endpoint(req)
                # Speech that ran on from the name keeps the words said with it.
                joined = req.started_at is not None and req.started_at <= JOINED_S * RATE * 2
                return (req.prefix if joined else b"") + ev.pcm
        return None

    def _wake_release_chime(self, req: WakeRequest) -> bytes | None:
        """The held start of try 0 is long enough now: strip the client's own
        chime echo and feed the chunks through the VAD in order."""
        req.chime_done = True
        chunks, req.pending = req.pending, []
        req.pending_bytes = 0
        if not chunks:
            return None
        joined = b"".join(chunks)
        stripped = strip_chime(joined) if req.attempt == 0 else joined
        pos = 0
        for c in chunks:
            piece = stripped[pos : pos + len(c)]
            pos += len(c)
            out = self._wake_feed_vad(req, piece)
            if out is not None:
                return out
        return None

    def _wake_cap_end(self, req: WakeRequest) -> bytes:
        """The shared MAX_REQUEST_S window ended: the utterance held so far,
        or b"" when no speech started."""
        if req.attempt == 0 and not req.chime_done and req.pending:
            out = self._wake_release_chime(req)
            if out is not None:
                return out
        if req.started_at is not None:
            self._wake_mark_endpoint(req)
            pcm = req.vad.utterance()
            if pcm:
                joined = req.started_at <= JOINED_S * RATE * 2
                return (req.prefix if joined else b"") + pcm
        return b""

    def wake_request_audio(self, payload: bytes, *, counted: bool = True) -> bytes | None:
        """Return the finished request (possibly empty), or None while waiting.
        `counted=False`: the audio was already counted toward the shared
        window when it was kept as tail (replayed now through the VAD)."""
        req = self.wake_request
        if req is None:
            return None
        if counted:
            remain = self._wake_remaining_audio()
            if remain <= 0:
                return self._wake_cap_end(req)
            if len(payload) > remain:
                payload = payload[: remain - (remain & 1)]
            if not payload:
                return self._wake_cap_end(req)
            self._wake_heard_bytes += len(payload)
        req.heard += len(payload)
        if req.attempt == 0 and not req.chime_done:
            req.pending.append(payload)
            req.pending_bytes += len(payload)
            if req.pending_bytes < int(CHIME_HOLD_S * RATE) * 2:
                if _monotonic() >= self._wake_deadline or (counted and self._wake_remaining_audio() <= 0):
                    return self._wake_cap_end(req)
                return None
            out = self._wake_release_chime(req)
            if out is not None:
                return out
        else:
            out = self._wake_feed_vad(req, payload)
            if out is not None:
                return out
        if req.started_at is None and req.heard >= WAIT_S * RATE * 2:
            return b""
        if counted and (_monotonic() >= self._wake_deadline or self._wake_remaining_audio() <= 0):
            return self._wake_cap_end(req)
        return None

    def wake_heard(self, hit) -> None:
        if self.talk_idle_s and self.talk_client():
            self.talk_open(hit)
            return
        req = WakeRequest(hit.word, bytes(hit.prefix[-int(wake.PREFIX_S * RATE) * 2 :]) + hit.since)
        self._wake_new_trace(req)
        self.wake_request = req
        self.audio.clear()
        # B4: a new detection starts a fresh episode (the tries of an old one
        # do not carry over, nothing of it is kept, and one shared window
        # MAX_REQUEST_S runs from here for every try).
        self._wake_rounds = 0
        self._wake_active = True
        self._wake_terminal = False
        self._wake_deadline = _monotonic() + MAX_REQUEST_S
        self._wake_heard_bytes = 0
        self._wake_relisten = None
        self._wake_tail.clear()
        self.wake_sound = None
        self._wake_sound_seen.clear()
        self._wake_sound_open = False
        self._wake_spawn(self.emit("wake.detected", word=hit.word, at=self.clock.now()))

    def wake_finish(self, pcm: bytes) -> None:
        if self.wake_request is not None and pcm:
            self._wake_mark_endpoint(self.wake_request)
        early = self.early_act_wake_started(self.wake_request)  # its wake.ended and sound report already went
        req, self.wake_request = self.wake_request, None
        self.audio.clear()
        trace = req.trace if req is not None else None
        heard = bool(pcm)
        if heard:
            self._wake_empty = 0
            # B4: the transcript may turn out to be only the name or filler
            # words: keep the audio heard while it is being made to lead the
            # recording that then opens again. The client's frame and sound
            # report belong to the real request: its terminal wake.ended is
            # sent only once a real request is transcribed.
            self._wake_relisten = req.word if req else None
            self._wake_tail.clear()
            if not early:
                self.wake_sound = None
                self._wake_sound_seen.clear()
            self._wake_sound_open = True
            if self.transcription and not self.transcription.done():
                self.early_act_drop("busy", kind="wake")
                self._wake_spawn(self._wake_busy())
                return
            self.request_pointer = None
            word = req.word if req else ""
            number = self.early_act_wake_number(req)
            if trace is None:
                self.transcription = asyncio.create_task(self.listen(pcm, None, wake_word=word, recording=number))
            else:
                # The final listen task gets the same collector as the early
                # partials: its transcript mark and the task it starts carry
                # this request's id.
                self.voice_latency = trace
                with voice_latency.bind(trace):
                    self.transcription = asyncio.create_task(self.listen(pcm, None, wake_word=word, recording=number))
        else:
            self._wake_relisten = None
            self._wake_tail.clear()
            self._wake_sound_open = False
            if not self._wake_rounds:
                # S22: nothing said after the name: nothing goes to
                # speech-to-text, and the next detections wait (longer for
                # each one in a row). Real speech was heard in a filler
                # round: that is not a sound-alike trigger, so no cooldown.
                self._wake_empty += 1
                self._wake_quiet_until = _monotonic() + COOLDOWN_S[min(self._wake_empty, len(COOLDOWN_S)) - 1]
            self._wake_spawn(self._wake_ended_silent())

    async def _wake_busy(self) -> None:
        self._wake_terminal = True
        self._wake_active = False
        await self.emit("error", code="audio_busy", message="Still transcribing, try again")

    async def wake_request_heard(self) -> None:
        """The one terminal event of this detection when a real request (or a
        spoken stop) was transcribed: the client takes its fresh frame,
        reports the sound and authorizes a launch for this utterance."""
        if self._wake_terminal:
            return
        self._wake_terminal = True
        self._wake_active = False
        self._wake_relisten = None
        self._wake_tail.clear()
        self.wake_heard_t = self.clock.now()
        await self.emit("wake.ended", heard=True)

    async def _wake_ended_silent(self) -> None:
        """The one terminal event of this detection when nothing real was
        heard (silence, or only the name/fillers up to the cap): the client
        returns to listening for the name."""
        if self._wake_terminal:
            return
        self._wake_terminal = True
        self._wake_active = False
        self._wake_relisten = None
        self._wake_tail.clear()
        self._wake_sound_open = False
        await self.emit("wake.ended", heard=False)

    async def wake_again(self, text: str) -> bytes | None:
        """B4: what was transcribed after the name is not the request (the
        name alone, or only filler words): the recording opens again for the
        real one, so "Heffy … okay … open notepad" is one task, not "Okay.".
        The words said while the last transcript was made are replayed
        through the new VAD: a complete request already followed by silence
        ends right away. Whatever buffered audio followed the utterance that
        ended the replay stays in the tail for the next round, so the replay
        keeps going through any number of fillers until real speech or the
        shared MAX_REQUEST_S deadline of the detection ends it; when that
        deadline passes (or listening ended meanwhile) the episode ends with
        a single wake.ended {heard: false} and the name listens again.
        Returns audio from the replayed tail that is ready to transcribe now
        (the caller's listen loop transcribes it), or None."""
        word, self._wake_relisten = self._wake_relisten, None
        tail = bytes(self._wake_tail)
        self._wake_tail.clear()
        if word is None or self.wake is None or self.wake_request is not None:
            # Listening ended meanwhile (wake.stop, S21), or a newer recording
            # already runs: what was heard is dropped.
            log_wake("after the name nothing real was heard; it is dropped")
            if not text and not self._wake_terminal:
                await self.emit("error", code="audio", message="No speech heard")
            return None
        self._wake_sound_open = False
        self.wake_sound = None
        self._wake_sound_seen.clear()
        if _monotonic() >= self._wake_deadline:
            log_wake("after the name still not heard: listening for the name again")
            await self._wake_ended_silent()
            return None
        self._wake_rounds += 1
        req = WakeRequest(word, b"", attempt=self._wake_rounds)
        # The filler's listener task stays the one that finishes this retry,
        # so the marks of the real request (its endpoint, transcript and the
        # task it starts) belong to the collector already bound in this task:
        # the endpoint and speech_end the filler try set are dropped and the
        # next VAD end re-marks them. With nothing bound (the binding was
        # lost along the way) a fresh collector starts, as a new try does.
        trace = voice_latency.current()
        if trace is None:
            trace = self._wake_new_trace(req)
        else:
            req.trace = trace
            self.voice_latency = trace
            trace.retry_endpoint()
        self.wake_request = req
        log_wake(f"after the name nothing real was heard ({'the name alone' if not text else 'only filler words'})")
        log_wake(f"listening on for the request (try {self._wake_rounds})")

        def replayed_done(pcm: bytes, rest: bytes) -> bytes | None:
            self.wake_request = None
            self.audio.clear()
            if not pcm:
                return None
            self._wake_relisten = word
            self._wake_tail.clear()
            if rest:
                # Keep the buffered audio that followed this utterance: if
                # its transcript is another filler, the next wake_again
                # replays it (already counted toward the shared window).
                self._wake_tail += rest
            self.wake_sound = None
            self._wake_sound_seen.clear()
            self._wake_sound_open = True
            return pcm

        step = (RATE // 50) * 2  # 20 ms chunks, the VAD's own grain in the tests too
        for i in range(0, len(tail), step):
            if self.wake_request is not req:
                return None
            pcm = self.wake_request_audio(tail[i : i + step], counted=False)
            if pcm is None:
                continue
            done = replayed_done(pcm, tail[i + step :])
            if done is None:
                await self._wake_ended_silent()
            return done
        if self.wake_request is req and self._wake_remaining_audio() <= 0:
            done = replayed_done(self._wake_cap_end(req), b"")
            if done is None:
                await self._wake_ended_silent()
            return done
        return None

    def wake_sound_reported(self, d: dict) -> None:
        """`wake.sound` from the client: was this computer playing sound
        while the name and the request were heard."""
        if set(d) != {"sound"} or d["sound"] not in SOUNDS:
            raise ValueError("invalid wake sound")
        if self.wake_sound is not None or not self._wake_sound_open:
            return
        self.wake_sound = d["sound"]
        self._wake_sound_seen.set()

    async def wake_sound_report(self) -> str:
        """The client's report for the request just heard; "unknown" when it
        sends none in time (an older client, or one that cannot tell)."""
        if self.wake_sound is None:
            try:
                async with asyncio.timeout(WAKE_SOUND_WAIT_S):
                    await self._wake_sound_seen.wait()
            except TimeoutError:
                return "unknown"
        return self.wake_sound or "unknown"

    async def _windows_open_sound(self, text: str) -> str | None:
        """The client's wake.sound for a current Windows direct-launch open:
        wait briefly for a fresh report, "unknown" on timeout, None outside
        that context."""
        if not (
            getattr(self, "_wake_terminal", False)
            and getattr(self, "_wake_sound_open", False)
            and getattr(self, "platform", None) == "windows"
            and self.launch_direct()
            and self.launch_request(text)
        ):
            return None
        if self.wake_sound is None:
            try:
                async with asyncio.timeout(0.35):
                    await self._wake_sound_seen.wait()
            except TimeoutError:
                return "unknown"
        return self.wake_sound or "unknown"

    async def _start_with_title(self, text: str, title: str | None, **kw):
        """Start a wake task with its full heard wording as the task title."""
        self._task_title = title or text
        try:
            return await self.start(text, **kw)
        finally:
            self._task_title = None

    async def wake_heard_request(
        self, text: str, *, title: str | None = None, origin: str = "wake", ask: bool = False, **start_kw
    ) -> None:
        """A request transcribed after the name (not a stop), or the answer
        to the model's question (origin "follow_up"): it is asked first when
        the request itself names something dangerous (the gate's own word
        list: sending, deleting, paying, passwords, ...) and then runs with
        that origin, so the gate keeps confirmations on like wake audio.
        When a question is needed it is shown at once; for a Windows
        direct-launch open a fresh sound report is awaited briefly first, and
        unknown or playing asks with it. The report never grants a start."""
        from ..decide.local import harmless_lead, risky

        # B4: the request is real: nothing of a filler round is kept, and no
        # later part of it waits for a sound report any more.
        self._wake_relisten = None
        if hasattr(self, "_wake_tail"):
            self._wake_tail.clear()
        if self.guard_tripped():
            return
        if origin == "wake" and self.launch_direct() and self.launch_request(text):
            short = instant.spoken_command(text, self.platform)
            if short != text:  # the client compares the title with the open: the plain words only
                text, title = short, None
        self.idle()
        await self.withdraw_wake_question()
        # Older `open.launch` clients get a question before every spoken
        # direct open; clients with `open.launch.direct` start it in silence.
        # `ask`: early_act.py found a dangerous clause the whole-text check may not see.
        safe = not ask and (not risky(text) or harmless_lead(text) or self.plain_search(text))
        direct = self.launch_direct()
        if safe and (direct or not self.launch_request(text)):
            sound = None
            if direct and origin == "wake" and start_kw.get("provider") is None and self.launch_request(text):
                sound = await self._windows_open_sound(text)
                if self.guard_tripped() or getattr(getattr(self, "_work_item", None), "dropped", False):
                    return  # stopped, or listening was turned off, before it started
            # The wait above only lets the client's launch grant arrive before the task; for an app, a folder
            # or a known site what is playing decides nothing (talk.py known_launch).
            if sound in ("unknown", "playing") and not self.known_launch(text):
                self._wake_sound_open = False
                self.wake_sound = None
                seen = getattr(self, "_wake_sound_seen", None)
                if seen is not None:
                    seen.clear()
                log_wake(f"request heard; sound {sound}: asked first (origin {origin}, {len(text)} characters)")
                self.wake_question = asyncio.create_task(
                    self.wake_ask(
                        text, sound, title=title, origin=origin, physical_only=(sound == "playing"), start_kw=start_kw
                    )
                )
                return
            self._wake_sound_open = False
            log_wake(f"request heard: started (origin {origin}, {len(text)} characters)")
            await self._start_with_title(text, title, origin=origin, **start_kw)
            return
        # The sound report is only a log label here and grants nothing.
        # Never wait for it before asking: show "Heard: ..." immediately with
        # the pending report taken as "unknown". Close and clear the report
        # first so a late or stale wake.sound can neither be read later nor
        # turn this question into a hands-free start.
        self._wake_sound_open = False
        self.wake_sound = None
        seen = getattr(self, "_wake_sound_seen", None)
        if seen is not None:
            seen.clear()
        if self.guard_tripped():
            return
        log_wake(f"request heard; sound pending (unknown): asked first (origin {origin}, {len(text)} characters)")
        self.wake_question = asyncio.create_task(
            self.wake_ask(text, "unknown", title=title, origin=origin, start_kw=start_kw)
        )

    async def wake_ask(
        self,
        text: str,
        sound: str,
        *,
        user: bool = False,
        title: str | None = None,
        origin: str = "wake",
        physical_only: bool = False,
        start_kw: dict | None = None,
    ) -> None:
        """Show "Heard: <request>" with Yes / No; only a yes starts it.
        `sound` decides whether a spoken yes is allowed (not while playing) and
        is kept for the log line; the words of the request are never logged."""
        key = uuid.uuid4().hex
        self._wake_question_key = key
        started = cancelled = False
        try:
            await self.label("Waiting for you")
            from .dispatch import confirm_detail

            heard, extra = text, {}
            detail = None
            if len(text) > MAX_HEARD_CHARS:
                keep = (MAX_HEARD_CHARS - 3) // 2
                heard = f"{text[:keep]} … {text[-keep:]}"
                detail = confirm_detail(text)
                if detail:
                    extra["detail"] = detail
            # A spoken yes works, except for a question the person must click
            # through: the whole text for reading (detail), a payment or
            # credentials request (click_only), or sound playing on this computer.
            from heffy.decide.local import click_only

            voice = detail is None and not click_only(text) and not physical_only
            approved = await self.request(
                key,
                "confirm.request",
                WAKE_ASK_S,
                confirm_id=key,
                summary=f"Heard: {heard}",
                countdown_s=WAKE_ASK_S,
                wake=origin == "wake",
                voice=voice,
                **extra,
            )
            self._wake_question_key = None
            if approved is True and not self.turn_busy() and not self.guard_tripped():
                log_wake(f"heard request approved by the person (sound was {sound})")
                started = True
                if user:
                    await self._start_with_title(text, title, user=True)
                else:
                    await self._start_with_title(text, title, origin=origin, **(start_kw or {}))
            else:
                log_wake("heard request not started: " + ("no" if approved is False else "no answer"))
        except asyncio.CancelledError:
            cancelled = True  # withdrawn: whoever withdrew it tells the client
            raise
        except Exception as exc:  # the start failed: said like a push-to-talk failure
            await self.wake_failed(exc)
        finally:
            self._wake_question_key = None
            if self.wake_question is asyncio.current_task():
                self.wake_question = None
            if not started:
                # 026-B5: a heard request that did not start continues
                # nothing (the answer marker, if this was one, is forgotten).
                self.followup_invalidate()
            if not started and not cancelled and not self.turn_busy():
                await self.label("Listening")

    async def wake_failed(self, exc: Exception) -> None:
        from .dispatch import DryRunOnly, MissingKey

        if isinstance(exc, MissingKey):
            self.last_error = str(exc)
            await self.emit("error", code="missing_key", message=str(exc))
            return
        if isinstance(exc, DryRunOnly):
            self.last_error = str(exc)
            await self.emit("error", code="dry_run_only", message=str(exc))
            return
        await self.audio_error("Speech recognized. Task did not start.", f"{type(exc).__name__}: {exc}"[:300])

    def plain_search(self, text: str) -> bool:
        return False  # as known_launch

    def known_launch(self, text: str) -> bool:
        return False  # Session's talk.py decides; a host without it keeps the question

    async def withdraw_wake_question(self) -> bool:
        """The person made a request of their own, or stopped: a waiting
        "Heard: ..." goes (the client denies it on the Listening label)."""
        job = self.wake_question
        if job is None or job.done() or job is asyncio.current_task():
            return False
        self.wake_question = None
        job.cancel()
        await asyncio.gather(job, return_exceptions=True)
        try:
            await self.label("Listening")
        except Exception as exc:
            # The client went away (closing): the question is gone already,
            # and whoever withdrew it (stop, close) must still finish.
            log_wake(f"question withdrawn, the client could not be told ({type(exc).__name__})")
        return True

    def _wake_spawn(self, work) -> None:
        self._wake_out.append(work)

    async def wake_flush(self) -> None:
        """Send what the audio just fed made happen (wake.detected, wake.ended), in order."""
        while self._wake_out:
            await self._wake_out.pop(0)


@dataclass
class NameTest:
    """One "Test the name" run: the detector and what it heard (levels and
    closeness only)."""

    detector: object
    word: str
    sensitivity: str
    seconds: float = 0.0
    peak_db: float = -120.0
    open_s: float = 0.0
    best: dict = field(default_factory=dict)
    heard_by: str | None = None
    last_db: float = -120.0
    last_open: bool = False
    level_t: float = 0.0
    watchdog: asyncio.Task | None = None

    def add(self, h, hit) -> None:
        self.seconds += h.seconds
        self.peak_db = max(self.peak_db, h.peak_db)
        self.open_s += h.open_s
        self.last_db, self.last_open = h.peak_db, h.open_s > 0
        for k, v in h.best.items():
            self.best[k] = max(self.best.get(k, 0), v)
        if hit is not None:
            self.heard_by = hit.model

    def result(self) -> dict:
        """`wake.test.result`: heard or not, and one hint for the person."""
        if self.heard_by:
            hint = "none"
        elif self.seconds < 1.0:
            hint = "no_audio"
        elif self.peak_db < QUIET_DB or self.open_s == 0:
            hint = "quiet"
        elif max(self.best.values(), default=0) >= wake.NEAR:
            hint = "close_high" if self.sensitivity == "high" else "close"
        else:
            hint = "say" if self.sensitivity == "high" else "higher"
        out = {
            "heard": bool(self.heard_by),
            "hint": hint,
            "message": "Heard you." if self.heard_by else "Did not hear the name.",
            "level_db": round(max(self.peak_db, -120.0)),
        }
        if hint != "none":
            out["hint_text"] = TEST_HINTS[hint]
        return out


def wake_error(exc: Exception) -> str:
    """What wake.state says when the detector cannot start."""
    if isinstance(exc, (ValueError, wake.WakeError, OSError)):
        return str(exc)
    return f"The wake word detector could not start ({type(exc).__name__})."


def log_wake(line: str) -> None:
    from .session import log

    log("wake: " + line)
