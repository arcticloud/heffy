"""Whole-utterance shortcuts for everyday Windows and macOS commands."""

from __future__ import annotations

import json
import re
from functools import lru_cache
from importlib import resources

from . import instant, instant_lang, instant_player, instant_stems
from .commands import MAX_TYPE_CHARS
from .platforms import resolve_platform

_RECIPIENT = re.compile(
    r"^(?:письм\w*|сообщени\w*|ответ\w*|комментари\w*|маме|папе|бабушке|дедушке|сестре|брату|"
    r"другу|подруге|жене|мужу|коллеге|начальнику|ему|ей|им|мне|тебе|анн[еы]|маше|саше|пете|бобу)\b"
    r"|^@|^(?:to\s+|(?:\w+\s+)?(?:a\s+|an\s+)?(?:message|reply|email|letter)\s+to\s+)"
    r"|^(?:mom|mum|dad|my (?:friend|wife|husband|boss))\b"
    r"|^\w+\s+(?:a\s+|an\s+)?(?:message|reply|email|letter)\b"
)
_NAMED_RECIPIENT = re.compile(r"^[А-ЯЁ][а-яё]+(?:е|у|ю|и)\s+(?:привет|здравствуй|спасибо|что\b)", re.I)

_TARGETS = {
    "chrome": "(?:google )?chrome",
    "edge": "(?:microsoft )?edge",
    "firefox": "(?:mozilla )?firefox",
    "opera": "opera",
    "brave": "brave(?: browser)?",
    "yandex": "yandex(?: browser)?",
    "хром": "(?:(?:гугл|google) )?хром(?:е|а|у|ом)?",
    "эдж": "(?:майкрософт )?(?:эдж|эйдж)(?:е|а|у|ем)?",
    "файрфокс": "(?:мозилле |мозилла )?(?:файрфокс|фаерфокс|файерфокс)(?:е|а|у|ом)?",
    "опера": "опер(?:а|е|у|ой)",
    "брейв": "(?:брейв|браве|брэйв)(?:е|а|у|ом)?",
    "яндекс браузер": "яндекс(?:е|а)?(?:[ -]браузер(?:е|а|у|ом)?)?",
}
_TARGET = re.compile(
    r"^(.+?) (?:in (?:the )?|в (?:браузере )?)(?:" + "|".join(f"({pattern})" for pattern in _TARGETS.values()) + r")$"
)
_EDITORS = {"word", "winword", "excel", "powerpoint", "powerpnt", "outlook", "notepad", "wordpad", "onenote"}
# Shortcuts that only show, move or play something: nothing is lost when the person goes on speaking. After the name
# they start at the first pause, without a new picture of the screen (server/talk.py).
_EASY = frozenset(
    "youtube_play_pause youtube_fullscreen youtube_captions youtube_theater youtube_miniplayer youtube_next "
    "youtube_previous youtube_restart youtube_faster youtube_slower new_tab reopen_tab next_tab prev_tab tab_1 tab_2 "
    "tab_3 tab_4 tab_5 tab_6 tab_7 tab_8 last_tab back forward reload address_bar history downloads find_on_page "
    "zoom_in zoom_out zoom_reset fullscreen new_window private_window minimize maximize snap_left snap_right "
    "show_desktop task_view switch_window top bottom volume_up volume_down mute play_pause next_track prev_track "
    "stop_media desktop_next desktop_prev window_next_monitor window_prev_monitor windows_search notifications "
    "quick_settings emoji_panel clipboard_history".split()
)


