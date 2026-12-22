"""Exact spoken names for Microsoft Edge in Russian instant commands."""

from __future__ import annotations

import pytest

from heffy import instant

PREFIX = "\u041e\u0442\u043a\u0440\u043e\u0439 "
NAMES = (
    "\u043c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442 edge",
    "microsoft \u044d\u0434\u0436",
    "\u043c\u0438\u043a\u0440\u043e\u0441\u043e\u0444\u0442 \u044d\u0434\u0436",
    "\u043c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442 \u044d\u0439\u0434\u0436",
    "\u044d\u0439\u0434\u0436",
    "\u043c\u0438\u043a\u0440\u043e\u0441\u043e\u0444\u0442 edge",
    "\u043c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442 \u0435\u0434\u0436",
)


@pytest.mark.parametrize("name", NAMES)
def test_open_microsoft_edge_on_windows(name):
    intent = instant.match(PREFIX + name, platform="windows")
    assert intent is not None
    assert intent.kind == "open"
    assert intent.text == "Microsoft Edge"
