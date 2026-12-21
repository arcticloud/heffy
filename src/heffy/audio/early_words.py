"""Word helpers for acting on a request while the person is still speaking.

Pure functions, no I/O and no logging (nothing said is ever written down here).

  words(text)               the normalized words of a transcript
  stable_prefix(a, b)       the leading words two partial transcripts agree on
  rest_after(started, fin)  what the final transcript adds to a request that
                            was started from a partial one
  trim_connective(text)     "open Chrome and" -> "open Chrome"
  opposed(text)             True when the words name an alternative or a
                            refusal, never one more thing to open
  actionable(text)          True when text may start a task
  StableRequest             feeds on the partial transcripts of one recording
                            and answers with the request to start from

A request is started only from two partial transcripts that agree on its
words: the first word of a partial is often half heard, and a task must not
start from a guess.
"""

from __future__ import annotations

import re
import unicodedata

from ..decide.local import imperative
from .utterance import _norm, clean_transcript, is_stop
from .wake import is_filler, strip_name

# Dangling words between two parts of a request ("open Chrome AND go to ...").
_CONNECTIVES = frozenset(
    _norm(w) for w in ("and", "then", "also", "so", "plus", "и", "а", "потом", "затем", "ещё", "еще")
)
# Words that make the rest of a request its own thought, never one more thing
# to open: an alternative ("open Edge or Chrome", "открой Edge или Pinterest")
# or a refusal ("open Edge, not Pinterest", "открой Edge, не Pinterest"). The
# open verb is never inherited across any of them (server/early_act.py).
_OPPOSED = frozenset(
    _norm(w)
    for w in (
        "or",
        "nor",
        "either",
        "neither",
        "not",
        "no",
        "never",
        "without",
        "but",
        "except",
        "don't",
        "doesn't",
        "didn't",
        "won't",
        "can't",
        "dont",
        "doesnt",
        "didnt",
        "wont",
        "cant",
        "или",
        "либо",
        "не",
        "нет",
        "но",
        "без",
        "кроме",
        "никогда",
        "нельзя",
    )
)


# Heads of multi-word app names whose first word alone is not the app the
# person is still naming: "Open Microsoft" before "Open Microsoft Edge",
# "Open Google" before "Open Google Chrome" (and their Russian forms).
_MULTIWORD_APP_CONTINUATIONS = {
    "microsoft": frozenset({"edge", "эдж"}),
    "google": frozenset({"chrome", "хром"}),
    _norm("майкрософт"): frozenset({"эдж", "edge"}),
    "гугл": frozenset({"хром", "chrome"}),
}


def _grows_into_app_name(candidate: str, current: str) -> bool:
    """True when `candidate` stops on the first word of a multi-word app name
    and `current` has already gone on to the rest of it ("Open Microsoft" ->
    "Open Microsoft Edge"). Such a partial is not a finished request."""
    cand = words(candidate)
    if not cand or cand[-1] not in _MULTIWORD_APP_CONTINUATIONS:
        return False
    cur = words(current)
    for i in range(len(cur) - len(cand) + 1):
        if cur[i : i + len(cand)] == cand:
            nxt = i + len(cand)
            return nxt < len(cur) and cur[nxt] in _MULTIWORD_APP_CONTINUATIONS[cand[-1]]
    return False


def opposed(text: str) -> bool:
    """The words name an alternative or a refusal, not one more target to open."""
    return any(w in _OPPOSED for w in words(text))


# Punctuation around a word that is not part of how it is spelled.
_EDGE = ',.;:!?…"“”„«»¿¡。、，！？'
# Quote marks open and close a payload ("Thank You"): its words and marks are never trimmed.
_QUOTE_CHARS = '"“”„«»‘’'
_EDGE_PLAIN = "".join(c for c in _EDGE if c not in _QUOTE_CHARS)


# A pair of ASCII single quotes is a quote only when the first starts a word and the last ends one ("don't" is not).
_SINGLE_PAIR = re.compile(r"(?<!\w)'[^']*'(?!\w)")


def has_quote(text: str) -> bool:
    return any(c in _QUOTE_CHARS for c in text) or _SINGLE_PAIR.search(text) is not None


def _tokens(text: str) -> list[tuple[str, list[str]]]:
    """(the word as it was written, its normalized words) for every
    whitespace-separated piece of the cleaned transcript. A piece may hold
    no word (a lone dash) or several ("pinterest.com")."""
    out = []
    for piece in clean_transcript(text).split():
        out.append((piece, _norm(piece).split()))
    return out


