"""The 0.2.7 gate review: each narrow fix and the twin that still asks."""

import asyncio

import pytest
from brain_host import as_brain_host

from heffy import instant_grammar
from heffy.commands import parse_line
from heffy.decide.local import LocalDecider
from heffy.safety.gate import SafetyGate


@pytest.fixture(autouse=True)
def _windows_brain(monkeypatch):
    as_brain_host(monkeypatch, "windows")


def plan(lines, request, targets=(), app=None, **kw):
    """Every line assessed before any is finalized, as streamed lines are."""

    async def go():
        gate = SafetyGate(LocalDecider(), platform="windows", **kw)
        cmds = [parse_line(line, width=640, height=400) for line in lines]
        scored = [await gate.assess(c, targets=list(targets), app=app, request=request) for c in cmds]
        return [await gate.finalize(c, v) for c, v in zip(cmds, scored, strict=True)]

    return asyncio.run(go())


def field(name, program="chrome.exe", role="field"):
    return dict(role=role, title=name, program=program)


FIND = "open youtube and find lofi music"
BORSCHT = "найди рецепт борща"


@pytest.mark.parametrize("request_text", [FIND, BORSCHT])
def test_a_blind_return_after_a_click_asks(request_text):
    assert plan(["click 10 10", "press return"], request_text)[-1].action == "confirm"
    for lines in (
        ["click 10 10", 'type "cats"', "press return"],
        ["click 10 10", 'type "cats\\n"'],
        ["press return"],
    ):
        v = plan(lines, request_text)[-1]
        assert v.action == "allow", (lines, v.reason)


@pytest.mark.parametrize("app", ["explorer.exe", "explorer", "File Explorer", "Проводник"])
def test_redo_in_file_explorer_asks(app):
    for request_text in ("redo that", "верни отменённое действие"):
        v = plan(["press control+y"], request_text, app=app)[0]
        assert v.action == "confirm" and "deletion" in v.reason


def test_redo_elsewhere_runs():
    for app in (None, "notepad.exe", "WINWORD.EXE"):
        assert plan(["press control+y"], "redo that", app=app)[0].action == "allow", app
    assert plan(["press control+y"], "redo that", [field("Items View", "explorer.exe", "row")])[0].action == "confirm"


@pytest.mark.parametrize(
    "request_text",
    ["Find how to close Chrome", "how do I quit this app", "найди, как закрыть Хром", "почему не закрыть окно"],
)
def test_asking_about_closing_does_not_close(request_text):
    assert plan(["press option+f4"], request_text)[0].action == "confirm"


@pytest.mark.parametrize(
    "line,request_text",
    [
        ("press option+f4", "Dismiss this window"),
        ("press control+w", "dismiss this tab"),
        ("press control+w", "убери вкладку"),
        ("press option+f4", "убери окно"),
        ("press option+f4", "как только сможешь, закрой окно"),
    ],
)
def test_an_advertised_close_phrase_runs(line, request_text):
    v = plan([line], request_text)[0]
    assert v.action == "allow", v.reason


def test_a_close_phrase_allows_only_its_own_keys():
    assert plan(["press control+q"], "Dismiss this window")[0].action == "confirm"


@pytest.mark.parametrize("request_text", ["private window", "приватное окно"])
def test_firefox_private_window(request_text):
    for platform, keys in (("windows", ("control", "shift", "p")), ("linux", ("control", "shift", "p"))):
        assert instant_grammar.match(request_text, platform, "firefox.exe").keys == keys
    assert instant_grammar.match(request_text, "macos", "Mozilla Firefox").keys == ("cmd", "shift", "p")
    assert instant_grammar.match(request_text, "windows", "chrome.exe").keys == ("control", "shift", "n")
    assert not SafetyGate(platform="windows", request=request_text).needs_risk_check(
        parse_line("press control+shift+p")
    )
    assert plan(["press control+shift+p"], request_text, app="firefox.exe")[0].action == "allow"
    assert SafetyGate(platform="windows", request="print it").needs_risk_check(parse_line("press control+shift+p"))


@pytest.mark.parametrize("request_text", ["show downloads", "покажи список загрузок"])
def test_browser_downloads_is_not_a_return(request_text):
    for confirmations in (True, False):
        v = plan(["press control+j"], request_text, [field("Name")], confirmations=confirmations)[0]
        assert v.action == "allow" and not v.terminal, v.reason


@pytest.mark.parametrize(
    "request_text,el",
    [
        ("scroll down", field("Name")),
        ("show downloads", field("Name", "notepad.exe")),
        ("show downloads", field("Windows PowerShell", "WindowsTerminal.exe", "text")),
    ],
)
def test_control_j_elsewhere_still_asks(request_text, el):
    assert plan(["press control+j"], request_text, [el])[0].action == "confirm"
