"""Find enabled, visible accessibility controls for spoken requests."""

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
_SKIP_NAMES = (
    "Skip",
    "Skip Ad",
    "Skip Ads",
    "Пропустить",
    "Пропустить рекламу",
    "Omitir",
    "Omitir anuncio",
    "Omitir anuncios",
    "Saltar anuncio",
    "Saltar anuncios",
    "Pular",
    "Pular anúncio",
    "Pular anúncios",
    "Ignorar anúncio",
    "Ignorar anúncios",
    "Überspringen",
    "Werbung überspringen",
    "Passer",
    "Passer l'annonce",
    "Passer les annonces",
    "Ignorer l'annonce",
    "Ignorer les annonces",
    "スキップ",
    "広告をスキップ",
    "건너뛰기",
    "광고 건너뛰기",
    "跳过",
    "跳过广告",
    "تخطي",
    "تخطي الإعلان",
    "छोड़ें",
    "विज्ञापन छोड़ें",
)
_TIME_UNITS = {
    "hours": (
        3600,
        r"hours?|час(?:а|ов)?|horas?|stunden?|heures?|小[时時]|[钟鐘][头頭]|時間|시간|ساعتان|ساعتين|ساعات|ساعة|घंट[ाेों]",
    ),
    "minutes": (60, r"minutes?|минут(?:а|ы|у)?|minutos?|minuten?|分[钟鐘]?|분|دقيقتان|دقيقتين|دقائق|دقيقة|मिनट"),
    "seconds": (
        1,
        r"seconde?s?|секунд(?:а|ы|у)?|segundos?|sekunden?|秒[钟鐘]?|초|ثانيتان|ثانيتين|ثوان[يٍ]?|ثانية|सेक(?:ंड|ेंड|ण्ड)",
    ),
}
_TIME_PART = re.compile(
    r"(?<!\d)(\d{1,9})\s*(?:" + "|".join(f"(?P<{unit}>{words})" for unit, (_, words) in _TIME_UNITS.items()) + ")"
)
_TIME_JOIN = re.compile(r"\s*(?:[,،、，]\s*)?(?:(?:and|и|y|e|und|et)\s+|و\s*)?")


def _name(text: str) -> str:
    text = " ".join(text.partition("\t")[0].split())
    while suffix := _SUFFIX.search(text):
        text = text[: suffix.start()]
    return unicodedata.normalize("NFC", text).casefold().replace("ё", "е")


