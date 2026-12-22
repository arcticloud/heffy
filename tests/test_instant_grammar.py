import asyncio
import json
from importlib import resources

import pytest

from brain_host import as_brain_host
from heffy import instant, instant_grammar, instant_lang
from heffy.commands import parse_line
from heffy.decide.local import LocalDecider
from heffy.safety.gate import SafetyGate


def test_every_template_expands_to_one_shortcut():
    rows = json.loads(resources.files("heffy").joinpath("instant_grammar.json").read_text(encoding="utf-8"))
    seen = {}
    for row in rows:
        total = 0
        for lang in ("ru", "en"):
            assert 2 <= len(row[lang]) <= 6
            for template in row[lang]:
                for phrase in instant_lang.expand(template):
                    phrase = phrase.strip().replace("{x}", "Hello" if lang == "en" else "Привет")
                    key, _ = instant_lang.fold(phrase, how="ru")
                    assert seen.setdefault(key, row["id"]) == row["id"]
                    total += 1
                    for platform, keys in row.get("keys", {"windows": None}).items():
                        intent = instant_grammar.match(phrase, platform, "chrome.exe")
                        assert intent is not None and intent.rule == row["id"], phrase
                        line = instant.plan(intent, 100, 100)[0]
                        assert parse_line(line).verb == intent.kind
                        if keys:
                            assert line == f"press {keys}"
                        else:
                            assert intent.text in ("Hello", "Привет")
                    if row["target"] == "browser":
                        assert instant_grammar.match(phrase, "windows", "notepad.exe") is None
        assert total <= 60, row["id"]
    assert len(seen) > 500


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
