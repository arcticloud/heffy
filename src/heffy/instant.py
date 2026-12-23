"""Instant commands: a small English grammar matched before any model call.

    open <app or folder>       -> open "<name>"
    scroll up|down [N]         -> scroll X Y 0 DY   (N notches of 3 lines, default 3)
    scroll down a [full] page | page down | scroll up 2 pages | half a page
                               -> scroll X Y 0 DY   (a page is 85% of the frame height)
    next tab | previous tab    -> press control+tab | press control+shift+tab
    zoom in | zoom out         -> press cmd+= | press cmd+-   (ctrl on Windows and Linux)
    find | open the find bar | go back | go forward | reload | new tab | undo
    (and Spanish: buscar en esta página, atrás, adelante, recargar, nueva pestaña, deshacer)
                               -> press cmd+f | cmd+[ | cmd+] | cmd+r | cmd+t | cmd+z
                                  (ctrl+f, alt+left, alt+right, ctrl+r, ctrl+t, ctrl+z off macOS)
                                  all but undo only in a known browser (is_browser)
    press <key chord>          -> press <chord>
    click | double click | right click   -> at the pointer
    click <control name>       -> click the matching accessible control
    skip the ad | open the first video -> click the matching accessible control or video
    type <text>                -> type "<text>"
    again | a little more      -> within 15 s of a scroll: the same scroll
                                  (a little more: half of it)
    another page | one more page -> the same scroll again within 15 s, else one page down

    screenshot                 -> copy 0 0 W H   (the frame Heffy sees, to the clipboard)
    label <text>               -> label X Y "<text>"   (a note on the overlay, fades)
    what can I say | help      -> the list below, in the person's language
    routines | run <name> [with <words>]   -> saved routines (session.py)

The same commands in Russian, Spanish, Portuguese, German, French, Chinese,
Japanese, Korean, Arabic and Hindi come from phrase tables in data files
(instant_lang.py, instant_phrases/), read as UTF-8 and matched just as
strictly: the whole utterance or nothing.

A match becomes ordinary command lines. The session runs them through the
safety gate and its mode (dry-run, background, drive) exactly like lines a
model wrote. Anything else, including a phrase that only looks like one of
these ("open the settings and turn on dark mode", "type a reply to Anna",
or the same request said in any other language), returns None and goes to the
model as before. No model, network or key is needed for a match.
"""

from __future__ import annotations

import math
import re
import unicodedata
from dataclasses import dataclass

from . import instant_everyday, instant_grammar, instant_lang, instant_tidy, sites
from .act.keys import parse_combo
from .platforms import resolve_platform
from .commands import MAX_TYPE_CHARS, quote
from .commands import MAX_OPEN_CHARS as MAX_LINK_CHARS
from .open_links import SCHEME, instant_link, link_error

REPEAT_WINDOW_S = 15.0
NOTCH_PX = 120  # one scroll notch: 3 lines of 40 px in screenshot space
DEFAULT_NOTCHES = 3
MAX_NOTCHES = 30
MAX_OPEN_CHARS = 60
PAGE_FRACTION = 0.85  # a page: this much of the frame height, so a little context stays
MAX_PAGES = 10
MAX_LABEL_WORDS = 6  # without quotes: more words read like a task for the model
MAX_LABEL_CHARS = 80  # a note, not a page (the overlay draws up to draw.MAX_LABEL)
# Kinds that post no input: the session answers them itself.
SPOKEN = frozenset({"help", "routines", "save_hint", "clock", "date"})
CONTROL_CLICKS = frozenset({"press_named", "skip_ad", "nth_video"})

