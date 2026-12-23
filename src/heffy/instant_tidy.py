"""The plain command inside an everyday way of saying it.

People do not say "открой Пинтерест": they say "привет, открой, пожалуйста,
Пинтерест", "а теперь открой там Пинтерест" or "can you open up the browser
for me?". `plain(text)` returns the short command such a phrase stands for, or
None when there is nothing to take off. It only drops words that add nothing
to the request; what a phrase asks for is still decided by instant.match.
"""

from __future__ import annotations

import json
import re
from functools import lru_cache
from pathlib import Path

from . import instant_lang, sites
from .audio.early_words import has_quote, opposed

MAX_CHARS = 160
# The words around a command that ask for nothing. The Windows client reads the same list (open_words.rs).
_WORDS = json.loads(Path(__file__).with_name("instant_tidy.json").read_text(encoding="utf-8"))


def _any(*keys: str) -> str:
    """A pattern for any phrase the word list has under `keys`, the longest first."""
    said = {phrase for key in keys for template in _WORDS[key] for phrase in instant_lang.expand(template)}
    escaped = (re.escape(phrase) for phrase in sorted(said, key=lambda phrase: (-len(phrase), phrase)))
    return "|".join(p.replace(r"\ ", r"\s+").replace("'", "['’]?").replace("е", "[её]") for p in escaped)


_PLEASE = _any("please")
_LEAD = re.compile(rf"(?:(?:{_any('leads', 'asks', 'please')})(?:\s*[,.!…]+\s*|\s+))+", re.I)
_PLEASE_ANYWHERE = re.compile(rf"\s*,?\s*(?<!\w)(?:{_PLEASE})(?!\w)\s*,?", re.I)
_EMPTY_CLAUSE = re.compile(
    rf"(?:{_any('leads', 'please')}|спасибо(?:\s+(?:большое|тебе|огромное))?|благодарю|всё|все|это\s+всё|вот|"
    r"thanks(?:\s+a\s+lot)?|thank\s+you(?:\s+very\s+much)?|cheers|that['’]?s\s+(?:it|all))",
    re.I,
)

_OPEN = re.compile(
    rf"(?P<ru>{_any('open_ru')})\s+(?P<rn>.+)|(?P<rg>{_any('go_ru')})\s+(?P<gn>.+)|"
    rf"(?P<en>{_any('open_en')})\s+(?P<eo>.+)|(?P<eg>{_any('go_en')})\s+(?P<et>.+)",
    re.I | re.S,
)
# Said around the name, not a part of it.
_AROUND = re.compile(rf"(?:{_any('around')})", re.I)
_BEFORE = re.compile(rf"(?:{_any('around', 'before')})\s*,?\s+", re.I)
_AFTER = re.compile(rf"\s*,?\s+(?:{_any('around')})", re.I)
_SITE_KIND = re.compile(rf"(?:{_any('site')})\s+", re.I)
_APP_KIND = re.compile(rf"(?:{_any('app')})\s+", re.I)
_KIND_AFTER = re.compile(rf"\s+(?:{_any('after')})", re.I)
_THE = re.compile(rf"(?:{_any('the')})\s+", re.I)
_BROWSER = re.compile(rf"(?:{_any('browser')})", re.I)
_IN_BROWSER = re.compile(
    r"(?:(?:в|через)\s+(?P<b1>[\w ]{2,30}?)\s+(?P<n1>.+)|(?P<n2>.+?)\s+(?:в|через|in|on|with|using)\s+(?P<b2>[\w ]{2,30}))",
    re.I,
)
_FIND = re.compile(
    r"(?:найди(?:те)?|поищи(?:те)?|найти|поискать)\s+(?P<ru>.+)|(?:search(?:\s+for)?|find|look\s+for)\s+(?P<en>.+)",
    re.I,
)
# Something on the screen, on this computer, or a word that points back: not words to search for.
_NOT_A_QUERY = re.compile(
    r"\b(?:страниц\w*|вкладк\w*|кнопк\w*|окн[оаеу]|файл\w*|папк\w*|е[её]|его|их|это|эту|этот|page|tab|button|window|"
    r"files?|folders?|it|them|this|that|экран\w*|компьютер\w*|диск\w*|screen|computer|disk|drive)\b",
    re.I,
)
_TAIL = " .,!?…"
# Said after a shortcut, it changes nothing in what the shortcut does: "обнови страницу ещё разок", "louder now".
_LATE = re.compile(
    r"\s*,?\s+(?:(?:прямо\s+)?сейчас|быстро|быстренько|быстрее|побыстрее|скорее|еще\s+раз(?:ок)?|ещё\s+раз(?:ок)?|разок|снова|"
    r"немного|немножко|чуть[- ]чуть|чуток|чутка|слегка|на\s+(?:секунду|секундочку|минуту|минутку)|совсем|тут|здесь|мне|"
    r"(?:right\s+)?now|(?:real\s+)?quick(?:ly)?|again|once\s+more|for\s+me|for\s+a\s+(?:second|sec|minute|moment)|"
    r"a\s+(?:little\s+)?bit|a\s+little|a\s+notch|slightly|completely|here)$",
    re.I,
)
_KA = re.compile(r"(?<=[а-яё]{3})-ка(?!\w)", re.I)  # "прибавь-ка"


