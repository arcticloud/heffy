"""Requests said in a person's own words: whether to ask a small model which command they mean.

No phrase table matches "make it a bit quieter", yet it asks for a command Heffy already has.
These functions are pure: which rows may be offered, which requests may be asked about at all,
the one multiple-choice question, and how to read the answer back into an Intent.
"""

from __future__ import annotations

import math
import re

from . import instant, instant_chain, instant_grammar, instant_lang, instant_tidy
from .audio.early_words import has_quote, opposed
from .config import split_spec
from .decide.base import Question
from .decide.local import risky

NONE = "none"
MAX_WORDS = 9
MAX_CHARS = 80
MAX_CHARS_NO_SPACES = 24  # Chinese, Japanese
MIN_PROBABILITY = 0.9
# A wrong guess there loses or sends something.
NEVER = frozenset({"type_text", "enter", "delete_char", "cut", "paste", "close_window", "close_tab", "print_page"})

_QUESTION_MARKS = "?？؟\u037e"
_CJK = re.compile(r"[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff]")
_DOT_BETWEEN_LETTERS = re.compile(r"[^\W\d_]\.(?=[^\W\d_])")
_CYRILLIC = re.compile(r"[\u0400-\u04ff]")
_FAST_KINDS = frozenset(
    {"openai", "openai-decisions", "decisions", "gemini-decision", "gemini", "jev", "typesafe", "nemotron"}
)
_COMMUNICATE = re.compile(
    r"^(?:напиши(?:те)?|напечатай(?:те)?|скажи(?:те)?|передай(?:те)?|позвони(?:те)?|ответь(?:те)?|напомни(?:те)?|"
    r"write|tell|say|text|message|call|email|remind)\b[\s,]+",
    re.I,
)
_INSTRUCTIONS = (
    "The text is what a person said to a voice assistant on a computer. Pick the command they ask for. "
    "Pick a command only when the whole request is exactly this one action, done to the window, tab, sound or "
    "page in front. A complaint about this computer that one of the commands settles asks for that command: the "
    "sound is too loud means quieter, the screen is too dark means brighter. Pick none when they ask for anything "
    "more or anything else, name a person, a file, a site or a program, ask a question, only talk, or when you are "
    "not sure."
)


def rows(platform, app, page=None, system=False) -> list[dict]:
    """Rows of the phrase table that may run in this app and on this page right now.
    system: brightness and locking too, for a client that runs them."""
    out = []
    for rule, row in instant_grammar._load()[0].items():
        if rule in NEVER or row["id"] in NEVER or not row.get("wake"):
            continue
        if "page" in row and row["page"] != page or "system" in row and not system:
            continue
        if instant_grammar.row_intent(row, platform, app) is None:
            continue
        out.append(row)
    return out


def asks(text: str) -> bool:
    """May this request be asked about at all? True only for a short, plain, single request."""
    if not isinstance(text, str):
        return False
    s = text.strip()
    if not s or not s.isprintable() or "\n" in s or "\r" in s:
        return False
    if not any(ch.isspace() for ch in s) and _CJK.search(s):
        if len(s) > MAX_CHARS_NO_SPACES:
            return False
    elif len(s) > MAX_CHARS or len(s.split()) > MAX_WORDS:
        return False
    if any(ch.isdigit() for ch in s):
        return False
    if has_quote(s) or "@" in s or "://" in s or _DOT_BETWEEN_LETTERS.search(s):
        return False
    if s[-1] in _QUESTION_MARKS:
        return False
    if risky(s):
        return False
    clauses = [(start, clause) for start, clause in instant_chain._clauses(s) if not instant_tidy.empty_clause(clause)]
    if not clauses or len(clauses) > 2:
        return False
    if len(clauses) == 2:
        if len(s.split()) > 6:
            return False
        if any(instant_chain._THEN.search(clause) for _, clause in clauses):
            return False
        first_start, first = clauses[0]
        gap = s[first_start + len(first) : clauses[1][0]]
        if any(ch.isalpha() for ch in gap):
            return False  # two commands joined by a word ("open Chrome and make it louder")
    if opposed(s):
        return False
    if instant_grammar.addresses_recipient(s):
        return False
    if (verb := _COMMUNICATE.match(s)) is not None and instant_grammar.addresses_recipient(s[verb.end() :]):
        return False
    return True


def question(options: list[dict]) -> Question:
    """The one multiple-choice question that places the request among `options`."""
    lines = [f"{row['id']}: {instant_lang.expand(row['en'][0])[0]}" for row in options]
    lines.append(f"{NONE}: anything else")
    return Question(
        name="own_words",
        kind="choice",
        instructions="\n".join([_INSTRUCTIONS, *lines]),
        options=[*(row["id"] for row in options), NONE],
    )


def usable(spec: str) -> bool:
    """The decider spec can answer such a question fast, without a big model."""
    if not isinstance(spec, str):
        return False
    kind, _ = split_spec(spec)
    return kind in _FAST_KINDS


def _option_ids(options) -> set[str]:
    ids = set()
    for item in options:
        value = item.get("id") if isinstance(item, dict) else item
        if isinstance(value, str):
            ids.add(value)
    return ids


def pick(answer, options) -> str | None:
    """The row id the decider chose, when it is sure enough and not "none"."""
    if answer is None:
        return None
    choice = getattr(answer, "choice", None)
    if not isinstance(choice, str) or choice == NONE:
        return None
    try:
        ids = _option_ids(options)
    except TypeError:
        return None
    ids.discard(NONE)
    if choice not in ids:
        return None
    probabilities = getattr(answer, "probabilities", None)
    if probabilities is not None:
        if not isinstance(probabilities, dict) or choice not in probabilities:
            return None
        probability = probabilities[choice]
    else:
        probability = getattr(answer, "confidence", None)
    if probability is None:
        return choice
    if isinstance(probability, bool) or not isinstance(probability, (int, float)):
        return None
    if not math.isfinite(probability) or probability < MIN_PROBABILITY:
        return None
    return choice


def intent(rule, text, platform, app, page=None, system=False) -> instant.Intent | None:
    """The Intent of row `rule` for this request, in the language the person said it in."""
    lang = "ru" if isinstance(text, str) and _CYRILLIC.search(text) else "en"
    for row in rows(platform, app, page, system):
        if row["id"] == rule:
            return instant_grammar.row_intent(row, platform, app, lang)
    return None
