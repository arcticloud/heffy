"""A request in the person's own words: the decider may name one of Heffy's own commands for it.

No phrase of the tables matched, so the planner gets the request, as always. At the same moment the decider is
asked one multiple-choice question: which of Heffy's commands do these words mean (src/heffy/own_words.py). Exactly
one of the two acts:

- the planner's first lines wait for the answer (`Brain.first_hold`), at most HOLD_S after the request started,
  which is less than a planner needs for its first line;
- an answer that names a command ends the planner's run while every line of it still waits, and the command runs in
  the same task through `run_instant`: the same gate, mode and acknowledgement as a phrase of the tables;
- "none", an error or no answer in time lets the planner's lines go. A late answer is never read.

Words that worked are kept on this computer while Memory is on (src/heffy/learned_words.py): the next time they are
a phrase like any other and no model is asked.
"""

from __future__ import annotations

import asyncio
import re

from .. import instant, own_words
from ..learned_words import LearnedWords
from ..platforms import resolve_platform

HOLD_S = 0.6
REGRET_S = 5.0
# Said right after a command that was not what the person meant.
_REGRET = re.compile(
    r"(?:no\s*,?\s*)?(?:undo(?:\s+(?:it|that))?|cancel(?:\s+(?:it|that))?|not\s+that|that['’]?s\s+wrong|wrong)|"
    r"(?:нет\s*,?\s*)?(?:отмена|отмени(?:\s+это)?|верни(?:\s+(?:назад|обратно|как\s+было))?|не\s+то|не\s+это|неправильно)",
    re.I,
)


def _log(line: str) -> None:
    from .session import log

    log(line)


class CommandFound(Exception):
    """The decider named a command before the planner did anything: the planner's run is over."""


class OwnWords:
    """The part of Session that asks, runs and remembers commands said in one's own words."""

    _learned_words: LearnedWords | None = None
    _own_last: tuple[str, float] | None = None  # the last words that ran as a learned or asked command, and when

    @property
    def learned_words(self) -> LearnedWords | None:
        """The kept words; None while Memory is off (or holds nothing yet)."""
        if not self.memory or self.private_capture or not (folder := getattr(self.cfg, "data_dir", "")):
            return None
        if self._learned_words is None:
            self._learned_words = LearnedWords.in_data_dir(folder)
        return self._learned_words

    def own_intent(self, rule: str, text: str, wake: bool, mode: str) -> instant.Intent | None:
        """The command of table row `rule`, when it may run for this request in the app and on the page in front."""
        app, page = self.input_app(), self.input_page()
        intent = own_words.intent(rule, text, self.platform, app, page, system=self.system_basic(mode))
        if intent is None or (wake and not self.wake_nav_intent(intent, text, app, mode)):
            return None
        return intent

    def learned_intent(self, text: str, wake: bool, mode: str) -> instant.Intent | None:
        """The command these very words meant before. Asked only after every table said nothing."""
        words = self.learned_words
        rule = words.find(text) if words is not None else None
        intent = self.own_intent(rule, text, wake, mode) if rule is not None else None
        if intent is not None:
            words.used(text)
            self._own_last = (text, self.clock.now())
        return intent

    def own_words_rows(self, text: str, spec: str, wake: bool) -> list[dict]:
        """The commands the decider may choose from for this request; none: it is not asked."""
        if self.local or self.mode not in ("background", "drive") or not own_words.usable(spec):
            return []
        if wake and not (self.launch_direct() and resolve_platform(self.platform) == "windows"):
            return []  # a request after the name runs no shortcut there (wake_nav_intent)
        if not own_words.asks(text):
            return []
        return own_words.rows(self.platform, self.input_app(), self.input_page(), system=self.system_basic(self.mode))

    async def own_words_answer(self, decider, text: str, rows: list[dict], wake: bool) -> instant.Intent | None:
        """The command the decider names, None for any other answer, an error or silence. Never raises."""
        started = self.clock.now()
        try:
            async with asyncio.timeout(HOLD_S):
                answers = await decider.decide([own_words.question(rows)], text=text)
            rule = own_words.pick(answers[0], rows)
            # Read again now: another app may have come to the front meanwhile.
            intent = self.own_intent(rule, text, wake, self.mode) if rule is not None else None
        except Exception as exc:
            _log(f"own words: no answer ({type(exc).__name__}) after {1000 * (self.clock.now() - started):.0f} ms")
            return None
        _log(f"own words: {intent.rule if intent else 'none'} in {1000 * (self.clock.now() - started):.0f} ms")
        return intent

    async def run_own_words(self, t, intent: instant.Intent, text: str, decider=None) -> None:
        """Run the named command in the task the planner had begun: the planner did nothing in it."""
        self.planned_by[t.id] = "words"
        await self.run_instant(t, intent, decider, origin="wake" if t.id in self.wake_tasks else "user", request=text)
        if t.id in self.stopped:
            return
        self._own_last = (text, self.clock.now())
        if (words := self.learned_words) is not None:
            words.learn(text, intent.rule)

    def own_words_regret(self, text: str | None = None) -> None:
        """A stop, or `text` like "undo" or "не то", right after such a command: its words mean nothing again."""
        last, self._own_last = self._own_last, None
        if last is None or self.clock.now() - last[1] > REGRET_S:
            return
        if text is not None and not _REGRET.fullmatch(" ".join(text.split()).strip(" .,!…")):
            return
        if (words := self.learned_words) is not None and words.forget(last[0]):
            _log("own words: the last words were taken back")

    def forget_own_words(self) -> None:
        """Memory was turned off or cleared: the kept words go too."""
        self._own_last = None
        if folder := getattr(self.cfg, "data_dir", ""):
            words, self._learned_words = self._learned_words or LearnedWords.in_data_dir(folder), None
            words.clear()
