"""0.2.5: a spoken yes may answer every question the gate asks, except typing
into a known password field (a click). A request that only looks starts at once."""

import asyncio

import pytest

from brain_host import as_brain_host
from heffy.commands import parse_line
from heffy.decide.fake import FakeDecider
from heffy.decide.local import harmless_lead
from heffy.safety.gate import SafetyGate


@pytest.fixture(autouse=True)
def _host(monkeypatch):
    as_brain_host(monkeypatch, "windows")


@pytest.mark.parametrize(
    "text,expected",
    [
        ("open the password manager", True),
        ("show me how to delete a file", True),
        ("Открой, пожалуйста, Майкрософт Эдж", True),
        ("how do I pay my bills", True),
        ("Show and explain how to delete files", True),
        ("Show me how to delete a file, safely", True),
        ("Open Password Manager and Calculator", True),
        ("open the bank and pay the bill", False),
        ("delete the old report", False),
        ("send the email to Anna", False),
        ("pay the bill", False),
    ],
)
def test_a_request_that_only_looks_starts_at_once(text, expected):
    assert harmless_lead(text) is expected


def assess(line, targets, risk=0):
    async def run():
        gate = SafetyGate(FakeDecider({"risk": risk}), platform="windows", request="fill in the form")
        return await gate.assess(parse_line(line), under="", targets=targets)

    return asyncio.run(run())


@pytest.mark.parametrize(
    "el", [{"role": "AXSecureTextField", "title": "Field"}, {"role": "securefield", "title": "Field"}]
)
def test_typing_into_a_password_field_asks_and_is_a_click(el):
    v = assess('type "1234"', [el])
    assert v.action == "confirm" and v.secret is True


def test_typing_into_an_ordinary_field_and_a_delete_question_may_be_answered_aloud():
    v = assess('type "hello"', [{"role": "AXTextField", "title": "Search"}])
    assert v.action == "allow"
    v = assess("click 10 10", [{"role": "AXButton", "title": "Delete selected"}])
    assert v.action == "confirm" and v.secret is False


def test_the_password_field_question_survives_confirmations_off():
    async def run():
        gate = SafetyGate(FakeDecider({"risk": 0}), platform="windows", request="fill in the form", confirmations=False)
        cmd = parse_line('type "1234"')
        v = await gate.assess(cmd, under="", targets=[{"role": "securefield", "title": "Field"}])
        return gate.ordered_verdict(cmd, v)

    v = asyncio.run(run())
    assert v.action == "confirm" and v.secret is True


def test_open_a_list_of_apps_starts_at_once():
    assert harmless_lead("Open Calculator and Password Manager")
    assert not harmless_lead("Open Calculator and delete all files")


@pytest.mark.parametrize(
    "text",
    ["Open Calculator and submit the form", "Open Notes and transfer funds", "Open Files and empty the recycle bin"],
)
def test_a_dangerous_second_clause_is_not_an_app_name(text):
    assert not harmless_lead(text)