def _edge(piece: str) -> str:
    return piece.strip(_EDGE + " ")


def words(text: str) -> list[str]:
    """Normalized words: clean_transcript, then _norm (lower case, punctuation
    off, ' and - kept), split."""
    return [w for _, ws in _tokens(text) for w in ws]


def stable_prefix(previous: str, current: str) -> str:
    """The longest run of leading words the two transcripts share (compared
    normalized), in the spelling of `current`, joined by single spaces; ""
    when none. Whole words only: "open Chr" and "open Chrome" share just
    "open" (the last word of a partial is often cut)."""
    before = words(previous)
    common = 0
    for a, b in zip(before, words(current), strict=False):
        if a != b:
            break
        common += 1
    out: list[str] = []
    taken = 0
    for piece, ws in _tokens(current):
        if not ws:
            continue
        if taken + len(ws) > common:
            break  # a piece that is only partly shared is left out whole
        out.append(_edge(piece))
        taken += len(ws)
    return " ".join(p for p in out if p)


def trim_connective(text: str) -> str:
    """Drop trailing and leading dangling connectives and commas: and, then,
    also, so, plus, и, а, потом, затем, ещё. "open Chrome and" -> "open
    Chrome"; "and go to Pinterest" -> "go to Pinterest"."""
    pieces = text.split()

    def dangling(piece: str) -> bool:
        if has_quote(piece):
            return False  # a quoted word ("and", "Thank You") is a payload, not a joiner
        return not _norm(piece) or _norm(piece) in _CONNECTIVES

    while pieces and dangling(pieces[0]):
        pieces.pop(0)
    while pieces and dangling(pieces[-1]):
        pieces.pop()
    if not pieces:
        return ""
    pieces[0] = pieces[0].lstrip(_EDGE_PLAIN)
    pieces[-1] = pieces[-1].rstrip(_EDGE_PLAIN)
    return " ".join(p for p in pieces if p)


def rest_after(started: str, final: str) -> str | None:
    """`started` is the request a task began with (a partial transcript),
    `final` the full final transcript, both with the name already handled.

    ""    final adds nothing (the same words, or only filler or punctuation
          after them).
    text  `started` is a leading word-prefix of `final`: the rest of `final`
          in its own spelling, leading connectives removed.
    None  `final` does not begin with `started` (misheard or changed): the
          caller treats it as a correction."""
    begun = words(started)
    pieces = _tokens(final)
    if [w for _, ws in pieces for w in ws][: len(begun)] != begun:
        return None
    taken = 0
    index = 0
    while taken < len(begun):
        taken += len(pieces[index][1])
        index += 1
    if taken != len(begun):
        return None  # the end of `started` falls inside one written word
    rest = trim_connective(" ".join(p for p, _ in pieces[index:]))
    if (
        not rest
        or (is_filler(rest) and not has_quote(rest))
        or not any(unicodedata.category(c)[0] in "LN" for c in rest)
    ):
        return ""
    return rest


def actionable(text: str, *, min_words: int = 2) -> bool:
    """True when `text` (name already stripped) may start a task: at least
    `min_words` words, not filler, not a stop word, and an action verb the
    product already knows (open, search, click, go to, find ...)."""
    if len(words(text)) < min_words:
        return False
    if is_filler(text) or is_stop(text):
        return False
    return imperative(text)


class StableRequest:
    """Feeds on successive partial transcripts of ONE recording, answers with
    the request to start from."""

    def __init__(self, word: str = ""):
        self.word = word  # the wake word to strip ("" for push to talk)
        self._previous: str | None = None
        self._given = 0  # words of the longest request returned so far

    def feed(self, partial: str) -> str | None:
        """The request once two partials in a row agree on it and it is
        actionable, else None. The first partial never answers. A later call
        returns a request only when it grew past the one returned before; the
        caller starts a task once."""
        current = strip_name(partial, self.word) if self.word else partial
        previous, self._previous = self._previous, current
        if previous is None:
            return None
        candidate = trim_connective(stable_prefix(previous, current))
        if not candidate or not actionable(candidate):
            return None
        if _grows_into_app_name(candidate, current):
            return None
        size = len(words(candidate))
        if size <= self._given:
            return None
        self._given = size
        return candidate
