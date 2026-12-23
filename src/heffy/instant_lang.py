"""Instant commands in more languages: phrase tables read from data files.

English keeps its grammar in instant.py. Every other language (and the
English phrases added later: help, screenshot, label, routines) lives in
`instant_phrases/<lang>.json`, read as UTF-8, so no non-ASCII phrase sits in
code. A file holds:

    commands  {name: [template, ...]}   whole utterances, e.g. "scroll_down"
    everyday  {row id: [template, ...]}   shortcuts from instant_grammar.json
    args      {name: [template, ...]}   one slot {x}: open, label, type, press, run
    polite    {"lead": [...], "trail": [...]}   words dropped at either end
    tasky     words that make an `open` name a task for the model
    names     {spoken folder or app name: the name the clients resolve}
    strip     {"lead": [...], "trail": [...]}   dropped around an `open` name
    help      the lines "what can I say" answers, examples in quotes
    with      the words before a routine's blank ("run search with tickets")
    text      the few sentences the routine commands answer with

A template is literal text with `(a|b)` for one of several choices, `[a|b]`
for an optional one, and (in `args` only) `{x}` for the rest of the
utterance. Spaces in a template stand for any run of white space. Matching
is exact on the whole utterance after folding case, accents where the
language allows it (`fold`), spaces where the language does not use them
(`spaces: false`) and polite words at the ends: a Russian "open the settings
and turn on dark mode" is no phrase here and goes to the model.
"""

from __future__ import annotations

import json
import re
import unicodedata
from dataclasses import dataclass
from functools import lru_cache
from importlib import resources
from itertools import groupby

from . import instant_stems

# Checked in this order; the first language with the phrase wins (a phrase
# two languages share must mean the same command: test_instant_lang).
LANGS = ("en", "ru", "es", "pt", "de", "fr", "zh", "ja", "ko", "ar", "hi")
COMMANDS = frozenset(
    {
        "scroll_down",
        "scroll_up",
        "scroll_down_bit",
        "scroll_up_bit",
        "scroll_down_lot",
        "scroll_up_lot",
        "page_down",
        "page_up",
        "again",
        "little_more",
        "another_page",
        "next_tab",
        "prev_tab",
        "new_tab",
        "back",
        "forward",
        "reload",
        "find",
        "undo",
        "zoom_in",
        "zoom_out",
        "click",
        "double_click",
        "right_click",
        "screenshot",
        "help",
        "routines",
        "save_hint",
    }
)
ARG_ORDER = ("run_named", "save_hint", "run", "label", "type", "press", "open")
ARGS = frozenset(ARG_ORDER)
TEXTS = (
    "routines_title",
    "routines_none",
    "save_hint",
    "blank",
    "locking",
    "lock_failed",
    "brightness_unsupported",
    "brightness_failed",
)
MAX_EXPANSIONS = 4096  # per template: a typo in a data file must not hang the brain

# Ends of an utterance that are never part of a command: sentence marks of
# every script here. Quotes are kept: quoted words are text to act on.
_EDGE = ".!?,;:\u2026\u3002\uff01\uff1f\u3001\uff0c\uff1b\uff1a\xa1\xbf\u061f\u060c\u061b\u0964"
_ARABIC_MARKS = re.compile("[\u064b-\u065f\u0670\u0640]")  # harakat, superscript alef, tatweel
_ARABIC_LETTERS = str.maketrans(
    {
        "\u0623": "\u0627",
        "\u0625": "\u0627",
        "\u0622": "\u0627",
        "\u0671": "\u0627",
        "\u0649": "\u064a",
        "\u0629": "\u0647",
        "\u0624": "\u0648",
        "\u0626": "\u064a",
    }
)


@dataclass(frozen=True)
class Hit:
    lang: str
    command: str
    arg: str | None = None  # the slot, as the person wrote it


@dataclass(frozen=True)
class Lang:
    code: str
    spaces: bool
    fold: str
    table: dict  # folded phrase -> command
    args: tuple  # (command, compiled regex on the folded text)
    lead: tuple  # folded polite words
    trail: tuple
    tasky: frozenset
    names: dict  # folded name -> client name
    strip_lead: tuple
    strip_trail: tuple
    help: tuple
    text: dict
    with_words: tuple  # folded: "run search with tickets" (a routine's blank)
    everyday: dict  # shortcut row id -> tuple of templates