# Words that make a phrase a task for the model rather than an instant command.
_TASKY = re.compile(
    r"\b(and|then|in|into|on|onto|to|with|for|from|at|about|after|before|until|so|that|which|if)\b|[,;:!?]", re.I
)
_ARTICLE = re.compile(r"^(a|an|the|my|some|this|that|new)\b", re.I)
_OPEN_NAME = re.compile(r"^[\w .'&+~/-]+$")
_HOME_FOLDERS = frozenset({"downloads", "documents", "desktop", "pictures", "music", "videos"})
_SETTINGS_PAGE_NAMES = (
    "sound|volume|display|screen|bluetooth|wi-fi|wifi|network|internet|vpn|notifications|battery|power|storage|"
    "apps|installed apps|default apps|startup apps|date and time|time|language|keyboard|typing|mouse|touchpad|"
    "printers|camera privacy|microphone privacy|microphone|wallpaper|background|colors|dark mode|lock screen|"
    "taskbar|windows update|update|accounts|night light|about|system information"
)
_SETTINGS_PAGES = frozenset(
    form.format(name)
    for name in _SETTINGS_PAGE_NAMES.split("|")
    for form in ("{} settings", "settings {}", "{} in settings")
)
_KNOWN_APPS = (
    (frozenset(name.casefold() for name in instant_lang.load("ru").names.values()) - _HOME_FOLDERS) | _SETTINGS_PAGES
) | frozenset(
    {
        "chrome",
        "google chrome",
        "edge",
        "microsoft edge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "yandex browser",
        "notepad",
        "notepad++",
        "calculator",
        "paint",
        "terminal",
        "powershell",
        "explorer",
        "file explorer",
        "settings",
        "trash",
        "word",
        "excel",
        "powerpoint",
        "outlook",
        "onenote",
        "teams",
        "slack",
        "zoom",
        "discord",
        "telegram",
        "whatsapp",
        "spotify",
        "steam",
        "vlc",
        "obs",
        "obs studio",
        "photoshop",
        "figma",
        "notion",
        "obsidian",
        "cursor",
        "visual studio code",
        "vs code",
        "vscode",
        "visual studio",
        "blender",
        "davinci resolve",
        "capcut",
        "task manager",
        "snipping tool",
        "epic games",
        "epic games launcher",
    }
)
_POLITE = re.compile(r"^(?:please\s+|hey\s+heffy[,\s]+|heffy[,\s]+|can you\s+|could you\s+)+", re.I)
# For trailing words (also app, folder and key below), match only the last
# separator and strip the rest. On a miss, \s+ retries at every space in a run.
_PLEASE_SUFFIX = re.compile(r"\splease[.!]*$", re.I)
_SCROLL = re.compile(
    r"^scroll\s+(?:(a\s+(?:little\s+)?bit|a\s+little|slightly|a\s+lot|further)\s+)?(up|down)"
    r"(?:\s+(?:by\s+)?(\d{1,3})(?:\s+(?:times|notches|steps|lines))?"
    r"|\s+(a\s+(?:little\s+)?bit|a\s+little|slightly|a\s+lot|(?:some\s+)?more|further))?$",
    re.I,
)
# "scroll the page down", "scroll down on this page": it is always the page on the screen.
_ON_PAGE = re.compile(
    r"(?<=\w)\s+(?:(?:on|in)\s+)?(?:the|this|my)\s+(?:page|screen|window|site|website|article|list|feed)\b", re.I
)
_NUM = {"a": 1, "one": 1, "1": 1, "two": 2, "three": 3, "four": 4, "five": 5}
_PAGE_SCROLL = re.compile(
    r"^(?:scroll|go|move)\s+(up|down)\s+(?:by\s+)?"
    r"(?:(half)\s+(?:a\s+|of\s+a\s+)?|(a|one|two|three|four|five|\d{1,2})\s+(?:full\s+|whole\s+|entire\s+)?)"
    r"(?:page|screen)s?$",
    re.I,
)
_PAGE_KEY = re.compile(r"^page\s+(up|down)$", re.I)
_ANOTHER_PAGE = re.compile(r"^(?:another|one\s+more|next)\s+(?:full\s+)?(?:page|screen)$|^another(?:\s+one)?$", re.I)
_TAB = re.compile(r"^(?:(?:go|switch)\s+to\s+)?(?:the\s+)?(next|previous|prev)\s+tab$", re.I)
_ZOOM = re.compile(r"^zoom\s+(in|out)$", re.I)
_CLICK = re.compile(r"^(?:(double|right)[\s-]+)?click(?:\s+(?:here|there))?$", re.I)
_NAMED_EN = re.compile(
    r"(?P<verb>click|press|tap|hit|push)\s+(?:on\s+)?(?:the\s+)?(?P<label>.+?)(?:\s+(?:button|link|tab))?", re.I
)
_NAMED_RU = re.compile(
    r"(?P<verb>нажми(?:те)?|нажать|кликни(?:те)?|тыкни(?:те)?|ткни(?:те)?|щ[её]лкни(?:те)?|клацни|жми(?:те)?)\s+(?:(?:на|по)\s+)?"
    r"(?:(?:кнопку|ссылку|вкладку)\s+)?(?P<label>.+)",
    re.I,
)
_VIDEO_ORDINALS = {
    word: n
    for n, words in enumerate(
        (
            ("first", "первое", "первый"),
            ("second", "второе", "второй"),
            ("third", "третье", "третий"),
            ("fourth", "четвертое", "четвертый"),
            ("fifth", "пятое", "пятый"),
        ),
        1,
    )
    for word in words
}
_SKIP_EN = frozenset({"skip ad", "skip ads", "skip the ad", "skip the ads", "skip this ad"})
_SKIP_RU = frozenset(
    {"пропусти рекламу", "пропустить рекламу", "скип рекламу", "скипни рекламу", "промотай рекламу", "закрой рекламу"}
)
_VIDEO_EN = re.compile(r"(?P<verb>open|play|click(?:\s+on)?)\s+(?:the\s+)?(?P<order>[a-z]+)\s+(?P<noun>video|one)")
_VIDEO_RU = re.compile(r"(?:открой|включи|нажми(?:\s+на)?)\s+(?P<order>[а-я]+)\s+(?P<noun>видео|ролик)")
# Words that point at a control or start a second step: what is said is not the name on a button.
_NOT_A_LABEL = re.compile(
    r"\b(?:it|them|that|these|those|here|there|above|below|under|beside|near|between|next to|next (?:one|video|item)|"
    r"button|link|tab|on|key|keys)\b|"
    r"\b(?:ее|нее|его|него|их|них|им|ним|он|она|оно|это|эту|этот|эти|тот|ту|те|там|тут|сюда|здесь|"
    r"под|над|возле|около|рядом|между|вверху|внизу|сверху|снизу|ниже|выше|слева|справа|"
    r"кнопк\w*|ссылк\w*|вкладк\w*|после|потом|затем|чтобы|котор\w*)\b|"
    r"\bи\s+(?:[а-я]+(?:ть|ти|чь)|нажми|кликни|жми|открой|закрой|выбери|сделай|напиши|введи|"
    r"удали|отправь|оплати|купи|настрой|перейди|прокрути|выйди|войди|продолжи|сохрани|"
    r"подтверди|запусти|перезапусти|включи|выключи|скопируй|вставь|прими|отмени)\b|(?<=\w)\.(?=\s)"
)
# A place, a number, a colour or a size: "the red one", "первую". It may also stand in a name ("Black Friday",
# "Последние новости"): such a label is pressed only when a control is called exactly so.
_ADJ = r"(?:ый|ий|ой|ая|яя|ое|ее|ую|юю|ые|ие|ого|его|ому|ему|ым|им|ом|ем|ей|ых|их|ыми|ими)"
_DESCRIBES = re.compile(
    r"\b(?:a|an|the|my|some|this|one|another|other|left|right|top|bottom|upper|lower|middle|center|corner|previous|"
    r"first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|last|\d+(?:st|nd|rd|th)|"
    r"red|blue|green|yellow|orange|purple|pink|black|white|gr[ae]y|brown|dark|light|small|big|large|tiny)\b|"
    r"\b(?:на|по|треть(?:я|ю|е|и|ей|его|ем)|третий|\d+[-‑](?:й|я|ю|ую|ой|ая)|"
    rf"(?:лев|прав|верхн|нижн|средн|крайн|перв|втор|четверт|пят|шест|седьм|восьм|девят|десят|последн|красн|син|голуб|"
    rf"зелен|желт|оранжев|фиолетов|розов|черн|бел|сер|коричнев|маленьк|больш|кругл|квадратн){_ADJ})\b"
)
# What a description is of: "the last result", "зелёный значок".
_ANY_THING = re.compile(
    r"\b(?:items?|results?|videos?|pictures?|images?|photos?|icons?|logos?|fields?|box(?:es)?|rows?|lines?|options?|"
    r"entr(?:y|ies)|messages?|e?-?mails?|letters?|posts?|articles?|stor(?:y|ies)|songs?|tracks?|products?|pages?|"
    r"elements?|things?|menus?|windows?|checkbox(?:es)?|squares?|circles?|arrows?|signs?|symbols?|cards?|blocks?|"
    r"sections?|значо?к\w*|икон\w*|логотип\w*|результат\w*|пункт\w*|элемент\w*|строк\w*|строчк\w*|пол[ея]|картин\w*|"
    r"изображени\w*|фот\w*|видео\w*|ролик\w*|сообщени\w*|письм\w*|пост\w{0,2}|стать\w*|песн\w*|трек\w*|товар\w*|"
    r"карточк\w*|блок\w{0,2}|раздел\w*|стрел\w*|галочк\w*|квадрат\w{0,2}|круж?о?к\w*|штук\w*|меню|ок(?:но|на)|"
    r"вариант\w*|страниц\w*)\b"
)


def describes(label: str) -> bool:
    """Whether a label holds a word that also describes a control ("Black Friday"): only its whole name counts then."""
    return _DESCRIBES.search(label.casefold().replace("ё", "е")) is not None


