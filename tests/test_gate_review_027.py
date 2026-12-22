"""The 0.2.7 gate review: each narrow fix and the twin that still asks."""

import asyncio

import pytest
from brain_host import as_brain_host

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
