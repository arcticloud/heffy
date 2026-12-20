"""Review of the alt-instant branch (C:/ft-app/REVIEW-ALT-INSTANT.md): a
phrase that is not clearly a whole local command from the person goes to
the model. No TCP, model, key or real input: a request that reaches the
model ends with `missing_key` here."""

import asyncio
import json
import re
from pathlib import Path

import pytest

from test_instant import NoNetwork, ack, client, frame, send, until

from heffy import instant, instant_lang
from heffy.server import local_routines
from heffy.server.dispatch import MissingKey

PHRASES = Path(__file__).resolve().parents[1] / "src" / "heffy" / "instant_phrases"
SEARCH = dict(name="search", steps=["find", "type", "press enter"], blank=1)
NOW = 1000.0


def search_table():
    return local_routines.catalog(dict(routines=[SEARCH]))


async def routines(ws, *rows):
    await send(ws, "local_routines.set", routines=list(rows))


async def to_model(ws, s, text):
    before = len(s.acted)
    await send(ws, "input.text.append", text=text)
    await until(ws, "error", code="missing_key")
    assert len(s.acted) == before


# 1. The words for a blank come only after "with" (in the phrase's language) or a colon.


@pytest.mark.parametrize(
    "said, lang",
    [
        ("search hotels in Paris and book the cheapest", "en"),
        ("search engine", "en"),
        ("search\u2019s results", "en"),
    ],
)
def test_more_words_after_a_routine_name_without_with_are_not_its_blank(said, lang):
    assert local_routines.resolve(search_table(), said, lang) is None


def test_the_russian_request_that_starts_with_a_routine_name_is_not_its_blank():
    table = local_routines.catalog(dict(routines=[dict(SEARCH, name="\u043f\u043e\u0438\u0441\u043a")]))
    # "search for hotels in Paris" in Russian
    said = "\u043f\u043e\u0438\u0441\u043a \u043e\u0442\u0435\u043b\u0435\u0439 \u0432 \u041f\u0430\u0440\u0438\u0436\u0435"
    assert local_routines.resolve(table, said, "ru") is None
    # "search with the words hotels"
    with_words = "\u043f\u043e\u0438\u0441\u043a \u0441\u043e \u0441\u043b\u043e\u0432\u0430\u043c\u0438 \u043e\u0442\u0435\u043b\u0438"
    found = local_routines.resolve(table, with_words, "ru")
    assert found is not None and found[1] == "\u043e\u0442\u0435\u043b\u0438"


@pytest.mark.parametrize(
    "said, value", [("search", None), ("search with ferry tickets", "ferry tickets"), ("search: hotels", "hotels")]
)
def test_the_name_alone_with_or_a_colon_still_resolve(said, value):
    found = local_routines.resolve(search_table(), said, "en")
    assert found is not None and found[1] == value


