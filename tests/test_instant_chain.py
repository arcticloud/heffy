from functools import partial

import pytest

from heffy import instant
from heffy.instant_chain import leading

match = partial(instant.match, platform="windows", app="msedge.exe")


@pytest.mark.parametrize(
    "text, commands, rest",
    [
        ("открой эдж и пинтерест", ["открой эдж", "открой пинтерест"], ""),
        ("open Edge and Pinterest", ["open Edge", "open Pinterest"], ""),
        ("открой хром, новая вкладка", ["открой хром", "новая вкладка"], ""),
        ("open chrome, new tab, then scroll down", ["open chrome", "new tab", "scroll down"], ""),
        ("открой блокнот и напиши письмо маме", ["открой блокнот"], "напиши письмо маме"),
        ("open Edge or Chrome", [], "open Edge or Chrome"),
        ("открой эдж, не хром", [], "открой эдж, не хром"),
        ("open Edge, not Chrome", [], "open Edge, not Chrome"),
        ("открой эдж или хром", [], "открой эдж или хром"),
        ("open Chrome and Edge or Firefox", [], "open Chrome and Edge or Firefox"),
        ("open example.com", ["open example.com"], ""),
        ('open "example.com"', ['open "example.com"'], ""),
        ("open example.com. then scroll down", ["open example.com", "scroll down"], ""),
        ("открой хром и удали все файлы", ["открой хром"], "удали все файлы"),
        ("open Chrome and delete all files", ["open Chrome"], "delete all files"),
        ("open Chrome and press delete", ["open Chrome"], "press delete"),
        ("open Chrome and delete", ["open Chrome"], "delete"),
        ("go forward", ["go forward"], ""),
        ("найди рецепт борща", [], "найди рецепт борща"),
        ("", [], ""),
        ("   ", [], "   "),
        ("scroll down and SCROLL DOWN!", ["scroll down", "SCROLL DOWN"], ""),
        ("Open Edge, thanks.", ["Open Edge"], ""),
        ("Привет, открой хром, спасибо!", ["открой хром"], ""),
        ("open Pinterest in Edge", ["open Edge", "open Pinterest"], ""),
        ("open Pinterest and find cats", ["search Pinterest for cats"], ""),
        ("open Edge and find cats", ["open Edge", "search google for cats"], ""),
        ("open Pinterest and find it", ["open Pinterest"], "find it"),
        ("search YouTube for jazz and then open Calculator", ["search YouTube for jazz", "open Calculator"], ""),
        ("search YouTube for jazz and blues", ["search YouTube for jazz and blues"], ""),
        ("загугли погоду и открой калькулятор", ["загугли погоду", "открой калькулятор"], ""),
        ("type the text hello and then scroll down", ["type the text hello", "scroll down"], ""),
        ("type the text tea, scroll down", ["type the text tea, scroll down"], ""),
        ("open Edge and edge", ["open Edge"], ""),
        ("open Edge, open Edge", ["open Edge, open Edge"], ""),
        ("scroll down; scroll up. scroll down", ["scroll down", "scroll up", "scroll down"], ""),
        ("open Edge and then Chrome", ["open Edge", "open Chrome"], ""),
        ("open Edge after that Firefox", ["open Edge", "open Firefox"], ""),
        ("открой эдж, а потом хром", ["открой эдж", "открой хром"], ""),
        ("открой эдж и потом блокнот", ["открой эдж", "открой блокнот"], ""),
        ("открой эдж, а затем хром", ["открой эдж", "открой хром"], ""),
        ("открой эдж после этого хром", ["открой эдж", "открой хром"], ""),
        ("открой эдж потом хром затем блокнот", ["открой эдж", "открой хром", "открой блокнот"], ""),
        ("open Edge, Chrome, Firefox", ["open Edge", "open Chrome", "open Firefox"], ""),
        ("open Edge, Google Chrome", ["open Edge", "open Google Chrome"], ""),
        ("open Edge and cat pictures", ["open Edge"], "cat pictures"),
        ("open Edge and this very long unknown app name", ["open Edge"], "this very long unknown app name"),
        ("open Edge and scroll down and Chrome", ["open Edge", "scroll down"], "Chrome"),
        ("open Chrome!? New tab; scroll down.", ["open Chrome", "New tab", "scroll down"], ""),
        (
            "open Edge, and then   Find a recipe.  Scroll up! ",
            ["open Edge", "search google for a recipe", "Scroll up"],
            "",
        ),
        ("open Edge, and then   Plan a trip.  Scroll up! ", ["open Edge"], "Plan a trip.  Scroll up! "),
        ("find a recipe, then scroll up", [], "find a recipe, then scroll up"),
        ('type "Tea, and coffee"', ['type "Tea, and coffee"'], ""),
        ('type "Tea, and coffee"; new tab', ['type "Tea, and coffee"', "new tab"], ""),
        ('open Edge and "Pinterest"', ["open Edge"], '"Pinterest"'),
        ('open "Command and Conquer", new tab', [], 'open "Command and Conquer", new tab'),
        ("open Bob's Tools and scroll down", ["open Bob's Tools", "scroll down"], ""),
        ('type "not now, then later"', ['type "not now, then later"'], ""),
    ],
)
def test_leading(text, commands, rest):
    assert leading(text, match) == (commands, rest)


