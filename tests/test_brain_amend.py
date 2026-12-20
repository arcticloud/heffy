"""Brain.amend_request: a running planner run takes a changed request (026-early-act-2)."""

import asyncio
from types import SimpleNamespace

from test_app_notes import session
from test_brain import _screen_moves_after_each_action, make

from heffy.decide.fake import FakeDecider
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


# ---------------------------------------------------------------- a stale completion verdict (review finding 2)
class AmendingDecider(FakeDecider):
    """The early step_done is in flight when the person's final words arrive: the verdict it returns was judged on
    the old request."""

    def __init__(self, brain_box, **kw):
        super().__init__({"risk": 0, "step_done": 0.9}, **kw)
        self.box = brain_box

    async def decide(self, questions, **kwargs):
        if questions[0].name == "step_done" and not self.box.get("done"):
            self.box["done"] = True
            self.box["brain"].amend_request(NEW, NOTE)
            await asyncio.sleep(0.2)  # the amended prompt is read and cleared _amended meanwhile
        return await super().decide(questions, **kwargs)


def test_a_done_verdict_judged_before_the_amend_does_not_cancel_the_amended_turn():
    box = {}
    decider = AmendingDecider(box)
    brain, provider, backend, _ = make(
        ["click 10 10\n", 'click 20 20\ndone "all of it"\n'], decider=decider, app_response_timeout_s=0.05
    )
    box["brain"] = brain
    brain.cfg.dry_run = False
    _screen_moves_after_each_action(brain)
    result = asyncio.run(brain.run("open Chrome"))
    assert f"Task: {NEW}" in told(provider, 1)  # the second turn did carry the amended request
    assert len(provider.calls) == 2
    assert len([e for e in backend.posted if e.kind == "mouse_down"]) == 2  # and it acted
    assert "early" not in result.summary
    assert result.summary == "all of it"


def test_a_verdict_after_done_judged_before_the_amend_is_ignored():
    box = {}

    class LateAmend(FakeDecider):
        async def decide(self, questions, **kwargs):
            if questions[0].name == "step_done" and not box.get("done"):
                box["done"] = True
                box["brain"].amend_request(NEW, NOTE)
            return await super().decide(questions, **kwargs)

    brain, provider, _, _ = make(
        ['done "first"\n', 'done "second"\n'],
        decider=LateAmend({"risk": 0, "step_done": 0.9}),
        early_done_threshold=None,
    )
    box["brain"] = brain
    result = asyncio.run(brain.run("open Chrome"))
    assert len(provider.calls) == 2 and f"Task: {NEW}" in told(provider, 1)
    assert result.summary == "second"


# ------------------------------------------------ what the person said never reaches the session log (finding 1)
def logged_run(tmp_path, brain):
    from heffy.telemetry import Telemetry

    brain.telemetry = Telemetry(tmp_path / "runs", brain.clock, session_id="s")
    try:
        result = asyncio.run(brain.run("open Chrome"))
    finally:
        brain.telemetry.close()
    return result, (tmp_path / "runs" / "s.jsonl").read_text(encoding="utf-8")


def test_a_voice_request_and_its_amendment_are_not_in_the_session_log(tmp_path):
    brain, provider, _, _ = make(["click 10 10\n", 'done "ok"\n'])
    brain.mark_spoken()  # the talk key started this task from a partial transcript
    amend_before_turn(brain, 2)
    result, log = logged_run(tmp_path, brain)
    assert result.status == "done"
    # The model got the real words ...
    assert "Task: open Chrome" in told(provider, 0)
    assert f"Task: {NEW}" in told(provider, 1) and NOTE in told(provider, 1)
    # ... the log did not.
    for word in ("Chrome", "cats", "search", "kept talking"):
        assert word not in log
    assert "<speech: " in log


def test_an_amendment_alone_is_speech_and_stays_out_of_the_log(tmp_path):
    brain, provider, _, _ = make(["click 10 10\n", 'done "ok"\n'])
    amend_before_turn(brain, 2)
    _, log = logged_run(tmp_path, brain)
    assert f"Task: {NEW}" in told(provider, 1)
    assert "cats" not in log and "kept talking" not in log
    assert "Chrome" in log  # the typed first request is logged as before