@lru_cache(maxsize=1)
def _load():
    resource = resources.files(__package__).joinpath("instant_grammar.json")
    try:
        rows = json.loads(resource.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {}, {}, {}
    by_id = {row["id"]: row for row in rows}
    table, slots = {}, {}
    for code in instant_lang.LANGS:
        lang = instant_lang.load(code)
        for row_id in lang.everyday:
            if row_id not in by_id or row_id == "type_text":
                raise ValueError(f"{code}: invalid everyday shortcut {row_id!r}")
        for row in rows:
            templates = row.get(code) or lang.everyday.get(row["id"], ())
            if not templates:
                continue
            phrases = [phrase for template in templates for phrase in instant_lang.expand(template)]
            if "type" in row:
                slots[code] = (row, instant_lang._slot_regex(phrases, lang.fold, lang.spaces))
                continue
            for phrase in phrases:
                key = (row.get("page"), code, instant_lang._key(phrase, lang.fold, lang.spaces))
                if table.get(key, row) != row:
                    raise ValueError(f"{code}: ambiguous instant command {phrase!r}")
                table[key] = row
    return by_id, table, slots


def _in_target(row: dict, app: str | None) -> bool:
    target = row["target"]
    if target == "any":
        return True
    if not app:
        return False
    if target == "browser":
        return instant.is_browser(app)
    name = app.strip().casefold().removesuffix(".exe").strip()
    if target == "explorer":
        return name in {"explorer", "file explorer", "проводник", "finder"}
    if target in ("editor", "office"):  # office: the keys do something else in a browser
        return name.removeprefix("microsoft ") in _EDITORS or (target == "editor" and instant.is_browser(app))
    return False


def wake_allowed(rule: str, app: str | None, page: str | None = None) -> bool:
    if rule in instant_player.AMOUNT_RULES:
        return page == "youtube" and instant.is_browser(app)
    row = _load()[0].get(rule)
    return bool(row and row["wake"] and row.get("page") in (None, page) and _in_target(row, app))


@lru_cache(maxsize=2)
def _easy_keys(os: str) -> frozenset[tuple[str, ...]]:
    rows = _load()[0]
    return frozenset(tuple(sorted(rows[r]["keys"][os].split("+"))) for r in _EASY if os in rows[r]["keys"])


def easy(intent: instant.Intent, platform: str | None) -> bool:
    """A shortcut that only shows, moves or plays something (`_EASY`), a scroll or a volume."""
    if intent.kind in ("scroll", "repeat", "volume"):
        return True
    if intent.kind != "press":
        return False
    if intent.rule:
        return intent.rule in _EASY
    os = "macos" if resolve_platform(platform) == "macos" else "windows"
    return tuple(sorted(intent.keys)) in _easy_keys(os)


def anywhere(intent: instant.Intent) -> bool:
    """Volume, brightness and the lock do the same whatever program is in front."""
    return intent.kind in ("volume", "system") or intent.rule in ("volume_up", "volume_down", "mute")


def addresses_recipient(text: str) -> bool:
    folded, _ = instant_lang.fold(text, how="ru")
    return bool(_RECIPIENT.match(folded) or _NAMED_RECIPIENT.match(text))


def by_id(rule: str) -> dict | None:
    return _load()[0].get(rule) if isinstance(rule, str) else None


def _press(row: dict, os: str, app: str | None, code: str) -> instant.Intent | None:
    if not _in_target(row, app):
        return None
    if action := row.get("system"):  # no key does it: the client asks Windows
        return instant.Intent("system", text=action, lang=code, rule=row["id"]) if os == "windows" else None
    system = "windows" if os == "linux" else os
    own = row.get("firefox", {}) if (app or "").strip().lower().removesuffix(".exe").endswith("firefox") else {}
    if keys := own.get(system) or row["keys"].get(system):
        count = 5 if row["id"] in ("volume_up", "volume_down") else 1
        return instant.Intent(
            "press", keys=tuple(keys.split("+")), count=count, lang=code, rule=row["id"], page=row.get("page")
        )
    return None


def row_intent(row: dict, platform: str | None, app: str | None, code: str = "en") -> instant.Intent | None:
    if not isinstance(row, dict) or not ("keys" in row or "system" in row):
        return None
    return _press(row, resolve_platform(platform), app, code)


def match(text: str, platform: str | None, app: str | None, page: str | None = None) -> instant.Intent | None:
    if not isinstance(text, str) or not text.strip() or len(text) > MAX_TYPE_CHARS + 20:
        return None
    text = text.strip()
    if not text.isprintable():
        return None
    _, table, slots = _load()
    if not table and not slots:
        return None
    os = resolve_platform(platform)
    if page == "youtube" and instant.is_browser(app):
        for code in instant_lang.LANGS:
            folded, _ = instant_lang.fold(text, instant_lang.load(code))
            if row := table.get((page, code, folded.rstrip(".!… "))):
                return _press(row, os, app, code)
            if code in instant_player.AMOUNT_LANGS and (intent := instant_player.match(text, code)):
                return intent
    for code in instant_lang.LANGS:
        folded, where = instant_lang.fold(text, instant_lang.load(code))
        key = folded.rstrip(".!… ")
        # A speech model puts commas where it hears a pause: "сохрани, как есть".
        if row := table.get((None, code, key)) or table.get((None, code, key.replace(",", ""))):
            return _press(row, os, app, code)
        slot = slots.get(code)
        if slot is None:
            continue
        row, rx = slot
        if _in_target(row, app) and (hit := rx.fullmatch(folded)):
            start, end = hit.span(hit.lastgroup)
            arg = text[where[start] : where[end - 1] + 1]
            quoted = instant._quoted(arg)
            if quoted is None and (
                addresses_recipient(arg)
                or (
                    code == "en"
                    and start == len("type ")
                    and (instant._ARTICLE.match(arg) or instant._TASKY.search(arg))
                )
            ):
                return None
            body = arg if quoted is None else quoted
            if body and len(body) <= MAX_TYPE_CHARS:
                return instant.Intent("type", text=row["type"].format(x=body), lang=code, rule=row["id"])
    return None


@lru_cache(maxsize=1)
def _loose_ru() -> dict[str, dict]:
    rows = {key: row["id"] for (page, code, key), row in _load()[1].items() if code == "ru" and page is None}
    return {key: _load()[0][rule] for key, rule in instant_stems.by_stems(rows).items()}


def loose(text: str, platform: str | None, app: str | None) -> instant.Intent | None:
    """The Russian shortcut `text` is, whatever endings its nouns and adjectives have."""
    folded, _ = instant_lang.fold(text, instant_lang.load("ru"))
    row = _loose_ru().get(instant_stems.stems(folded.rstrip(".!… ")))
    return _press(row, resolve_platform(platform), app, "ru") if row else None


def split_target(text: str) -> tuple[str, str] | None:
    """Recognize a shortcut followed by an explicit browser destination."""
    original = text.strip().rstrip(".!… ")
    folded, where = instant_lang.fold(original, how="ru")
    suffix = _TARGET.fullmatch(folded)
    if suffix is None:
        return None
    command = original[: where[suffix.end(1) - 1] + 1]
    intent = match(command, "windows", "chrome")
    if intent is None or intent.kind != "press" or intent.lang not in ("en", "ru"):
        return None
    name = next(name for name, value in zip(_TARGETS, suffix.groups()[1:], strict=True) if value is not None)
    return name, command