@lru_cache(maxsize=2048)
def _fold_char(ch: str, fold: str) -> str:
    t = ch.casefold()
    if fold == "ru":
        t = t.replace("\u0451", "\u0435")
    elif fold == "accents":
        t = "".join(c for c in unicodedata.normalize("NFD", t) if not unicodedata.combining(c))
        t = unicodedata.normalize("NFC", t)
    elif fold == "arabic":
        t = _ARABIC_MARKS.sub("", t).translate(_ARABIC_LETTERS)
    elif fold == "hindi":
        t = t.replace("\u093c", "").replace("\u0901", "\u0902")  # nukta; candrabindu as anusvara
    return t


def fold(text: str, lang: Lang | None = None, *, how: str = "", spaces: bool = True) -> tuple[str, list[int]]:
    """`text` folded for matching, and for each folded character the index of
    the character of `text` it came from (to cut a slot out of the original)."""
    if lang is not None:
        how, spaces = lang.fold, lang.spaces
    out: list[str] = []
    where: list[int] = []
    for i, ch in enumerate(text):
        if ch.isspace():
            if spaces and out and out[-1] != " ":
                out.append(" ")
                where.append(i)
            continue
        if ch in "\u2019\u02bc`":
            ch = "'"
        for c in _fold_char(ch, how):
            out.append(c)
            where.append(i)
        if ch == "'" and spaces:
            # "l'onglet" and "l' onglet" alike: an elided word stands apart.
            out.append(" ")
            where.append(i)
    while out and out[-1] == " ":
        out.pop()
        where.pop()
    return "".join(out), where


# ------------------------------------------------------------------ templates
def _parse(template: str) -> list:
    """Tokens: str, ("alt", [seq, ...], optional), ("slot",)."""
    pos = 0

    def seq(stop: str) -> list:
        nonlocal pos
        items: list = []
        while pos < len(template):
            c = template[pos]
            if c in stop:
                return items
            if c in "([":
                close = ")" if c == "(" else "]"
                pos += 1
                choices = [seq("|" + close)]
                while pos < len(template) and template[pos] == "|":
                    pos += 1
                    choices.append(seq("|" + close))
                if pos >= len(template) or template[pos] != close:
                    raise ValueError(f"unclosed {c} in {template!r}")
                pos += 1
                items.append(("alt", choices, c == "["))
            elif c == "{":
                end = template.index("}", pos)
                if template[pos : end + 1] != "{x}":
                    raise ValueError(f"only {{x}} is a slot: {template!r}")
                pos = end + 1
                items.append(("slot",))
            elif c in ")]|":
                raise ValueError(f"stray {c} in {template!r}")
            else:
                start = pos
                while pos < len(template) and template[pos] not in "([{)]|":
                    pos += 1
                items.append(template[start:pos])
        return items

    tokens = seq("")
    if pos != len(template):
        raise ValueError(f"cannot read {template!r}")
    return tokens


def expand(template: str) -> list[str]:
    """Every phrase a template stands for (a slot stays as "{x}")."""

    def go(items: list) -> list[str]:
        out = [""]
        for it in items:
            if isinstance(it, str):
                out = [o + it for o in out]
            elif it[0] == "slot":
                out = [o + "{x}" for o in out]
            else:
                options = [p for choice in it[1] for p in go(choice)]
                if it[2]:
                    options.append("")
                out = [o + p for o in out for p in options]
            if len(out) > MAX_EXPANSIONS:
                raise ValueError(f"template has over {MAX_EXPANSIONS} phrases: {template!r}")
        return out

    return go(_parse(template))


@lru_cache(maxsize=8192)
def _key(phrase: str, how: str, spaces: bool) -> str:
    folded = "".join(_fold_char("'" if ch in "\u2019\u02bc`" else ch, how) for ch in phrase)
    if spaces:
        return " ".join(folded.replace("'", "' ").split())
    return "".join(folded.split())