def empty_clause(text: str) -> bool:
    """A greeting, a thank-you or a joining word on its own: it asks for nothing."""
    s = text.strip(_TAIL)
    return not s or _EMPTY_CLAUSE.fullmatch(s) is not None


def without_please(text: str) -> str:
    """`text` with "please" taken out, wherever it was said (not inside quotes)."""
    if has_quote(text) or not _PLEASE_ANYWHERE.search(text):
        return text
    return re.sub(r"\s+([.!?…])", r"\1", " ".join(_PLEASE_ANYWHERE.sub(" ", text).split()))


def _known_app(name: str) -> str | None:
    """The app's name when the phrase tables or the list of common apps know it."""
    from .instant import _KNOWN_APPS

    if " ".join(name.casefold().split()) in _KNOWN_APPS:
        return name
    for lang in ("ru", "en"):
        found = instant_lang.open_name(lang, name)
        if found is not None and found.known:
            return found.known
    return None


def _browser_name(name: str) -> str | None:
    from .instant import is_browser

    known = _known_app(name)
    return known if known is not None and is_browser(known) else None


def _bare(name: str) -> str:
    """The name with the words around it taken off."""
    while True:
        before = name
        if m := _BEFORE.match(name):
            name = name[m.end() :]
        for m in _AFTER.finditer(name):
            if m.end() == len(name):
                name = name[: m.start()]
                break
        name = name.strip(_TAIL)
        if name == before:
            return name


def _head(text: str) -> tuple[str, str, bool] | None:
    """(plain verb, what is said after it, a "go to" verb) of an open, None for any other request."""
    m = _OPEN.fullmatch(text)
    if m is None:
        return None
    name = next(g for g in (m["rn"], m["gn"], m["eo"], m["et"]) if g)
    return ("открой" if m["ru"] or m["rg"] else "open"), name, bool(m["rg"] or m["eg"])


def _start(text: str) -> str:
    """The request without the words before it and without "please"."""
    s = without_please(" ".join(text.split())).strip()
    m = _LEAD.match(s)
    return s[m.end() :] if m and s[m.end() :].strip(_TAIL) else s


def _open(text: str) -> str | None:
    if (head := _head(text.rstrip(_TAIL))) is None:
        return None
    verb, name, going = head
    name = _bare(name)
    if _BROWSER.fullmatch(name):
        return f"{verb} " + (
            "браузер" if verb == "открой" else "browser"
        )  # opens the person's own browser, whichever it is
    kinds = []
    for kind in (_SITE_KIND, _APP_KIND):
        if m := kind.match(name):
            kinds.append(_bare(name[m.end() :]))
    if m := list(_KIND_AFTER.finditer(name)):
        if m[-1].end() == len(name):
            kinds.append(_THE.sub("", name[: m[-1].start()], count=1))
    for one in (name, _THE.sub("", name, count=1), *kinds):
        if one and sites.site_url(one):
            return f"{verb} {one}"
    for one in (_THE.sub("", name, count=1), *kinds):
        if not going and one and (app := _known_app(one)):
            return f"{verb} {app}"
    if going or _AROUND.fullmatch(name) or re.search(r"[,;:!?]", name):
        return None
    if verb == "open":  # "start the meeting" stays as it was said: only the words around it go
        verb = text[: text.lower().index(head[1].lower())].strip()
    return f"{verb} {name}"


