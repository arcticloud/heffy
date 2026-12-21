"""Exact spoken application names for Russian instant open commands on Windows."""

from __future__ import annotations

import pytest

from heffy import instant

VERBS = (
    "\u041e\u0442\u043a\u0440\u043e\u0439",
    "\u043e\u0442\u043a\u0440\u044b\u0442\u044c",
    "\u0437\u0430\u043f\u0443\u0441\u0442\u0438",
    "\u0437\u0430\u043f\u0443\u0441\u0442\u0438\u0442\u044c",
)
APPS = {
    "\u0445\u0440\u043e\u043c": "Google Chrome",
    "\u0433\u0443\u0433\u043b \u0445\u0440\u043e\u043c": "Google Chrome",
    "\u0433\u0443\u0433\u043b chrome": "Google Chrome",
    "google \u0445\u0440\u043e\u043c": "Google Chrome",
    "\u0444\u0430\u0439\u0440\u0444\u043e\u043a\u0441": "Firefox",
    "\u0444\u0430\u0435\u0440\u0444\u043e\u043a\u0441": "Firefox",
    "\u043c\u043e\u0437\u0438\u043b\u043b\u0430 \u0444\u0430\u0439\u0440\u0444\u043e\u043a\u0441": "Firefox",
    "\u0442\u0435\u043b\u0435\u0433\u0440\u0430\u043c": "Telegram",
    "\u0442\u0435\u043b\u0435\u0433\u0440\u0430\u043c\u043c": "Telegram",
    "\u0434\u0438\u0441\u043a\u043e\u0440\u0434": "Discord",
    "\u0441\u0442\u0438\u043c": "Steam",
    "\u0441\u043f\u043e\u0442\u0438\u0444\u0430\u0439": "Spotify",
    "\u0432\u043e\u0440\u0434": "Word",
    "\u044d\u043a\u0441\u0435\u043b\u044c": "Excel",
    "\u043f\u0430\u0443\u044d\u0440\u043f\u043e\u0438\u043d\u0442": "PowerPoint",
    "\u0432\u0430\u0442\u0441\u0430\u043f": "WhatsApp",
    "\u0437\u0443\u043c": "Zoom",
    "\u0441\u043b\u0430\u043a": "Slack",
    "\u0442\u0438\u043c\u0441": "Microsoft Teams",
    "\u0432\u0438 \u044d\u043b \u0441\u0438": "VLC",
    "\u043a\u0430\u043b\u0435\u043d\u0434\u0430\u0440\u044c": "Calendar",
    "\u0447\u0430\u0441\u044b": "Clock",
}


@pytest.mark.parametrize(("name", "target"), APPS.items())
def test_open_ru_app_alias_on_windows(name, target):
    for verb in VERBS:
        intent = instant.match(f"{verb} {name}", platform="windows")
        assert intent is not None, (verb, name)
        assert intent.kind == "open" and intent.text == target, (verb, name)


@pytest.mark.parametrize(
    "text",
    [
        "\u043e\u0442\u043a\u0440\u043e\u0439 \u0445\u0440\u043e\u043c \u0438 \u043d\u0430\u0439\u0434\u0438 \u043f\u043e\u0433\u043e\u0434\u0443",
        "\u0437\u0430\u043f\u0443\u0441\u0442\u0438 \u0442\u0435\u043b\u0435\u0433\u0440\u0430\u043c \u0438 \u043d\u0430\u043f\u0438\u0448\u0438 \u043c\u0430\u043c\u0435",
        "\u043e\u0442\u043a\u0440\u043e\u0439 \u0434\u0438\u0441\u043a\u043e\u0440\u0434 \u043f\u043e\u0442\u043e\u043c \u0441\u0442\u0438\u043c",
    ],
)
def test_mixed_clause_ru_app_alias_still_goes_to_planner(text):
    assert instant.match(text, platform="windows") is None
