"""Requests the way people say them: greetings, "please", "now", "there" and a kind word do not hide the command."""

import asyncio
import json
from types import SimpleNamespace

import pytest

from brain_host import as_brain_host
from test_server import ack, client, frame, send
from test_wake import END, QUIET, SPEECH, ScriptedDetector, mic

from heffy import instant, instant_tidy, sites
from heffy.decide.local import click_only, explicit_credential, risky
from heffy.instant_chain import leading
from heffy.server.early_act import _dangerous_anywhere
from heffy.server import session as session_mod

PINTEREST = "https://www.pinterest.com"


def match(text):
    return instant.match(text, platform="windows", app="msedge.exe")


@pytest.mark.parametrize(
    "said",
    [
        "Открой, пожалуйста, Пинтерест.",
        "Открой мне, пожалуйста, Пинтерест.",
        "Теперь открой Пинтерест.",
        "А теперь открой Пинтерест.",
        "Давай открой Пинтерест.",
        "Открой Пинтерест в браузере.",
        "Открой в браузере Пинтерест.",
        "Открой там Пинтерест.",
        "Открой в нём Пинтерест.",
        "Можешь открыть Пинтерест?",
        "Откройте Пинтерест.",
        "Открой вкладку Пинтерест.",
        "Перейди на сайт Пинтерест.",
        "Мне нужно открыть Пинтерест",
        "Hey, could you please go to Pinterest?",
        "Open the Pinterest website.",
        "Now open Pinterest in the browser",
        "I want to open Pinterest",
    ],
)
def test_a_known_site_opens_however_it_is_asked(said):
    assert match(said).text == PINTEREST
    assert not _dangerous_anywhere(said)
    assert leading(said, match) == ([said], "")


@pytest.mark.parametrize("said", ["Открой браузер.", "Открой мне браузер, пожалуйста.", "Open up the browser for me"])
def test_the_browser_opens_without_its_name(said):
    assert match(said).text == sites.site_url("google")


@pytest.mark.parametrize("prefix", ["настройки", "параметры"])
@pytest.mark.parametrize(
    ("name", "target"),
    [
        ("звука", "Sound settings"),
        ("экрана", "Display settings"),
        ("дисплея", "Display settings"),
        ("вайфай", "Wi-Fi settings"),
        ("вай-фай", "Wi-Fi settings"),
        ("wi-fi", "Wi-Fi settings"),
        ("блютуз", "Bluetooth settings"),
        ("блютус", "Bluetooth settings"),
        ("bluetooth", "Bluetooth settings"),
        ("сети", "Network settings"),
        ("уведомлений", "Notifications settings"),
        ("питания", "Power settings"),
        ("батареи", "Battery settings"),
        ("мыши", "Mouse settings"),
        ("клавиатуры", "Keyboard settings"),
        ("языка", "Language settings"),
        ("обновлений", "Windows Update settings"),
        ("времени", "Time settings"),
        ("микрофона", "Microphone settings"),
        ("камеры", "Camera privacy settings"),
        ("обоев", "Wallpaper settings"),
        ("панели задач", "Taskbar settings"),
        ("хранилища", "Storage settings"),
        ("приложений", "Apps settings"),
    ],
)
def test_a_russian_settings_page_names_a_direct_open(prefix, name, target):
    said = f"Открой {prefix} {name}."
    intent = match(said)
    assert (intent.kind, intent.text) == ("open", target)
    assert leading(said, match) == ([said], "")


@pytest.mark.parametrize("form", ["{} settings", "settings {}", "{} in settings"])
@pytest.mark.parametrize("name", ["sound", "date and time", "camera privacy", "system information"])
def test_an_english_settings_page_keeps_the_spoken_name(form, name):
    target = form.format(name)
    said = f"Open {target}."
    intent = match(said)
    assert (intent.kind, intent.text) == ("open", target)
    assert instant.clear_target(intent, said)
    assert leading(said, match) == ([said], "")


@pytest.mark.parametrize(
    ("said", "target"),
    [("Открой корзину.", "Recycle Bin"), ("Open the Recycle Bin.", "Recycle Bin"), ("Open trash.", "trash")],
)
def test_the_recycle_bin_names_a_direct_open(said, target):
    intent = match(said)
    assert (intent.kind, intent.text) == ("open", target)
    assert leading(said, match) == ([said], "")


@pytest.mark.parametrize("said", ["включи блютуз", "выключи вай-фай"])
def test_changing_a_setting_still_goes_to_the_planner(said):
    assert match(said) is None
    assert leading(said, match) == ([], said)