def _slot_regex(phrases: list[str], how: str, spaces: bool) -> re.Pattern:
    alts = []
    for p in phrases:
        if p.count("{x}") != 1:
            raise ValueError(f"an args template needs exactly one {{x}}: {p!r}")
        before, after = p.split("{x}")
        # Folded like the text it meets: one space between words, none at
        # all in a language written without them.
        b, a = _key(before, how, spaces), _key(after, how, spaces)
        left = re.escape(b) + (" " if spaces and before.endswith(" ") else "") if b else ""
        right = (" " if spaces and after.startswith(" ") else "") + re.escape(a) if a else ""
        alts.append((left, right))
    # Consecutive alternatives with the same suffix can share a slot group.
    # Keep their order: a longer prefix may name a different slot.
    numbered = []
    for i, (right, group) in enumerate(groupby(dict.fromkeys(alts), key=lambda pair: pair[1])):
        lefts = "|".join(left for left, _ in group)
        numbered.append(f"(?:{lefts})(?P<x{i}>.+?){right}")
    return re.compile("^(?:" + "|".join(f"(?:{a})" for a in numbered) + ")$", re.S)


@lru_cache(maxsize=None)
def load(code: str) -> Lang:
    raw = resources.files(__package__).joinpath("instant_phrases", f"{code}.json").read_text(encoding="utf-8")
    data = json.loads(raw)
    how = data.get("fold", "")
    spaces = data.get("spaces", True) is not False
    table: dict[str, str] = {}
    for command, templates in data.get("commands", {}).items():
        if command not in COMMANDS:
            raise ValueError(f"{code}: unknown command {command!r}")
        for t in templates:
            for phrase in expand(t):
                k = _key(phrase, how, spaces)
                if not k:
                    raise ValueError(f"{code}: empty phrase in {t!r}")
                if table.get(k, command) != command:
                    raise ValueError(f"{code}: {phrase!r} is both {table[k]} and {command}")
                table[k] = command
    args = []
    given = data.get("args", {})
    if unknown := set(given) - ARGS:
        raise ValueError(f"{code}: unknown args command {sorted(unknown)[0]!r}")
    # Tried in this order whatever the file's order: "run routine X" names a
    # routine before "run X" reads "routine X" as its name.
    for command in ARG_ORDER:
        templates = given.get(command, [])
        phrases = [p for t in templates for p in expand(t)]
        if phrases:
            args.append((command, _slot_regex(phrases, how, spaces)))
    polite = data.get("polite", {})
    strip = data.get("strip", {})
    words = lambda xs: tuple(sorted({_key(w, how, spaces) for w in xs}, key=len, reverse=True))  # noqa: E731
    text = data.get("text", {})
    missing = [k for k in TEXTS if k not in text]
    if missing:
        raise ValueError(f"{code}: text is missing {missing}")
    return Lang(
        code=code,
        spaces=spaces,
        fold=how,
        table=table,
        args=tuple(args),
        lead=words(polite.get("lead", [])),
        trail=words(polite.get("trail", [])),
        tasky=frozenset(_key(w, how, spaces) for w in data.get("tasky", [])),
        names={_key(k, how, spaces): v for k, v in data.get("names", {}).items()},
        strip_lead=words(strip.get("lead", [])),
        strip_trail=words(strip.get("trail", [])),
        help=tuple(data.get("help", [])),
        text=text,
        with_words=words(data.get("with", [])),
        everyday={key: tuple(templates) for key, templates in data.get("everyday", {}).items()},
    )


def _trim(s: str, where: list[int], lang: Lang) -> tuple[str, list[int]]:
    """Sentence marks and polite words off both ends, repeatedly."""
    sep = " " + _EDGE
    while True:
        before = s
        i, j = 0, len(s)
        while i < j and s[i] in sep:
            i += 1
        while j > i and s[j - 1] in sep:
            j -= 1
        s, where = s[i:j], where[i:j]
        for w in lang.lead:
            if s.startswith(w) and (not lang.spaces or len(s) == len(w) or s[len(w)] in sep):
                s, where = s[len(w) :], where[len(w) :]
                break
        for w in lang.trail:
            if s.endswith(w) and len(s) > len(w) and (not lang.spaces or s[-len(w) - 1] in sep):
                s, where = s[: -len(w)], where[: -len(w)]
                break
        if s == before:
            return s, where