# Common app shortcuts, English and Spanish, by exact phrasing only: anything
# longer ("find Jev on this page", "go back to the inbox") goes to the model.
# Each is one key chord, so nothing is typed and no text field is involved.
_SHORTCUT_PHRASES = {
    "find": (
        r"find|find\s+(?:on|in)\s+(?:this\s+|the\s+)?page|(?:open|show)\s+(?:the\s+)?find(?:\s+bar)?"
        r"|search\s+(?:on\s+)?(?:this|the)\s+page"
        r"|abr[ea]\s+(?:la\s+)?barra\s+de\s+b[uú]squeda|buscar\s+en\s+(?:la|esta)\s+p[aá]gina"
    ),
    "back": r"(?:go\s+)?back|go\s+back\s+a\s+page|(?:ir\s+)?atr[aá]s|vuelve\s+atr[aá]s|volver(?:\s+atr[aá]s)?|regresar",
    "forward": r"go\s+forward|(?:ir\s+)?adelante|avanzar",  # a bare "forward" could mean an email
    "reload": (
        r"(?:reload|refresh)(?:\s+(?:the|this)\s+page)?"
        r"|(?:recarga|recargar|actualiza|actualizar)(?:\s+(?:la|esta)\s+p[aá]gina)?"
    ),
    "new_tab": r"(?:open\s+)?(?:a\s+)?new\s+tab|(?:abr[ea]\s+)?(?:una\s+)?nueva\s+pesta[nñ]a",
    "undo": r"undo(?:\s+(?:that|it|this))?|deshac(?:er|e)(?:\s+eso)?",
}
_SHORTCUT = re.compile("^(?:" + "|".join(f"(?P<{name}>{rx})" for name, rx in _SHORTCUT_PHRASES.items()) + ")$", re.I)
# These keys mean something else outside a browser: cmd+r is Run in Xcode and
# Reply in Mail, cmd+[ outdents in code editors, cmd+t opens the Fonts panel
# in Mail, cmd+f finds in the source, not on a page. They run locally only
# when the app input goes to is a known browser; anywhere else (or when the
# brain does not know the app) the phrase goes to the model. Undo is global.
BROWSER_ONLY = frozenset({"find", "back", "forward", "reload", "new_tab"})
# Browser app names as the clients report them (macOS localizedName, the
# Windows and Linux target's name), lowercased, without ".exe".
_BROWSER_NAMES = frozenset(
    {
        "chrome",
        "msedge",
        "edge",
        "arc",
        "orion",
        "zen",
        "zen browser",
        "duckduckgo",
        "librewolf",
        "tor browser",
        "mullvad browser",
        "waterfox",
        "floorp",
        "vivaldi",
        "sigmaos",
        "dia",
        "comet",
        "thorium",
        "browser",
        "yandex",
        "yandex browser",
        "whale",
        "naver whale",
        "epiphany",
        "gnome web",
        "konqueror",
    }
)
# Families with channels and editions: "Google Chrome Canary", "Firefox
# Developer Edition", "Safari Technology Preview", "Microsoft Edge Beta".
_BROWSER_FAMILY = re.compile(
    r"^(?:google\s+chrome|chromium|microsoft\s+edge|mozilla\s+firefox|firefox|safari|brave(?:\s+browser)?|opera)"
    r"(?:\s.*)?$"
)


def is_browser(app: str | None) -> bool:
    """True when `app` (a reported or target app name) is a known web browser."""
    if not isinstance(app, str):
        return False
    name = re.sub(r"\.exe$", "", app.strip().lower()).strip()
    return name in _BROWSER_NAMES or bool(_BROWSER_FAMILY.match(name))


def _shortcut_keys(name: str, platform: str | None) -> tuple[str, ...]:
    mac = resolve_platform(platform) == "macos"
    if name == "back":
        return ("cmd", "[") if mac else ("alt", "left")
    if name == "forward":
        return ("cmd", "]") if mac else ("alt", "right")
    key = {"find": "f", "reload": "r", "new_tab": "t", "undo": "z"}[name]
    return ("cmd" if mac else "control", key)


_REPEAT = re.compile(
    r"^(?:(again|once\s+more|one\s+more\s+time|keep\s+going|keep\s+scrolling|scroll\s+more|more)"
    r"|((?:a\s+)?(?:little|tiny|bit|wee)(?:\s+bit)?\s+more))$",
    re.I,
)


class InstantError(ValueError):
    """A matched command that cannot run here; the message is for the user."""


@dataclass(frozen=True)
class Intent:
    # open | scroll | press | click | press_named | skip_ad | nth_video | type | repeat | label | screenshot
    # | help | routines | save_hint | run | keys | volume | clock | date | system
    kind: str
    text: str = ""  # open, press_named: the name; type, label: the text; run: what follows the verb
    keys: tuple[str, ...] = ()
    dx: int = 0
    dy: int = 0
    button: str = "left"
    count: int = 1
    scale: float = 1.0  # repeat: 1 = again, 0.5 = a little more
    pages: float = 0.0  # scroll: signed pages (down > 0); plan() turns it into pixels of the frame
    lang: str = "en"  # the language the phrase was said in (help answers in it)
    named: bool = False  # run: the phrase said "routine", so an unknown name is an error, not a task
    rule: str = ""  # the everyday shortcut row, when the phrase tables did not match
    page: str | None = None  # the site this shortcut needs
    combos: tuple[str, ...] = ()  # keys: the chords to press in order


_QUOTE_PAIRS = {
    "\u201c": "\u201d",
    "\xab": "\xbb",
    "\u201e": "\u201c",
    "\u300c": "\u300d",
    "\u300e": "\u300f",
    "\u2018": "\u2019",
    "\xbb": "\xab",
    "\u201a": "\u2018",
}


# The client capability for the launch step (TASK-OPEN-APP): the person
# picked Background ("Do it for me") but no app yet, so the session runs in
# Dry-run, and the client opens for real what the person's own `open` asks.
LAUNCH_CAPABILITY = "open.launch"
# The 0.2.4 direct launch contract: a silent paired wake request starts a
# launch without a "Heard" question, the talk key starts a direct open without
# one, and a wake task title keeps the name as heard. A client that offers
# only `open.launch` keeps the older contract (confirmed voice launches and
# the stripped request as the exact task title).
DIRECT_LAUNCH_CAPABILITY = "open.launch.direct"
# A file name the shell would run or follow, never an app name.
_LAUNCH_SUFFIX = re.compile(
    r"\.(exe|com|bat|cmd|ps1|psm1|vbs|vbe|js|jse|wsf|wsh|hta|msi|msc|msp|scr|pif|cpl|lnk|url|reg|appref-ms)$", re.I
)


def launchable(text: str) -> bool:
    """What the launch step may open for real: an http or https link, or a
    plain name the client looks up among the installed apps and the home
    folders. Never a path (`C:\\...`, `~/...`, `\\\\server`), a file with a
    program or shortcut suffix, a mail draft or any other scheme; the
    client checks the same again."""
    if not isinstance(text, str):
        return False
    t = text.strip()
    if not t or len(t) > MAX_LINK_CHARS or not t.isprintable():
        return False
    if SCHEME.match(t):
        return t.partition(":")[0].lower() in ("http", "https") and link_error(t) is None
    device = t.split(".", 1)[0].rstrip().lower()
    return (
        len(t) <= MAX_OPEN_CHARS
        and _OPEN_NAME.match(t) is not None
        and not any(c in t for c in "/\\~:")
        and not t.startswith(("-", "."))
        and not t.endswith(".")
        and re.fullmatch(r"(?:con|prn|aux|nul|(?:com|lpt)[1-9¹²³])", device) is None
        and _LAUNCH_SUFFIX.search(t) is None
    )


def _quoted(s: str) -> str | None:
    s = s.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'“":
        return s[1:-1]
    if len(s) >= 2 and _QUOTE_PAIRS.get(s[0]) == s[-1]:
        return s[1:-1]
    return None


def match(
    text: str,
    *,
    last_scroll: tuple[float, int, int] | None = None,
    now: float | None = None,
    platform: str | None = None,
    app: str | None = None,
    page: str | None = None,
) -> Intent | None:
    """The instant command `text` asks for, or None (send it to the model).

    `last_scroll` is (time, dx, dy) of the last scroll that ran in this
    session; "again" and "a little more" match only within 15 s of it.
    `platform` (session.create; None: the brain's own OS): zoom uses ctrl off macOS.
    `app` is the app input goes to (the target app, else the frontmost app
    the client reports; None: unknown). Find, back, forward, reload and new
    tab match only when it is a known browser (BROWSER_ONLY).
    """
    if not isinstance(text, str) or "\n" in text.strip() or len(text) > MAX_TYPE_CHARS + 16:
        return None
    return _read(text, last_scroll=last_scroll, now=now, platform=platform, app=app, page=page)[1]


