"""Everyday phrases Heffy answers or runs itself.

The time and the date are answered as a `say` line in the language of the
question (Russian or English), with the month and weekday names from the
small tables here, never from the system locale. No model and no network.

Volume to a level is a Windows command: the volume keys move it 2% each, so
the plan presses volume down 50 times, then volume up round(N / 2) times.
The matcher returns None on macOS and Linux: their volume keys step differently.
"""

from __future__ import annotations

import re
import unicodedata
from datetime import datetime

from .platforms import resolve_platform

ANSWERED = frozenset({"clock", "date"})

_MONTHS_EN = (
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
)
_WEEKDAYS_EN = ("Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday")
_MONTHS_RU = (
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
)
_WEEKDAYS_RU = ("понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье")

_RU_CLOCK = frozenset(
    {
        "сколько времени",
        "сколько сейчас времени",
        "сколько времени сейчас",
        "который час",
        "который сейчас час",
    }
)
_RU_DATE = frozenset(
    {
        "какое сегодня число",
        "какое число сегодня",
        "какой сегодня день",
        "какой день сегодня",
    }
)
_EN_CLOCK = frozenset(
    {
        "what time is it",
        "what time is it now",
        "what's the time",
        "whats the time",
        "what's the time now",
        "whats the time now",
        "what is the time",
        "what is the time now",
    }
)
_EN_DATE = frozenset(
    {
        "what's the date",
        "whats the date",
        "what is the date",
        "what's the date today",
        "whats the date today",
        "what is the date today",
        "what's today's date",
        "whats todays date",
        "what is today's date",
        "what day is it",
        "what day is it today",
        "what day is today",
        "what date is it",
        "what date is it today",
    }
)

_RU_LEVELS = {
    "десять": 10,
    "двадцать": 20,
    "тридцать": 30,
    "сорок": 40,
    "пятьдесят": 50,
    "шестьдесят": 60,
    "семьдесят": 70,
    "восемьдесят": 80,
    "девяносто": 90,
    "сто": 100,
    "половину": 50,
    "максимум": 100,
    "полную": 100,
    "минимум": 0,
}
_EN_LEVELS = {
    "ten": 10,
    "twenty": 20,
    "thirty": 30,
    "forty": 40,
    "fifty": 50,
    "sixty": 60,
    "seventy": 70,
    "eighty": 80,
    "ninety": 90,
    "hundred": 100,
    "one hundred": 100,
    "half": 50,
    "full": 100,
    "max": 100,
    "maximum": 100,
    "min": 0,
    "minimum": 0,
}

_RU_VERBS = r"(?:поставь|сделай|установи)"
_RU_NOUN = r"(?:громкость|звук)"
_LEVEL = r".+?"
_RU_SUFFIX = r"(?: ?(?:процентов|процент|%))?"
_RU_LEVEL_WORDS = r"[0-9]{1,3}|десять|двадцать|тридцать|сорок|пятьдесят|шестьдесят|семьдесят|восемьдесят|девяносто|сто"
_RU_VOLUME = re.compile(rf"^(?:{_RU_VERBS} )?{_RU_NOUN}(?: на)? (?P<level>{_LEVEL}){_RU_SUFFIX}$")
_RU_VOLUME_VERB = re.compile(rf"^{_RU_VERBS}(?: на)? (?P<level>{_RU_LEVEL_WORDS})(?: ?(?:процентов|процент|%))$")
_EN_VOLUME = re.compile(rf"^(?:(?:set|turn) )?(?:the )?volume(?: (?:to|at))? (?P<level>{_LEVEL})(?: ?(?:percent|%))?$")

_RU_BRIGHTNESS = re.compile(rf"(?:{_RU_VERBS} )?яркость(?: на)? (?P<level>{_LEVEL}){_RU_SUFFIX}")
_EN_BRIGHTNESS = re.compile(
    rf"(?:(?:set|turn) )?(?:the )?(?:screen )?brightness(?: (?:to|at))? (?P<level>{_LEVEL})(?: ?(?:percent|%))?"
)
_SYSTEM = {
    "lock the computer": ("lock", "en"),
    "lock my pc": ("lock", "en"),
    "lock the screen": ("lock", "en"),
    "заблокируй компьютер": ("lock", "ru"),
    "заблокируй экран": ("lock", "ru"),
    "brighter": ("brightness +10", "en"),
    "make it brighter": ("brightness +10", "en"),
    "dim the screen": ("brightness -10", "en"),
    "darker": ("brightness -10", "en"),
    "ярче": ("brightness +10", "ru"),
    "сделай ярче": ("brightness +10", "ru"),
    "темнее": ("brightness -10", "ru"),
    "сделай темнее": ("brightness -10", "ru"),
    "прибавь яркость": ("brightness +10", "ru"),
    "убавь яркость": ("brightness -10", "ru"),
}

