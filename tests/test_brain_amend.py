"""Brain.amend_request: a running planner run takes a changed request (026-early-act-2)."""

import asyncio

from test_app_notes import session
from test_brain import make

from heffy.providers.fake import FakeProvider
from heffy.server.dispatch import WireSink

NEW = "open Chrome and search cats"
NOTE = "The person kept talking."


def told(provider, call: int) -> str:
    return "\n".join(str(m.content) for m in provider.calls[call]["messages"])


def amend_before_turn(brain, number: int):
    """Amend between two turns: after turn number-1 ended, before turn `number` reads its prompt."""
    orig = brain._turn

    async def turn(n):
        if n == number:
            brain.amend_request(NEW, NOTE)
        return await orig(n)

    brain._turn = turn


def amend_after_turn(brain, number: int):
    """Amend after turn `number` was planned (its prompt was read long ago), before the run judges it."""
    orig = brain._turn

    async def turn(n):
        result = await orig(n)
        if n == number:
            brain.amend_request(NEW, NOTE)
        return result

    brain._turn = turn


class AmendingProvider(FakeProvider):
    """Calls amend_request from inside the model call, as another asyncio task could."""

    def __init__(self, script, on_call: int):
        super().__init__(script=script, chunk=5)
        self.on_call, self.brain = on_call, None

    async def stream(self, *args, **kwargs):
        first = True
        async for piece in super().stream(*args, **kwargs):
            if first and len(self.calls) == self.on_call:
                self.brain.amend_request(NEW, NOTE)
            first = False
            yield piece


def test_amend_changes_the_next_prompt():
    brain, provider, _, _ = make(["click 10 10\n", 'done "ok"\n'])
    amend_before_turn(brain, 2)
    result = asyncio.run(brain.run("open Chrome"))
    assert result.status == "done"
    assert "Task: open Chrome\n" in told(provider, 0) + "\n"
    assert f"Task: {NEW}" in told(provider, 1)
    assert NOTE in told(provider, 1)
    assert NEW not in told(provider, 0)


def test_a_done_planned_before_the_amend_is_not_accepted():
    brain, _, _, _ = make(["x"])
    provider = AmendingProvider(['done "ok"\n', 'done "all of it"\n'], on_call=1)
    brain.provider = provider
    provider.brain = brain
    result = asyncio.run(brain.run("open Chrome"))
    assert result.status == "done"
    assert len(provider.calls) == 2
    assert NEW not in told(provider, 0)
    assert f"Task: {NEW}" in told(provider, 1) and NOTE in told(provider, 1)
    assert result.summary == "all of it"


def test_amend_after_the_prompt_was_read_but_before_done_forces_one_more_turn():
    brain, provider, _, _ = make(['done "ok"\n', 'done "all of it"\n'])
    amend_after_turn(brain, 1)
    result = asyncio.run(brain.run("open Chrome"))
    assert result.status == "done"
    assert len(provider.calls) == 2
    assert f"Task: {NEW}" in told(provider, 1) and NOTE in told(provider, 1)
    assert result.summary == "all of it"


def test_amend_at_the_last_turn_does_not_loop_forever():
    brain, provider, _, _ = make(['done "ok"\n'], max_turns=1)
    amend_after_turn(brain, 1)
    result = asyncio.run(brain.run("open Chrome"))
    assert len(provider.calls) == 1  # no turn was added past the limit
    assert result.status == "done"


def test_the_session_brain_updates_the_sinks_request_text(tmp_path):
    s = session(tmp_path)
    try:
        b = s.brain()
        assert isinstance(b.executor, WireSink)
        b.executor.request_text = "a"
        b.amend_request("a b", "n")
        assert b.executor.request_text == "a b"
        assert b.task == "a b" and b.feedback == ["n"] and b._amended
    finally:
        s.tasks.close()


def test_the_gate_sees_the_new_request():
    brain, provider, _, _ = make(["click 10 10\n", "click 20 20\n", 'done "ok"\n'], max_turns=4)
    amend_before_turn(brain, 2)
    contexts = []
    assess = brain.gate.assess

    async def spy(cmd, frame=None, context="", **kw):
        contexts.append(context)
        return await assess(cmd, frame, context, **kw)

    brain.gate.assess = spy
    result = asyncio.run(brain.run("open Chrome"))
    assert result.status == "done"
    assert contexts[0].startswith("Task: open Chrome")
    assert any(c.startswith(f"Task: {NEW}") for c in contexts[1:])