@pytest.mark.parametrize("left, right", [('"', '"'), ("'", "'"), ("“", "”"), ("„", "“"), ("«", "»")])
def test_quotes_keep_their_contents_and_offsets(left, right):
    rest = f"find {left}Tea, and coffee. Then tea?{right}; scroll up"
    assert leading(f"open Edge, after that {rest}", match) == (["open Edge"], rest)
    typing = f"type {left}Tea, and coffee. Then tea?{right}"
    assert leading(f"{typing}; new tab", match) == ([typing, "new tab"], "")


def test_join_a_name_before_inheriting_the_verb():
    # A matcher that knows the game's launch name as a single target.
    def game_match(text):
        if text == "open Command  and  Conquer":
            return instant.Intent("open", text="Command&Conquer")
        return match(text)

    text = "open Command  and  Conquer, then new tab"
    assert leading(text, game_match) == (["open Command  and  Conquer", "new tab"], "")


def test_command_limit_leaves_original_tail():
    commands = ["scroll down", "scroll up", "new tab", "go back", "next tab", "click", "zoom in", "zoom out"]
    rest = "scroll down;  open Edge."
    assert leading(", ".join(commands) + ", and then " + rest, match) == (commands, rest)


def test_duplicates_do_not_use_the_command_limit():
    text = ", ".join(["open Edge"] * 10 + ["scroll up"])
    assert leading(text, match) == (["open Edge", "scroll up"], "")


@pytest.mark.parametrize(
    "text, commands",
    [
        ("Открой Википедию. Ой, нет, лучше открой Пинтерест.", ["открой Пинтерест."]),
        # "Пинтерест" after "лучше", as the speech model wrote it (measured).
        ("Ой нет, лучше открой поинтереснее.", ["открой поинтереснее."]),
        ("Открой Википедию, нет, Пинтерест.", ["открой Пинтерест."]),
        ("Открой Википедию, то есть Пинтерест.", ["открой Пинтерест."]),
        ("Нет, открой Пинтерест.", ["открой Пинтерест."]),
        ("Open Wikipedia. Oh, no, open Pinterest instead.", ["open Pinterest."]),
        ("Open Chrome, wait, no, Edge", ["open Edge"]),
        ("Open the calculator. Wait, no, open a new tab.", ["open a new tab."]),
        ("Закрой вкладку. Нет, подожди, открой новую вкладку.", ["открой новую вкладку."]),
        ("Прокрути вниз. Нет, вверх.", ["вверх."]),
        ("Сделай громче, нет, тише", ["тише"]),
        ("Не то, назад.", ["назад."]),
    ],
)
def test_a_sentence_corrected_on_the_way_does_only_what_is_meant(text, commands):
    assert leading(text, match) == (commands, "")


@pytest.mark.parametrize(
    "text",
    [
        "Открой Википедию. Нет, не открывай.",
        "Нет, не открывай Пинтерест.",
        "No, don't open Pinterest.",
        "Нет, спасибо.",
        "Удали файл. Нет, открой Пинтерест.",
        "Напиши Ане, что нет, я не приеду",
        "найди на ютубе котов, нет, собак",
        "Открой почту, нет ли там письма от Ани",
        "Что лучше, Хром или Эдж?",
        "Which one is better",
        "I actually like it",
    ],
)
def test_a_refusal_and_a_text_are_no_correction(text):
    assert leading(text, match) == ([], text)


def test_a_search_with_the_word_better_stays_a_search():
    said = "search youtube for better call saul"
    assert leading(said, match) == ([said], "")


@pytest.mark.parametrize(
    "text, commands, rest",
    [
        ("Громче, не слышно", ["Громче"], ""),
        ("Ничего не слышно", ["Ничего не слышно"], ""),
        ("Не слышно, сделай погромче", ["сделай погромче"], ""),
        ("Zoom in, I can't read this.", ["Zoom in"], ""),
        ("Страница не загрузилась", ["Страница не загрузилась"], ""),
        ("Прокрути вниз, не надо", [], "Прокрути вниз, не надо"),
        ("Прокрути вниз, но не сильно", [], "Прокрути вниз, но не сильно"),
        ("Не открывай Пинтерест, ничего не видно", [], "Не открывай Пинтерест, ничего не видно"),
    ],
)
def test_why_something_is_asked_is_no_refusal(text, commands, rest):
    assert leading(text, match) == (commands, rest)
