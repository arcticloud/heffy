"""Routines of local commands: a few instant commands saved under a name.

The app keeps them (in its DPAPI-protected copy, written only when the person
types "save last 2 as NAME" in its panel) and sends this session the list with
`local_routines.set` after every connect and every change. The brain never
creates, saves or edits one: it holds this session's copy, answers "routines"
with the list, and runs one on request ("run search" and the same in every
language of the phrase tables). Each step is matched again as an instant command
when it runs, so a step that would need a model, or a browser key outside a
browser, stops the routine instead of reaching a model. The lines go through
the same safety gate and mode as a typed command (session.run_instant).

One step may be the blank: a `type` step whose words come with the request,
"run search with ferry tickets". A routine stores no typed text for it.
"""

from __future__ import annotations

import unicodedata
from dataclasses import dataclass

from .. import instant_lang

MAX_ROUTINES = 32
MAX_STEPS = 8
MAX_NAME = 48
MAX_STEP = 300


@dataclass(frozen=True)
class LocalRoutine:
    name: str
    steps: tuple[str, ...]
    blank: int | None = None  # the step that types the words given with the request

    def texts(self) -> list[str | None]:
        """The step utterances, None for the blank: its words are typed as
        given (session.run_instant), never parsed again as a command."""
        return [None if i == self.blank else s for i, s in enumerate(self.steps)]

    def describe(self, lang: str) -> str:
        """One line for the list: the name and its steps."""
        blank = instant_lang.text(lang, "blank")
        steps = [f"type \u2039{blank}\u203a" if i == self.blank else s for i, s in enumerate(self.steps)]
        return f"{self.name}: " + " \u2192 ".join(steps)


def key(name: str) -> str:
    return " ".join(name.split()).casefold()


def _shown(c: str) -> bool:
    """One character of a name or step. The app keeps exactly this rule
    (routines.rs `plain`): no control, line or paragraph separator, private
    use or bidi override, but the joiners real names need (a ZWJ in an emoji,
    a ZWNJ in Hindi or Arabic) are fine. `str.isprintable` is not this rule:
    it refuses every format character and so refused the whole list."""
    return not (
        unicodedata.category(c) in ("Cc", "Cs", "Co", "Zl", "Zp")
        or "\u202a" <= c <= "\u202e"
        or "\u2066" <= c <= "\u2069"
    )


def _plain(s, limit: int) -> bool:
    return isinstance(s, str) and 0 < len(s.strip()) <= limit and all(_shown(c) for c in s)


def catalog(data: dict) -> dict[str, LocalRoutine]:
    """`local_routines.set` data, checked: ValueError when anything is off
    (the whole list is refused, never half of it)."""
    rows = data.get("routines")
    if not isinstance(rows, list) or len(rows) > MAX_ROUTINES:
        raise ValueError("invalid local routine list")
    out: dict[str, LocalRoutine] = {}
    for row in rows:
        if not isinstance(row, dict) or not set(row) <= {"name", "steps", "blank"} or not {"name", "steps"} <= set(row):
            raise ValueError("invalid local routine")
        name, steps, blank = row["name"], row["steps"], row.get("blank")
        if not _plain(name, MAX_NAME) or name != name.strip():
            raise ValueError("invalid local routine name")
        if (
            not isinstance(steps, list)
            or not 1 <= len(steps) <= MAX_STEPS
            or not all(_plain(s, MAX_STEP) for s in steps)
        ):
            raise ValueError("invalid local routine steps")
        if blank is not None and (type(blank) is not int or not 0 <= blank < len(steps)):
            raise ValueError("invalid local routine blank")
        if key(name) in out:
            continue  # "Strasse" after "STRASSE": the app keeps one name per key; the first is used
        out[key(name)] = LocalRoutine(name, tuple(" ".join(s.split()) for s in steps), blank)
    return out


def resolve(routines: dict[str, LocalRoutine], said: str, lang: str) -> tuple[LocalRoutine, str | None] | None:
    """The routine `said` names and the words for its blank, or None.

    The longest saved name that starts `said` wins. Words after it are the
    value only after a "with" word of the language or a colon: "run search
    hotels in Paris and book it" is a request for the model, not a blank."""
    said = " ".join(said.split())
    table = instant_lang.load(lang)
    with_words = sorted(table.with_words + instant_lang.load("en").with_words, key=len, reverse=True)
    # Where the name may end: after a word, or after any character in a
    # language written without spaces ("run search with tickets" in Chinese).
    ends = [i for i in range(len(said), 0, -1) if i == len(said) or said[i] in " :\uff1a" or not table.spaces]
    for end in ends:
        found = routines.get(key(said[:end]))
        if found is None:
            continue
        rest = said[end:].strip()
        if not rest:
            return found, None
        if rest[:1] in (":", "\uff1a"):
            return found, (rest[1:].strip() or None)
        folded, where = instant_lang.fold(rest, table)
        for w in with_words:
            if folded == w:
                return found, None
            if folded.startswith(w) and (not table.spaces or folded[len(w) : len(w) + 1] == " "):
                return found, (rest[where[len(w) - 1] + 1 :].strip() or None)
    return None
