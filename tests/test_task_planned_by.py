"""task.updated says how a task was planned (planned_by): a built-in command
with no model, or the planner that planned it. The owner asked "open
Microsoft Edge", it ran as an instant command, and an empty provider console
was the only hint that no model was called."""

import asyncio

from heffy.providers.fake import FakeProvider

from test_companion import updates_until
from test_server import client, send


def test_an_instant_command_says_no_model_and_a_planned_task_names_its_planner(monkeypatch):
    planner = FakeProvider(script=['done "ok"\n'])
    monkeypatch.setattr("heffy.server.session.get_provider", lambda *_: planner)

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="scroll down")
            seen = await updates_until(ws, "scroll down", "done")
            assert {d.get("planned_by") for d in seen if d["title"] == "scroll down"} == {"builtin"}
            await send(ws, "input.text.append", text="summarize this page for me")
            seen = await updates_until(ws, "summarize this page for me", "done")
            mine = [d for d in seen if d["title"] == "summarize this page for me"]
            assert {d.get("planned_by") for d in mine} == {s.cfg.provider}
            # Only words: no token count, no price.
            assert all(
                set(d) <= {"task_id", "state", "title", "notes", "routine", "origin", "planned_by"} for d in mine
            )

    asyncio.run(run())


def test_a_task_nobody_started_has_no_planner_yet():
    async def run():
        async with client() as (ws, s):
            t = s.tasks.add("added by the model")
            assert "planned_by" not in s.describe(t)

    asyncio.run(run())