def _read(text: str, **where) -> tuple[str, Intent | None]:
    """The words an intent was read from: `text`, the plain command inside it, or the open of a site whose name the
    speech model wrote by ear ("open Pin Arrest" is "open Pinterest")."""
    said, found = _read_as_written(text, **where)
    if found is None or found.kind == "open" and not _named(found) and not SCHEME.match(found.text):
        for words in dict.fromkeys((text, instant_tidy.plain(text) or text)):
            site = _heard_site(words, found)
            if site is not None and (meant := _match_once(site, **where)) is not None and _named(meant):
                return site, meant
    return said, found


def _heard_site(text: str, found: Intent | None) -> str | None:
    """`text` as the open of the site it means, when a speech model wrote the site's name by ear."""
    asked = [("en", found.text)] if found is not None else []
    for lang, opening in (("en", _EN_OPEN), ("ru", _RU_OPEN)):
        if hit := opening.fullmatch(_site_request(text, lang)):
            asked.insert(0, (lang, _sentence_name(hit[1])))
    for lang, name in asked:
        if len(name) <= MAX_OPEN_CHARS and (site := sites.heard_name(name)):
            return f"{'открой' if lang == 'ru' else 'open'} {site[0].upper()}{site[1:]}"
    return None


def _read_as_written(text: str, **where) -> tuple[str, Intent | None]:
    """`text`, or the plain command inside it ("а теперь открой там Пинтерест" is "открой Пинтерест") when only that
    reads as one, or as the open of a site or an app known by name."""
    if video := _video_request(text):
        return text, video
    found = _match_once(text, **where)
    plain = instant_tidy.plain(text)
    if plain is not None and (found is None or found.kind == "open") and _video_request(plain) is None:
        short = _match_once(plain, **where)
        if short is not None and (found is None or _named(short) and short.text != found.text):
            return plain, short
    if found is None:
        found = _match_repeated_open(text, platform=where.get("platform"), app=where.get("app"))
    found = found or _shortcut_by_ear(text, **where)
    return text, found or _press_named(text) or (_press_named(plain) if plain is not None else None)


def _shortcut_by_ear(text: str, **where) -> Intent | None:
    """A shortcut with words around it that change nothing ("обнови страницу ещё разок"), or with endings the speech
    model did not catch ("прокрути страниц вниз"): the second only for what shows, moves or plays something, never
    for what closes, deletes or saves."""
    if (said := instant_tidy.shortcut(text)) is None:
        return None
    platform, app = where.get("platform"), where.get("app")
    for found in (instant_grammar.match(said, platform, app), _match_once(said, **where)):
        if found is not None and (
            found.kind in ("scroll", "repeat", "volume") or (found.rule and found.kind in ("press", "system"))
        ):
            return found
    if found := instant_grammar.loose(said, platform, app):
        return found if instant_grammar.easy(found, platform) or found.rule.startswith("brightness") else None
    if hit := instant_lang.loose(said):
        found = _from_hit(hit, last_scroll=where.get("last_scroll"), now=where.get("now"), platform=platform, app=app)
    return found if found is not None and found.kind in ("scroll", "repeat") else None


def _video_request(text: str) -> Intent | None:
    said = " ".join(text.split()).casefold().replace("ё", "е")
    for lang, skips, ordinal in (
        ("en", _SKIP_EN, _VIDEO_EN),
        ("ru", _SKIP_RU, _VIDEO_RU),
    ):
        request = _site_request(said, lang).rstrip(" .!…")
        if request in skips:
            return Intent("skip_ad", lang=lang)
        if (hit := ordinal.fullmatch(request)) and (n := _VIDEO_ORDINALS.get(hit["order"])):
            if hit["noun"] != "one" or hit["verb"] == "play":
                return Intent("nth_video", count=n, lang=lang)
    return None


# Button labels that hold a word _TASKY reads as the start of a longer request.
_LABEL_IDIOM = re.compile(
    r"(?:sign|log|check|opt) in|(?:sign|log) in with (?:google|apple|facebook|microsoft|github)|"
    r"continue with (?:google|apple|facebook|microsoft|github|email)|add to (?:cart|bag|basket|playlist|favou?rites)|"
    r"back to top|read about|learn about|go to cart",
    re.I,
)


_QUOTED_LABEL = re.compile(r"[\"“”„«]([^\"“”„«»]+)[\"“”„»]")


def _press_named(text: str) -> Intent | None:
    said = text.strip().rstrip(" .…")
    match = _NAMED_EN.fullmatch(said)
    lang = "en"
    if match is None:
        match = _NAMED_RU.fullmatch(said)
        lang = "ru"
    if match is None:
        return None
    label = " ".join(match["label"].split())
    if inside := _QUOTED_LABEL.fullmatch(label):
        label = " ".join(inside[1].split())
    low = label.casefold().replace("ё", "е")
    if (
        not 1 <= len(label) <= 60
        or len(label.split()) > 5
        or not any(c.isalnum() for c in label)
        or (_TASKY.search(label) and not _LABEL_IDIOM.fullmatch(label))
        or _NOT_A_LABEL.search(low)
        or not re.search(r"\w", _ANY_THING.sub("", rest) if (rest := _DESCRIBES.sub("", low)) != low else low)
        or (match["verb"].casefold() == "press" and "+" in label)
    ):
        return None
    return Intent("press_named", text=label, lang=lang)


def _named(intent: Intent) -> bool:
    """An open of a site or an app known by name."""
    return intent.kind == "open" and (
        sites.known_url(intent.text) or " ".join(intent.text.casefold().split()) in _KNOWN_APPS
    )


def spoken_command(text: str, platform: str | None = None) -> str:
    """`text`, or the plain command inside it when only that names what to open: the client compares a launch
    with these words, so they are the title of the task."""
    if not isinstance(text, str) or "\n" in text.strip() or len(text) > MAX_TYPE_CHARS + 16:
        return text
    said, found = _read(text, platform=platform)
    if found is None or found.kind != "open":
        return text
    if found.lang == "en" and not SCHEME.match(found.text) and found.text.casefold() not in said.casefold():
        return f"open {found.text}"  # "Open VS Code": the client knows the app by its full name
    return said


_EN_OPEN = re.compile(r"(?:open(?:\s+up)?|go\s+to|visit|launch|start|switch\s+to)\s+(.+)", re.I)
_RU_EXTRA = r"открой\s+мне|переключись\s+на|перейди\s+в|(?:зайди|заходи)\s+(?:на|в)|перейди\s+на"
_RU_OPEN = re.compile(
    rf"(?:{_RU_EXTRA}|открой|открыть|запусти|запустить)(?:\s+сайт)?\s+(.+)",
    re.I,
)
_CREATE = {
    "en": re.compile(r"(?:create|make|start)\s+(.+)", re.I),
    "ru": re.compile(r"(?:создай|создать|сделай)\s+(.+)", re.I),
}
_RU_POLITE = re.compile(r"^(?:пожалуйста\s*,\s*|(?:хеффи|хэффи|heffy)[,\s]+)+", re.I)
_RU_PLEASE_SUFFIX = re.compile(r"\sпожалуйста[.!]?$", re.I)
_RU_APP_OPEN = re.compile(rf"({_RU_EXTRA})(\s+сайт)?\s+(.+)", re.I)