_QUOTES = '"\u201c\u201d\xab\xbb\u201e\u300c\u300d\u300e\u300f\u2018'  # an apostrophe is no quote: capture d'ecran


def match(text: str) -> Hit | None:
    """The phrase-table command `text` is, in the first language that has it."""
    return next(matches(text), None)


@lru_cache(maxsize=1)
def _loose_ru() -> dict[str, str]:
    return instant_stems.by_stems(load("ru").table)


def loose(text: str) -> Hit | None:
    """The Russian phrase `text` is, whatever endings its nouns and adjectives have."""
    lang = load("ru")
    folded = _trim(*fold(text, lang), lang)[0]
    return Hit("ru", command) if (command := _loose_ru().get(instant_stems.stems(folded))) else None


def matches(text: str):
    """Every reading of `text` the tables have, in the order of LANGS, at most
    one per language ("abre {x}" is Spanish and Portuguese)."""
    if not isinstance(text, str) or not text.strip() or "\n" in text.strip() or len(text) > 600:
        return
    original = unicodedata.normalize("NFC", text)
    quoted = any(q in original for q in _QUOTES)
    for code in LANGS:
        lang = load(code)
        s, where = fold(original, lang)
        s, where = _trim(s, where, lang)
        if not s:
            continue
        # Quoted words are text to act on, never a command by themselves.
        if not quoted and (command := lang.table.get(s)):
            yield Hit(code, command)
            continue
        for command, rx in lang.args:
            m = rx.match(s)
            if not m:
                continue
            name = next(k for k, v in m.groupdict().items() if v is not None)
            a, b = m.span(name)
            arg = original[where[a] : where[b - 1] + 1].strip()
            if arg:
                yield Hit(code, command, arg)
                break


def help_text(code: str) -> str:
    return "\n".join(load(code).help)


def text(code: str, key: str, **fields) -> str:
    return load(code).text[key].format(**fields)


def reads_like_task(code: str, text: str, *, max_words: int) -> bool:
    """Free words after a verb (a label without quotes) that read like a task:
    too many words, or a joining word of the language ("and", "then", "to")."""
    lang = load(code)
    s, _ = fold(text, lang)
    if lang.spaces:
        words = s.split()
        return len(words) > max_words or any(w in lang.tasky for w in words) or bool(_EN_TASKY.search(text))
    # One-character particles ("in", "and") are inside ordinary words here.
    return len(s) > max_words * 4 or any(len(t) > 1 and t in s for t in lang.tasky)


_EN_TASKY = re.compile(r"\b(and|then|into|onto|from|until|after|before)\b", re.I)


@dataclass(frozen=True)
class OpenName:
    known: str | None  # a folder or app this language names: the name the clients resolve
    name: str  # else the words as the person wrote them, articles and "folder" dropped
    tasky: bool  # the words read like a task ("open the mail and answer Anna")


def open_name(code: str, arg: str) -> OpenName | None:
    """What an `open` slot names, or None when nothing is left of it."""
    lang = load(code)
    s, where = fold(arg, lang)

    def cut(i: int, j: int) -> None:
        nonlocal s, where
        s, where = s[i:j], where[i:j]
        while s.startswith(" "):
            s, where = s[1:], where[1:]
        while s.endswith(" "):
            s, where = s[:-1], where[:-1]

    for _ in range(4):
        before = s
        for w in lang.strip_lead:
            if s.startswith(w) and len(s) > len(w) and (not lang.spaces or s[len(w)] == " "):
                cut(len(w), len(s))
                break
        for w in lang.strip_trail:
            if s.endswith(w) and len(s) > len(w) and (not lang.spaces or s[-len(w) - 1] == " "):
                cut(0, len(s) - len(w))
                break
        if s == before:
            break
    if not s:
        return None
    name = arg[where[0] : where[-1] + 1].strip()
    if lang.spaces:
        tasky = any(w in lang.tasky for w in s.split(" "))
    else:
        tasky = any(t in s for t in lang.tasky)
    # A comma said in an app name (Edge, Microsoft) is part of the name,
    # not a list: try it as spaces too before treating the words as unknown.
    known = lang.names.get(s) or lang.names.get(" ".join(s.replace(",", " ").split()))
    return OpenName(known, name, tasky)
