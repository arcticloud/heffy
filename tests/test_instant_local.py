"""Local commands a session answers or runs with no model: "what can I say",
labels, screenshots and routines of instant commands the app saved
(local_routines.set). No TCP, model, key or real input."""

import asyncio

import pytest

from test_instant import NoNetwork, ack, client, send, until

from heffy import instant_lang
from heffy.server import local_routines

RU_HELP = (
    "\u0447\u0442\u043e \u044f \u043c\u043e\u0433\u0443 \u0441\u043a\u0430\u0437\u0430\u0442\u044c"  # "what can I say"
)
RU_RUN = "\u0432\u044b\u043f\u043e\u043b\u043d\u0438 "  # "run "
RU_WITH = " \u0441\u043e \u0441\u043b\u043e\u0432\u0430\u043c\u0438 "  # " with the words "


SEARCH_FOCUS = dict(held=[], frontmost_app=None, ax_focus=dict(role="AXTextField", title="Search"))


async def routines(ws, *rows):
    await send(ws, "local_routines.set", routines=list(rows))


async def done(ws, s, title=None):
    fields = dict(state="done") | (dict(title=title) if title else {})
    t = await until(ws, "task.updated", **fields)
    await asyncio.wait_for(s.job, 1)
    return t


def test_session_created_offers_local_routines(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            assert s.local_routines == {}

    asyncio.run(run())


def _help_asks():
    """Every language's "what can I say" from the phrase fixture."""
    import json
    from pathlib import Path

    cases = json.loads((Path(__file__).parent / "fixtures" / "instant_lang_cases.json").read_text(encoding="utf-8"))
    return [
        (t, code) for code, v in cases.items() if isinstance(v, dict) for t, kind in v.get("yes", []) if kind == "help"
    ]


HELP_ASKS = _help_asks()


def test_every_language_has_a_help_ask():
    assert {code for _, code in HELP_ASKS} == {"en", "ru", "es", "pt", "de", "fr", "zh", "ja", "ko", "ar", "hi"}


@pytest.mark.parametrize("text, lang", HELP_ASKS)
def test_what_can_i_say_is_answered_in_that_language_with_no_command(monkeypatch, text, lang):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "input.text.append", text=text)
            said = await until(ws, "say")
            assert said["text"] == instant_lang.help_text(lang)
            t = await done(ws, s)
            assert t["local"] == "answer" and "secret" not in t
            assert not s.acted

    asyncio.run(run())


def test_the_routine_list_answers_with_names_and_steps(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="my routines")
            assert (await until(ws, "say"))["text"] == instant_lang.text("en", "routines_none")
            await done(ws, s)
            await routines(
                ws,
                dict(name="search", steps=["find", "type"], blank=1),
                dict(name="two down", steps=["scroll down", "scroll down"]),
            )
            await send(ws, "input.text.append", text="my routines")
            text = (await until(ws, "say"))["text"]
            assert text.splitlines() == [
                instant_lang.text("en", "routines_title"),
                "search: find \u2192 type \u2039" + instant_lang.text("en", "blank") + "\u203a",
                "two down: scroll down \u2192 scroll down",
            ]

    asyncio.run(run())


