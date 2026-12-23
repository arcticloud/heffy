import asyncio
import json
from dataclasses import replace
from importlib import resources
from types import SimpleNamespace

import pytest

from brain_host import as_brain_host
from heffy import instant, instant_grammar, instant_lang
from heffy.act.keys import parse_combo
from heffy.commands import parse_line
from heffy.decide.local import LocalDecider
from heffy.safety.gate import SafetyGate

SYSTEMS = {"windows": "win32", "macos": "darwin"}


def test_every_template_expands_to_one_shortcut(monkeypatch):
    rows = json.loads(resources.files("heffy").joinpath("instant_grammar.json").read_text(encoding="utf-8"))
    seen = {}
    for row in rows:
        total = 0
        page = row.get("page")
        app = {
            "any": None,
            "browser": "chrome.exe",
            "editor": "winword.exe",
            "office": "winword.exe",
            "explorer": "explorer.exe",
        }[row["target"]]
        wrong = {
            "any": (),
            "browser": (None, "notepad.exe"),
            "editor": (None, "explorer.exe"),
            "office": (None, "explorer.exe", "chrome.exe"),
            "explorer": (None, "winword.exe"),
        }[row["target"]]
        for lang in instant_lang.LANGS:
            language = instant_lang.load(lang)
            templates = row.get(lang) or language.everyday.get(row["id"], ())
            if page is not None:
                assert (3 if lang in ("ru", "en") else 1) <= len(templates) <= 8
            elif lang in ("ru", "en"):
                assert 2 <= len(templates) <= 6
            elif row["id"] == "type_text":
                assert not templates
            else:
                assert 1 <= len(templates) <= 4
            for template in templates:
                phrases = instant_lang.expand(template)
                if lang not in ("ru", "en"):
                    assert len(phrases) <= 40
                for phrase in phrases:
                    phrase = phrase.strip().replace("{x}", "Hello" if lang == "en" else "Привет")
                    key, _ = instant_lang.fold(phrase, language)
                    assert key
                    assert seen.setdefault((page, key), row["id"]) == row["id"]
                    if lang in ("ru", "en"):
                        total += 1
                    for platform, keys in row.get("keys", {"windows": None}).items():
                        intent = instant_grammar.match(phrase, platform, app, page=page)
                        assert intent is not None and intent.rule == row["id"], phrase
                        line = instant.plan(intent, 100, 100)[0]
                        # Each keyboard has keys the other lacks, whatever computer runs this test.
                        monkeypatch.setattr("heffy.act.keys.sys", SimpleNamespace(platform=SYSTEMS[platform]))
                        assert parse_line(line).verb == intent.kind
                        if keys:
                            assert line == f"press {keys}"
                        elif "system" in row:
                            assert line == f"system {row['system']}"
                        else:
                            assert intent.text in ("Hello", "Привет")
                    assert instant_grammar.wake_allowed(row["id"], app, page=page) == row["wake"]
                    if page is not None:
                        general = instant_grammar.match(phrase, "windows", app)
                        assert general is None or general.page is None
                        assert not instant_grammar.wake_allowed(row["id"], app)
                    for other_app in wrong:
                        other = instant_grammar.match(phrase, "windows", other_app, page=page)
                        assert other is None or (page is not None and other.page is None)
                        assert not instant_grammar.wake_allowed(row["id"], other_app, page=page)
                    if "system" in row or "macos" not in row.get("keys", {"macos": None}):
                        assert instant_grammar.match(phrase, "macos", app) is None
        # Both languages have more ways to ask for the top and the bottom of a page.
        assert total <= {"top": 85, "bottom": 95}.get(row["id"], 60), row["id"]
    assert len(seen) > 500


@pytest.mark.parametrize("row_id", ["unknown_shortcut", "type_text"])
def test_invalid_everyday_row_is_refused(monkeypatch, row_id):
    original = instant_lang.load

    def load(code):
        lang = original(code)
        return replace(lang, everyday={row_id: ("test phrase",)}) if code == "es" else lang

    monkeypatch.setattr(instant_lang, "load", load)
    instant_grammar._load.cache_clear()
    try:
        with pytest.raises(ValueError, match=f"es:.*{row_id}"):
            instant_grammar._load()
    finally:
        instant_grammar._load.cache_clear()