def _site_request(text: str, lang: str) -> str:
    lead, trail = (_POLITE, _PLEASE_SUFFIX) if lang == "en" else (_RU_POLITE, _RU_PLEASE_SUFFIX)
    request = lead.sub("", text.strip())
    if please := trail.search(request):
        request = request[: please.start()].rstrip().removesuffix(",")
    return request.strip()


def _sentence_name(name: str) -> str:
    return name[:-1] if name.endswith((".", "!")) else name


def _search_site(request: str, lang: str) -> str | None:
    if lang == "en":
        if found := re.fullmatch(r"google\s+(.+)", request, re.I):
            name = _sentence_name(request)
            if sites.site_url(name) or re.match(r"google\s+(?:chrome|it|this|that)\b", name, re.I):
                return None  # "Google Chrome", "Google Maps": a name, not a search
            return sites.search_url("google", found[1])
        if found := re.fullmatch(r"search\s+(.+?)\s+for\s+(.+)", request, re.I):
            if url := sites.search_url(found[1], found[2]):
                return url
        suffix = r"(?:search\s+for|find)\s+(.+)\s+(?:on|in)\s+(.+)"
    else:
        if found := re.fullmatch(r"загугли\s+(.+)", request, re.I):
            return sites.search_url("google", found[1])
        if found := re.fullmatch(r"найди\s+(?:на|в)\s+(.+)", request, re.I):
            body = found[1]
            # Try the longest site name first ("яндекс карты", not "яндекс").
            for gap in reversed(list(re.finditer(r"\s+", body))):
                name = body[: gap.start()]
                if sites.site_url(name):
                    return sites.search_url(name, _sentence_name(body[gap.end() :]))
        suffix = r"(?:найди|поищи|включи)\s+(.+)\s+(?:на|в)\s+(.+)"
    if found := re.fullmatch(suffix, request, re.I):
        url = sites.search_url(_sentence_name(found[2]), found[1])
        if lang == "ru" and request.casefold().startswith("включи ") and url != sites.search_url("youtube", found[1]):
            return None
        return url
    return None


def _site_intent(text: str) -> Intent | None:
    if len(text) > 600:
        return None
    for lang, opening in (("en", _EN_OPEN), ("ru", _RU_OPEN)):
        request = _site_request(text, lang)
        if found := opening.fullmatch(request):
            name = found[1]
            if url := sites.open_url(_sentence_name(name)):
                return Intent("open", text=url, lang=lang)
        if found := _CREATE[lang].fullmatch(request):
            if url := sites.new_page_url(_sentence_name(found[1])):
                return Intent("open", text=url, lang=lang)
        if url := _search_site(request, lang):
            return Intent("open", text=url, lang=lang)
    return None


def _match_once(
    text: str,
    *,
    last_scroll: tuple[float, int, int] | None = None,
    now: float | None = None,
    platform: str | None = None,
    app: str | None = None,
    page: str | None = None,
) -> Intent | None:
    """One request in the English grammar or the phrase tables (no repeat split)."""
    grammar = instant_grammar.match(text, platform, app, page=page) if page else None
    if grammar is not None and grammar.page == page:
        return grammar
    alias = _site_intent(text)
    if alias is not None:
        # A verb at the end can turn "Google Maps ..." into a site open.
        if sites.searching(alias.text) and not _scheme_residue(text):
            for hit in instant_lang.matches(text):
                if (
                    hit.command == "open"
                    and hit.lang not in ("en", "ru")
                    and (opened := _open_intent(hit.lang, hit.arg or ""))
                    and sites.known_url(opened.text)
                ):
                    return opened
        return alias
    found = _match_en(text, last_scroll=last_scroll, now=now, platform=platform, app=app)
    if found is not None and found.kind != "open":
        return found
    if extra := _RU_APP_OPEN.fullmatch(_site_request(text, "ru")):
        head = " ".join(extra[1].casefold().split())
        data = _open_intent("ru", _sentence_name(extra[3]))
        if data is not None:
            if head == "перейди в" and data.text.casefold() == "settings":
                return None  # the settings of the app on screen
            exact = extra[2] or head in {"зайди в", "зайди на", "заходи в", "заходи на", "перейди на"}
            if not exact or data.text.casefold() in _KNOWN_APPS:
                return data
        # Not an app: the phrase tables may know it ("перейди на следующую вкладку").
    # "abre os downloads": the English and Spanish rules read a name "os
    # downloads", the Portuguese table reads the Downloads folder. A folder or
    # app a table knows wins, then the first reading.
    first = None
    hits = list(instant_lang.matches(text))
    if any(h.command == "label" and _label_reads_like_task(h) for h in hits):
        # One language reads "label this email as important" as a task: so
        # do they all ("label" is a word in English and German alike).
        hits = [h for h in hits if h.command != "label"]
    for hit in hits:
        data = _from_hit(hit, last_scroll=last_scroll, now=now, platform=platform, app=app)
        if data is None:
            continue
        if data.kind != "open":
            return data
        if _scheme_residue(text):
            continue  # "открой ms-settings:" is refused as "open ms-settings:" is
        if sites.known_url(data.text):
            return data
        named = instant_lang.open_name(hit.lang, hit.arg or "")
        if named is not None and named.known:
            return data
        first = first or data
    found = found or first
    if not page:
        grammar = instant_grammar.match(text, platform, app)
    if found is not None and found.kind == "open" and (grammar or instant_grammar.match(text, platform, "chrome")):
        # An exact shortcut like "open an incognito window" is not an app name.
        return grammar
    return found or grammar or instant_everyday.match(text, platform=platform)


_QUOTE_MARKS = frozenset("\"'\u201c\u201d\u2018\u2019\u00ab\u00bb\u201e\u300c\u300d\u300e\u300f")
_TERMINAL_MARKS = " .!?\u2026\u3002\uff01\uff1f"
_REPEATED_OPEN_APPS = frozenset(
    {"edge", "microsoft edge", "chrome", "google chrome", "firefox", "notepad", "calculator", "paint"}
)
_REPEATED_OPEN_VERBS = (
    "open",
    "\u043e\u0442\u043a\u0440\u043e\u0439",
    "\u043e\u0442\u043a\u0440\u044b\u0442\u044c",
    "\u0437\u0430\u043f\u0443\u0441\u0442\u0438",
    "\u0437\u0430\u043f\u0443\u0441\u0442\u0438\u0442\u044c",
)


def _known_repeated_app(name: str) -> bool:
    return name.casefold() in _REPEATED_OPEN_APPS


def _repeated_open_intent(clause: str, *, platform: str | None, app: str | None) -> Intent | None:
    if any(q in clause for q in _QUOTE_MARKS):
        return None
    head = clause.lstrip().casefold()
    verb = next((v for v in _REPEATED_OPEN_VERBS if head.startswith(v)), None)
    if verb is None or (len(head) > len(verb) and not head[len(verb)].isspace()):
        return None
    found = _match_once(clause, platform=platform, app=app)
    if found is None or found.kind != "open" or found.lang not in ("en", "ru"):
        return None
    text = found.text.strip()
    if not text or SCHEME.match(text) or not launchable(text) or not _known_repeated_app(text):
        return None
    if _TASKY.search(text) or _ARTICLE.match(text):
        return None
    return found


