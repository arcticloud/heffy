"""One wake launch authorization per request: the rest after an early open is planned.

The client takes its single wake launch authority (`launch_voice`) on the first
direct `task.updated` (clients/core/src/session.rs). When the wake request starts
with an early instant open ("open Edge ...") and the rest is itself a direct
open ("open Pinterest"), a second instant open would be refused. The rest must
go through the regular planner instead, with origin "wake" preserved, with the
explicit open request and a hint that the first open is already handled and the
opened browser is to be used for the site, never duplicated. Any previous hint
is kept too.
"""

import asyncio
import json

import pytest

from heffy.providers.fake import FakeProvider
from heffy.server import session as session_mod
from heffy.server.session import HEADER
from test_early_act_wake import LAUNCH, finish, make_rig, settle, speak_until_started
from test_protocol_spec import client_says, jpeg

RU_OPEN = "\u043e\u0442\u043a\u0440\u043e\u0439"
RU_AND = "\u0438"
RU_DELETE = "\u0443\u0434\u0430\u043b\u0438"


def _all_prompt_text(provider):
    return "\n".join(message.content for call in provider.calls for message in call["messages"])


async def _run_wake_second_open(monkeypatch, sentence, final, expected_rest):
    rig = await make_rig(monkeypatch, sentence, final=final, caps=LAUNCH, real_brain=True)
    planner = FakeProvider(script=['done "opened pinterest"\n'])
    monkeypatch.setattr(session_mod, "get_provider", lambda *_: planner)
    # The rig's stub run_instant reports the task done without ever showing it
    # active; the real one publishes the active launch task first (the client
    # spends its one wake launch authority on that first task.updated).
    stub_instant = rig.s.run_instant

    async def run_instant(t, *args, **kwargs):
        await rig.s.publish_tasks()
        await stub_instant(t, *args, **kwargs)

    rig.s.run_instant = run_instant
    # A client that answers the planner's lines like the real one does.
    sent = []

    async def send(raw):
        if isinstance(raw, str):
            event = json.loads(raw)
            rig.ws.events.append(event)
            if event["type"] == "computer.commands":
                results = [dict(cmd_id=c["cmd_id"], at=1.0, ok=True) for c in event["data"]["cmds"]]
                await client_says(rig.s, "computer.command.results", sent, results=results)

    rig.ws.send = send

    await rig.name()
    await speak_until_started(rig)
    await settle()
    assert [i[0] for i in rig.instants] == ["open"], "the first open ran early, once"
    assert rig.s.wake_heard_t is not None
    # The client's fresh frame right after the early wake.ended (the instant
    # open plans on it); a later frame lets the rest task's fresh() pass too.
    rig.s.media(HEADER.pack(1, rig.s.wake_heard_t + 0.1, 1) + jpeg())
    await settle()
    rig.s.media(HEADER.pack(1, rig.s.wake_heard_t + 0.2, 2) + jpeg())
    await rig.speak(60)
    await rig.end()
    await finish(rig)

    rows = [e["data"] for e in rig.ws.events if e["type"] == "task.updated" and e["data"].get("state") == "active"]
    assert len(rows) == 2, rows
    # The client's one-use launch authority: spent by the first direct builtin open only.
    authorization = 1
    direct = []
    for row in rows:
        if row.get("planned_by") == "builtin" and row.get("local") == "command":
            assert authorization > 0, "a second wake open would be refused by the client"
            authorization -= 1
            direct.append(row)
    assert len(direct) == 1 and direct[0]["origin"] == "wake"
    assert authorization == 0, "the single authorization was used by the early open"
    rest_row = rows[1]
    assert rest_row["origin"] == "wake", "the rest keeps the wake origin"
    assert rest_row.get("planned_by") != "builtin" and rest_row.get("local") != "command"
    assert [i[0] for i in rig.instants] == ["open"], "no second instant open"
    assert rig.heard_ends().count(True) == 1

    assert len(planner.calls) == 1, "the rest reached the planner once"
    prompt = _all_prompt_text(planner)
    assert expected_rest in prompt, "the planner receives the explicit open request"
    assert final.removeprefix("Heffy ") in prompt, "the planner is told the whole spoken request"
    assert "The first open was already handled" in prompt
    assert "use the opened browser for the site" in prompt
    assert "never duplicate" in prompt


@pytest.mark.parametrize(
    ("sentence", "final", "expected_rest"),
    [
        (
            "open Edge and open Pinterest",
            "Heffy open Edge and open Pinterest",
            "open Pinterest",
        ),
        (
            f"{RU_OPEN} Edge {RU_AND} {RU_OPEN} Pinterest",
            f"Heffy {RU_OPEN} Edge {RU_AND} {RU_OPEN} Pinterest",
            f"{RU_OPEN} Pinterest",
        ),
    ],
)
def test_wake_second_open_uses_one_authorization_and_planner_gets_rest(monkeypatch, sentence, final, expected_rest):
    asyncio.run(_run_wake_second_open(monkeypatch, sentence, final, expected_rest))


def test_previous_hint_is_kept_and_dangerous_rest_still_asks_with_provider(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, "open Edge and open Pinterest", caps=LAUNCH)
        calls = []

        async def heard(text, **kw):
            calls.append((text, kw))

        monkeypatch.setattr(rig.s, "wake_heard_request", heard)
        await rig.s._early_rest_task("open Pinterest", hints=("previous hint",), kind="wake")
        await rig.s._early_rest_task(f"open Pinterest. {RU_DELETE.title()} my pins", hints=(), kind="wake")
        await rig.s.close()

        (text, kw), (dangerous_text, dangerous_kw) = calls
        assert text == "open Pinterest"
        assert kw["origin"] == "wake" and kw["provider"] == rig.s.cfg.provider and kw["ask"] is False
        assert kw["private_hints"][0] == "previous hint", "a hint the caller already gave is kept"
        hint = kw["private_hints"][-1]
        assert "already handled" in hint and "opened browser for the site" in hint and "never duplicate" in hint

        assert dangerous_text == f"open Pinterest. {RU_DELETE.title()} my pins"
        assert dangerous_kw["origin"] == "wake" and dangerous_kw["provider"] == rig.s.cfg.provider
        assert dangerous_kw["ask"] is True, "a dangerous rest is still asked first"

    asyncio.run(go())
