"""A request in one's own words against a live session: the decider's answer and the planner race, one of them acts.

The planner double writes its line at once, so a line that did not wait for the answer is seen.
"""

import asyncio
import json
from contextlib import asynccontextmanager

import pytest

from brain_host import as_brain_host
from heffy import own_words
from heffy.decide.base import Answer
from heffy.providers.fake import FakeProvider
from heffy.server import own_words as race
from heffy.server.early_act import EARLY_START_HINT
from test_server import ack, client, send, until

SAID = "make it a bit less noisy in here"
MEMORY = "Recent requests (newest first): \u201copen the mail\u201d"
CAPS = ("open", "open.launch", "open.launch.direct", "system.basic")
PLANNER_KEY = "press pagedown"


class Decider:
    """Names one row after `delay`; every other question (risk, step_done) is answered harmlessly."""

    name = "openai:test"

    def __init__(self, choice="volume_down", delay=0.05, probability=0.97, error=None):
        self.choice, self.delay, self.probability, self.error = choice, delay, probability, error
        self.asked = []
        self.answered = 0

    async def decide(self, questions, *, text="", images=(), state=None):
        if questions[0].name != "own_words":
            return [Answer(q.name, q.kind, probability=0.0, score=0.0) for q in questions]
        assert not images
        self.asked.append(text)
        self.options = questions[0].options
        await asyncio.sleep(self.delay)
        if self.error is not None:
            raise self.error
        self.answered += 1
        return [Answer("own_words", "choice", choice=self.choice, probabilities={self.choice: self.probability})]


@asynccontextmanager
async def session(monkeypatch, decider, *, mode="background", capabilities=CAPS, memory="", script=None, **more):
    as_brain_host(monkeypatch, "windows")
    monkeypatch.setattr(own_words, "usable", lambda spec: True)
    monkeypatch.setattr("heffy.server.session.get_decider", lambda *_: decider)
    planner = FakeProvider(script=script or [f"{PLANNER_KEY}\n"] * 9)
    monkeypatch.setattr("heffy.server.session.get_provider", lambda *_: planner)
    async with client(
        mode,
        platform="windows",
        capabilities=list(capabilities),
        modes=["dry-run", "background", "drive"],
        drive_consent=True,
        **more,
    ) as (ws, s):
        s.cfg.provider = "ollama:test"  # no key needed, and no scripted model by name
        s.planner = planner
        if memory:
            await send(ws, "memory.set", text=memory)
        yield ws, s


async def lines(ws, s, wait=6):
    """Every line sent until the running task is over, acknowledged one by one, and the task's last row."""
    sent, row = [], None
    async with asyncio.timeout(wait):
        while True:
            event = json.loads(await ws.recv())
            if event["type"] == "computer.commands":
                for cmd in event["data"]["cmds"]:
                    sent.append(cmd["line"])
                    await ack(ws, cmd)
            elif event["type"] == "task.updated":
                row = event["data"]
                if row["state"] in ("done", "stopped"):
                    return sent, row


async def first_line(ws, s, wait=4):
    """The first line sent and the task's row at that moment; the task is stopped then."""
    row = None
    async with asyncio.timeout(wait):
        while True:
            event = json.loads(await ws.recv())
            if event["type"] == "task.updated":
                row = event["data"]
            elif event["type"] == "computer.commands":
                await s.stop()
                return event["data"]["cmds"][0]["line"], row


def pressed(line):
    return line.startswith("press ") and "volume" in line.lower()


def test_the_named_command_runs_and_the_planner_does_nothing(monkeypatch):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            sent, row = await lines(ws, s)
            assert sent and all(pressed(line) for line in sent)
            assert (row["state"], row["planned_by"], row["origin"]) == ("done", "words", "user")
            assert "local" not in row  # a model was asked: the app must not say that none was
            assert len(s.tasks.list()) == 1
            assert decider.asked == [SAID] and "none" in decider.options and "close_tab" not in decider.options

    asyncio.run(run())