_EN_LEAD = ("hey heffy", "ok heffy", "heffy", "please", "can you", "could you")
_EN_TRAIL = ("please",)
_RU_LEAD = ("эй хеффи", "эй хэффи", "хеффи", "хэффи", "heffy", "пожалуйста", "слушай", "можешь", "давай")
_RU_TRAIL = ("пожалуйста", "плиз")
_PUNCT = " .!?…"


def _strip_lead(s: str, words: tuple[str, ...]) -> str:
    changed = True
    while changed:
        changed = False
        for w in words:
            if s.startswith(w) and (len(s) == len(w) or s[len(w)] in " ,"):
                s = s[len(w) :].lstrip(" ,")
                changed = True
    return s


def _strip_trail(s: str, words: tuple[str, ...]) -> str:
    changed = True
    while changed:
        changed = False
        for w in words:
            if s.endswith(w) and len(s) > len(w) and s[-len(w) - 1] in " ,":
                s = s[: -len(w)].rstrip(" ,")
                changed = True
    return s


def _norm(text: str) -> str:
    """Folded words for matching: no politeness words or sentence marks, no case, ё as е."""
    if not isinstance(text, str):
        return ""
    s = unicodedata.normalize("NFC", text).strip()
    if not s or "\n" in s or "\r" in s or len(s) > 300 or not s.isprintable():
        return ""
    s = " ".join(s.replace("\u2019", "'").replace("\u02bc", "'").split()).casefold()
    s = s.replace("ё", "е").rstrip(_PUNCT)
    s = _strip_lead(s, _RU_LEAD + _EN_LEAD)
    s = _strip_trail(s, _RU_TRAIL + _EN_TRAIL).rstrip(_PUNCT)
    return s


def _level(token: str, words: dict[str, int]) -> int | None:
    if re.fullmatch(r"[0-9]{1,3}", token):
        n = int(token)
    else:
        n = words.get(token)
    return n if n is not None and 0 <= n <= 100 else None


def clock_text(lang: str, at: datetime) -> str:
    """The time of day at `at`, spoken in `lang`."""
    if lang == "ru":
        return f"Сейчас {at.hour}:{at.minute:02d}."
    hour = at.hour % 12 or 12
    return f"It is {hour}:{at.minute:02d} {'AM' if at.hour < 12 else 'PM'}."


def date_text(lang: str, at: datetime) -> str:
    """The weekday and date of `at`, spoken in `lang`."""
    if lang == "ru":
        return f"Сегодня {_WEEKDAYS_RU[at.weekday()]}, {at.day} {_MONTHS_RU[at.month - 1]}."
    return f"Today is {_WEEKDAYS_EN[at.weekday()]}, {_MONTHS_EN[at.month - 1]} {at.day}."


def answer(kind: str, lang: str, at: datetime) -> str:
    """What Heffy says for an answered intent `kind` ("clock" or "date") at `at`."""
    if kind == "clock":
        return clock_text(lang, at)
    if kind == "date":
        return date_text(lang, at)
    raise ValueError(f"not an answered intent: {kind!r}")


def match(text: str, *, platform: str | None = None):
    """The Intent an everyday phrase asks for, or None (let the model handle it)."""
    from .instant import Intent

    s = _norm(text)
    if not s:
        return None
    if s in _RU_CLOCK:
        return Intent("clock", lang="ru")
    if s in _EN_CLOCK:
        return Intent("clock", lang="en")
    if s in _RU_DATE:
        return Intent("date", lang="ru")
    if s in _EN_DATE:
        return Intent("date", lang="en")
    if s == "half volume":
        return Intent("volume", count=50, lang="en") if resolve_platform(platform) == "windows" else None
    if s == "full volume":
        return Intent("volume", count=100, lang="en") if resolve_platform(platform) == "windows" else None
    if resolve_platform(platform) != "windows":
        return None
    if s in _SYSTEM:
        action, lang = _SYSTEM[s]
        return Intent("system", text=action, lang=lang)
    for lang, rx, words in (("ru", _RU_BRIGHTNESS, _RU_LEVELS), ("en", _EN_BRIGHTNESS, _EN_LEVELS)):
        if (found := rx.fullmatch(s)) is not None and (n := _level(found["level"], words)) is not None:
            return Intent(
                "system", text=f"brightness {max(10, n) if n == 0 and not found['level'].isdigit() else n}", lang=lang
            )
    for lang, rx, words in (
        ("ru", _RU_VOLUME, _RU_LEVELS),
        ("ru", _RU_VOLUME_VERB, _RU_LEVELS),
        ("en", _EN_VOLUME, _EN_LEVELS),
    ):
        if (found := rx.fullmatch(s)) is not None and (n := _level(found["level"], words)) is not None:
            return Intent("volume", count=n, lang=lang)
    return None
