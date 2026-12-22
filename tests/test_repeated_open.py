"""Two identical simple app-open clauses said with one comma run as one open.

Real Windows Parakeet transcription "Открой Эдж, открой Эдж." must match the
same known Edge open as its single clause, never a free target or a model
fallback. Only exactly two repeated identical known-app opens separated by
one comma match; case and terminal punctuation may differ. No network, no
real input.
"""

from __future__ import annotations

import pytest

from heffy import instant

RU_EDGE = "\u041e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436"
RU_NOTEPAD = "\u041e\u0442\u043a\u0440\u043e\u0439 \u0411\u043b\u043e\u043a\u043d\u043e\u0442"
RU_UNKNOWN = "\u041e\u0442\u043a\u0440\u043e\u0439 \u0424\u0443\u0443"


@pytest.mark.parametrize(
    "text, single",
    [
        (RU_EDGE + ", \u043e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436.", RU_EDGE),
        (
            "\u041e\u0422\u041a\u0420\u041e\u0419 \u042d\u0414\u0416, \u041e\u0422\u041a\u0420\u041e\u0419 \u042d\u0414\u0416!",
            RU_EDGE,
        ),
        (RU_NOTEPAD + ", \u043e\u0442\u043a\u0440\u043e\u0439 \u0411\u043b\u043e\u043a\u043d\u043e\u0442?", RU_NOTEPAD),
        ("open Edge, open Edge.", "open Edge"),
        ("Open Edge, OPEN EDGE!", "open Edge"),
        ("open Microsoft Edge, open Microsoft Edge.", "open Microsoft Edge"),
        ("open Notepad, open notepad.", "open Notepad"),
        ("open Chrome, open Chrome?", "open Chrome"),
    ],
)
def test_two_identical_known_app_opens_match_once_on_windows(text, single):
    expected = instant.match(single, platform="windows")
    got = instant.match(text, platform="windows")
    assert expected is not None and expected.kind == "open"
    assert got == expected
    assert instant.launchable(got.text)
    assert instant.plan(got, 1280, 800) == ["open " + '"' + expected.text + '"']


@pytest.mark.parametrize(
    "text",
    [
        # unknown targets
        RU_UNKNOWN + ", \u043e\u0442\u043a\u0440\u043e\u0439 \u0424\u0443\u0443.",
        "open Foo, open Foo.",
        "open cat pictures, open cat pictures.",
        # urls
        "open example.com, open example.com.",
        "open https://example.com, open https://example.com.",
        # quoting
        'open "Edge", open "Edge".',
        "\u00ab" + RU_EDGE + "\u00bb, \u00ab" + RU_EDGE + "\u00bb.",
        # negation
        "open not Edge, open not Edge.",
        "not " + RU_EDGE.lower() + ", not " + RU_EDGE.lower() + ".",
        # different names / different languages' names / different verbs
        "open Edge, open Chrome.",
        RU_EDGE + ", " + RU_NOTEPAD + ".",
        RU_EDGE + ", open Edge.",
        RU_EDGE + ", \u0437\u0430\u043f\u0443\u0441\u0442\u0438 \u042d\u0434\u0436.",
        # side effects and trailing words
        RU_EDGE + ", \u0437\u0430\u043a\u0440\u043e\u0439 \u042d\u0434\u0436.",
        RU_EDGE + ", \u043e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436 \u0441\u0435\u0439\u0447\u0430\u0441.",
        "open Edge, open Edge now.",
        "open Edge, open Edge and close it.",
        "open Edge, open Edge please.",
        "open Edge and close it, open Edge and close it.",
        "scroll down, scroll down.",
        # not exactly two clauses with one comma
        RU_EDGE + ", " + RU_EDGE.lower() + ", " + RU_EDGE.lower() + ".",
        RU_EDGE + "; " + RU_EDGE.lower() + ".",
        ",",
    ],
)
def test_non_repeated_or_unsafe_forms_are_not_instant(text):
    assert instant.match(text, platform="windows") is None, text


def test_the_single_clause_behavior_is_unchanged():
    assert instant.match(RU_EDGE, platform="windows") == instant.Intent("open", text="Microsoft Edge", lang="ru")
    assert instant.match("open Edge", platform="windows") == instant.Intent("open", text="Edge")
    assert instant.match("open Foo", platform="windows") == instant.Intent("open", text="Foo")
    # A comma name remains one app, not two repeated opens.
    known = instant.match(
        "\u041e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436, \u041c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442",
        platform="windows",
    )
    assert known is not None and known.text == "Microsoft Edge"