def test_duplicate_everyday_phrase_is_refused(monkeypatch):
    original = instant_lang.load

    def load(code):
        lang = original(code)
        return replace(lang, everyday={"copy": ("copiar",), "paste": ("copiar",)}) if code == "es" else lang

    monkeypatch.setattr(instant_lang, "load", load)
    instant_grammar._load.cache_clear()
    try:
        with pytest.raises(ValueError, match="es:.*copiar"):
            instant_grammar._load()
    finally:
        instant_grammar._load.cache_clear()


def test_duplicate_player_phrase_is_refused(monkeypatch):
    original = instant_lang.load

    def load(code):
        lang = original(code)
        everyday = {"youtube_fullscreen": ("pantalla",), "youtube_next": ("pantalla",)}
        return replace(lang, everyday=everyday) if code == "es" else lang

    monkeypatch.setattr(instant_lang, "load", load)
    instant_grammar._load.cache_clear()
    try:
        with pytest.raises(ValueError, match="es:.*pantalla"):
            instant_grammar._load()
    finally:
        instant_grammar._load.cache_clear()


_NOT_SHORTCUTS = """
where is the address bar
what does the history show
which is the first tab
how do I open another tab
why is the volume up so high
is the window maximized
what happens if I close this window
where are today's downloads
who can see my browsing history
what should I type here
how can I delete a character
what's in my clipboard
close your eyes
cut the cake
paste the recipe into Notes
copy that recipe into notes
bring back the report I deleted
save this recipe in notes
enter the password from my email
delete that document
save my work and close the window
find the word calendar on the page
move the chair left
open the window and turn on the fan
zoom in on the face in the photo
send Anna a message
pay for the order
type a reply to Anna
type Bob a message
type the text to Bob
как открыть новую вкладку
где находится адресная строка
какая вкладка сейчас открыта
почему звук такой тихий
когда ты обновил страницу
что будет если закрыть окно
куда пропали загрузки
кто может видеть историю
что здесь можно написать
как отменить правку
как включить режим инкогнито
где в браузере кнопка назад
закрой глаза
вырежи круг из бумаги
перейди на вторую строку таблицы
сохрани этот рецепт в заметки
найди на странице слово календарь
включи песню из моего плейлиста
отправь письмо Бобу
оплати заказ
удали следующий файл
скопируй рецепт в заметки
убери эту книгу со стола
напиши маме привет
напиши сообщение маме
напиши письмо Бобу
напечатай письмо маме
напиши текст маме привет
напиши текст Маше спасибо
напиши текст @anna привет
поставь лайк
play music
включи музыку
make it bigger
save it as a new document
save it to my desktop
""".strip().splitlines()


@pytest.mark.parametrize("phrase", _NOT_SHORTCUTS)
def test_questions_and_tasks_are_not_grammar_shortcuts(phrase):
    assert instant_grammar.match(phrase, "windows", "chrome.exe") is None
    assert instant.match(phrase, platform="windows", app="chrome.exe") is None


@pytest.mark.parametrize(
    "phrase, rule, key",
    [
        ("перейди на вторую вкладку", "tab_2", "control+2"),
        ("вторая вкладка", "tab_2", "control+2"),
        ("second tab", "tab_2", "control+2"),
        ("switch to the second tab", "tab_2", "control+2"),
        ("go to tab 3", "tab_3", "control+3"),
        ("go to the top", "top", "control+home"),
        ("в начало страницы", "top", "control+home"),
        ("перейди в конец", "bottom", "control+end"),
        ("open an incognito window", "private_window", "control+shift+n"),
    ],
)
def test_grammar_reaches_the_instant_planner_in_yandex(phrase, rule, key):
    assert instant.is_browser("browser") and instant.is_browser("browser.exe")
    intent = instant.match(phrase, platform="windows", app="browser.exe")
    assert intent is not None and intent.rule == rule
    assert instant.plan(intent, 100, 100) == [f"press {key}"]


@pytest.mark.parametrize(
    "text, app, command",
    [
        ("новая вкладка в хроме", "хром", "новая вкладка"),
        ("new tab in Chrome", "chrome", "new tab"),
        ("новая вкладка в Эдже", "эдж", "новая вкладка"),
        ("новая вкладка в Файрфоксе", "файрфокс", "новая вкладка"),
        ("новая вкладка в Опере", "опера", "новая вкладка"),
        ("new tab in Brave", "brave", "new tab"),
        ("новая вкладка в Яндекс Браузере", "яндекс браузер", "новая вкладка"),
    ],
)
def test_explicit_browser_destination_is_split_for_the_caller(text, app, command):
    assert instant_grammar.split_target(text) == (app, command)
    assert instant.match(text, platform="windows", app="chrome.exe") is None
    assert instant_grammar.split_target("new tab in Notes") is None
    assert instant_grammar.split_target("where is history in Chrome") is None