def test_a_routine_runs_each_step_through_the_gate_and_the_mode(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("background") as (ws, s):
            await routines(ws, dict(name="two down", steps=["scroll down", "next tab"]))
            await send(ws, "input.text.append", text="run two down")
            lines = []
            for _ in range(2):
                c = (await until(ws, "computer.commands"))["cmds"][0]
                assert c["mode"] == "background"
                lines.append(c["line"])
                await ack(ws, c)
            assert lines == ["scroll 64 48 0 360", "press control+tab"]
            t = await done(ws, s, "run two down")
            assert t["local"] == "routine"

    asyncio.run(run())


def test_a_routine_types_the_words_given_for_its_blank(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "client.state", **SEARCH_FOCUS)
            await routines(ws, dict(name="search", steps=["type"], blank=0))
            await send(ws, "input.text.append", text=RU_RUN + "search" + RU_WITH + "ferry tickets")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'type "ferry tickets"'
            await ack(ws, c)
            t = await done(ws, s)
            assert t["local"] == "routine" and "secret" not in t
            # Without the words: a plain-words error, nothing typed.
            await send(ws, "input.text.append", text="run search")
            assert "types the words you add" in (await until(ws, "error", code="instant"))["message"]
            await asyncio.wait_for(s.job, 1)
            assert [v for _, v, _ in s.acted] == ["type"]

    asyncio.run(run())


def test_dangerous_words_for_a_blank_are_blocked_like_typed_ones(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await routines(ws, dict(name="search", steps=["type"], blank=0))
            await send(ws, "input.text.append", text="run search with sudo rm -rf ~")
            assert (await until(ws, "computer.safety.finished"))["outcome"] == "block"
            assert "did not run" in (await until(ws, "error", code="instant"))["message"]
            await asyncio.wait_for(s.job, 1)
            assert not s.acted

    asyncio.run(run())


def test_a_step_that_needs_a_model_stops_the_routine(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            # A browser key outside a browser is not a local command there.
            await routines(ws, dict(name="back twice", steps=["scroll down", "go back"]))
            await send(ws, "input.text.append", text="run back twice")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, c)
            err = await until(ws, "error", code="instant")
            assert "Step 2" in err["message"] and "did not run" in err["message"]
            await asyncio.wait_for(s.job, 1)
            assert [v for _, v, _ in s.acted] == ["scroll"]

    asyncio.run(run())


def test_run_names_a_routine_or_goes_to_the_model(monkeypatch):
    guard = NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            # "run routine X" names a routine: an unknown one is an error.
            await send(ws, "input.text.append", text="run routine nothing here")
            assert "No routine is called" in (await until(ws, "error", code="instant"))["message"]
            await asyncio.wait_for(s.job, 1)
            assert not guard.calls

    asyncio.run(run())
    assert local_routines.resolve({}, "the tests", "en") is None


def test_a_label_needs_drawing_turned_on(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "input.text.append", text="label Look here")
            assert "Let Heffy draw on my screen" in (await until(ws, "error", code="instant"))["message"]
            await asyncio.wait_for(s.job, 1)
            s.capabilities.add("draw")
            await send(ws, "input.text.append", text="label Look here", pointer=dict(x=110, y=60))
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'label 20 20 "Look here"'
            await ack(ws, c)
            t = await done(ws, s)
            assert t["local"] == "command"

    asyncio.run(run())


def test_a_screenshot_copies_the_frame_heffy_sees(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "input.text.append", text="take a screenshot")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "copy 0 0 128 96"
            assert c["image"]["width"] == 128 and c["image"]["png"]
            await ack(ws, c)
            t = await done(ws, s)
            assert t["local"] == "command"

    asyncio.run(run())


class FocusBrain:
    def __init__(self, focus):
        self.focus = focus

    def client_focus(self):
        return self.focus


@pytest.mark.parametrize(
    "focus, secret",
    [
        (None, True),
        (dict(role="AXSecureTextField", title="Password"), True),
        (dict(role="securefield", title="Sign in"), True),
        (dict(role="edit", title="PIN code"), True),
        (dict(role="edit", title="Search"), False),
        (dict(role="AXTextArea", title="Notes"), False),
    ],
)
def test_typing_into_an_unknown_or_password_field_is_secret(focus, secret):
    from heffy.server.session import Session

    assert Session.typing_secret(FocusBrain(focus)) is secret


def test_a_typed_task_into_a_known_field_is_not_secret(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "client.state", **SEARCH_FOCUS)
            await send(ws, "input.text.append", text='type "abc"')
            c = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, c)
            t = await done(ws, s)
            assert t["local"] == "command" and "secret" not in t

    asyncio.run(run())


@pytest.mark.parametrize(
    "data",
    [
        {},
        {"routines": "x"},
        {"routines": [{"name": "a"}]},
        {"routines": [{"name": "a", "steps": []}]},
        {"routines": [{"name": "a", "steps": ["x"] * 9}]},
        {"routines": [{"name": "a", "steps": ["x"], "blank": 1}]},
        {"routines": [{"name": "a", "steps": ["x"], "blank": True}]},
        {"routines": [{"name": "a", "steps": ["x"], "extra": 1}]},
        {"routines": [{"name": " a", "steps": ["x"]}]},
        {"routines": [{"name": "a\nb", "steps": ["x"]}]},
        {"routines": [{"name": f"r{i}", "steps": ["x"]} for i in range(33)]},
    ],
)
def test_a_bad_routine_list_is_refused_whole(data):
    with pytest.raises(ValueError):
        local_routines.catalog(data)


def test_a_bad_list_leaves_the_session_list_as_it_was(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            await routines(ws, dict(name="down", steps=["scroll down"]))
            await send(ws, "local_routines.set", routines=[{"name": "x", "steps": []}])
            await until(ws, "error")
            assert list(s.local_routines) == ["down"]

    asyncio.run(run())


def test_resolve_finds_the_longest_name_and_the_words_after_with():
    table = local_routines.catalog(
        {
            "routines": [
                {"name": "search", "steps": ["type"], "blank": 0},
                {"name": "search page", "steps": ["find", "type"], "blank": 1},
            ]
        }
    )
    r, value = local_routines.resolve(table, "search page with cheap ferries", "en")
    assert r.name == "search page" and value == "cheap ferries"
    r, value = local_routines.resolve(table, "Search: hotels", "en")
    assert r.name == "search" and value == "hotels"
    r, value = local_routines.resolve(table, "search", "en")
    assert value is None
    # Chinese: no spaces between the name and the words.
    zh = local_routines.catalog({"routines": [{"name": "\u641c\u7d22", "steps": ["type"], "blank": 0}]})
    r, value = local_routines.resolve(zh, "\u641c\u7d22\u7528\u673a\u7968", "zh")
    assert r.name == "\u641c\u7d22" and value == "\u673a\u7968"


def test_the_brain_never_writes_a_routine():
    # No code path of the brain sends local routines anywhere: the app owns them.
    import heffy.server.session as session_module
    from pathlib import Path

    source = Path(session_module.__file__).read_text(encoding="utf-8")
    assert source.count("local_routines.catalog(") == 1
    assert "local_routines.set" in source and 'emit("local_routines' not in source
