"""YouTube player shortcuts with spoken amounts."""

from __future__ import annotations

import re
from decimal import ROUND_HALF_UP, Decimal

from . import instant, instant_lang
from .commands import element_name, element_role

AMOUNT_RULES = frozenset({"youtube_seek", "youtube_speed"})
AMOUNT_LANGS = ("en", "ru")  # languages whose numbers and directions are read here
PLAYER_KEYS = frozenset({"k", "f", "c", "t", "i", "0", "l", "j", "right", "left"})
PLAYER_SHIFT_KEYS = frozenset({"n", "p", ".", ","})
# A letter pressed there is typed text. A focus without a clear role counts as one too.
_TEXT_ROLES = frozenset(
    {
        "combobox",
        "edit",
        "element",
        "field",
        "searchfield",
        "securefield",
        "securetextfield",
        "textarea",
        "textfield",
        "unknown",
    }
)


def input_page(state: dict, app: str | None) -> str | None:
    """ "youtube" when that page has the keyboard and a letter there is a key of the player, not typed text."""
    focus = state.get("ax_focus")
    if not isinstance(focus, dict) or focus.get("page") != "youtube" or not instant.is_browser(app):
        return None
    program, role = focus.get("program"), element_role(focus)
    if (isinstance(program, str) and program and not instant.is_browser(program)) or role in _TEXT_ROLES:
        return None
    if role == "group" and "youtube" not in (name := element_name(focus).casefold()) and name:
        return None  # the comment box is a group with a name of its own; the player is called after the site
    return "youtube"


_EN_ONES = (
    "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen "
    "fifteen sixteen seventeen eighteen nineteen"
)
_RU_ONES = (
    "ноль один два три четыре пять шесть семь восемь девять десять одиннадцать двенадцать тринадцать "
    "четырнадцать пятнадцать шестнадцать семнадцать восемнадцать девятнадцать"
)
_EN_TENS = "twenty thirty forty fifty sixty seventy eighty ninety"
_RU_TENS = "двадцать тридцать сорок пятьдесят шестьдесят семьдесят восемьдесят девяносто"
_ONES = {
    "en": {**{word: n for n, word in enumerate(_EN_ONES.split())}, "a": 1, "an": 1},
    "ru": {**{word: n for n, word in enumerate(_RU_ONES.split())}, "одна": 1, "одну": 1, "две": 2},
}
_TENS = {
    lang: {word: n * 10 for n, word in enumerate(words.split(), 2)}
    for lang, words in (("en", _EN_TENS), ("ru", _RU_TENS))
}
_RU_HUNDREDS = {
    word: n * 100
    for n, word in enumerate("сто двести триста четыреста пятьсот шестьсот семьсот восемьсот девятьсот".split(), 1)
}
_DIGITS = re.compile(r"[0-9]{1,3}(?:[.,][0-9]{1,6})?|[.,][0-9]{1,6}")


def _number(text: str, lang: str) -> Decimal | None:
    if _DIGITS.fullmatch(text):
        return Decimal(text.replace(",", "."))
    if text in ("полтора", "полторы", "one and a half"):
        return Decimal("1.5")
    if text in ("half a", "half an", "half", "пол"):
        return Decimal("0.5")
    words = text.replace("-", " ").split()
    ones, tens = _ONES[lang], _TENS[lang]
    hundreds = 0
    if lang == "en" and len(words) >= 2 and words[1] == "hundred" and 0 < ones.get(words[0], 0) < 10:
        hundreds, words = 100 * ones[words[0]], words[2:]
        if len(words) > 1 and words[0] == "and":
            words = words[1:]
    elif lang == "ru" and words and words[0] in _RU_HUNDREDS:
        hundreds, words = _RU_HUNDREDS[words[0]], words[1:]
    if not words:
        return Decimal(hundreds) if hundreds else None
    value = ones.get(words[0], tens.get(words[0]))
    if len(words) == 1 and value is not None:
        return Decimal(hundreds + value)
    if len(words) == 2 and words[0] in tens and 0 < ones.get(words[1], 0) < 10:
        return Decimal(hundreds + tens[words[0]] + ones[words[1]])
    return None


