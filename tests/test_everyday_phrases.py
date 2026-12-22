"""Requests the way people say them: greetings, "please", "now", "there" and a kind word do not hide the command."""

import pytest

from heffy import instant, instant_tidy, sites
from heffy.decide.local import click_only, explicit_credential, risky
from heffy.instant_chain import leading
from heffy.server.early_act import _dangerous_anywhere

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
