"""Push to talk that acts while the person is still speaking.

Holding the talk keys and saying "open Chrome and go to Pinterest and find
cat pictures" starts opening Chrome after the first few words, not after the
key release. While the keys are held, local speech-to-text transcribes the
recording so far every moment (audio/partials.py). The first request two
partials in a row agree on, that is safe to start, becomes the task. The
recording goes on. When the final transcript has more than that, the rest
goes to the SAME running task (Brain.amend_request), or, when that run
already finished, to a continuation run inside the same `plan()` job and the
same task id. There is never a second task row and never a double run.

The wake word does the same (task 4): the request recorded after the name
gets the same ticker, and the early task is a normal wake task (origin
"wake", confirmations on, its one terminal `wake.ended {heard: true}` sent
first). It gets no talk-key launch authority: an early open goes through the
wake launch rules the client already has. The recording after the name goes
on until its own pause ends it, and its final joins that task.

The wake request may use bounded partials with the default official OpenAI
cloud model under `stt_early: auto` (first call after ~0.5 s, then ~0.45 s
apart, one in flight, at most 4 calls); push to talk keeps `early_enabled`
and its local partials as before. `off`, strict-offline and unknown settings
start nothing early.

Nothing said is ever logged here: only counts and states.
"""

from __future__ import annotations

import asyncio
import re
from dataclasses import dataclass, field

from .. import instant
from ..audio.early import early_enabled, partials_enabled
from ..audio.early_words import StableRequest, has_quote, opposed, rest_after, words
from ..audio.partials import PartialTicker, partial_ticker
from ..audio.stt import make_stt
from ..audio.utterance import is_stop
from ..audio.wake import is_filler
from ..decide.local import harmless_lead, imperative, risky
from ..sites import searching
from . import routines

EARLY_START_HINT = (
    "The person is still speaking: this is only the beginning of their request. Do the first step "
    "now, quietly. Do not use say and do not ask a question until the rest of the request has been given to you; "
    "if the rest changes the task you will be told in the next prompt."
)

# How long the words after an instant open wait for that open to finish.
REST_WAIT_S = 10.0

# Where one clause of a spoken request ends: a stop or an app name is judged per clause.
# A dot between word characters is part of a name ("example.com", "report.pdf"), not the end of a clause.
_CLAUSE_BREAK = re.compile(r"[,;!?]+|\.+(?!\w)|(?:\s(?:and|then|и|потом|затем))+\s", re.I)
# Quoted words are text to type or search, never a command ("type \"go, stop\"").
_QUOTED = re.compile(
    r"\"[^\"]*\"|\u201c[^\u201d]*\u201d|\u201e[^\u201c\u201d]*[\u201c\u201d]|\u00ab[^\u00bb]*\u00bb"
    r"|\u2018[^\u2019]*\u2019|(?<!\w)'[^']*'(?!\w)"
)


def _clauses(text: str, *, quoted: str | None = None) -> list[str]:
    """The clauses of `text`, cut only outside quotes: a quoted payload is one word of its clause. `quoted`: what
    stands for every quoted span (None keeps it as it was said)."""
    spans: list[str] = []

    def hide(match: re.Match) -> str:
        spans.append(match.group(0) if quoted is None else quoted)
        return f"\x00{len(spans) - 1}\x00"

    masked = _QUOTED.sub(hide, text)
    parts = (c.strip() for c in _CLAUSE_BREAK.split(masked) if c and c.strip(" .!?"))
    return [re.sub(r"\x00(\d+)\x00", lambda m: spans[int(m[1])], c) for c in parts]


def _stops(text: str) -> bool:
    """The words ask to stop: all of them, or the last clause ("open Chrome. Cancel."), outside quotes."""
    plain = _QUOTED.sub(" x ", text)
    parts = _clauses(text, quoted="x")
    return is_stop(plain) or bool(parts) and is_stop(parts[-1])


# A new step after an open, not a longer app name ("open Chrome followed by going to Pinterest").
_FOLLOW_ON = re.compile(r"^(?:followed\s+by|after\s+that|afterwards?|next|later)\b[\s,]*", re.I)
_GOING = re.compile(
    r"^(?:go(?:ing)?|open(?:ing)?|search(?:ing)?|find(?:ing)?|look(?:ing)?|navigat\w+|visit\w*|typ(?:e|ing)|click\w*)\b",
    re.I,
)


_POLITE_WORDS = frozenset(("please", "thanks", "thank", "you", "now", "пожалуйста", "спасибо", "сейчас"))


def _only_polite(text: str) -> bool:
    """ "please" after "open example.com" asks for nothing more."""
    if has_quote(text):
        return False  # a quoted title ("Thank You") is what to look for, not courtesy
    spoken = words(text)
    return bool(spoken) and all(w in _POLITE_WORDS for w in spoken)


def _dangerous(text: str) -> bool:
    # A quoted payload is one word to the lead check: "and" or "then" inside it does not start another step.
    return risky(text) and not harmless_lead(_QUOTED.sub("x", text))