@pytest.mark.parametrize("mode", ["background", "drive"])
def test_a_settings_page_heard_after_the_name_runs_without_a_question(monkeypatch, mode):
    as_brain_host(monkeypatch, "windows")
    title = "Heffy, open Sound settings."

    async def transcribe(*_):
        return title

    monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))

    async def run():
        async with client(
            mode,
            platform="windows",
            capabilities=["ax.query", "ax.elements", "open", "open.launch", "open.launch.direct", "wake"],
            drive_consent=True,
        ) as (ws, session):
            monkeypatch.setattr(session, "wake_factory", ScriptedDetector)
            await send(ws, "wake.start", words=["Heffy"])
            await ws.send(mic(ScriptedDetector.NAME))
            for chunk in [SPEECH] * 50 + [QUIET] * END:
                await ws.send(mic(chunk))
            sent, wake_events = [], []
            async with asyncio.timeout(20):
                while True:
                    event = json.loads(await ws.recv())
                    kind, data = event["type"], event["data"]
                    assert kind not in {"confirm.request", "error"}, event
                    if kind in {"wake.detected", "wake.ended"}:
                        wake_events.append(kind)
                    if kind == "wake.ended":
                        assert data["heard"]
                        await send(ws, "wake.sound", sound="playing")
                        await ws.send(frame(seq=18))
                        await send(ws, "media.frame.meta", seq=18, display=7)
                    if kind == "computer.commands":
                        for command in data["cmds"]:
                            sent.append(command)
                            await ack(ws, command)
                    if kind == "task.updated" and data["state"] in {"done", "stopped"}:
                        return sent, wake_events, data

    sent, wake_events, done = asyncio.run(run())
    assert wake_events == ["wake.detected", "wake.ended"]
    assert [c["line"] for c in sent] == ['open "Sound settings"']
    assert sent[0]["launch"] is True and sent[0]["mode"] == mode
    assert done["title"] == title and done["origin"] == "wake" and done["state"] == "done"


@pytest.mark.parametrize(
    "said",
    [
        "Открой последний счёт.",
        "Открой письмо от Анны.",
        "Открой в Word последний документ.",
        "Start the meeting.",
        "Open the last invoice in Chrome.",
        "Перейди в настройки.",
        "Не открывай Пинтерест",
        "Скажи ему: открой Пинтерест",
    ],
)
def test_a_task_is_still_a_task(said):
    assert match(said) is None


def test_plain_leaves_quotes_refusals_and_plain_commands_alone():
    for said in ('открой "Пинтерест, пожалуйста"', "не открывай Пинтерест", "открой Пинтерест", "open Edge or Chrome"):
        assert instant_tidy.plain(said) is None, said


@pytest.mark.parametrize("name", sorted(sites._NAMES))
def test_no_site_sounds_dangerous(name):
    for form in ("открой {}", "зайди на {}", "открой Edge и зайди на {}", "go to {}"):
        assert not _dangerous_anywhere(form.format(name))


@pytest.mark.parametrize("said", ["введи пин", "введи пинкод", "набери пин-код", "скажи пином", "сделай перевод"])
def test_a_pin_and_a_transfer_stay_dangerous(said):
    assert risky(said)
    assert click_only(said)


def test_a_pin_is_still_an_explicit_secret():
    assert explicit_credential("введи пинкод") and explicit_credential("введи пин")
    assert not explicit_credential("зайди на Пинтерест")


def test_the_words_of_a_web_search_are_not_an_order():
    assert not _dangerous_anywhere("загугли как удалить файл")
    assert not _dangerous_anywhere("google how to delete a file")
    assert _dangerous_anywhere("загугли рецепт и удали файл")
    assert _dangerous_anywhere("удали файл")


def test_the_title_names_the_app_the_way_the_client_knows_it():
    assert instant.spoken_command("Open VS Code") == "open Visual Studio Code"
    assert instant.spoken_command("Открой Эдж.") == "Открой Эдж."


def shortcut(said, page=None):
    found = instant.match(said, platform="windows", app="chrome.exe", page=page)
    return found and (found.rule or "+".join(found.keys) or found.kind)


