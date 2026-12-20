"""Review G1 of the alt-instant branch (C:/ft-app/REVIEW-ALT7-INSTANT-G1.md).
No TCP, model, key or real input."""

import asyncio
import json
from pathlib import Path

import pytest

from test_instant import NoNetwork, client, send, until

from heffy import instant
from heffy.server import dispatch, local_routines


async def routines(ws, *rows):
    await send(ws, "local_routines.set", routines=list(rows))


def test_G1_a_saved_routine_never_runs_a_click(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await routines(ws, dict(name="pick", steps=["click"]))
            s.request_pointer = {"x": 4.0, "y": 6.0}  # the cursor, sent with the push to talk
            await send(ws, "input.text.append", text="run pick")
            err = await until(ws, "error", code="instant")
            assert "Step 1" in err["message"] and "did not run" in err["message"]
            await asyncio.wait_for(s.job, 1)
            assert len(s.acted) == 0

    asyncio.run(run())


def test_G6_a_denied_instant_scroll_does_not_adopt_a_model_scroll(monkeypatch):
    NoNetwork(monkeypatch)

    async def deny(self, lines, *, task="Direct commands"):
        return None  # nothing acted, nothing timed: as a denial leaves it

    monkeypatch.setattr(dispatch.SessionBrain, "raw", deny)

    async def run():
        async with client("drive") as (ws, s):
            s.last_scroll = (s.clock.now(), 0, 360)  # a model's scroll down
            await send(ws, "input.text.append", text="scroll up")
            await until(ws, "task.updated", state="stopped")
            await asyncio.wait_for(s.job, 1)
            assert s.last_instant_scroll is None

    asyncio.run(run())


# Finding 9 (earlier, not fixed): the brain's save_hint needs a count or the
# word for "commands", like the panel's own parse.
SAVE_HINT = [
    ("save last as draft", "en", False),
    ("save the last as PDF", "en", False),
    ("save last 2 as two", "en", True),
    ("save last commands as two", "en", True),
    (
        "\u0441\u043e\u0445\u0440\u0430\u043d\u0438 \u043f\u043e\u0441\u043b\u0435\u0434\u043d\u0435\u0435 \u043a\u0430\u043a \u0447\u0435\u0440\u043d\u043e\u0432\u0438\u043a",
        "ru",
        False,
    ),
    (
        "\u0441\u043e\u0445\u0440\u0430\u043d\u0438 \u043f\u043e\u0441\u043b\u0435\u0434\u043d\u0438\u0439 \u043a\u0430\u043a PDF",
        "ru",
        False,
    ),
    (
        "\u0441\u043e\u0445\u0440\u0430\u043d\u0438 \u043f\u043e\u0441\u043b\u0435\u0434\u043d\u0438\u0435 2 \u043a\u0430\u043a \u043f\u043e\u0438\u0441\u043a",
        "ru",
        True,
    ),
    ("speichere die letzten als Entwurf", "de", False),
    ("guarda los \u00faltimos como borrador", "es", False),
    ("enregistre les derni\u00e8res comme brouillon", "fr", False),
    ("salva os \u00faltimos como rascunho", "pt", False),
    ("speichere die letzten 2 als x", "de", True),
]


@pytest.mark.parametrize("said, lang, hint", SAVE_HINT)
def test_finding9_save_hint_needs_a_count_or_commands(said, lang, hint):
    got = instant.match(said, platform="windows")
    assert (got is not None and got.kind == "save_hint") == hint


# Finding 12 (earlier, not fixed): the app and the brain take the same text.
TEXTS = json.loads((Path(__file__).resolve().parent / "fixtures" / "routine_text.json").read_text(encoding="utf-8"))


@pytest.mark.parametrize("text, ok", TEXTS)
def test_finding12_the_brain_takes_the_same_names_and_steps_as_the_app(text, ok):
    row = dict(name=text, steps=[text])
    if ok:
        assert list(local_routines.catalog(dict(routines=[row]))) == [local_routines.key(text)]
    else:
        with pytest.raises(ValueError):
            local_routines.catalog(dict(routines=[row]))


# G4: an accented or look-alike letter does not get a task past the English rules.
@pytest.mark.parametrize(
    "said, opens",
    [
        ("abre Th\u00eds and That", False),
        ("abre This and That", False),
        ("\u043e\u0442\u043a\u0440\u043e\u0439 This \u0430nd That", False),  # Cyrillic a in "and"
        ("\u043e\u0442\u043a\u0440\u043e\u0439 My file", False),
        ("abre Caf\u00e9 Central", True),
        (
            "\u043e\u0442\u043a\u0440\u043e\u0439 \u042f\u043d\u0434\u0435\u043a\u0441 \u0411\u0440\u0430\u0443\u0437\u0435\u0440",
            True,
        ),
    ],
)
def test_G4_native_open_names_get_the_english_task_rules_too(said, opens):
    got = instant.match(said, platform="windows")
    assert (got is not None and got.kind == "open") == opens, got


# G7: an English "start routine X" is not a German request.
@pytest.mark.parametrize("said", ["start routine maintenance", "start routine backup"])
def test_G7_an_english_start_routine_is_not_german(said):
    got = instant.match(said, platform="windows")
    assert got is None or got.lang != "de", got


def test_G7_the_german_start_still_runs_a_routine():
    for said in ("starte die routine suche", "starte routine suche", "f\u00fchre die routine suche aus"):
        got = instant.match(said, platform="windows")
        assert got is not None and got.kind == "run" and got.lang == "de", (said, got)