@lru_cache(maxsize=512)
def plain(text: str) -> str | None:
    """The short command `text` stands for, None when it already is one, holds a quote or a refusal."""
    if not isinstance(text, str) or len(text) > MAX_CHARS or "\n" in text.strip() or has_quote(text) or opposed(text):
        return None
    start = _start(text)
    out = _open(start) or start
    same = " ".join(text.split())
    return None if not out or out in (same, same[:-1].rstrip() if same[-1:] in (".", "!") else same) else out


@lru_cache(maxsize=512)
def shortcut(text: str) -> str | None:
    """`text` as a bare shortcut: without the words around it that change nothing, without "-ка" and commas."""
    if not isinstance(text, str) or len(text) > MAX_CHARS or "\n" in text.strip() or has_quote(text) or opposed(text):
        return None
    if ",," in "".join(text.split()):
        return None  # nobody says that
    s = _KA.sub("", _start(text)).rstrip(_TAIL)
    while (m := _LATE.search(s)) and s[: m.start()].strip(_TAIL):
        s = s[: m.start()].rstrip(_TAIL)
    return " ".join(s.replace(",", " ").split()) or None


@lru_cache(maxsize=512)
def in_browser(text: str) -> tuple[str, str] | None:
    """ "открой в Edge Пинтерест", "open Pinterest in Chrome": the two opens it stands for, the browser first.
    None unless both the browser and the site are known by name."""
    if not isinstance(text, str) or len(text) > MAX_CHARS or has_quote(text) or opposed(text):
        return None
    if (head := _head(_start(text).rstrip(_TAIL))) is None:
        return None
    verb, name, _ = head
    for m in _IN_BROWSER.finditer(_bare(name)):
        if m.start():
            break
        said, site = (m["b1"], m["n1"]) if m["b1"] else (m["b2"], m["n2"])
        for browser, rest in _splits(said, site) if m["b1"] else [(said, site)]:
            browser = _browser_name(re.sub(r"^браузере?\s+", "", browser.strip(), flags=re.I))
            opened = _open(f"{verb} {rest}")
            if browser and opened and sites.site_url(opened.partition(" ")[2]):
                return f"{verb} {browser}", opened
    return None


def search_after(opened: str, clause: str) -> str | None:
    """ "зайди на Пинтерест" and then "найди там котов": the search on that very site; after a browser alone, a web
    search. The command as one phrase, None when the clause is no plain search."""
    from .instant import is_browser

    if has_quote(clause) or opposed(clause) or (m := _FIND.fullmatch(_start(clause).rstrip(_TAIL))) is None:
        return None
    what = _bare(m["ru"] or m["en"])
    if not what or _NOT_A_QUERY.search(what):
        return None
    name = (plain(opened) or opened).rstrip(_TAIL).partition(" ")[2]
    if sites.site_url(name) is None:
        name = "google" if (app := _known_app(name)) is not None and is_browser(app) else ""
    if not name or sites.search_url(name, what) is None:
        return None
    return f"найди {what} на {name}" if m["ru"] else f"search {name} for {what}"


def _splits(first: str, rest: str) -> list[tuple[str, str]]:
    """Every way to cut "Microsoft Edge Пинтерест" into a browser and a site, the longest browser first."""
    pieces = f"{first} {rest}".split()
    return [(" ".join(pieces[:i]), " ".join(pieces[i:])) for i in range(min(3, len(pieces) - 1), 0, -1)]
