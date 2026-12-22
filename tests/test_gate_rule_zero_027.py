"""Rule zero (0.2.7): ordinary typing, a search's Return, clicks and a
requested close run without a question; their dangerous twins still ask."""

import asyncio

import pytest
from brain_host import as_brain_host
from test_elements import payload
from test_pointer_target import DOCS, SEND, UNKNOWN, act, client, run
from test_server import send

from heffy.commands import parse_line
from heffy.decide.local import LocalDecider
from heffy.safety.gate import SafetyGate, Spot
from heffy.server.dispatch import CUT_TABLE, UNKNOWN_UNDER_POINTER


@pytest.fixture(autouse=True)
def _windows_brain(monkeypatch):
    as_brain_host(monkeypatch, "windows")


def judge(line, request, targets=(), *, platform="windows", spot=None, origin="user", **kw):
    """The verdict of one line, in command order."""

    async def go():
        gate = SafetyGate(LocalDecider(), platform=platform, origin=origin, **kw)
        gate.lines.spot = spot
        cmd = parse_line(line)
        v = await gate.assess(cmd, targets=list(targets), request=request)
        return gate.ordered_verdict(cmd, v)

    return asyncio.run(go())


def field(name, role="field", program="chrome.exe", **kw):
    return dict(role=role, title=name, program=program, **kw)


TERMINAL = field("Windows PowerShell", "text", "WindowsTerminal.exe")
FIND = "open youtube and find lofi music"
BORSCHT = "найди рецепт борща"


# A: the focused element is unknown.
@pytest.mark.parametrize(
    "line,request_text",
    [
        ('type "lofi hip hop"', FIND),
        ('type "рецепт борща"', BORSCHT),
        ('type "hello world"', "type hello world"),
        ("press return", FIND),
        ("press return", BORSCHT),
        ('type "lofi music\\n"', FIND),
        ('type "борщ\\n"', BORSCHT),
    ],
)
def test_ordinary_typing_and_search_return_run_with_unknown_focus(line, request_text):
    v = judge(line, request_text)
    assert v.action == "allow", v.reason


@pytest.mark.parametrize(
    "line,request_text",
    [
        ("press return", "write mom hello in telegram"),
        ('type "hello\\n"', "write mom hello in telegram"),
        ("press return", "open telegram"),
        ("press return", "open chrome and write mom hi"),
        ("press return", "open the chat and say hi"),
        ('type "hi\\n"', "открой чат и напиши маме"),
        ("press return", "открой телеграм"),
        ("press return", "open the terminal"),
        ("press return", "scroll down"),
        ("press return", "delete the file"),
        ("press return", "find the delete button and press it"),
        ("press return", "open amazon and order pizza"),
        ("press return", "open the shop and pay"),
        ("press shift+return", FIND),
        ("press control+return", FIND),
        ("press space", FIND),
        ('type " hello"', FIND),
    ],
)
def test_unknown_focus_still_asks_for_the_dangerous_twin(line, request_text):
    v = judge(line, request_text)
    assert v.action == "confirm", line


def test_return_in_a_terminal_still_asks():
    for line in ("press return", 'type "dir\\n"'):
        for request_text in (FIND, BORSCHT):
            v = judge(line, request_text, [TERMINAL])
            assert v.action == "confirm" and v.terminal, line
            # And where only the session remembers the terminal.
            v = judge(line, request_text, spot=Spot("terminal", "WindowsTerminal.exe", "windowsterminal.exe"))
            assert v.action == "confirm" and v.terminal, line


def test_a_remembered_messenger_keeps_the_question():
    for key in ("telegram.exe", "outlook.exe", "ms-teams.exe"):
        v = judge("press return", FIND, spot=Spot("other", "field", key))
        assert v.action == "confirm", key


def test_a_models_own_words_and_no_request_keep_the_question():
    assert judge("press return", FIND, origin="model").action == "confirm"
    assert judge("press return", "").action == "confirm"