_FORWARD = {"ahead", "forward", "fast-forward", "fast forward", "вперед"}
_EN_DIRECTION = r"ahead|forward|back(?:ward|wards)?"
_RU_SEEK = r"перемотай|отмотай|промотай|мотай"
_SEEK = {
    "en": (
        re.compile(rf"(?:(?:skip|seek|jump|go) )?(?P<direction>{_EN_DIRECTION})(?: (?:by )?(?P<amount>.+))?"),
        re.compile(rf"(?:skip|seek|jump|go) (?P<amount>.+) (?P<direction>{_EN_DIRECTION})"),
        re.compile(r"(?P<direction>fast[ -]forward|rewind)(?: (?:by )?(?P<amount>.+))?"),
    ),
    "ru": (
        re.compile(rf"(?:{_RU_SEEK}) (?P<direction>вперед|назад)(?: (?:на )?(?P<amount>.+))?"),
        re.compile(r"(?P<direction>вперед|назад) (?:на )?(?P<amount>.+)"),
        re.compile(rf"(?:(?:{_RU_SEEK}) )?(?:на )?(?P<amount>.+) (?P<direction>вперед|назад)"),
    ),
}
_UNITS = {"en": r"seconds?|secs?|minutes?|mins?", "ru": r"секунд[ауы]?|сек|минут[ауы]?|мин"}
_SPEED = {
    "en": re.compile(r"(?:(?:set|change) )?(?:the )?(?:playback )?speed(?: (?:to|at))? (.+)|(.+) speed"),
    "ru": re.compile(r"(?:(?:поставь|установи|сделай) )?скорость (?:на )?(.+)|(.+) скорость"),
}
_SPEED_WORDS = {
    "en": {"normal": "1", "regular": "1", "double": "2", "half": "0.5", "quarter": "0.25"},
    "ru": {"нормальная": "1", "обычная": "1", "двойная": "2", "удвоенная": "2", "половинная": "0.5"},
}
_DECIMAL_WORD = {"en": r" point ", "ru": r" (?:точка|запятая|и|целая|целых) "}


def _seek(text: str, lang: str) -> instant.Intent | None:
    for pattern in _SEEK[lang]:
        hit = pattern.fullmatch(text)
        if hit is None:
            continue
        direction, amount = hit["direction"], hit["amount"]
        # Keep the browser history shortcuts.
        if amount is None and text in {"back", "go back", "go forward"}:
            return None
        seconds = Decimal(10)
        if amount is not None:
            unit = re.fullmatch(rf"(.+?) ?({_UNITS[lang]})", amount)
            if unit is None or (seconds := _number(unit[1], lang)) is None:
                continue
            if unit[2].startswith(("min", "мин")):
                seconds *= 60
        if seconds > 600:
            return None
        long, short = ("l", "right") if direction in _FORWARD else ("j", "left")
        count, remainder = divmod(int((seconds / 5).to_integral_value(rounding=ROUND_HALF_UP)), 2)
        if count and remainder:
            return instant.Intent(
                "keys", combos=(long,) * count + (short,), lang=lang, rule="youtube_seek", page="youtube"
            )
        return instant.Intent(
            "press",
            keys=(short if remainder else long,),
            count=count + remainder,
            lang=lang,
            rule="youtube_seek",
            page="youtube",
        )
    return None


def _spoken_decimal(value: str, lang: str) -> Decimal | None:
    parts = re.split(_DECIMAL_WORD[lang], value, maxsplit=1)
    if len(parts) != 2:
        return None
    whole = _number(parts[0], lang)
    if whole is None or whole != int(whole):
        return None
    tail = parts[1]
    for suffix, divisor in ((" десятых", 10), (" сотых", 100)):
        if tail.endswith(suffix):
            fraction = _number(tail.removesuffix(suffix), lang)
            return whole + fraction / divisor if fraction is not None and 0 <= fraction < divisor else None
    digits = [_number(word, lang) for word in tail.split()]
    if digits and all(n is not None and n == int(n) and 0 <= n < 10 for n in digits):
        fraction = "".join(str(int(n)) for n in digits)
    else:
        number = _number(tail, lang)
        if number is None or number != int(number):
            return None
        fraction = str(int(number))
    return whole + Decimal(f"0.{fraction}")


def _speed(text: str, lang: str) -> instant.Intent | None:
    hit = _SPEED[lang].fullmatch(text)
    if hit is None:
        return None
    value = (hit[1] or hit[2]).removesuffix("x").removesuffix("х").rstrip()
    value = _SPEED_WORDS[lang].get(value, value)
    speed = _number(value, lang)
    if speed is None and (speed := _spoken_decimal(value, lang)) is None:
        return None
    steps = speed * 4
    if not 1 <= steps <= 8 or steps != int(steps):
        return None
    if steps == 1:
        return instant.Intent("press", keys=("shift", ","), count=7, lang=lang, rule="youtube_speed", page="youtube")
    return instant.Intent(
        "keys",
        combos=("shift+,",) * 7 + ("shift+.",) * (int(steps) - 1),
        lang=lang,
        rule="youtube_speed",
        page="youtube",
    )


def match(text: str, lang: str) -> instant.Intent | None:
    folded, _ = instant_lang.fold(text, instant_lang.load(lang))
    folded = folded.rstrip(".!… ")
    return _seek(folded, lang) or _speed(folded, lang)