def test_a_long_request_starting_with_a_routine_name_goes_to_the_model(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await routines(ws, SEARCH)
            await to_model(ws, s, "run search hotels in Paris and book the cheapest")

    asyncio.run(run())


# 2. Only the person's own request runs a routine or reads the list.


@pytest.mark.parametrize("text", ["run search with x", "run routine search with x", "routines", "what can I say"])
def test_mcp_live_and_replay_never_run_or_list_the_persons_routines(monkeypatch, text):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await routines(ws, SEARCH)
            await asyncio.sleep(0.05)
            with pytest.raises(MissingKey):
                await s.start(text, user=False)
            assert not s.acted

    asyncio.run(run())


def test_the_persons_own_request_still_runs_its_routine(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await routines(ws, dict(name="two down", steps=["scroll down", "scroll down"]))
            await send(ws, "input.text.append", text="run two down")
            c1 = (await until(ws, "computer.commands"))["cmds"][0]
            assert c1["line"].startswith("scroll ") and c1["step_id"]
            await ack(ws, c1)
            await asyncio.sleep(0.02)
            await ws.send(frame(18))
            c2 = (await until(ws, "computer.commands"))["cmds"][0]
            assert c2["line"] == c1["line"]
            assert c2["step_id"] and c2["step_id"] != c1["step_id"], (c1, c2)
            await ack(ws, c2)
            t = await until(ws, "task.updated", state="done")
            assert t["local"] == "routine"
            assert [a[2] for a in s.acted].count(c1["line"]) == 2

    asyncio.run(run())


def test_an_authored_step_never_reuses_an_id_held_by_already_applied(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await routines(ws, dict(name="two down", steps=["scroll down", "scroll down"]))
            await send(ws, "input.text.append", text="run two down")
            c1 = (await until(ws, "computer.commands"))["cmds"][0]
            assert c1["line"].startswith("scroll ") and c1["step_id"]
            # The client's ledger reports the first scroll as already applied:
            # its id is held for a planner continuation, never for an authored
            # step of the routine.
            await send(
                ws,
                "computer.command.results",
                results=[
                    dict(
                        cmd_id=c1["cmd_id"],
                        at=1,
                        ok=True,
                        observed={"via": "ledger", "status": "already_applied", "step_id": c1["step_id"]},
                    )
                ],
            )
            await asyncio.sleep(0.02)
            await ws.send(frame(18))
            c2 = (await until(ws, "computer.commands"))["cmds"][0]
            assert c2["line"] == c1["line"]
            assert c2["step_id"] and c2["step_id"] != c1["step_id"], "the authored step reused the held id"
            await ack(ws, c2)
            t = await until(ws, "task.updated", state="done")
            assert t["local"] == "routine"

    asyncio.run(run())


# 4. "label" without quotes takes no request about an email, a file or a photo.


@pytest.mark.parametrize(
    "text",
    [
        "label this email as important",
        "label it urgent",
        "label these photos Paris trip",
        "label the file as done",
        "label my messages from Anna",
    ],
)
def test_label_requests_about_things_go_to_the_model(text):
    assert instant.match(text) is None


@pytest.mark.parametrize(
    "text, body",
    [("label Look here", "Look here"), ('label "this email"', "this email"), ("show a label Step two", "Step two")],
)
def test_a_plain_or_quoted_label_still_draws(text, body):
    i = instant.match(text)
    assert i is not None and i.kind == "label" and i.text == body


@pytest.mark.parametrize(
    "lang, text",
    [
        # "label this email as important", "label this mail as important"
        ("fr", "\u00e9tiquette ce mail comme important"),
        ("de", "label diese E-Mail als wichtig"),
        ("es", "etiqueta este correo como importante"),
    ],
)
def test_label_requests_about_things_go_to_the_model_in_other_languages(lang, text):
    assert instant.match(text) is None


# 5. "routine X" with no verb is not a command; an unknown routine is told in the phrase's language.


@pytest.mark.parametrize(
    "text",
    [
        "\u0441\u0446\u0435\u043d\u0430\u0440\u0438\u0439 \u0440\u043e\u043b\u0438\u043a\u0430 \u043f\u0440\u043e \u043a\u043e\u0442\u043e\u0432",  # "a script for a video about cats"
        "routine maintenance for the server",
        "routine du matin pour mon fils",
        "rutina de ejercicios",
        "rotina de estudos",
        "\u0627\u0644\u0631\u0648\u062a\u064a\u0646 \u0627\u0644\u064a\u0648\u0645\u064a",  # "the daily routine"
    ],
)
def test_a_bare_routine_word_is_not_a_command(text):
    assert instant.match(text) is None


def test_bare_routine_templates_are_gone_from_every_table():
    for path in PHRASES.glob("*.json"):
        data = json.loads(path.read_text(encoding="utf-8"))
        for template in data.get("args", {}).get("run_named", []):
            # "routine {x}" alone: a verb must say to run it.
            assert not re.fullmatch(r"\S+ \{x\}", template.strip()), (path.name, template)


def test_an_unknown_routine_is_told_in_the_language_it_was_asked_in(monkeypatch):
    NoNetwork(monkeypatch)
    # "run the routine nothing"
    ru = "\u0437\u0430\u043f\u0443\u0441\u0442\u0438 \u0441\u0446\u0435\u043d\u0430\u0440\u0438\u0439 \u043d\u0438\u0447\u0435\u0433\u043e"

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text=ru)
            msg = (await until(ws, "error", code="instant"))["message"]
            assert msg == instant_lang.text("ru", "routine_unknown", name="\u043d\u0438\u0447\u0435\u0433\u043e")
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


def test_every_language_words_the_routine_errors():
    for path in PHRASES.glob("*.json"):
        code = path.stem
        assert "{name}" in instant_lang.load(code).text["routine_unknown"]
        assert "{name}" in instant_lang.load(code).text["routine_needs_words"]


# 6. "again" repeats only Heffy's own instant scroll, and "continue" is not "again".

CONTINUE = [
    "continue",
    "continua",
    "mais",
    "weiter",
    "mehr",
    "sigue",
    "contin\u00faa",
    "m\u00e1s",
    "aur",
    "\u0914\u0930",
    "\u043f\u0440\u043e\u0434\u043e\u043b\u0436\u0430\u0439",  # "go on"
    "\u0434\u0430\u043b\u044c\u0448\u0435",  # "further"
    "\u043f\u043e\u0432\u0442\u043e\u0440\u0438",  # "repeat"
    "\u7ee7\u7eed",  # "continue"
    "\u7d9a\u3051\u3066",  # "go on"
    "\uacc4\uc18d",  # "continue"
    "\u0627\u0633\u062a\u0645\u0631",  # "continue"
]


@pytest.mark.parametrize("text", CONTINUE)
def test_continue_words_are_never_a_repeated_scroll(text):
    assert instant.match(text, last_scroll=(NOW - 1, 0, 360), now=NOW) is None


def test_again_after_a_models_scroll_goes_to_the_model(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            s.last_scroll = (s.clock.now(), 0, 360)  # the model scrolled (dispatch.py)
            await to_model(ws, s, "again")

    asyncio.run(run())


def test_again_after_heffys_own_scroll_repeats_it(monkeypatch):
    NoNetwork(monkeypatch)
    # Upstream 0.3.0: an instant scroll waits for the screen (up to
    # app_response_timeout_s) before it is done; this test has no frames, so
    # the screen shows the scroll at once.
    from heffy.brain.loop import Brain

    async def moved_at_once():
        return True

    monkeypatch.setattr(Brain, "screen_moved", lambda self: moved_at_once())

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "input.text.append", text="scroll down")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, c)
            await asyncio.wait_for(s.job, 1)
            await send(ws, "input.text.append", text="again")
            c2 = (await until(ws, "computer.commands"))["cmds"][0]
            assert c2["line"] == c["line"]
            await ack(ws, c2)
            await asyncio.wait_for(s.job, 1)
            # A scroll by the model after it: "again" is no longer Heffy's.
            s.last_scroll = (s.clock.now(), 0, -360)
            await to_model(ws, s, "again")

    asyncio.run(run())


# 7. Heffy's own words carry the brain's flag; a model's never do.


def test_heffys_own_answer_says_local_and_the_flag_is_in_the_protocol(monkeypatch):
    NoNetwork(monkeypatch)
    root = Path(__file__).resolve().parents[1]
    spec = json.loads((root / "protocol" / "heffy-protocol.v1.json").read_text(encoding="utf-8"))
    assert spec["$defs"]["Say"]["properties"]["local"]["const"] is True

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="what can I say")
            said = await until(ws, "say")
            assert said.get("local") is True

    asyncio.run(run())