def test_a_typed_request_is_logged_as_before(tmp_path):
    brain, _, _, _ = make(['done "ok"\n'])
    _, log = logged_run(tmp_path, brain)
    assert "open Chrome" in log and "<speech" not in log


def test_the_session_brain_knows_a_request_the_early_act_started(tmp_path):
    s = session(tmp_path)
    try:
        b = s.brain()
        assert not b.is_spoken()
        s.early_act = SimpleNamespace(brain=b, kind="talk")
        assert b.is_spoken()
        s.early_act = None
        assert b.is_spoken()  # and stays so when the act is cleared
        b2 = s.brain()
        b2.private_hints.append("This continues the same task. The person's whole spoken request was: 'x'.")
        assert b2.is_spoken()
    finally:
        s.tasks.close()


# ------------------------------------------- round 2: echoed words in commands, and lines an old prompt queued
DICTATED = "zebra quartz marmalade"


def test_a_spoken_runs_commands_keep_their_text_out_of_the_log(tmp_path):
    brain, provider, backend, _ = make(
        [f'type "{DICTATED}"\nopen "https://example.com/search?q=zebra"\n', 'done "ok"\n']
    )
    brain.mark_spoken()
    result, log = logged_run(tmp_path, brain)
    assert result.status == "done"
    assert DICTATED not in log and "zebra" not in log
    assert "<text: " in log and "type" in log  # the verb stays, the argument does not
    # The action itself is unchanged: it ran, and the model is told what it did, with the real text.
    assert [t.command for t in result.timings][0] == f'type "{DICTATED}"'
    assert f'type "{DICTATED}"' in told(provider, 1)


def test_a_typed_runs_commands_are_logged_as_before(tmp_path):
    brain, _, _, _ = make([f'type "{DICTATED}"\n', 'done "ok"\n'])
    _, log = logged_run(tmp_path, brain)
    assert DICTATED in log


class AmendMidReply(FakeProvider):
    """The person's final words arrive while the reply is still streaming: after the first line, before the second."""

    def __init__(self, script):
        super().__init__(script=script, chunk=5)
        self.brain = None
        self.done = False

    async def stream(self, *args, **kwargs):
        text = ""
        async for piece in super().stream(*args, **kwargs):
            text += piece if isinstance(piece, str) else getattr(piece, "text", "")
            yield piece
            if len(self.calls) == 1 and not self.done and "click 10 10\n" in text:
                self.done = True
                await asyncio.sleep(0.2)  # the dispatcher sends the first line
                self.brain.amend_request(NEW, NOTE)


def test_lines_an_obsolete_prompt_queued_are_not_sent_after_the_amend():
    brain, _, backend, _ = make(["x"])
    provider = AmendMidReply(["click 10 10\nclick 20 20\nclick 30 30\n", 'done "ok"\n'])
    provider.brain = brain
    brain.provider = provider
    result = asyncio.run(brain.run("open Chrome"))
    downs = [(round(e.x), round(e.y)) for e in backend.posted if e.kind == "mouse_down"]
    assert len(downs) == 1  # the line already sent stays sent, the ones planned for the old request do not run
    assert result.status == "done" and len(provider.calls) == 2
    assert f"Task: {NEW}" in told(provider, 1)  # and the amended request is planned again


# ------------------------------------------------------------------ round 3
def test_a_spoken_log_is_redacted_by_the_command_grammar_not_by_quotes():
    brain, _, _, _ = make(["x"])
    brain.mark_spoken()
    red = brain._redact_line
    for line in (
        "write zebra quartz",
        'write "zebra quartz"',
        "finish zebra quartz",
        "type #7 zebra quartz",
        "type(zebra quartz)",
        "search for zebra quartz",
        "- find zebra quartz",
        "open https://example.com/zebra",
        "say zebra quartz",
        "a sentence about zebra",
    ):
        assert "zebra" not in red(line), line
    assert red("write zebra quartz").startswith("write <text: ")
    assert red("finish zebra").startswith("finish <text: ")
    assert red("type #7 zebra") == "type #7 <text: 5 chars>"
    assert red("click 10 20") == "click 10 20"  # a verb with no text keeps its numbers
    assert red("press ctrl+c") == "press ctrl+c"


