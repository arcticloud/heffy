"""Shared catalog of spoken web destinations and their search templates."""

from __future__ import annotations

import json
import re
from pathlib import Path
from urllib.parse import quote, unquote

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
