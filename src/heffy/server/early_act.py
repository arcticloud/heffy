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

Cloud speech-to-text keeps today's behaviour (no partials): this uses the
same `stt_early` switch as audio/early.py.

Nothing said is ever logged here: only counts and states.
"""

from __future__ import annotations

import asyncio
import re
from dataclasses import dataclass, field

from .. import instant
from ..audio.early import early_enabled
from ..audio.early_words import StableRequest, rest_after, words
from ..audio.partials import PartialTicker
from ..audio.stt import make_stt
from ..audio.utterance import is_stop
from ..decide.local import harmless_lead, risky
from . import routines

EARLY_START_HINT = (
    "The person is still speaking: this is only the beginning of their request. Do the first step "
    "now, quietly. Do not use say and do not ask a question until the rest of the request has been given to you; "
    "if the rest changes the task you will be told in the next prompt."
)

# How long the words after an instant open wait for that open to finish.
REST_WAIT_S = 10.0

# Where one clause of a spoken request ends: a stop or an app name is judged per clause.
_CLAUSE_BREAK = re.compile(r"[.,;!?]+|(?:\s(?:and|then|и|потом|затем))+\s", re.I)


def _clauses(text: str) -> list[str]:
    return [c.strip() for c in _CLAUSE_BREAK.split(text) if c and c.strip(" .!?")]


def _stops(text: str) -> bool:
    """The words ask to stop: all of them, or the last clause ("open Chrome. Cancel.")."""
    parts = _clauses(text)
    return is_stop(text) or bool(parts) and is_stop(parts[-1])


def _dangerous(text: str) -> bool:
    return risky(text) and not harmless_lead(text)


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
    kind: str  # "talk" now; "wake" in task 4
    recording: int  # generation of the recording it belongs to
    ticker: PartialTicker | None
    judge: StableRequest
    state: str = "listening"  # listening | starting | started | instant | failed | closed
    started_text: str = ""  # the request the task began with
    task_id: int | None = None
    brain: object | None = None  # the SessionBrain of the model task, None for an instant open
    run_state: str = "running"  # running | holding (plan() finished the first run, waits for the final) | over
    amended: bool = False  # the final text was handed to the running brain
    starting: asyncio.Task | None = None
    final: asyncio.Future = field(default_factory=lambda: asyncio.get_running_loop().create_future())


class EarlyActing:
    """Mixin of `Session`; state is set up by `init_early_act()`."""

    def init_early_act(self) -> None:
        self.early_act: EarlyAct | None = None
        self._early_gen = 0  # the recording an act belongs to
        # One act per recording: set when an act was made or dropped, cleared when the keys are released.
        self._early_spent = False
        self._early_ending = True  # between input.audio.end and the first chunk of the next recording

    # ------------------------------------------------------------ the gate
    def _early_ok(self) -> bool:
        """Everything that must hold for a partial transcript to start a task (not counting an existing act)."""
        try:
            return bool(
                early_enabled(self.cfg)
                and self.mode in ("drive", "background")
                and self.live is None
                and not self.turn_busy()
                and self.current is None
                and self.followup_window is None
                and not self.guard_tripped()
                and self.wake_question is None
                and (self.transcription is None or self.transcription.done())
            )
        except Exception:
            return False  # a bad setting falls back to today's path

    def early_act_allowed(self) -> bool:
        try:
            return self.early_act is None and self._early_ok()
        except Exception:
            return False

    # ------------------------------------------------------------ the recording
    def early_act_boundary(self) -> None:
        """input.audio.end: the next recording may have an act of its own."""
        self._early_spent = False
        self._early_ending = True

    def early_act_feed(self, payload: bytes) -> None:
        """Every chunk of the push to talk recording. Never raises."""
        try:
            self._early_ending = False
            act = self.early_act
            if act is None:
                if self._early_spent or not self.early_act_allowed():
                    return
                self._early_gen += 1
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

    def _early_close_ticker(self, act: EarlyAct) -> None:
        if act.ticker is not None:
            act.ticker.close()

    # ------------------------------------------------------------ a partial transcript
    async def early_act_partial(self, act: EarlyAct, raw: str) -> None:
        if act is not self.early_act or act.state != "listening":
            return
        candidate = act.judge.feed(raw)
        if not candidate:
            return
        if not self._early_ok():
            # The session got busy (a typed task, a question): this recording takes today's path.
            self._early_close_ticker(act)
            act.state = "closed"
            return
        if (risky(candidate) and not harmless_lead(candidate)) or is_stop(candidate):
            return  # a longer candidate may still pass
        if self.act_now_request(candidate) or routines.match(self.routines, candidate):
            return
        front = self.state.get("frontmost_app")
        app = self.target_app or (front if isinstance(front, str) else None)
        intent = instant.match(
            candidate, last_scroll=self.instant_scroll(), now=self.clock.now(), platform=self.platform, app=app
        )
        if intent is not None:
            # Only a launch can start early: Chrome opens at once. Scroll, click, routines and answers cannot take a
            # rest, so they wait for the final as today. An older client wants a confirmed transcript for an open.
            if not (
                intent.kind == "open"
                and instant.launchable(intent.text)
                and self.launch_stage()
                and self.launch_direct()
            ):
                return
        act.state = "starting"
        act.started_text = candidate
        log_early(f"early act: starting ({len(candidate)} characters)")
        act.starting = asyncio.create_task(self._early_start(act, candidate))
        self._early_close_ticker(act)

    async def _early_start(self, act: EarlyAct, candidate: str) -> None:
        try:
            self.idle()
            self.followup_cancel_all("a new task")
            # A spoken early start has no pointer: the one sent with input.audio.end is not used for it.
            self.request_pointer = None
            await self.start(candidate, user=True, voice=True, extra_hints=(EARLY_START_HINT,))
            if act.state == "starting":
                act.task_id = self.current
                act.state = "instant" if self.local_tasks.get(self.current) == "command" else "started"
                log_early(f"early act: {act.state}")
        except Exception as exc:
            if act.state == "starting":
                act.state = "failed"
            log_early(f"early act: not started ({type(exc).__name__})")

    # ------------------------------------------------------------ plan() hooks
    def early_act_bind(self, t, b) -> None:
        """plan() has its brain: remember it, the rest of the sentence may have to reach it."""
        act = self.early_act
        if act is not None and act.state in ("starting", "started") and self.current == t.id:
            act.brain = b
            act.task_id = t.id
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
        ft = await self._early_hold_for_final(act)  # None when no final will come (stop, drop)
        self._early_act_clear(act)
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
        b2.hints.append(hint)
        b2.private_hints.append(hint)
        self.planning = b2  # draw.event feedback goes to the live brain; plan()'s finally resets it
        return b2, await b2.run(ft.text)

    async def _early_hold_for_final(self, act: EarlyAct):
        """plan() runs inside asyncio.timeout(max_seconds), which bounds this wait; Stop cancels it. The label stays
        "Thinking": "Listening" would tell the app the task ended."""
        return await act.final

    def early_act_ended(self, t) -> None:
        """plan() is leaving (any way): an act of this task must not outlive it or keep a final waiting."""
        act = self.early_act
        if act is not None and act.task_id == t.id:
            act.run_state = "over"
            if not act.final.done():
                act.final.set_result(None)
            self._early_act_clear(act)

    # ------------------------------------------------------------ the final transcript
    async def early_act_final(self, text: str, *, wake_word: str = "") -> bool:
        """True when this handled the transcript (listen() returns), False when listen() runs today's path."""
        act = self.early_act
        if act is None or act.kind != "talk" or wake_word or act.final.done():
            return False  # (a done final: this is the next request, not the end of the one that started the task)
        if act.starting is not None:
            await asyncio.wait({act.starting})  # a start in flight finishes first: never a second task
        if act is not self.early_act or act.state in ("listening", "failed", "closed"):
            if act is self.early_act:
                self._early_act_clear(act)
            return False  # nothing was started: today's path with the full text
        rest = rest_after(act.started_text, text)
        if not text.strip():
            rest = ""  # noise or empty: keep what runs
        ft = FinalText(text, rest)
        if rest != "" and _stops(text if rest is None else rest):
            # "Open Chrome. Cancel.": an explicit stop is never a task. The same Stop as saying "stop".
            await self.stop()
            return True
        if _dangerous(text) or (rest and _dangerous(rest)):
            # The final is dangerous (also where the words started were allowed only by a harmless lead): nothing
            # dangerous runs on the strength of a partial. Stop only this task, then today's path (the gate asks
            # per action).
            if act.state != "instant" or self.current == act.task_id:
                await self._early_act_abort(act)
            else:
                self._early_act_clear(act)  # the open is over: nothing of it is running
            return False
        if act.state == "instant":
            # An instant open has no planner to amend: the words after it are a normal new task, started once that
            # open is done.
            if rest and self._open_target_changed(act, text):
                rest = None  # "open Google Chrome" then "Canary": the final names another app
            if rest is None:
                rest = text  # the final contradicts the open: do the whole final request
            self._early_act_clear(act)
            if rest:
                await self._early_rest_task(rest)
            return True
        if act.run_state == "running" and act.brain is not None and rest != "":
            act.brain.amend_request(text, _amend_note(act, text, rest))
            act.amended = True
        if not act.final.done():
            act.final.set_result(ft)
        return True

    def _open_target_changed(self, act: EarlyAct, text: str) -> bool:
        """The instant open began with some words; the final's first clause opens a different app or place."""
        front = self.state.get("frontmost_app")
        app = self.target_app or (front if isinstance(front, str) else None)

        def target(said: str):
            intent = instant.match(
                said, last_scroll=self.instant_scroll(), now=self.clock.now(), platform=self.platform, app=app
            )
            return words(intent.text) if intent is not None and intent.kind == "open" else None

        parts = _clauses(text)
        began, now = target(act.started_text), target(parts[0] if parts else text)
        return began is not None and now is not None and began != now

    async def _early_rest_task(self, rest: str) -> None:
        """The words after an instant open: a normal request, once the open is done."""
        async with asyncio.timeout(REST_WAIT_S):
            while self.turn_busy():
                await asyncio.sleep(0.05)
        await self.start(rest, user=True, voice=True)

    # ------------------------------------------------------------ ending an act
    def early_act_drop(self, why: str, kind: str | None = None) -> None:
        """The recording is gone (Stop, invalid audio, no transcript). Sync, idempotent, never cancels a job:
        a task that already started keeps running (Stop cancels jobs itself)."""
        if not self._early_ending:
            self._early_spent = True  # the rest of this recording starts nothing
        act = self.early_act
        if act is None or (kind is not None and act.kind != kind):
            return
        self._early_close_ticker(act)
        act.state = "closed"
        if not act.final.done():
            act.final.set_result(None)  # a plan() holding for the final ends
        self.early_act = None
        log_early(f"early act: dropped ({why})")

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