@pytest.mark.parametrize(
    "decider",
    [
        Decider("none"),
        Decider("volume_down", probability=0.6),
        Decider("close_tab"),  # never offered: a wrong guess there loses something
        Decider(error=RuntimeError("the service is down")),
        Decider(delay=5),
    ],
    ids=["none", "not sure", "not offered", "error", "too slow"],
)
def test_any_other_answer_leaves_the_request_to_the_planner(monkeypatch, decider):
    monkeypatch.setattr(race, "HOLD_S", 0.25)

    async def run():
        async with session(monkeypatch, decider) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            line, row = await first_line(ws, s)  # within 4 s: the slow answer (5 s) was not waited for
            assert line == PLANNER_KEY and row["planned_by"] == "ollama:test"
            assert decider.asked == [SAID]

    asyncio.run(run())


def test_a_planner_that_failed_first_still_leaves_the_command(monkeypatch):
    decider = Decider(delay=0.2)

    async def run():
        async with session(monkeypatch, decider) as (ws, s):

            async def broken(*a, **kw):
                raise RuntimeError("no such model")
                yield

            monkeypatch.setattr(s.planner, "stream", broken)
            await send(ws, "input.text.append", text=SAID)
            sent, row = await lines(ws, s)
            assert sent and all(pressed(line) for line in sent) and row["state"] == "done"

    asyncio.run(run())


def test_a_stop_during_the_question_ends_everything(monkeypatch):
    decider = Decider(delay=0.4)

    async def run():
        async with session(monkeypatch, decider) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            while not decider.asked:
                await asyncio.sleep(0.01)
            await s.stop()
            await asyncio.sleep(0.6)
            assert decider.answered == 0 and s.current is None
            assert not s.turn_busy()
            with pytest.raises(TimeoutError):
                async with asyncio.timeout(0.3):
                    await until(ws, "computer.commands")

    asyncio.run(run())


def test_the_answer_is_dropped_once_the_person_added_to_the_request(monkeypatch):
    decider = Decider(delay=0.3)

    async def run():
        async with session(monkeypatch, decider, script=['done "seen it all"\n'] * 9) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            while s.planning is None:
                await asyncio.sleep(0.01)
            s.planning.amend_request(SAID + " and open the mail", "The request is now longer.")
            sent, row = await lines(ws, s)
            assert not any(pressed(line) for line in sent) and row["planned_by"] == "ollama:test"

    asyncio.run(run())


def test_another_app_in_front_when_the_answer_comes_leaves_it_to_the_planner(monkeypatch):
    decider = Decider("reload", delay=0.2)

    async def run():
        async with session(monkeypatch, decider) as (ws, s):
            s.state["frontmost_app"] = "chrome.exe"
            await send(ws, "input.text.append", text="fetch a fresh copy of this page")
            while not decider.asked:
                await asyncio.sleep(0.01)
            assert "reload" in decider.options
            s.state["frontmost_app"] = "notepad.exe"  # reload is a browser's command
            line, row = await first_line(ws, s)
            assert line == PLANNER_KEY and row["planned_by"] == "ollama:test"

    asyncio.run(run())


@pytest.mark.parametrize("capabilities, offered", [(CAPS, True), (CAPS[:-1], False)])
def test_brightness_and_locking_are_offered_only_to_a_client_that_does_them(monkeypatch, capabilities, offered):
    decider = Decider("brightness_down" if offered else "none")

    async def run():
        async with session(monkeypatch, decider, capabilities=capabilities) as (ws, s):
            await send(ws, "input.text.append", text="my eyes hurt from this bright screen")
            line, _ = await first_line(ws, s)
            assert ("brightness_down" in decider.options) is offered
            assert ("lock_computer" in decider.options) is offered
            assert line == ("system brightness -10" if offered else PLANNER_KEY)

    asyncio.run(run())


def test_a_request_after_the_name_is_understood_the_same_way(monkeypatch):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider) as (ws, s):
            await s.start(SAID, origin="wake")
            sent, row = await lines(ws, s)
            assert sent and all(pressed(line) for line in sent)
            assert (row["origin"], row["planned_by"]) == ("wake", "words")

    asyncio.run(run())