def _match_repeated_open(text: str, *, platform: str | None, app: str | None) -> Intent | None:
    """Exactly two identical simple known-app opens joined by one comma:
    "Открой Эдж, открой Эдж." or "Open Edge, open Edge." Case and terminal
    punctuation may differ. Both clauses are parsed on their own; anything
    else (links, quotes, unknown names, tasks, extra words) returns None."""
    s = text.strip()
    if s.count(",") != 1 or any(q in s for q in _QUOTE_MARKS):
        return None
    left, right = (part.strip() for part in s.split(",", 1))
    left = left.rstrip(_TERMINAL_MARKS).strip()
    right = right.rstrip(_TERMINAL_MARKS).strip()
    if not left or not right:
        return None
    if " ".join(left.split()).casefold() != " ".join(right.split()).casefold():
        return None
    first = _repeated_open_intent(left, platform=platform, app=app)
    second = _repeated_open_intent(right, platform=platform, app=app)
    if first is None or second is None:
        return None
    if first.text.strip().casefold() != second.text.strip().casefold():
        return None
    return first


def _scheme_residue(text: str) -> bool:
    """The request ends in a colon, as a link scheme does (`ms-settings:`,
    `shell:`). English keeps that colon in the name, so `launchable` refuses
    it; the other languages trim sentence marks off the name, so the colon
    must be seen here, before the trim (merge 7 seam 1)."""
    return text.rstrip(" .!\u3002\uff01\u2026").endswith((":", "\uff1a"))


def _label_reads_like_task(hit) -> bool:
    """An unquoted label that reads like a task in its language or in English."""
    arg = (hit.arg or "").strip()
    if _quoted(arg) is not None:
        return False
    return any(instant_lang.reads_like_task(code, arg, max_words=MAX_LABEL_WORDS) for code in {hit.lang, "en"})


def _recent(last_scroll, now) -> tuple[int, int] | None:
    """(dx, dy) of a scroll in the last 15 s, else None."""
    if last_scroll is None or now is None:
        return None
    t, dx, dy = last_scroll
    return (dx, dy) if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy) else None


_DATA_SCROLL = {
    "scroll_down": DEFAULT_NOTCHES,
    "scroll_up": -DEFAULT_NOTCHES,
    "scroll_down_bit": 1,
    "scroll_up_bit": -1,
    "scroll_down_lot": 8,
    "scroll_up_lot": -8,
}
_DATA_PRESS = {"next_tab": ("control", "tab"), "prev_tab": ("control", "shift", "tab")}


def _from_hit(hit, *, last_scroll, now, platform, app) -> Intent | None:
    """The intent a phrase-table hit stands for, by the same rules as the
    English grammar: browser keys only in a browser, a repeat only within 15 s
    of a scroll, typed text only when it is quoted."""
    c, lang = hit.command, hit.lang
    if c in _DATA_SCROLL:
        return Intent("scroll", dy=_DATA_SCROLL[c] * NOTCH_PX, lang=lang)
    if c in ("page_down", "page_up"):
        return Intent("scroll", pages=1.0 if c == "page_down" else -1.0, lang=lang)
    if c in ("again", "little_more"):
        if (recent := _recent(last_scroll, now)) is None:
            return None  # "more (in Russian)" means nothing without a scroll just before
        return Intent("repeat", dx=recent[0], dy=recent[1], scale=0.5 if c == "little_more" else 1.0, lang=lang)
    if c == "another_page":
        if (recent := _recent(last_scroll, now)) is not None:
            return Intent("repeat", dx=recent[0], dy=recent[1], lang=lang)
        return Intent("scroll", pages=1.0, lang=lang)
    if c in _DATA_PRESS:
        return Intent("press", keys=_DATA_PRESS[c], lang=lang)
    if c in ("zoom_in", "zoom_out"):
        shortcut = "cmd" if resolve_platform(platform) == "macos" else "control"
        return Intent("press", keys=(shortcut, "=" if c == "zoom_in" else "-"), lang=lang)
    shortcut = {"new_tab": "new_tab", "back": "back", "forward": "forward", "reload": "reload", "find": "find"}
    if c in shortcut or c == "undo":
        name = shortcut.get(c, "undo")
        if name in BROWSER_ONLY and not is_browser(app):
            return None
        return Intent("press", keys=_shortcut_keys(name, platform), lang=lang)
    if c == "click":
        return Intent("click", lang=lang)
    if c == "double_click":
        return Intent("click", count=2, lang=lang)
    if c == "right_click":
        return Intent("click", button="right", lang=lang)
    if c in ("screenshot", "help", "routines"):
        return Intent(c, lang=lang)
    arg = (hit.arg or "").strip()
    if c == "save_hint":
        return Intent("save_hint", lang=lang)
    if c in ("run", "run_named"):
        if not arg or len(arg) > 200 or not arg.isprintable():
            return None
        return Intent("run", text=arg, lang=lang, named=c == "run_named")
    if c == "label":
        body = _quoted(arg)
        if _label_reads_like_task(hit):
            return None  # "label the photos by date and move them" is a task
        body = (arg if body is None else body).strip()
        if not body or len(body) > MAX_LABEL_CHARS or not body.isprintable():
            return None
        return Intent("label", text=body, lang=lang)
    if c == "type":
        # Only quoted text: "write a letter to Anna" in Russian is a task for
        # the model; the same verb with quoted words types these words.
        body = _quoted(arg)
        if not body or len(body) > MAX_TYPE_CHARS or "\n" in body or not body.isprintable():
            return None
        return Intent("type", text=body, lang=lang)
    if c == "press":
        words = re.sub(r"\s(key|keys)$", "", arg, flags=re.I).replace("+", " ").split()
        if not words or len(words) > 5:
            return None
        keys = parse_combo("+".join(words))
        return Intent("press", keys=tuple(keys), lang=lang) if keys is not None else None
    if c == "open":
        return _open_intent(lang, arg)
    return None


_LATIN_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9 .'&+-]*$")
_NATIVE_NAME = re.compile(r"^[^\W_][\w .'-]*$")
# Languages whose app names are words between spaces, with a list of the
# words that make a request a task; the rest open only the names they list.
_NATIVE_OPEN = frozenset({"ru", "es", "pt", "fr"})
# German writes every noun with a capital ("Letzte Rechnung \u00f6ffnen" is
# "open the last invoice"), so a capital letter says nothing about an app:
# German opens only the apps and folders its table names.
_KNOWN_OPEN_ONLY = frozenset({"de"})


def _mixed_scripts(name: str) -> bool:
    """Letters of two scripts in one name ("This аnd" with a Cyrillic а):
    a real program name is written in one."""
    scripts = {unicodedata.name(c, "?").split()[0] for c in name if c.isalpha()}
    return len(scripts) > 1


