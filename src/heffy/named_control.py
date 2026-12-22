"""Match a spoken label to one enabled, visible accessibility control."""

import re
import unicodedata
from itertools import combinations

from .commands import element_role
from .safety.gate import secure_element

_ROLES = {
    "button",
    "menubutton",
    "popupbutton",
    "link",
    "tab",
    "menuitem",
    "menubaritem",
    "checkbox",
    "radiobutton",
    "radio",
    "listitem",
    "row",
}
# The client names at most this many controls (privacy::MAX_NAMED): a full list may miss a second one of the name.
CUT_AT = 600
_SUFFIX = re.compile(r"(?:\s*\(&[^\W_]\)|\s*(?:…|\.\.\.|:))\s*$")


def _name(text: str) -> str:
    text = " ".join(text.partition("\t")[0].split())
    while suffix := _SUFFIX.search(text):
        text = text[: suffix.start()]
    return unicodedata.normalize("NFC", text).casefold().replace("ё", "е")


def _label(element: dict) -> str:
    return next(
        (name for k in ("title", "label") if isinstance(v := element.get(k), str) and (name := _name(v))),
        "",
    )


def same(element: dict, at: dict | None) -> bool:
    """Whether what the client names under the point is `element`, or a part of it (the text inside a button)."""
    if not isinstance(at, dict) or not isinstance(at.get("title"), str) or secure_element(at):
        return False
    here, label = f" {_name(at['title'])} ", f" {_label(element)} "
    return bool(here.strip()) and (here in label or label in here)


def center(element: dict) -> tuple[int, int]:
    return element["x"] + element["w"] // 2, element["y"] + element["h"] // 2


def _contains(outer: dict, inner: dict) -> bool:
    return all(
        outer[p] <= inner[p] and inner[p] + inner[size] <= outer[p] + outer[size]
        for p, size in (("x", "w"), ("y", "h"))
    )


def _same_control(a: dict, b: dict) -> bool:
    (ax, ay), (bx, by) = center(a), center(b)
    return (ax - bx) ** 2 + (ay - by) ** 2 <= 8**2 or _contains(a, b) or _contains(b, a)


def _word_character(char: str) -> bool:
    return char.isalnum() or char in "_\u200c\u200d" or unicodedata.category(char).startswith("M")


def pick(name: str, elements: list[dict], *, frame: tuple[int, int] | None = None) -> dict | None:
    """Prefer an exact label, then a unique whole-word prefix, in frame pixels."""
    name = _name(name)
    if not name:
        return None
    exact = []
    prefixes = []
    for el in elements:
        if (
            element_role(el) not in _ROLES
            or el.get("enabled") is False
            or el.get("offscreen") is True
            or secure_element(el)
            or any(type(el.get(key)) is not int for key in ("x", "y", "w", "h"))
            or min(el["w"], el["h"]) <= 0
        ):
            continue
        x, y = center(el)
        if min(x, y) < 0 or (frame is not None and (x >= frame[0] or y >= frame[1])):
            continue
        label = _label(el)
        if label == name:
            exact.append((label, el))
        elif label.startswith(name) and not _word_character(label[len(name)]):
            prefixes.append((label, el))
    candidates = exact or prefixes
    if any(a != b or not _same_control(x, y) for (a, x), (b, y) in combinations(candidates, 2)):
        return None
    return min((el for _, el in candidates), key=lambda el: el["w"] * el["h"], default=None)