# ------------------------------------------------------------ when nobody is asked
@pytest.mark.parametrize(
    "text, mode, start",
    [
        (SAID, "background", dict(origin="mcp")),
        (SAID, "background", dict()),
        (SAID, "dry-run", dict(user=True)),
        (SAID, "background", dict(user=True, extra_hints=(EARLY_START_HINT,))),
        ("send it to Anna", "background", dict(user=True)),
        ("what is on my screen?", "background", dict(user=True)),
        ("make it a bit less noisy and then open the mail and write to Bob", "background", dict(user=True)),
    ],
    ids=["mcp", "model", "dry run", "still speaking", "a person", "a question", "more than one thing"],
)
def test_only_a_short_plain_request_of_the_person_is_asked_about(monkeypatch, text, mode, start):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider, mode=mode, script=['done "ok"\n'] * 9) as (ws, s):
            await s.start(text, **start)
            await lines(ws, s)
            assert decider.asked == []

    asyncio.run(run())


def test_a_phrase_of_the_tables_asks_nobody(monkeypatch):
    decider = Decider("mute")

    async def run():
        async with session(monkeypatch, decider) as (ws, s):
            await send(ws, "input.text.append", text="turn the volume down")
            sent, row = await lines(ws, s)
            assert all(pressed(line) for line in sent)
            assert (row["planned_by"], row["local"]) == ("builtin", "command")
            assert decider.asked == []

    asyncio.run(run())


# ------------------------------------------------------------ the words are kept
def test_the_second_time_no_model_is_asked(monkeypatch):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider, memory=MEMORY) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            first, _ = await lines(ws, s)
            await send(ws, "input.text.append", text=SAID.upper() + ".")
            second, row = await lines(ws, s)
            assert first == second and first
            assert (row["planned_by"], row["local"]) == ("builtin", "command")
            assert decider.asked == [SAID] and s.planner.calls == s.planner.calls[:1]

    asyncio.run(run())


def test_without_memory_nothing_is_kept(monkeypatch):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider) as (ws, s):
            for _ in range(2):
                await send(ws, "input.text.append", text=SAID)
                await lines(ws, s)
            assert decider.asked == [SAID, SAID]
            assert s.learned_words is None

    asyncio.run(run())


@pytest.mark.parametrize("said, kept", [("undo", False), ("Не то.", False), ("scroll down", True)])
def test_taking_it_back_forgets_the_words(monkeypatch, said, kept):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider, memory=MEMORY, script=['done "ok"\n'] * 9) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            await lines(ws, s)
            assert s.learned_words.find(SAID) == "volume_down"
            await send(ws, "input.text.append", text=said)
            await lines(ws, s)
            assert (s.learned_words.find(SAID) is not None) is kept

    asyncio.run(run())


def test_a_stop_right_after_forgets_and_a_later_one_does_not(monkeypatch):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider, memory=MEMORY) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            await lines(ws, s)
            s._own_last = (SAID, s.clock.now() - race.REGRET_S - 1)
            await s.stop()
            assert s.learned_words.find(SAID) == "volume_down"
            s._own_last = (SAID, s.clock.now())
            await s.stop()
            assert s.learned_words.find(SAID) is None

    asyncio.run(run())


def test_clearing_memory_clears_the_words(monkeypatch):
    decider = Decider()

    async def run():
        async with session(monkeypatch, decider, memory=MEMORY) as (ws, s):
            await send(ws, "input.text.append", text=SAID)
            await lines(ws, s)
            path = s.learned_words.path
            assert path.is_file() and SAID in path.read_text(encoding="utf-8")
            await send(ws, "memory.set", text="")
            for _ in range(100):
                if not path.exists():
                    break
                await asyncio.sleep(0.01)
            assert not path.exists() and s.learned_words is None

    asyncio.run(run())


def test_a_command_that_did_not_run_is_not_kept(monkeypatch):
    decider = Decider("brightness_down")

    async def run():
        async with session(monkeypatch, decider, memory=MEMORY) as (ws, s):
            await send(ws, "input.text.append", text="my eyes hurt from this bright screen")
            (cmd,) = (await until(ws, "computer.commands"))["cmds"]
            await send(
                ws,
                "computer.command.results",
                results=[dict(cmd_id=cmd["cmd_id"], at=1, ok=False, error="brightness_unsupported")],
            )
            await until(ws, "task.updated", state="stopped")
            assert s.learned_words.find("my eyes hurt from this bright screen") is None

    asyncio.run(run())