def test_a_command_waiting_at_the_gate_is_dropped_when_the_request_changes(tmp_path):
    brain, provider, backend, _ = make(["click 10 10\n", 'done "ok"\n'], max_turns=2)
    orig = brain.gate.finalize
    seen = []

    async def finalize(cmd, v):
        out = await orig(cmd, v)
        if not seen:
            seen.append(cmd)
            brain.amend_request(NEW, NOTE)  # the person's words arrive while the gate answers
        return out

    brain.gate.finalize = finalize
    result = asyncio.run(brain.run("open Chrome"))
    assert not [e for e in backend.posted if e.kind == "mouse_down"]  # the obsolete click never went out
    assert len(provider.calls) == 2 and f"Task: {NEW}" in told(provider, 1)
    assert result.status == "done"


def test_a_stale_done_on_the_last_turn_does_not_use_up_the_turn_limit():
    brain, _, _, _ = make(["x"], max_turns=1)
    provider = AmendingProvider(['done "old"\n', 'done "the whole request"\n'], on_call=1)
    provider.brain = brain
    brain.provider = provider
    result = asyncio.run(brain.run("open Chrome"))
    assert len(provider.calls) == 2 and f"Task: {NEW}" in told(provider, 1)
    assert result.status == "done" and result.summary == "the whole request"


# ------------------------------------------------------------------ round 4
def amend_while_the_gate_answers(brain, verb: str):
    """The person's final words arrive while the gate answers for the first line with this verb."""
    orig = brain.gate.finalize
    seen = []

    async def finalize(cmd, v):
        out = await orig(cmd, v)
        if cmd.verb == verb and not seen:
            seen.append(cmd)
            brain.amend_request(NEW, NOTE)
        return out

    brain.gate.finalize = finalize


def test_a_dropped_obsolete_key_leaves_nothing_in_the_gates_typed_line():
    # `type` runs, the amendment lands while the gate answers for the Backspace: the Backspace is dropped, so the
    # field still holds all four digits. A gate that remembers the Backspace would think three and let a Return
    # submit the 4-digit payload on a line it believes it has read.
    brain, provider, backend, _ = make(['type "1234"\npress backspace\n', 'done "ok"\n'])
    amend_while_the_gate_answers(brain, "press")
    result = asyncio.run(brain.run("open Chrome"))
    assert brain.gate.line.text == "1234"
    assert not [e for e in backend.posted if e.kind == "key_down" and e.key == "delete"]
    assert len(provider.calls) == 2 and result.status == "done"


def test_the_confirmed_history_in_a_spoken_log_keeps_no_dictated_words(tmp_path):
    brain, provider, _, _ = make([f"type {DICTATED}\nwrite {DICTATED}\n", 'done "ok"\n'])
    brain.mark_spoken()
    brain.confirmed.extend([f"type {DICTATED} (ok)", f'write "{DICTATED}" (ok)', f"finish {DICTATED} (ok)"])
    _, log = logged_run(tmp_path, brain)
    assert "zebra" not in log and "marmalade" not in log
    assert "type <text: " in log
    assert f"type {DICTATED}" in told(provider, 0)  # the model prompt keeps the real history


def test_an_obsolete_line_is_not_sent_again_after_the_ax_fallback_gate():
    from heffy.act.executor import ExecResult
    from heffy.safety.gate import AX_FOCUS_FAILED, Verdict

    brain, provider, backend, _ = make(["click 10 10\n", 'done "ok"\n'], max_turns=3)
    sends = []

    async def execute(cmd, frame):
        sends.append(cmd)
        return ExecResult(cmd, error=f"{AX_FOCUS_FAILED}: nope")

    brain.executor.execute = execute
    assess = brain.gate.assess

    async def fast(cmd, frame=None, context="", **kw):
        v = await assess(cmd, frame, context, **kw)
        return Verdict("allow", "fast", fast=True) if kw.get("allow_fast", True) and cmd.verb == "click" else v

    brain.gate.assess = fast
    finals = []
    orig = brain.gate.finalize

    async def finalize(cmd, v):
        out = await orig(cmd, v)
        finals.append(cmd)
        if len(finals) == 2:  # the re-check after the AX focus failure
            brain.amend_request(NEW, NOTE)
        return out

    brain.gate.finalize = finalize
    asyncio.run(brain.run("open Chrome"))
    assert [c.verb for c in sends if c.verb == "click"] == [
        "click"
    ]  # the ax-only try; the obsolete re-send never went out
    assert f"Task: {NEW}" in told(provider, 1)
