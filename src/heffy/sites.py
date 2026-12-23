"""Shared catalog of spoken web destinations and their search templates."""

from __future__ import annotations

import json
import re
from functools import lru_cache
from pathlib import Path
from urllib.parse import quote, unquote

from .spelling import distance

_SITES = json.loads(Path(__file__).with_name("sites.json").read_text(encoding="utf-8"))["sites"]


def _name(text: str) -> str:
    return " ".join(text.casefold().replace("ё", "е").split())


_NAMES = {name: site for site in _SITES for name in site["names"] + site.get("in", [])}
_URLS = {site["url"] for site in _SITES}
_SEARCHES = tuple(site["search"] for site in _SITES if "search" in site)
_ENCODED_QUERY = re.compile(r"(?:[A-Za-z0-9_.~-]|%[0-9A-Fa-f]{2})+")


def site_url(name: str) -> str | None:
    site = _NAMES.get(_name(name))
    return site["url"] if site else None


def _letters(words: list[str]) -> str:
    return "".join(ch for word in words for ch in word if ch.isalnum())


_BY_FIRST: dict[str, list[str]] = {}
for _known in _NAMES:
    _BY_FIRST.setdefault(_known[0], []).append(_known)
_MOST_WORDS = 5  # said for one site: "chat g p t"
# "Open Pinterest and": more is coming, the last word is no part of a name.
_GOES_ON = frozenset("и а или но да на в во с со к по а and or then in on to at with from the a for".split())


@lru_cache(maxsize=512)
def heard_name(name: str) -> str | None:
    """The catalog's name of a site that was written by ear: cut into other words ("you tube", "Pin Arrest") or a
    letter off in a long name ("Google calender"). None when no site or more than one is that near, and for a short
    name of as many words as the site's: "Revolt" is an app of its own, not "Revolut"."""
    said = _name(name).split()
    if not 1 <= len(said) <= _MOST_WORDS or (len(said) > 1 and said[-1] in _GOES_ON):
        return None
    best, nearest = 3, {}
    for known in _BY_FIRST.get(said[0][0], ()):
        words, heard = known.split(), said
        whole = len(_letters(words))
        while words and heard and words[0] == heard[0]:
            words, heard = words[1:], heard[1:]
        a, b = _letters(heard), _letters(words)
        if whole < 4 or not a or not b or a[0] != b[0]:
            continue
        if len(heard) > len(words):
            most = 2 if len(b) >= 9 else 1 if len(b) >= 7 else 0
        else:
            most = 1 if whole >= 9 else 0
        if abs(len(a) - len(b)) > most or (d := distance(a, b)) > min(most, best):
            continue
        if d < best:
            best, nearest = d, {}
        nearest.setdefault(_NAMES[known]["url"], known)
    return next(iter(nearest.values())) if len(nearest) == 1 else None


_NEW = re.compile(r"(?:an?\s+)?new\b|нов", re.I)
_HOME_OF = {
    "https://docs.new": "https://docs.google.com",
    "https://sheets.new": "https://sheets.google.com",
    "https://slides.new": "https://slides.google.com",
    "https://forms.new": "https://forms.google.com",
    "https://meet.new": "https://meet.google.com",
    "https://keep.new": "https://keep.google.com",
}


def open_url(name: str) -> str | None:
    """`site_url` for "open X": only "a new google doc" starts one, "a google doc" is the list of them."""
    url = site_url(name)
    return url if _NEW.match(name.strip()) else _HOME_OF.get(url, url)


def new_page_url(name: str) -> str | None:
    """An address that starts something new ("a new google doc"), else None."""
    url = site_url(name)
    return url if url and url.endswith(".new") else None


def _valid_query(query: str) -> bool:
    return 1 <= len(query) <= 120 and query.isprintable() and bool(query.strip())


def search_url(site_name: str, query: str) -> str | None:
    site = _NAMES.get(_name(site_name))
    if site and (template := site.get("search")) and _valid_query(query):
        return template + quote(query, safe="")
    return None


def searching(url: str) -> bool:
    """A search on one of the sites, not a site itself."""
    return url not in _URLS and known_url(url)


def known_url(url: str) -> bool:
    if url in _URLS:
        return True
    for template in _SEARCHES:
        if url.startswith(template):
            encoded = url[len(template) :]
            if not _ENCODED_QUERY.fullmatch(encoded):
                return False
            try:
                return _valid_query(unquote(encoded, errors="strict"))
            except UnicodeDecodeError:
                return False
    return False
