"""Russian phrases by their stems, for a speech model that mishears an ending: "прокрути страниц вниз"."""

from __future__ import annotations

import re

_ENDING = re.compile(
    r"(?:ами|ями|ого|его|ому|ему|ой|ей|ый|ий|ая|яя|ое|ее|ую|юю|ые|ие|ых|их|ым|им|ом|ем|ам|ям|ах|ях|[аяуюыиоеь])$"
)
_ADJECTIVE = re.compile(r"\w{3,}(?:ая|яя|ую|юю|ые|ие|ых|их|ый|ое)$")


def stems(key: str) -> str:
    """A phrase as the tables keep it (lower case, single spaces), without the endings of its words. The verb at the
    beginning stays whole: "закрыл вкладку" is not "закрой вкладку"."""
    out = []
    for i, word in enumerate(key.split()):
        if (i or _ADJECTIVE.fullmatch(word)) and len(bare := _ENDING.sub("", word)) >= 3:
            word = bare
        out.append(word)
    return " ".join(out)


def by_stems(table: dict) -> dict:
    """The table by the stems of its phrases, without the ones two commands share."""
    out = {}
    for key, command in table.items():
        if out.setdefault(short := stems(key), command) != command:
            out[short] = None
    return {key: command for key, command in out.items() if command is not None}