def test_typing_keeps_the_persons_text_and_volume_repeats():
    typed = instant.match("напечатай Привет, Мир!", platform="windows")
    assert typed is not None and typed.rule == "type_text"
    assert instant.plan(typed, 100, 100) == ['type "Привет, Мир!"']
    for word, key in [("громче", "volumeup"), ("volume down", "volumedown")]:
        volume = instant.match(word, platform="windows")
        assert volume is not None
        assert instant.plan(volume, 100, 100) == [f"press {key}"] * 5


@pytest.mark.parametrize(
    "rule, app, keys, ru, en",
    [
        ("bold", "winword.exe", "control+b", ("сделай жирным", "выдели жирным"), ("make it bold", "toggle bold")),
        (
            "italic",
            "excel.exe",
            "control+i",
            ("сделай курсивом", "включи курсив"),
            ("make it italic", "toggle italics"),
        ),
        (
            "underline",
            "winword.exe",
            "control+u",
            ("подчеркни текст", "включи подчёркивание"),
            ("underline it", "toggle underline"),
        ),
        (
            "new_folder",
            "explorer.exe",
            "control+shift+n",
            ("создай папку", "новая папка"),
            ("create a new folder", "new folder"),
        ),
        (
            "rename",
            "File Explorer",
            "f2",
            ("переименуй файл", "переименуй папку"),
            ("rename this file", "rename the folder"),
        ),
        (
            "emoji_panel",
            None,
            "cmd+.",
            ("открой эмодзи", "покажи панель эмодзи"),
            ("show the emoji picker", "emoji panel"),
        ),
        (
            "clipboard_history",
            None,
            "cmd+v",
            ("открой историю буфера обмена", "покажи историю буфера"),
            ("show clipboard history", "clipboard history"),
        ),
        (
            "desktop_next",
            None,
            "control+cmd+right",
            ("следующий рабочий стол", "перейди на следующий рабочий стол"),
            ("next desktop", "switch to the next desktop"),
        ),
        (
            "desktop_prev",
            None,
            "control+cmd+left",
            ("предыдущий рабочий стол", "перейди на предыдущий рабочий стол"),
            ("previous desktop", "switch to the previous desktop"),
        ),
        (
            "desktop_new",
            None,
            "cmd+control+d",
            ("новый рабочий стол", "создай рабочий стол"),
            ("new desktop", "create a new desktop"),
        ),
        (
            "window_next_monitor",
            None,
            "cmd+shift+right",
            ("перемести окно на второй монитор", "перенеси окно на экран справа"),
            ("move this window to the other monitor", "move the window to the right monitor"),
        ),
        (
            "window_prev_monitor",
            None,
            "cmd+shift+left",
            ("перемести окно на левый монитор", "перенеси окно на экран слева"),
            ("move this window to the previous monitor", "move the window to the left monitor"),
        ),
        (
            "switch_layout",
            None,
            "cmd+space",
            ("переключи раскладку", "смени язык ввода"),
            ("switch keyboard layout", "change input language"),
        ),
        (
            "windows_search",
            None,
            "cmd+s",
            ("открой поиск", "открой поиск windows"),
            ("open search", "show Windows search"),
        ),
        (
            "notifications",
            None,
            "cmd+n",
            ("покажи уведомления", "открой центр уведомлений"),
            ("show notifications", "bring up notifications"),
        ),
        (
            "quick_settings",
            None,
            "cmd+a",
            ("открой быстрые настройки", "покажи быстрые настройки"),
            ("show quick settings", "quick settings panel"),
        ),
        (
            "print_page",
            None,
            "control+p",
            ("открой окно печати", "покажи диалог печати"),
            ("open the print dialog", "show the print dialog"),
        ),
        ("minimize", None, "cmd+down", ("сверни это", "спрячь это окно"), ("minimize this", "hide this window")),
        (
            "maximize",
            None,
            "cmd+up",
            ("разверни это", "разверни текущее окно целиком"),
            ("maximize this", "maximize this window"),
        ),
        ("save", None, "control+s", ("сохрани это", "сохрани этот файл"), ("save it", "save this file")),
        ("volume_up", None, "volumeup", ("погромче", "прибавь звук"), ("turn it up", "turn my volume up")),
        ("volume_down", None, "volumedown", ("потише", "убавь звук"), ("turn it down", "turn the volume down")),
        (
            "play_pause",
            None,
            "playpause",
            ("продолжай воспроизведение", "включи видео", "останови видео"),
            ("resume", "play"),
        ),
        (
            "top",
            "chrome.exe",
            "control+home",
            ("пролистай в самый верх", "наверх страницы"),
            ("scroll up to the top", "scroll all the way up to the very top"),
        ),
        (
            "bottom",
            "chrome.exe",
            "control+end",
            ("пролистай в самый низ", "перейди в низ страницы"),
            ("scroll down to the bottom", "scroll all the way down to the very bottom"),
        ),
    ],
)
def test_everyday_shortcuts_reach_the_planner_and_gate(monkeypatch, rule, app, keys, ru, en):
    as_brain_host(monkeypatch, "windows")
    for phrase in (*ru, *en):
        intent = instant.match(phrase, platform="windows", app=app)
        assert intent is not None and intent.rule == rule
        assert intent.keys == tuple(keys.split("+"))
        assert parse_combo(keys) == list(intent.keys)
        gate = SafetyGate(platform="windows", request=phrase)
        assert set(intent.keys) in gate.safe_combos
        assert not gate.needs_risk_check(parse_line(f"press {keys}"))