# How the same button is called in English and in Russian: people say "нажми сохранить" where the app says "Save".
_USUAL = (
    ("ok", "okay", "ок", "окей"),
    ("yes", "да"),
    ("no", "нет"),
    ("cancel", "отмена", "отменить"),
    ("close", "закрыть"),
    ("open", "открыть"),
    ("save", "сохранить"),
    ("save as", "сохранить как"),
    ("save changes", "сохранить изменения"),
    ("don't save", "не сохранять"),
    ("next", "далее", "дальше", "следующий", "следующая"),
    ("back", "назад"),
    ("previous", "предыдущий", "предыдущая"),
    ("continue", "продолжить"),
    ("skip", "пропустить"),
    ("done", "готово"),
    ("finish", "завершить", "закончить"),
    ("start", "начать", "старт", "пуск"),
    ("get started", "начать"),
    ("accept", "принять"),
    ("accept all", "принять все"),
    ("reject", "decline", "отклонить"),
    ("reject all", "decline all", "отклонить все"),
    ("agree", "i agree", "согласен", "согласиться", "принимаю"),
    ("allow", "разрешить"),
    ("block", "заблокировать", "блокировать"),
    ("apply", "применить"),
    ("submit", "send", "отправить"),
    ("search", "поиск", "найти", "искать"),
    ("settings", "options", "preferences", "настройки", "параметры"),
    ("sign in", "log in", "login", "войти", "вход"),
    ("sign up", "register", "create account", "зарегистрироваться", "регистрация", "создать аккаунт"),
    ("sign out", "log out", "logout", "выйти", "выход"),
    ("download", "скачать"),
    ("upload", "загрузить"),
    ("install", "установить"),
    ("update", "обновить"),
    ("refresh", "reload", "обновить"),
    ("retry", "try again", "повторить", "попробовать снова", "попробовать еще раз"),
    ("subscribe", "подписаться"),
    ("follow", "подписаться"),
    ("like", "нравится", "мне нравится"),
    ("share", "поделиться"),
    ("reply", "ответить"),
    ("comments", "комментарии"),
    ("copy", "копировать", "скопировать"),
    ("copy link", "копировать ссылку", "скопировать ссылку"),
    ("paste", "вставить"),
    ("cut", "вырезать"),
    ("edit", "изменить", "редактировать", "правка"),
    ("delete", "удалить"),
    ("remove", "удалить", "убрать"),
    ("add", "добавить"),
    ("create", "создать"),
    ("new", "создать", "новый"),
    ("print", "печать", "распечатать"),
    ("play", "воспроизвести", "смотреть", "играть"),
    ("pause", "пауза", "приостановить"),
    ("stop", "остановить", "стоп"),
    ("menu", "меню"),
    ("home", "главная", "домой"),
    ("more", "еще", "больше"),
    ("show more", "показать еще", "показать больше"),
    ("read more", "читать далее", "читать дальше", "подробнее"),
    ("learn more", "подробнее", "узнать больше"),
    ("profile", "профиль"),
    ("my account", "account", "аккаунт", "мой аккаунт"),
    ("help", "помощь", "справка"),
    ("notifications", "уведомления"),
    ("messages", "сообщения"),
    ("friends", "друзья"),
    ("history", "история"),
    ("downloads", "загрузки"),
    ("favorites", "favourites", "избранное"),
    ("cart", "basket", "корзина"),
    ("add to cart", "add to basket", "в корзину", "добавить в корзину"),
    ("buy", "купить"),
    ("buy now", "купить сейчас"),
    ("checkout", "оформить заказ"),
    ("pay", "оплатить"),
    ("file", "файл"),
    ("view", "вид"),
    ("insert", "вставка"),
    ("tools", "инструменты"),
    ("format", "формат"),
    ("minimize", "minimise", "свернуть"),
    ("maximize", "maximise", "развернуть"),
)
_ENDINGS = re.compile(r"(?<=[а-я]{3})(?:ую|юю|ая|яя|ою|ею|ой|ей|а|я|у|ю|ы|и|е|о|ь)\b")


def _usual(name: str) -> frozenset[int]:
    """The rows of `_USUAL` a button's name is in."""
    return frozenset(n for n, names in enumerate(_USUAL) if name in names)


def _stem(name: str) -> str:
    """`name` with the endings of its Russian words off: "корзину" and "корзина" are the same button."""
    return _ENDINGS.sub("", name)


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


def _visible(element: dict, frame: tuple[int, int] | None) -> bool:
    if (
        element.get("enabled") is False
        or element.get("offscreen") is True
        or secure_element(element)
        or any(type(element.get(key)) is not int for key in ("x", "y", "w", "h"))
        or min(element["w"], element["h"]) <= 0
    ):
        return False
    x, y = center(element)
    return min(x, y) >= 0 and (frame is None or (x < frame[0] and y < frame[1]))


def _starts(label: str, name: str) -> bool:
    return label.startswith(name) and (len(label) == len(name) or not _word_character(label[len(name)]))


def pick(name: str, elements: list[dict], *, frame: tuple[int, int] | None = None, whole: bool = False) -> dict | None:
    """Prefer an exact label, then a unique whole-word prefix, in frame pixels. Then the same words with other Russian
    endings ("нажми корзину" for "Корзина"), then the usual name of the button in English or Russian ("нажми
    сохранить" for "Save"). whole: only the exact label counts."""
    name = _name(name)
    if not name:
        return None
    seen = [
        (label, el) for el in elements if element_role(el) in _ROLES and _visible(el, frame) and (label := _label(el))
    ]
    stem, usual = _stem(name), _usual(name)
    for fits in (
        lambda label: label == name,
        lambda label: not whole and _starts(label, name),
        lambda label: not whole and stem != name and _starts(_stem(label), stem),
        lambda label: bool(usual & _usual(label)),
    ):
        if found := [(label, el) for label, el in seen if fits(label)]:
            if any(a != b or not _same_control(x, y) for (a, x), (b, y) in combinations(found, 2)):
                return None
            return min((el for _, el in found), key=lambda el: el["w"] * el["h"])
    return None