def test_macos_keeps_the_question(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    assert judge("press return", FIND, platform="macos").action == "confirm"


# B: fields and pages where Return "may send".
@pytest.mark.parametrize(
    "el",
    [
        field("Search YouTube"),
        field("Search", "combobox"),
        field("Поиск в Google"),
        field("Find in page"),
        field("lofi music - YouTube", "document"),
    ],
)
def test_return_in_a_search_box_or_browser_page_runs(el):
    for line in ("press return", 'type "lofi\\n"'):
        v = judge(line, FIND, [el])
        assert v.action == "allow", (line, v.reason)


@pytest.mark.parametrize(
    "el,request_text",
    [
        (field("Message"), FIND),
        (field("Search or type a message"), FIND),
        (field("Add a comment...", "combobox"), FIND),
        (field("Search YouTube", program="Telegram.exe"), FIND),
        (field("Email address"), FIND),
        (field("Name"), FIND),
        (field("Inbox - Gmail", "document"), FIND),
        (field("Untitled", "document", "notepad.exe"), FIND),
        (field("Page", "document", ""), FIND),
        (field("Search YouTube"), "scroll down"),
        (field("Search YouTube"), "open youtube and post a comment"),
    ],
)
def test_return_that_may_send_still_asks(el, request_text):
    assert judge("press return", request_text, [el]).action == "confirm"


# C: one line break at the end.
def test_two_lines_of_text_still_ask():
    for line in ('type "one\\ntwo"', 'type "one\\ntwo\\n"', 'type "one\\n\\n"'):
        v = judge(line, FIND)
        assert v.action == "confirm" and v.reason == "multiline text presses Return", line


def test_a_trailing_break_keeps_the_send_and_deny_rules():
    v = judge('type "hello\\n"', FIND, [field("Message")])
    assert v.action == "confirm" and "Return may send" in v.reason
    assert judge('type "rm -rf /\\n"', FIND).action == "deny"


# E: close shortcuts.
@pytest.mark.parametrize(
    "line,request_text",
    [
        ("press control+w", "закрой вкладку"),
        ("press control+w", "close the tab"),
        ("press option+f4", "close the window"),
        ("press control+q", "quit the app"),
        ("press control+f4", "закрой документ"),
    ],
)
def test_a_requested_close_runs(line, request_text):
    for confirmations in (True, False):
        v = judge(line, request_text, confirmations=confirmations)
        assert v.action == "allow", v.reason


@pytest.mark.parametrize(
    "line,request_text",
    [
        ("press control+w", "scroll down"),
        ("press option+f4", FIND),
        ("press control+w", "close it without saving"),
        ("press control+w", "закрой и не сохраняй"),
        ("press option+f4", "close everything and shut down the computer"),
        ("press control+shift+q", "close the tab"),
        ("press control+w", "close telegram"),
        ("press control+w", "delete the file and close the tab"),
    ],
)
def test_a_close_nobody_asked_for_still_asks(line, request_text):
    for confirmations in (True, False):
        assert judge(line, request_text, confirmations=confirmations).action == "confirm"


def test_a_requested_close_in_a_terminal_still_asks():
    spot = Spot("terminal", "WindowsTerminal.exe", "windowsterminal.exe")
    assert judge("press control+w", "close the tab", spot=spot).action == "confirm"


# D: a click on nothing Heffy can name.
def pointer(monkeypatch, request_text, at=None, *, truncated=False):
    """One planned click in a task with these words: the questions asked."""
    from heffy.server.dispatch import WireGate

    real = WireGate.__init__

    def init(self, *args, **kw):
        real(self, *args, **kw)
        self.request = request_text

        async def assess(cmd, *a, request=None, **k):
            return await SafetyGate.assess(self, cmd, *a, request=request_text, **k)

        self.assess = assess

    monkeypatch.setattr(WireGate, "__init__", init)
    got = {}

    async def go():
        capabilities = ("ax.query", "ax.at") + (("ax.elements",) if truncated else ())
        async with client(capabilities=capabilities) as (ws, s):
            if truncated:
                other = dict(n=1, role="AXButton", title="Search", x=90, y=10, w=30, h=16)
                await send(ws, "ax.elements", **payload(other), truncated=True)
                await asyncio.sleep(0.05)
            got["asked"] = (await act(ws, s, "click 4 6", at, planner=monkeypatch))[1]

    run(go())
    return got["asked"]


@pytest.mark.parametrize("request_text", [FIND, BORSCHT, "press the blue button"])
def test_a_click_on_nothing_named_runs_for_a_normal_request(monkeypatch, request_text):
    assert pointer(monkeypatch, request_text) == []


@pytest.mark.parametrize(
    "request_text",
    [
        "delete the file",
        "write mom hello in telegram",
        "reply to bob",
        "open the shop and pay",
        "turn off the firewall",
    ],
)
def test_a_click_on_nothing_named_still_asks_for_a_dangerous_request(monkeypatch, request_text):
    assert pointer(monkeypatch, request_text) == [f"click 4 6 {UNKNOWN}"]


def test_a_named_send_button_still_asks(monkeypatch):
    assert pointer(monkeypatch, FIND, SEND) == ['click 4 6 (button "Send")']


def test_a_named_harmless_control_still_runs(monkeypatch):
    assert pointer(monkeypatch, FIND, DOCS) == []


def test_a_truncated_table_still_says_so_for_a_dangerous_request(monkeypatch):
    asked = pointer(monkeypatch, "delete the file", truncated=True)
    assert asked == [f"click 4 6 ({UNKNOWN_UNDER_POINTER}{CUT_TABLE})"]