def _open_intent(lang: str, arg: str) -> Intent | None:
    other_language = lang not in ("en", "ru")
    # Check the whole name first: an article may be part of a site's name.
    if other_language and (url := sites.open_url(arg)):
        return Intent("open", text=url, lang=lang)
    if not any(c.isspace() for c in arg) and (link := instant_link(arg)) and link.startswith("https://"):
        return Intent("open", text=link, lang=lang)
    found = instant_lang.open_name(lang, arg)
    if found is None:
        return None
    name = found.name
    if other_language and name != arg and (url := sites.open_url(name)):
        return Intent("open", text=url, lang=lang)
    if found.known:
        return Intent("open", text=found.known, lang=lang)
    if (
        lang in _KNOWN_OPEN_ONLY
        or found.tasky
        or len(name) > MAX_OPEN_CHARS
        or len(name.split()) > 3
        or (lang == "ru" and name.casefold().replace("ё", "е") in _VIDEO_ORDINALS)
    ):
        return None
    if _LATIN_NAME.match(name):
        # Latin letters: the English rules ("open Chrome" in any language).
        if _ARTICLE.match(name) or _TASKY.search(name):
            return None
        return Intent("open", text=name, lang=lang)
    if (
        lang in _NATIVE_OPEN
        and _NATIVE_NAME.match(name)
        and name[0].isupper()
        and not _mixed_scripts(name)
        # An accented or look-alike letter does not get a task past the
        # English rules ("abre Thís and That").
        and not (_ARTICLE.match(name) or _TASKY.search(name))
    ):
        # A name as written, with its capital letter ("Yandex Browser" in
        # Russian letters); lower-case words ("the last download") go to the model.
        return Intent("open", text=name, lang=lang)  # a native name: the Start menu's own name
    return None


def open_head(text: str) -> str | None:
    """The words an instant `open` phrase says before its target: "открой" for
    "открой Edge", "open" for "open Google Chrome" and for "please open Edge"
    (a polite lead is dropped with the parser's own rules). None when `text`
    does not read as one open of a name said at its end: no verb is ever
    inherited from it. The early act uses this to give the words that follow
    a finished open the same verb ("open Edge and Pinterest" opens Pinterest
    the same direct way, server/early_act.py)."""
    s = " ".join((text or "").split())
    if not s or (intent := match(text)) is None or intent.kind != "open":
        return None
    s = spoken_command(s)
    for lang, opening in (("en", _EN_OPEN), ("ru", _RU_OPEN)):
        plain = _site_request(s, lang)
        if m := opening.fullmatch(plain):
            return plain[: m.start(1)].rstrip() or None
    for hit in instant_lang.matches(s):
        if hit.command != "open":
            continue
        arg = " ".join((hit.arg or "").split())
        if arg and s.casefold().endswith(arg.casefold()):
            head = s[: len(s) - len(arg)].strip()
            if head:
                return head
        return None  # the name is not the end of what was said: no safe head
    return None


def clear_target(intent: Intent, said: str) -> bool:
    """True when a matched open names ONE clear thing: a web address, a name
    of one word, or a folder or app a phrase table names ("Microsoft Edge").
    Longer free words ("cat pictures") parse as an open too, but they are a
    matter for the model: the early act never inherits the open verb onto
    them."""
    t = (intent.text or "").strip()
    if not t or not launchable(t):
        return False
    if SCHEME.match(t) or " " not in t:
        return True
    if " ".join(t.casefold().split()) in _KNOWN_APPS:
        return True
    return any(
        (found := instant_lang.open_name(code, said)) is not None and found.known is not None
        for code in instant_lang.LANGS
    )


def _match_en(
    text: str,
    *,
    last_scroll: tuple[float, int, int] | None = None,
    now: float | None = None,
    platform: str | None = None,
    app: str | None = None,
) -> Intent | None:
    """The English grammar (module docstring)."""
    # Do this before stripping sentence punctuation: a final dot or ! may
    # belong to the address. Keep multi-part requests on the planner path.
    request = _POLITE.sub("", text.strip())
    if please := _PLEASE_SUFFIX.search(request):
        request = request[: please.start()].rstrip().removesuffix(",")
    if match_open := _EN_OPEN.fullmatch(request):
        rest = match_open[1]
        quoted = _quoted(rest)
        if quoted is not None or not any(c.isspace() for c in rest):
            link = instant_link(quoted or rest)
            # A dictated sentence ends in a full stop: "Open Amazon.com."
            # Retry an unquoted bare name without one trailing period, and
            # keep the result only when it is an https link to a host with a
            # real TLD. Quoted addresses and anything with a path, query or
            # fragment keep the period, which may belong to the address.
            # App names win: "Notes." and "Safari.app." are no host, so they
            # stay app names below. The retry runs before accepting a
            # scheme-like reading ("example.org:8443." reads as a scheme).
            if (
                quoted is None
                and rest.endswith(".")
                and not any(c in rest for c in "/#?")
                and (link is None or not link.startswith("https://"))
            ):
                retry = instant_link(rest[:-1])
                if retry is not None and retry.startswith("https://"):
                    link = retry
            if link:
                return Intent("open", text=link)
    s = request.replace("’", "'").rstrip(" .!").strip()
    if not s:
        return None
    low = s.lower()
    # Split the verb on any whitespace run, not just a literal space: pasted
    # or dictated text may carry a tab or nonbreaking space after the verb
    # ("press\tcmd+t"), which must not send the command to the model (#422).
    verb_match = re.match(r"^(\S+)(?:\s+(.*))?$", s, re.S)
    if verb_match is None:
        return None
    verb = verb_match.group(1).lower()
    rest = (verb_match.group(2) or "").strip()

    # Quoted words are text to act on, never a shortcut ("search 'undo'").
    if not any(q in s for q in "\"'“”‘«»"):
        # Dictation and some keyboards send decomposed accents ("atra" plus a
        # combining acute), which the phrases below never match. Normalise
        # only this copy: the text that gets typed must stay as it was sent.
        m = _SHORTCUT.match(unicodedata.normalize("NFC", low).lstrip("¡¿").strip())
        if m and m.lastgroup:
            if m.lastgroup in BROWSER_ONLY and not is_browser(app):
                # Not here, and not as anything else either: "open the find
                # bar" must not become `open "find bar"`.
                return None
            return Intent("press", keys=_shortcut_keys(m.lastgroup, platform))

    if verb == "type" and rest:
        q = _quoted(rest)
        if q is not None:
            body = q
        else:
            # Unquoted: literal text only when it does not read like a task
            # ("type a reply to Anna" goes to the model; quote it to type it).
            body = rest
            if _ARTICLE.match(body) or _TASKY.search(body) or instant_grammar.addresses_recipient(body):
                return None
        if not body or len(body) > MAX_TYPE_CHARS or "\n" in body or not body.isprintable():
            return None
        return Intent("type", text=body)

    m = _TAB.match(low)
    if m:
        keys = ("control", "tab") if m.group(1) == "next" else ("control", "shift", "tab")
        return Intent("press", keys=keys)

    if (opening := _EN_OPEN.fullmatch(s)) and not s.casefold().startswith("visit "):
        rest = opening[1]
        name = re.sub(r"^(the|my)\s+", "", rest, flags=re.I).strip()
        name = re.sub(r"\s(app|application)$", "", name, flags=re.I).strip()
        name = re.sub(r"\sfolder$", "", name, flags=re.I).strip()
        key = " ".join(name.casefold().split())
        if platform in (None, "windows") and key in _SETTINGS_PAGES:
            return Intent("open", text=name)
        if (
            not name
            or len(name) > MAX_OPEN_CHARS
            or len(name.split()) > 4
            or not _OPEN_NAME.match(name)
            or _ARTICLE.match(name)
            or _TASKY.search(name)
            or name.lower() in {"tab", "window", "it", "this", "that", "up", "a new tab", "new tab"}
            or key in _VIDEO_ORDINALS
            or (key.endswith(" one") and key.removesuffix(" one") in _VIDEO_ORDINALS)
        ):
            return None
        if verb == "open":
            if name.casefold().endswith((" door", " doors")) or name.casefold().startswith(
                ("next page", "previous page")
            ):
                return None
        elif key in _HOME_FOLDERS:
            if verb != "go":
                return None
        elif key not in _KNOWN_APPS or (verb == "go" and key == "settings"):
            return None
        return Intent("open", text="Visual Studio Code" if key == "vs code" else name)

    m = _SCROLL.match(_ON_PAGE.sub("", low, count=1) if verb == "scroll" else low)
    if m:
        sign = 1 if m.group(2) == "down" else -1
        notches = DEFAULT_NOTCHES
        if m.group(3):
            notches = int(m.group(3))
            if not 1 <= notches <= MAX_NOTCHES:
                return None
        elif word := m.group(4) or m.group(1):
            notches = 8 if "lot" in word else DEFAULT_NOTCHES if word.endswith(("more", "further")) else 1
        return Intent("scroll", dy=sign * notches * NOTCH_PX)

    m = _PAGE_SCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "down" else -1
        if m.group(2):
            return Intent("scroll", pages=sign * 0.5)
        n = _NUM.get(m.group(3)) or int(m.group(3))
        if not 1 <= n <= MAX_PAGES:
            return None
        return Intent("scroll", pages=float(sign * n))

    m = _PAGE_KEY.match(low)
    if m:
        return Intent("scroll", pages=1.0 if m.group(1) == "down" else -1.0)

    if _ANOTHER_PAGE.match(low):
        if last_scroll is not None and now is not None:
            t, dx, dy = last_scroll
            if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
                return Intent("repeat", dx=dx, dy=dy)
        if low.startswith("another") and "page" not in low and "screen" not in low:
            return None  # a bare "another" means nothing without a scroll just before
        return Intent("scroll", pages=1.0)

    m = _ZOOM.match(low)
    if m:
        shortcut = "cmd" if resolve_platform(platform) == "macos" else "control"  # ctrl on Windows and Linux
        return Intent("press", keys=(shortcut, "=") if m.group(1) == "in" else (shortcut, "-"))

    if verb == "press" and rest:
        chord = re.sub(r"^(the\s+)", "", rest, flags=re.I)
        chord = re.sub(r"\s(key|keys)$", "", chord, flags=re.I).strip()
        words = chord.replace("+", " ").split()
        if not words or len(words) > 5:
            return None
        keys = parse_combo("+".join(words))
        if keys is None:
            return None
        return Intent("press", keys=tuple(keys))

    m = _CLICK.match(low)
    if m:
        modifier = m.group(1)
        if modifier == "double":
            return Intent("click", count=2)
        if modifier == "right":
            return Intent("click", button="right")
        return Intent("click")

    m = _REPEAT.match(low)
    if m and last_scroll is not None and now is not None:
        t, dx, dy = last_scroll
        if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
            return Intent("repeat", dx=dx, dy=dy, scale=0.5 if m.group(2) else 1.0)
    return None