def complete(name: str, elements: list[dict], *, frame: tuple[int, int] | None = None) -> bool:
    """Whether `name` is the whole label of one control and no other label goes on with the same words: "Save" next to
    "Save draft" may be only the beginning of what is being said."""
    name = _name(name)
    stem = _stem(name)
    labels = {_label(el) for el in elements if element_role(el) in _ROLES and _visible(el, frame)}
    return (
        name in labels
        and not any(label != name and (_starts(label, name) or _starts(_stem(label), stem)) for label in labels)
        and pick(name, elements, frame=frame, whole=True) is not None
    )


def skip_ad(elements: list[dict], *, frame: tuple[int, int] | None = None) -> dict | None:
    """The button that skips an ad, by its whole name: "Passer la commande", which places an order in a French shop,
    begins with the same word."""
    for name in _SKIP_NAMES:
        named = [el for el in elements if _label(el) == _name(name)]
        if (hit := pick(name, named, frame=frame)) is not None:
            return hit
    return None


def _video_duration(label: str) -> tuple[str, int] | None:
    end = len(label.rstrip(".。"))
    start, seconds, unit = end, 0, 0
    for part in reversed(list(_TIME_PART.finditer(label, 0, end))):
        if (start == end and part.end() != end) or not _TIME_JOIN.fullmatch(label[part.end() : start]):
            break
        factor = _TIME_UNITS[part.lastgroup][0]
        if factor <= unit:
            break
        start, unit = part.start(), factor
        seconds += int(part[1]) * factor
    if start != end and (title := _name(label[:start].rstrip(" ,،、，:–—-·"))):
        return title, seconds
    return None


def _below(title: dict, thumbnail: dict) -> bool:
    x, y = center(title)
    return (
        thumbnail["y"] + thumbnail["h"] <= y
        and title["y"] - (thumbnail["y"] + thumbnail["h"]) < 1.2 * thumbnail["h"]
        and thumbnail["x"] <= x < thumbnail["x"] + thumbnail["w"]
    )


def nth_video(n: int, elements: list[dict], *, frame: tuple[int, int] | None = None) -> dict | None:
    """Resolve a one-based video ordinal in thumbnail reading order."""
    if n < 1 or len(elements) >= CUT_AT:
        return None
    thumbnails = []
    titles = {}
    for element in elements:
        if element_role(element) != "link" or not _visible(element, frame) or not (label := _label(element)):
            continue
        if (duration := _video_duration(label)) is None:
            titles.setdefault(label, []).append(element)
        else:
            title, seconds = duration
            thumbnails.append((element, title, seconds))

    # Give a title to the nearest thumbnail above it when several cards use the same text.
    thumbnails.sort(key=lambda card: center(card[0])[1], reverse=True)
    videos = []
    for thumbnail, title, seconds in thumbnails:
        links = titles.get(title, [])
        target = min((link for link in links if _below(link, thumbnail)), key=lambda el: el["y"], default=None)
        if target is not None:
            links.remove(target)
        if seconds >= 60 or thumbnail["h"] <= thumbnail["w"]:
            videos.append((thumbnail, target or thumbnail))

    rows = []
    row_y, row_height = 0, 0
    for thumbnail, target in reversed(videos):
        y = center(thumbnail)[1]
        if not rows or y - row_y > min(row_height, thumbnail["h"]) / 2:
            rows.append([])
            row_y, row_height = y, thumbnail["h"]
        rows[-1].append((thumbnail, target))
    ordered = [target for row in rows for _, target in sorted(row, key=lambda card: center(card[0])[0])]
    return ordered[n - 1] if n <= len(ordered) else None