@pytest.mark.parametrize(
    ("said", "rule"),
    [
        ("Слишком громко.", "volume_down"),
        ("Too loud", "volume_down"),
        ("Ничего не слышно", "volume_up"),
        ("Прибавь-ка звука", "volume_up"),
        ("I can barely hear this", "volume_up"),
        ("Сделай потише немного", "volume_down"),
        ("turn it down a notch", "volume_down"),
        ("убери этот звук совсем", "mute"),
        ("экран какой-то тусклый", "brightness_up"),
        ("сделай поярче чуть-чуть", "brightness_up"),
        ("Слишком ярко", "brightness_down"),
        ("Верни вкладку, которую я случайно закрыл.", "reopen_tab"),
        ("bring back the tab I just closed", "reopen_tab"),
        ("хочу увидеть рабочий стол", "show_desktop"),
        ("hide everything", "show_desktop"),
        ("сделай буквы покрупнее", "zoom_in"),
        ("the text is tiny", "zoom_in"),
        ("everything here is way too big", "zoom_out"),
        ("обнови эту страничку ещё разок", "reload"),
        ("this page is stuck", "reload"),
        ("вернись туда, где я был", "back"),
        ("take me back where I was", "back"),
        ("отмотай в самое начало страницы", "top"),
        ("промотай до самого конца", "bottom"),
        ("scroll all the way down", "bottom"),
        ("эта песня надоела", "next_track"),
        ("skip this song", "next_track"),
        ("включи прошлую песню ещё раз", "prev_track"),
        ("прижми это окно к левому краю", "snap_left"),
        ("stick this window to the right side", "snap_right"),
        ("make this window fill the screen", "maximize"),
        ("перекинь окно на другой монитор", "window_next_monitor"),
        ("покажи все открытые окна", "task_view"),
        ("let me see all my windows", "task_view"),
        ("что я копировал раньше", "clipboard_history"),
        ("сохрани, что получилось", "save"),
        ("вырежь кусочек экрана", "snip"),
        ("запомни эту страницу в закладках", "bookmark"),
        ("поменяй язык на клавиатуре", "switch_layout"),
        ("закрой-ка вкладку", "close_tab"),
        ("закрой вкладку сейчас", "close_tab"),
        # Endings a speech model did not catch.
        ("Создай ещё одна вкладка.", "new_tab"),
        ("Покажи следующая вкладку", "next_tab"),
        ("Обнови страница", "reload"),
    ],
)
def test_a_shortcut_said_the_everyday_way(said, rule):
    assert shortcut(said) == rule


@pytest.mark.parametrize(
    ("said", "down"),
    [
        ("Прокрути страниц вниз.", True),
        ("Прокрути страница вверх", False),
        ("Покажи, что там дальше на странице.", True),
        ("Scroll down the page.", True),
        ("scroll the page up", False),
        ("scroll up on this page", False),
        ("scroll a little down", True),
        ("scroll down some more", True),
        ("scroll further down", True),
        ("keep scrolling", True),
        ("Show me what's further down on this page.", True),
        ("scroll down now", True),
    ],
)
def test_a_page_is_scrolled_however_it_is_asked(said, down):
    found = instant.match(said, platform="windows", app="chrome.exe")
    assert found.kind == "scroll" and (found.dy > 0) is down


@pytest.mark.parametrize(
    "said",
    [
        "закрыл вкладку",  # what was done already, or will be done later: not a request
        "закрою вкладку потом",
        "я закрою окно",
        "обновил страницу",
        "прокрутил страницу вниз",
        "закрой вкладки",  # all of them
        "закрой вкладка сейчас",
        "слишком громко говоришь",
        "не слишком громко",
        "говори громче",
        "сосед слишком громко орёт",
        "it's way too loud in this café",
        "на улице сегодня слишком ярко",
        "it's too dark outside",
        "слишком яркое платье",
        "эта песня просто супер",
        "last song was better",
        "какая песня играет",
        "положи обратно на полку",
        "обратно поедем на поезде",
        "take me back to 2010",
        "I'm back",
        "save this for later",
        "сохрани всё в папку проекта",
        "keep this between us",
        "а дальше что",
        "что дальше делать",
        "make the text bigger in the header",
        "put the image on the left side of the slide",
        "I closed the wrong deal",
        "поменяй язык сайта на английский",
        "промотай до конца недели",
        "scroll down the page to the comments",
        "scroll down until you see my name",
        "прокрути страницу до комментариев",
    ],
)
def test_talk_in_the_room_and_longer_tasks_are_no_shortcut(said):
    assert shortcut(said) is None


def test_words_to_type_keep_every_one_of_them():
    for said, text in (("напечатай приду сейчас", "приду сейчас"), ("type see you now", "see you now")):
        assert instant.match(said, platform="windows", app="notepad.exe").text == text