def web_search(text: str) -> bool:
    """`text` is one search on a site Heffy knows."""
    intent = instant.match(text)
    return intent is not None and intent.kind == "open" and searching(intent.text)


def _dangerous_anywhere(text: str) -> bool:
    """The whole text or any one clause of it is dangerous: one is enough. The words of a web search ("google how
    to delete a file") are looked for, not done; what follows them is judged as usual."""
    if web_search(text):
        return any(_dangerous(c) for c in _clauses(text)[1:])
    return _dangerous(text) or any(_dangerous(c) for c in _clauses(text))


def _launch_key(target: str) -> str:
    """One spelling of a launch target: lower case, no scheme, no trailing slash."""
    return re.sub(r"^https?://", "", " ".join(target.lower().split())).rstrip("/")


def _same_launch(a: str, b: str) -> bool:
    """Two spellings name the one thing to open: the same key, or one key ends
    on the other as its own last words ("edge" and "microsoft edge" are one
    app; "google chrome canary" is not "google chrome")."""
    return a == b or a.endswith(f" {b}") or b.endswith(f" {a}")


def _amend_note(act: "EarlyAct", text: str, rest: str | None) -> str:
    if rest is not None:
        return (
            "The person kept talking. The complete request is now: "
            f"{text!r}. You started from: {act.started_text!r}. Do not repeat steps already done."
        )
    return (
        f"The person finished speaking and the first words were misheard. The complete request is: "
        f"{text!r}. You started from {act.started_text!r}: check the screen and undo nothing you cannot "
        "see; do what the complete request says."
    )


def _talk_number(value) -> int | None:
    """client.state talk_recording when it is a recording number."""
    return value if isinstance(value, int) and not isinstance(value, bool) and 0 < value < 2**53 else None


def _heard_title(raw: str, word: str, candidate: str) -> str:
    """The words heard for `candidate`, the name included: the raw partial cut after the candidate's last word (a
    direct launch matches the task title against the open)."""
    from ..audio.wake import strip_name

    tokens = raw.split()
    for k in range(1, len(tokens) + 1):
        head = " ".join(tokens[:k])
        if words(strip_name(head, word)) == words(candidate):
            return head.rstrip(",.;:!?")
    return candidate


def log_early(line: str) -> None:
    from .session import log

    log(line)


@dataclass
class FinalText:
    """What the final transcript made of the early request."""

    text: str  # the whole final request (name already stripped)
    rest: str | None  # "" nothing new, str = words to do, None = the final contradicts what was started


@dataclass
class EarlyAct:
    kind: str  # "talk" (push to talk) or "wake" (the request after the name)
    recording: int  # number of the recording it belongs to (a final is matched by it); wake numbers are negative
    ticker: PartialTicker | None
    judge: StableRequest
    state: str = "listening"  # listening | starting | started | instant | failed | closed
    started_text: str = ""  # the request the task began with
    task_id: int | None = None
    brain: object | None = None  # the SessionBrain of the model task, None for an instant open
    run_state: str = "running"  # running | holding (plan() finished the first run, waits for the final) | over
    amended: bool = False  # the final text was handed to the running brain
    ran: bool = False  # the first run ended done: a later final of this recording never starts the whole text again
    heard: bool = False  # a final transcript of this recording was handled (the next one is a new request)
    unheard: bool = False  # the final transcript failed: plan() does not hold for one, the app may send its own
    summary: str = ""  # what the first run said it did (for a correction that comes after plan() ended)
    starting: asyncio.Task | None = None
    talk_number: int | None = None  # the client's number of its recording (talk_recording), taken at the start
    request: object | None = None  # kind "wake": the WakeRequest recording it belongs to
    raw: str = ""  # kind "wake": the last raw partial, name included (the title of a direct launch)
    final: asyncio.Future = field(default_factory=lambda: asyncio.get_running_loop().create_future())