def test_a_live_models_say_is_not_marked_local():
    import inspect

    from heffy.live import agent

    src = inspect.getsource(agent)
    assert 'emit("say", text=text[:300])' in src  # no local flag on the model's words


# 10. The words for a blank are typed as given.


def test_the_blank_is_typed_exactly_as_said(monkeypatch):
    NoNetwork(monkeypatch)
    value = 'C:\\Users "x"'

    async def run():
        async with client("drive") as (ws, s):
            await send(
                ws, "client.state", held=[], frontmost_app=None, ax_focus=dict(role="AXTextField", title="Search")
            )
            await routines(ws, dict(name="search", steps=["type"], blank=0))
            await send(ws, "input.text.append", text="run search with " + value)
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "type " + json.dumps(value)
            await ack(ws, c)

    asyncio.run(run())


# 11. German opens only the apps and folders the table names.


@pytest.mark.parametrize(
    "text",
    [
        "Letzte Rechnung \u00f6ffnen",  # "open the last invoice"
        "\u00f6ffne Rechnung Januar",
        "Steuererkl\u00e4rung \u00f6ffnen",
    ],
)
def test_german_open_of_an_unknown_noun_goes_to_the_model(text):
    assert instant.match(text) is None


@pytest.mark.parametrize(
    "text, name",
    [("\u00f6ffne Downloads", "Downloads"), ("Chrome \u00f6ffnen", "Chrome"), ("\u00f6ffne den Editor", "Notepad")],
)
def test_german_open_of_a_known_app_or_folder_still_opens(text, name):
    i = instant.match(text)
    assert i is not None and i.kind == "open" and i.text == name


# 12. One name rule on both sides: the brain keeps the first of two names that differ only in case.


def test_names_that_fold_together_do_not_refuse_the_whole_list():
    table = local_routines.catalog(
        dict(
            routines=[
                dict(name="Stra\u00dfe", steps=["scroll down"]),
                dict(name="STRASSE", steps=["next tab"]),
                dict(name="two", steps=["next tab"]),
            ]
        )
    )
    assert list(table) == [local_routines.key("Stra\u00dfe"), "two"]
    assert table[local_routines.key("strasse")].steps == ("scroll down",)


def test_the_name_rule_matches_the_apps_fixture():
    root = Path(__file__).resolve().parent / "fixtures" / "routine_keys.json"
    for name, key in json.loads(root.read_text(encoding="utf-8")):
        assert local_routines.key(name) == key, name