def _scaled(v: int, k: float) -> int:
    """`v` times `k`, at least one 40 px line, same direction."""
    if not v:
        return 0
    return int(math.copysign(max(40, round(abs(v) * k)), v))


def plan(intent: Intent, width: int, height: int, pointer: tuple[int, int] | None = None) -> list[str]:
    """Command lines for `intent` on a frame of `width` x `height` pixels.

    `pointer` is the user's pointer in that frame's pixels, or None when it
    is unknown or outside the frame. Scrolls land at the pointer when known
    (the pointer then does not jump), else at the frame centre. A click
    needs the pointer.
    """
    if intent.kind == "system":
        return [f"system {intent.text}"]
    if width <= 0 or height <= 0:
        raise InstantError("no screen frame yet")
    if pointer is not None and not (0 <= pointer[0] < width and 0 <= pointer[1] < height):
        pointer = None
    x, y = pointer if pointer is not None else (width // 2, height // 2)
    k = intent.kind
    if k == "scroll":
        dy = intent.dy
        if intent.pages:
            dy = int(math.copysign(max(NOTCH_PX, round(abs(intent.pages) * height * PAGE_FRACTION)), intent.pages))
        return [f"scroll {x} {y} {intent.dx} {dy}"]
    if k == "repeat":
        return [f"scroll {x} {y} {_scaled(intent.dx, intent.scale)} {_scaled(intent.dy, intent.scale)}"]
    if k == "press":
        return ["press " + "+".join(intent.keys)] * intent.count
    if k == "keys":
        return [f"press {combo}" for combo in intent.combos]
    if k == "volume":
        # The Windows volume keys move the level 2% each: down to 0, then up to the level.
        return ["press volumedown"] * 50 + ["press volumeup"] * round(intent.count / 2)
    if k == "type":
        return ["type " + quote(intent.text)]
    if k == "open":
        if error := link_error(intent.text):
            raise InstantError(error)
        if len(intent.text) > MAX_LINK_CHARS:
            raise InstantError(f"open address exceeds {MAX_LINK_CHARS} characters")
        return ["open " + quote(intent.text)]
    if k == "click":
        if pointer is None:
            raise InstantError(
                "Point at what to click, then hold the talk keys and say “click”: "
                "the pointer is not over the screen Heffy sees."
            )
        if intent.count == 2:
            return [f"double {x} {y}"]
        return [f"click {x} {y}" + (" right" if intent.button == "right" else "")]
    if k == "label":
        # Where the person points, else the middle of what Heffy sees. It
        # fades by itself like every drawing without `keep`.
        return [f"label {x} {y} {quote(intent.text)}"]
    if k == "screenshot":
        # The whole frame Heffy sees, password fields already blacked out
        # by the client: dispatch cuts the PNG from this very frame.
        return [f"copy 0 0 {width} {height}"]
    raise InstantError(f"unknown instant command {k!r}")


def pointer_in_frame(gx: float, gy: float, frame, displays: dict) -> tuple[int, int] | None:
    """Global Quartz point -> pixels of `frame`, or None when outside it.

    A cropped frame (target-app capture) carries `region` [x, y, w, h] in
    global points; a whole-display frame maps through its display's origin
    and size from `session.create`.
    """
    if not (isinstance(gx, (int, float)) and isinstance(gy, (int, float)) and math.isfinite(gx) and math.isfinite(gy)):
        return None
    region = frame.meta.get("region")
    if isinstance(region, list) and len(region) == 4 and all(isinstance(v, (int, float)) for v in region):
        ox, oy, w_pt, h_pt = region
    else:
        d = displays.get(frame.meta.get("display"))
        if not d:
            return None
        try:
            ox, oy = float(d["origin"][0]), float(d["origin"][1])
            w_pt, h_pt = float(d["width_pt"]), float(d["height_pt"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
    if not (w_pt > 0 and h_pt > 0):
        return None
    lx, ly = gx - ox, gy - oy
    if not (0 <= lx < w_pt and 0 <= ly < h_pt):
        return None
    return int(lx * frame.width / w_pt), int(ly * frame.height / h_pt)