@pytest.mark.parametrize(
    "phrase, keys, reason",
    [
        ("switch keyboard layout", "cmd+space", "the focused element is unknown"),
        ("открой поиск", "cmd+s", "opens Start search"),
    ],
)
def test_system_shortcuts_ask_only_when_the_person_did_not_say_them(monkeypatch, phrase, keys, reason):
    as_brain_host(monkeypatch, "windows")

    def verdict(line, **kw):
        return asyncio.run(SafetyGate(LocalDecider(), platform="windows", **kw).assess(parse_line(line)))

    for origin in ("user", "wake"):
        assert verdict(f"press {keys}", request=phrase, origin=origin).action == "allow"
    for kw in ({"request": phrase, "origin": "model"}, {"request": "write a letter"}, {}):
        found = verdict(f"press {keys}", **kw)
        assert found.action == "confirm" and reason in found.reason
    assert verdict("press cmd+r", request=phrase).action == "confirm"


@pytest.mark.parametrize("app", ["explorer.exe", "File Explorer", "Проводник", "Finder"])
def test_explorer_names(app):
    assert instant_grammar.match("создай папку", "windows", app).rule == "new_folder"
    assert instant_grammar.wake_allowed("rename", app)
    assert instant_grammar.match("make it bold", "windows", app) is None


@pytest.mark.parametrize(
    "app",
    [
        "Word",
        "winword.exe",
        "excel.exe",
        "powerpnt.exe",
        "outlook.exe",
        "notepad.exe",
        "wordpad.exe",
        "onenote.exe",
        "Microsoft Word",
        "Google Chrome",
        "firefox.exe",
    ],
)
def test_editor_names(app):
    assert instant_grammar.match("сделай жирным", "windows", app).rule == "bold"
    assert instant_grammar.wake_allowed("italic", app)
    assert instant_grammar.match("создай папку", "windows", app) is None
    assert not instant_grammar.wake_allowed("new_folder", app)


@pytest.mark.parametrize(
    "phrase, app, key",
    [
        ("создай папку", "explorer.exe", "control+shift+n"),
        ("make it bold", "winword.exe", "control+b"),
        ("show clipboard history", None, "cmd+v"),
    ],
)
def test_wake_shortcuts_run_without_questions(monkeypatch, phrase, app, key):
    from heffy.decide.fake import FakeDecider
    from heffy.server import session as session_mod
    from test_speed_nav import WINDOWS, client, heard

    as_brain_host(monkeypatch, "windows")
    decider = FakeDecider({"risk": 4})
    monkeypatch.setattr(session_mod, "get_decider", lambda *_: decider)

    async def run():
        async with client("background", **WINDOWS) as (ws, s):
            return await heard(ws, s, phrase, front=app)

    sent, questions, done = asyncio.run(run())
    assert [cmd["line"] for cmd in sent] == [f"press {key}"]
    assert questions == [] and decider.calls == []
    assert done["state"] == "done" and done["origin"] == "wake"