class EarlyActing:
    """Mixin of `Session`; state is set up by `init_early_act()`."""

    def init_early_act(self) -> None:
        self.early_act: EarlyAct | None = None
        self._early_gen = 0  # number of the current push to talk recording (from its first chunk)
        self._early_fallback: int | None = None  # the recording an app transcript (speech_fallback) would belong to
        self._early_late: asyncio.Task | None = None  # a final that arrived before plan() failed, on today's path
        # One act per recording: set when an act was made or dropped, cleared when the keys are released.
        self._early_spent = False
        self._early_ending = True  # between input.audio.end and the first chunk of the next recording
        self._early_discarded = False  # Stop during this recording: the rest of it is dropped until input.audio.end
        # The client's number of the held recording (client.state talk_recording) while an early start runs: the
        # task and its launch open carry it, and the client spends its hold authority only on that open.
        self.talk_launch_recording: tuple[int | None, str] | None = None  # (act.talk_number, the started words)
        self.task_recordings: dict[int, int] = {}
        self._early_wake_seq = 0  # wake recordings are numbered -1, -2, ...: never a push to talk number

    # ------------------------------------------------------------ the gate
    def _early_ok(self, wake: bool = False) -> bool:
        """Everything that must hold for a partial transcript to start a task (not counting an existing act).
        `wake`: the request after the name, which withdraws a leftover question itself (as wake_heard_request)."""
        try:
            enabled = partials_enabled(self.cfg) if wake else early_enabled(self.cfg)
            return bool(
                enabled
                and self.mode in ("drive", "background")
                and self.live is None
                and not self.turn_busy()
                and not self.work  # requests wait for their turn (talk.py): this one joins them
                and self._work_item is None
                and self.current is None
                and self.followup_window is None
                and not self.guard_tripped()
                and (wake or self.wake_question is None)
                and (self.transcription is None or self.transcription.done())
            )
        except Exception:
            return False  # a bad setting falls back to today's path

    def _early_wake_ok(self, req) -> bool:
        """The request after the name may still start early: it is the one being recorded, the first try of its
        detection, and its terminal wake.ended has not been sent."""
        return bool(
            req is not None
            and self.wake_request is req
            and self.wake is not None
            and not self._wake_terminal
            and req.attempt == 0
            and self._early_ok(wake=True)
        )

    def early_act_allowed(self) -> bool:
        try:
            return self.early_act is None and self._early_ok()
        except Exception:
            return False

    # ------------------------------------------------------------ the recording
    def early_act_boundary(self) -> bool:
        """input.audio.end: the next recording may have an act of its own. True when Stop discarded the recording
        that ends here: its release starts nothing."""
        discarded, self._early_discarded = self._early_discarded, False
        self.state.pop("talk_recording", None)  # that number belonged to the recording ending here
        self._early_spent = False
        self._early_ending = True
        return discarded

    def early_act_discard(self) -> None:
        """Stop while the keys are held: the rest of this recording is dropped (no act, no final) until its
        input.audio.end. The next press is a new recording."""
        if not self._early_ending:
            self._early_discarded = True

    def early_act_feed(self, payload: bytes) -> None:
        """Every chunk of the push to talk recording. Never raises."""
        try:
            new_recording, self._early_ending = self._early_ending, False
            if new_recording:
                self._early_gen += 1  # the first chunk after input.audio.end: a new recording
            act = self.early_act
            if (
                act is not None
                and act.run_state == "over"
                and new_recording
                and (self.transcription is None or self.transcription.done())
            ):
                # The final of that finished task's recording never came (no transcript from the app): a new press
                # is a new request.
                self._early_act_clear(act)
                act = None
            if act is None:
                if self._early_spent or not self.early_act_allowed():
                    return
                self._early_spent = True
                act = EarlyAct(kind="talk", recording=self._early_gen, ticker=None, judge=StableRequest(""))
                act.ticker = PartialTicker(
                    stt=make_stt(self.cfg.stt, self.cfg),
                    rate=24000,
                    snapshot=lambda: bytes(self.audio),
                    on_partial=lambda text, act=act: self.early_act_partial(act, text),
                )
                self.early_act = act
            if act.state == "listening" and act.ticker is not None:
                act.ticker.poke(len(self.audio))
        except Exception:
            return

    def early_act_feed_wake(self, req) -> None:
        """Every chunk of the request recorded after the name while it is still open. Sync, never raises."""
        try:
            act = self.early_act
            if act is not None and act.kind == "wake" and act.request is not req and act.state == "listening":
                self.early_act_drop("new try", kind="wake")
                act = None
            if act is None:
                # Not before the chime hold is released and speech began: earlier audio still has the chime in it.
                if not (req.chime_done and req.started_at is not None) or not self._early_wake_ok(req):
                    return
                number = getattr(req, "early_number", None)
                if number is None:
                    self._early_wake_seq += 1
                    number = req.early_number = -self._early_wake_seq
                act = EarlyAct(kind="wake", recording=number, ticker=None, judge=StableRequest(req.word), request=req)

                def snapshot():
                    return self._wake_partial_pcm(req)

                async def callback(text, act=act):
                    return await self.early_act_partial(act, text)

                act.ticker = partial_ticker(
                    self.cfg,
                    stt=make_stt(self.cfg.stt, self.cfg),
                    rate=24000,
                    snapshot=snapshot,
                    on_partial=callback,
                    ticker=PartialTicker,  # this module's symbol: a test can replace it
                )
                if act.ticker is None:
                    return  # the gate turned under us: this try takes today's path
                self.early_act = act
            if act.kind == "wake" and act.request is req and act.state == "listening" and act.ticker is not None:
                act.ticker.poke(req.fed)
        except Exception:
            return

    def _wake_partial_pcm(self, req) -> bytes | None:
        """The request after the name so far (a copy), as wake_listen builds it at the end; None before speech."""
        from .wake_listen import JOINED_S, RATE

        if self.wake_request is not req or not req.chime_done or req.started_at is None:
            return None
        pcm = req.vad.utterance()
        if not pcm:
            return None
        joined = req.started_at <= JOINED_S * RATE * 2
        return (req.prefix if joined else b"") + pcm

    def early_act_wake_number(self, req) -> int | None:
        """The number of the request recording `req` (wake_finish passes it to listen), None when it had no act."""
        return getattr(req, "early_number", None)

    def early_act_wake_started(self, req) -> bool:
        """An early start of this request recording already sent its terminal wake.ended."""
        act = self.early_act
        return (
            act is not None and act.kind == "wake" and act.request is req and act.state not in ("listening", "closed")
        )

    def _early_close_ticker(self, act: EarlyAct) -> None:
        if act.ticker is not None:
            act.ticker.close()

    # ------------------------------------------------------------ a partial transcript
    async def early_act_partial(self, act: EarlyAct, raw: str) -> None:
        if act is not self.early_act or act.state != "listening":
            return
        wake = act.kind == "wake"
        if wake:
            act.raw = raw
        candidate = act.judge.feed(raw)
        if not candidate:
            return
        if not (self._early_wake_ok(act.request) if wake else self._early_ok()):
            # The session got busy (a typed task, a question): this recording takes today's path.
            self._early_close_ticker(act)
            act.state = "closed"
            return
        if (risky(candidate) and not harmless_lead(candidate)) or is_stop(candidate):
            return  # a longer candidate may still pass
        if self.act_now_request(candidate) or routines.match(self.routines, candidate):
            return
        app = self.input_app()
        intent = instant.match(
            candidate,
            last_scroll=self.instant_scroll(),
            now=self.clock.now(),
            platform=self.platform,
            app=app,
            page=self.input_page(),
        )
        if wake and self.launch_request(candidate) and not self.launch_direct():
            return  # an older client asks "Heard: open X?" first, as for the whole request
        if intent is not None and wake:
            # After the name only a direct open may start early, under the wake launch rules the client already has
            # (its wake.ended, sound report and fresh frame): never the talk keys' hold authority.
            if not (
                intent.kind == "open"
                and instant.launchable(intent.text)
                and self.launch_stage()
                and self.launch_direct()
            ):
                return
        elif intent is not None:
            # Only a launch can start early: Chrome opens at once. Scroll, click, routines and answers cannot take a
            # rest, so they wait for the final as today. An older client wants a confirmed transcript for an open,
            # and only a client with `open.launch.early` holds the talk-key launch authority before the release.
            if not (
                intent.kind == "open"
                and instant.launchable(intent.text)
                and self.launch_stage()
                and self.launch_direct()
                and "open.launch.early" in self.capabilities
                and _talk_number(self.state.get("talk_recording")) is not None
            ):
                return
        act.state = "starting"
        act.started_text = candidate
        # Taken now: when the start runs, the keys may be released and another recording held.
        act.talk_number = None if wake else _talk_number(self.state.get("talk_recording"))
        log_early(f"early act: starting ({len(candidate)} characters{', after the name' if wake else ''})")
        act.starting = asyncio.create_task(
            self._early_wake_start(act, candidate) if wake else self._early_start(act, candidate)
        )
        self._early_close_ticker(act)

    async def _early_start(self, act: EarlyAct, candidate: str) -> None:
        if act is not self.early_act or act.state != "starting" or self._early_discarded:
            return  # dropped, stopped or closed before this task ran: nothing is dispatched
        try:
            self.idle()
            self.followup_cancel_all("a new task")
            # A spoken early start has no pointer: the one sent with input.audio.end is not used for it.
            self.request_pointer = None
            short = instant.spoken_command(candidate, self.platform)
            self.talk_launch_recording = (act.talk_number, short)
            try:
                await self.start(short, user=True, voice=True, extra_hints=(EARLY_START_HINT,))
            finally:
                self.talk_launch_recording = None
            if act.state == "starting":
                act.task_id = self.current
                act.state = "instant" if self.local_tasks.get(self.current) == "command" else "started"
                log_early(f"early act: {act.state}")
        except Exception as exc:
            if act.state == "starting":
                act.state = "failed"
            log_early(f"early act: not started ({type(exc).__name__})")

    async def _early_wake_start(self, act: EarlyAct, candidate: str) -> None:
        """The request after the name starts early as a normal wake task. Its terminal wake.ended goes first (the
        client takes its fresh frame and sends its sound report for this request); the recording goes on."""

        def current() -> bool:
            return act is self.early_act and act.state == "starting" and self._early_wake_ok(act.request)

        if not current():
            return  # dropped, stopped or closed before this task ran: nothing is sent, nothing starts
        try:
            # The client's wake.sound after this wake.ended is kept for the final: a dangerous one is asked with it.
            self.wake_sound = None
            self._wake_sound_seen.clear()
            self._wake_sound_open = True
            await self.wake_request_heard()
            if act is not self.early_act or act.state != "starting":
                return
            sound = getattr(self, "_windows_open_sound", None)
            if sound is not None:
                open_sound = await sound(candidate)
                if act is not self.early_act or act.state != "starting":
                    return
                if open_sound in ("unknown", "playing"):
                    act.state = "failed"
                    log_early("early act: not started (windows open sound)")
                    return  # left for the final wake request, which asks with the client's authorisation
            if self.guard_tripped():
                raise ValueError("capture stopped")
            self.idle()
            await self.withdraw_wake_question()
            if act is not self.early_act or act.state != "starting":
                return
            self.request_pointer = None
            title = _heard_title(act.raw, act.request.word, candidate) if self.launch_direct() else None
            short = instant.spoken_command(candidate, self.platform)
            if title is not None and short != candidate:
                candidate, title = short, None
            await self._start_with_title(candidate, title, origin="wake", extra_hints=(EARLY_START_HINT,))
            if act.state == "starting":
                act.task_id = self.current
                act.state = "instant" if self.local_tasks.get(self.current) == "command" else "started"
                log_early(f"early act: {act.state} (after the name)")
        except Exception as exc:
            if act.state == "starting":
                act.state = "failed"
            log_early(f"early act: not started ({type(exc).__name__})")

    # ------------------------------------------------------------ plan() hooks
    def early_act_bind(self, t, b) -> None:
        """plan() has its brain: remember it, the rest of the sentence may have to reach it."""
        act = self.early_act
        if (
            act is not None
            and act.state in ("starting", "started")
            and act.run_state == "running"  # an act whose plan() ended never binds to another task
            and act.task_id in (None, t.id)
            and self.current == t.id
        ):
            act.brain = b
            act.task_id = t.id
            b.mark_spoken()  # the session log keeps no words of a spoken request
            ft = act.final.result() if act.final.done() else None
            if ft is not None and ft.rest != "" and not act.amended:
                # The final arrived while the task still waited for its first frame: the first turn must already
                # plan the whole final request, not the words the task began with (run() sets the request).
                b.amend_request(ft.text, _amend_note(act, ft.text, ft.rest))
                act.amended = True
                first_run = b.run

                async def run(_task, text=ft.text):
                    return await first_run(text)

                b.run = run

    async def early_act_finish(self, b, t, result):
        """The first run ended. Wait for the final transcript and, when it has more than the run began with and the
        run did not see it, continue in the same plan() job. Returns (brain, result) for plan() to go on with."""
        act = self.early_act
        if act is None or act.task_id != t.id:
            return b, result
        act.run_state = "holding"  # no await between run() returning and this line
        if result.status != "done":
            # Failed, stopped, asked or timed out: this task is over, nothing continues. A final that comes later
            # finds no act, so listen() runs today's path with the whole text.
            self._early_act_clear(act)
            return b, result
        act.ran = True
        act.summary = result.summary or ""
        ft = await self._early_hold_for_final(act)  # None when no final will come (stop, drop, failed transcript)
        self._early_act_settle(act)
        if ft is None or ft.rest == "":
            return b, result
        unseen = (not act.amended) or getattr(b, "_amended", False)  # the run ended before it read the amendment
        if not unseen:
            return b, result
        hint = (
            f"This continues the same task. The person's whole spoken request was: {ft.text!r}. "
            f"You already started from {act.started_text!r} and finished with: {result.summary!r}. "
            "Check the screen, then do only what is still missing."
        )
        b2 = self.brain(planning=True, origin=b.origin, request=ft.text)
        b2.mark_spoken()
        b2.hints.append(hint)
        b2.private_hints.append(hint)
        self.planning = b2  # draw.event feedback goes to the live brain; plan()'s finally resets it
        return b2, await b2.run(ft.text)

    async def _early_hold_for_final(self, act: EarlyAct):
        """plan() runs inside asyncio.timeout(max_seconds), which bounds this wait; Stop cancels it. The label stays
        "Thinking": "Listening" would tell the app the task ended."""
        if act.unheard and not act.final.done():
            return None  # the final transcript failed: the app's own may never come, the run is not held for it
        return await act.final

    def early_act_ended(self, t, *, expired: bool = False) -> None:
        """plan() is leaving (any way): an act of this task must not outlive it or keep a final waiting.
        `expired`: the task's deadline (max_seconds) ended it, which is not a cancel from outside."""
        act = self.early_act
        if act is not None and act.task_id == t.id:
            act.run_state = "over"
            ft = act.final.result() if act.final.done() else None
            if not act.final.done():
                act.final.set_result(None)
            task = asyncio.current_task()
            cancelled = task is not None and task.cancelling() > (1 if expired else 0)
            if ft is not None and act.brain is None and not act.ran and not cancelled:
                # The final came while plan() still waited for its first frame, and plan() failed or ran out of time
                # there: nothing of the request ran. The whole final takes today's path once this task is over.
                self._early_act_clear(act)
                self._early_late = asyncio.get_running_loop().create_task(self._early_late_final(ft.text, act.kind))
                return
            self._early_act_settle(act)

    async def _early_late_final(self, text: str, kind: str = "talk") -> None:
        from .dispatch import DryRunOnly

        try:
            await self._early_rest_task(text, kind=kind)
        except DryRunOnly as exc:
            log_early(f"early act: the final did not start ({type(exc).__name__})")
            self.last_error = str(exc)
            await self.emit("error", code="dry_run_only", message=str(exc))
        except Exception as exc:
            log_early(f"early act: the final did not start ({type(exc).__name__})")
            self.last_error = f"{type(exc).__name__}: {exc}"[:300]
            await self.emit("error", code="audio", message="Speech recognized. Task did not start.")

    # ------------------------------------------------------------ the final transcript
    async def early_act_final(self, text: str, *, wake_word: str = "", recording: int | None = None) -> bool:
        """True when this handled the transcript (listen() returns), False when listen() runs today's path.
        `recording`: the push to talk recording the transcript is of; only the act of that same recording takes it."""
        act = self.early_act
        kind = "wake" if wake_word else "talk"
        if act is None or act.kind != kind or act.heard or act.recording != recording:
            return False  # (a heard final: this is the next request, not the end of the one that started the task)
        act.heard = True
        handled = await self._early_final(act, text)
        if handled and kind == "wake":
            self._wake_sound_open = False  # handled here: no later part of this request waits for a sound report
        return handled

    async def _early_final(self, act: EarlyAct, text: str) -> bool:
        wake = act.kind == "wake"
        if act.starting is not None:
            await asyncio.wait({act.starting})  # a start in flight finishes first: never a second task
        if act is not self.early_act or act.state in ("listening", "failed", "closed"):
            if act is self.early_act:
                self._early_act_clear(act)
            return False  # nothing was started: today's path with the full text
        rest = rest_after(act.started_text, text)
        if not text.strip() or (rest and _only_polite(rest)) or (wake and is_filler(text)):
            rest = ""  # noise, empty, only "please" (or after the name only filler words): keep what runs
        ft = FinalText(text, rest)
        if rest != "" and (_stops(text) or (rest and act.state == "instant" and _stops(rest))):
            # "Open Chrome. Cancel.": an explicit stop is never a task. The same Stop as saying "stop".
            await self.stop()
            if wake:
                sound = await self.wake_sound_report()
                self._wake_sound_open = False
                await self.wake_stop_heard(sound)
            return True
        if act.run_state == "over":
            # plan() of the finished prefix already ended (it timed out holding for the final, or this is the app's
            # transcript after a failed one): the prefix never runs again. Only new words run, as a new task on
            # today's path (no early hint, the gate asks per action).
            self._early_act_clear(act)
            if rest:
                await self._early_rest_task(rest, kind=act.kind)
            elif rest is None:
                # A correction ("find cat", then "find car photos ..."): the whole final, told what already ran.
                hint = (
                    f"Part of this spoken request already ran as its own task: it started from {act.started_text!r} "
                    f"and finished with: {act.summary!r}. The person's complete request is {text!r}. Check the "
                    "screen, then do what the complete request says; do not repeat steps that are already done."
                )
                await self._early_rest_task(text, hints=(hint,), kind=act.kind)
            return True
        if _dangerous_anywhere(text) or (rest and _dangerous_anywhere(rest)):
            # The final is dangerous (also where the words started were allowed only by a harmless lead): nothing
            # dangerous runs on the strength of a partial. Stop only this task, then today's path (the gate asks
            # per action).
            if act.state != "instant" or self.current == act.task_id:
                await self._early_act_abort(act)
            else:
                self._early_act_clear(act)  # the open is over: nothing of it is running
            if wake:
                # After the name the whole final is asked first ("Heard: ..."), with the client's sound report.
                await self.wake_heard_request(text, title=None, origin="wake", ask=True)
                return True
            return False
        if act.state == "instant" and act.kind == "talk" and rest and self.person_rest(act.started_text, text):
            self._early_act_clear(act)
            return True
        if act.state == "instant":
            # An instant open has no planner to amend: the words after it are a normal new task, started once that
            # open is done.
            hint = None
            if rest:
                step = _FOLLOW_ON.sub("", rest, count=1).strip()
                # An alternative, a negation or a quote is never one more target to open and never a longer
                # app name: it is never split and never given the verb (the planner decides, told everything).
                unclear = has_quote(rest) or opposed(rest)
                if self._instant_command(rest):
                    pass  # "then next tab": a command of its own, kept whole
                elif step != rest or _GOING.match(rest):
                    rest = step  # "followed by going to Pinterest": a new step after the finished open
                elif unclear:
                    pass  # "open Edge or Chrome", "open Edge, not Pinterest": kept whole for the planner
                elif self._open_target_changed(act, text, rest):
                    rest = None  # "open Google Chrome" then "Canary": the final names another app
                elif (more := self._coordinated_open(act, rest)) is not None:
                    rest = more  # "open Edge and Pinterest": one more clear target opens the same direct way
                if rest and rest != text and (unclear or not imperative(rest) or (wake and self.launch_request(rest))):
                    # A rest with no action of its own and no clear target ("open Edge and cat pictures"): the
                    # planner is told the whole request, so a bare name is never all it sees. After the name the
                    # same holds when the rest is itself a direct open ("open Edge and open Pinterest"): the
                    # client spent its one launch authority on the early open, so the rest is planned, and the
                    # planner is told the whole request as well.
                    hint = self._after_open_hint(act, text, rest)
            if rest is None:
                rest = text  # the final contradicts the open: do the whole final request
            self._early_act_clear(act)
            if rest:
                await self._early_rest_task(rest, hints=(hint,) if hint else (), kind=act.kind)
            return True
        if act.run_state == "running" and act.brain is not None and rest != "":
            act.brain.amend_request(text, _amend_note(act, text, rest))
            act.amended = True
        if not act.final.done():
            act.final.set_result(ft)
        return True

    def _instant_command(self, said: str):
        app = self.input_app()
        return instant.match(
            said,
            last_scroll=self.instant_scroll(),
            now=self.clock.now(),
            platform=self.platform,
            app=app,
            page=self.input_page(),
        )

    def _open_target_changed(self, act: EarlyAct, text: str, rest: str) -> bool:
        """The instant open began with some words; the final's first clause opens a different app or place."""
        app = self.input_app()

        def target(said: str):
            intent = instant.match(
                said,
                last_scroll=self.instant_scroll(),
                now=self.clock.now(),
                platform=self.platform,
                app=app,
                page=self.input_page(),
            )
            if intent is None or intent.kind != "open":
                return None
            return _launch_key(intent.text)

        parts = _clauses(text)
        clause = parts[0] if parts else text
        began = target(act.started_text)
        if began is None:
            return False
        now = target(clause)
        if now is None:
            # The launcher does not read the whole first clause as an open ("open Microsoft SQL Server Management
            # Studio" is too long for it): the words themselves must still be the ones that were started.
            first = _clauses(rest)
            if first and imperative(first[0]):
                return False  # the words after the open start a new step ("open Chrome type ..."), not a longer name
            return words(clause) != words(act.started_text)
        return now != began  # a different or longer target: the final names another app

    def _coordinated_open(self, act: EarlyAct, rest: str) -> str | None:
        """The words after a finished instant open may name one more thing to
        open ("open Edge and Pinterest", "открой Edge, потом Pinterest"): the
        open verb of the started request is inherited, so the rest opens the
        same direct way and no planner ever sees a bare name. "" when the rest
        names what already opened (nothing more to do), None when it is not
        one clear known target — an alternative ("or Chrome"), a negation
        ("not Pinterest"), a quote, or free words the parser would read as a
        name ("cat pictures"): the caller sends those to the planner with the
        whole request as a private hint. Alternatives, quoted, negated and
        dangerous words are never split into opens."""
        began = self._open_key(act.started_text)
        head = instant.open_head(act.started_text)
        if began is None or head is None or has_quote(rest) or opposed(rest):
            return None
        said = f"{head} {rest}"
        intent = self._instant_command(said)
        if intent is None or intent.kind != "open" or not instant.launchable(intent.text):
            return None
        if not instant.clear_target(intent, rest):
            return None
        return "" if _same_launch(_launch_key(intent.text), began) else said

    def _open_key(self, said: str) -> str | None:
        """The launch key of the app or address an instant open of `said`
        names, None when `said` does not read as one."""
        intent = self._instant_command(said)
        if intent is None or intent.kind != "open" or not instant.launchable(intent.text):
            return None
        return _launch_key(intent.text)

    def _after_open_hint(self, act: EarlyAct, text: str, rest: str) -> str:
        """What the planner of an unclear rest is told: the whole spoken
        request, what already opened, and the words still to do. A private
        hint: it holds the person's words, so it never reaches the run log."""
        opened = self._instant_command(act.started_text)
        name = opened.text if opened is not None and opened.kind == "open" else act.started_text
        return (
            f"The person's complete spoken request was {text!r}. Its first words, {act.started_text!r}, "
            f"already opened {name!r}. The remaining words are {rest!r}: do what they ask for, and do not "
            "open or start anything that is already open."
        )

    async def _early_rest_task(self, rest: str, hints: tuple[str, ...] = (), kind: str = "talk") -> None:
        """The words after an instant open: a normal request, once the open is done. `hints` hold the person's
        words: private hints of the new task. After the name (`kind` "wake") it is a wake request: asked first when
        any clause of it is dangerous, with the client's sound report.

        A wake rest that is itself a direct open ("open Edge and open Pinterest") must be planned, not run as a
        second instant open: the client spends its one wake launch authority on the early open already made
        (clients/core/src/session.rs takes launch_voice once on the first task.updated), so another instant open
        would be refused. Passing the configured provider makes Session.start skip its instant branch (it only
        runs while provider is None) and go through the regular planner with origin "wake" and confirmations on;
        no extra launch authority is invented. The planner is told the first open is already handled, to use the
        opened browser for the site and never to duplicate it; any hint the caller already gave is kept too."""
        async with asyncio.timeout(REST_WAIT_S):
            while self.turn_busy():
                await asyncio.sleep(0.05)
        if kind == "wake":
            extra = {"private_hints": hints} if hints else {}
            if self.launch_request(rest):
                hint = (
                    "The first open was already handled by the early start. "
                    f"The remaining request is {rest!r}: use the opened browser for the site and never duplicate "
                    "that first open (do not open a second browser or repeat a step that is already done)."
                )
                extra = {"private_hints": (*hints, hint), "provider": self.cfg.provider}
            await self.wake_heard_request(rest, title=None, origin="wake", ask=_dangerous_anywhere(rest), **extra)
            return
        if hints:
            await self.start(rest, user=True, voice=True, private_hints=hints)
        else:
            await self.start(rest, user=True, voice=True)

    # ------------------------------------------------------------ ending an act
    def early_act_recording(self) -> int:
        """The number of the push to talk recording now ending (input.audio.end)."""
        return self._early_gen

    def early_act_fallback(self) -> int | None:
        """The recording an app transcript (speech_fallback) belongs to: the last one that failed, once."""
        recording, self._early_fallback = self._early_fallback, None
        return recording

    def early_act_stop(self, why: str) -> None:
        """Stop or close: the recording is discarded, a queued start and a late final never run."""
        self.early_act_discard()
        late, self._early_late = self._early_late, None
        if late is not None and not late.done() and late is not asyncio.current_task():
            late.cancel()
        self.early_act_drop(why)

    def early_act_drop(self, why: str, kind: str | None = None) -> None:
        """The recording is gone (Stop, invalid audio, no transcript). Sync, idempotent, never cancels a job:
        a task that already started keeps running (Stop cancels jobs itself)."""
        if kind != "wake" and not self._early_ending:
            self._early_spent = True  # the rest of this push to talk recording starts nothing
        act = self.early_act
        if act is None or (kind is not None and act.kind != kind):
            return
        self._early_close_ticker(act)
        act.state = "closed"
        if act.starting is not None and not act.starting.done():
            act.starting.cancel()  # a start not dispatched yet never runs (start() dispatches without awaiting)
        if not act.final.done():
            act.final.set_result(None)  # a plan() holding for the final ends
        self.early_act = None
        log_early(f"early act: dropped ({why})")

    def early_act_unheard(self, recording: int | None = None) -> None:
        """The final transcript failed and the app may transcribe its own copy (speech_fallback). A prefix that is
        starting, running or ran keeps this recording bound, so that transcript also goes to early_act_final and
        never starts the whole text again; anything else is dropped as before."""
        self._early_fallback = recording
        act = self.early_act
        if act is not None and recording is not None and act.recording != recording:
            return  # the act belongs to another recording: this failure is not its final
        if act is None or act.kind != "talk" or act.heard or act.state not in ("starting", "started"):
            self.early_act_drop("no transcript")
            return
        self._early_close_ticker(act)
        act.unheard = True
        if act.run_state == "holding" and not act.final.done():
            act.final.set_result(None)  # a plan() holding for the final ends; the recording stays bound
        log_early("early act: no transcript, the recording stays with its task")

    def _early_act_settle(self, act: EarlyAct) -> None:
        """plan() is done with the act. A finished prefix whose final has not come yet keeps its recording bound
        (run_state "over") so that final never starts the whole text again; otherwise the act is cleared. A final
        that is being handled but has not reached plan() yet (it waits for the start) counts as not come."""
        taken = act.final.done() and act.final.result() is not None
        if act.ran and not taken and act.state == "started" and self.early_act is act:
            act.run_state = "over"
            self._early_close_ticker(act)
            return
        self._early_act_clear(act)

    def _early_act_clear(self, act: EarlyAct) -> None:
        if self.early_act is act:
            self.early_act = None
        self._early_close_ticker(act)

    async def _early_act_abort(self, act: EarlyAct) -> None:
        """Stop only the task the act started (not the recording, not the session)."""
        job, task_id = self.job, act.task_id
        self._early_act_clear(act)
        if not act.final.done():
            act.final.set_result(None)
        if job is not None and not job.done() and job is not asyncio.current_task():
            job.cancel()
            await asyncio.gather(job, return_exceptions=True)
        if task_id is not None:
            self.stopped.add(task_id)
            self.tasks.done(task_id)
            if self.current == task_id:
                self.current = None
        await self.publish_tasks()