def test_name_then_new_folder_has_no_questions(monkeypatch):
    from test_talk import talk_test

    async def scenario(rig):
        await rig.name()
        await rig.say("create a new folder")
        await rig.quiet(1.5)
        await rig.until(lambda: bool(rig.ran))
        assert rig.ran == [("press", "control+shift+n", "wake")]
        assert rig.ws.of("confirm.request") == []

    talk_test(monkeypatch, scenario, front="explorer.exe")


def test_app_aliases_resolve_to_client_names():
    expected = {
        "открой телега": "Telegram",
        "открой телегу": "Telegram",
        "открой вс код": "Visual Studio Code",
        "открой вскод": "Visual Studio Code",
        "open VS Code": "Visual Studio Code",
        "открой дискорд": "Discord",
        "открой стим": "Steam",
        "открой спотифай": "Spotify",
        "открой обс": "OBS Studio",
        "открой ватсап": "WhatsApp",
        "открой вацап": "WhatsApp",
        "открой фигму": "Figma",
        "открой ворд": "Word",
        "открой эксель": "Excel",
        "открой пауэрпоинт": "PowerPoint",
        "открой аутлук": "Outlook",
        "открой тимс": "Microsoft Teams",
        "открой зум": "Zoom",
        "открой фотошоп": "Photoshop",
        "открой премьер": "Adobe Premiere Pro",
        "открой проводник": "File Explorer",
        "открой проводника": "File Explorer",
        "открой блендер": "Blender",
        "открой курсор": "Cursor",
    }
    for phrase, app in expected.items():
        intent = instant.match(phrase, platform="windows")
        assert intent is not None and intent.kind == "open" and intent.text == app


async def ordered_gate(line, request, target):
    gate = SafetyGate(LocalDecider(), platform="windows", origin="wake")
    cmd = parse_line(line)
    verdict = await gate.assess(cmd, targets=[target], request=request)
    return gate.ordered_verdict(cmd, verdict)


@pytest.mark.parametrize("name", ["Send message", "Send", "Delete", "Отправить", "Оплатить"])
def test_return_in_a_single_line_action_field_asks(monkeypatch, name):
    as_brain_host(monkeypatch, "windows")
    verdict = asyncio.run(ordered_gate("press return", "press enter", {"role": "field", "title": name}))
    assert verdict.action == "confirm" and "Return may act" in verdict.reason
    assert verdict.secret == (name == "Оплатить")


@pytest.mark.parametrize("name", ["Search", "Address bar", "Поиск"])
def test_return_in_an_ordinary_single_line_field_runs(monkeypatch, name):
    as_brain_host(monkeypatch, "windows")
    verdict = asyncio.run(ordered_gate("press return", "press enter", {"role": "field", "title": name}))
    assert verdict.action == "allow"


def test_safe_paste_chord_still_asks_in_a_terminal(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    verdict = asyncio.run(
        ordered_gate("press control+v", "paste", {"role": "field", "title": "Terminal", "program": "cmd.exe"})
    )
    assert verdict.action == "confirm" and "pastes" in verdict.reason


@pytest.mark.parametrize(
    "said, rule",
    [
        ("Heffy, copy", "copy"),
        ("Hey Heffy, minimize the window", "minimize"),
        ("Heffy, louder, please", "volume_up"),
        ("Хеффи, закрой вкладку", "close_tab"),
        ("Эй, Хеффи, сделай жирным", "bold"),
        ("Хэффи, выдели всё, пожалуйста", "select_all"),
    ],
)
def test_the_name_before_a_command_changes_nothing(said, rule):
    # A spoken request loses the name earlier; a typed one, or one with the talk key held, brings it along.
    got = instant.match(said, platform="windows", app="chrome.exe")
    assert got is not None and got.rule == rule


def test_the_name_before_a_named_button_changes_nothing():
    assert instant.match("Heffy, press Subscribe", platform="windows") == instant.match(
        "press Subscribe", platform="windows"
    )
    assert instant.match("Хеффи, нажми Подписаться", platform="windows").text == "Подписаться"
    assert instant.match("Heffy, type heffy, hello", platform="windows") is None
