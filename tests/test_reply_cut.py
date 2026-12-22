"""A reply cut at the output token limit never runs its half-written last
line (public #1483): `click 640 300` cut to `click 640 3` is a valid command
the model never meant. The finished lines before the cut still run.

0.2.7: a plan cut before any of its lines went out is planned once more,
bounded, before anything of it executes — a truncated plan is never a
finished turn, and lines that already ran are never re-planned (that could
only repeat them)."""

import asyncio

import pytest

from heffy.decide.fake import FakeDecider
from heffy.providers import get_provider
from heffy.providers.fake import FakeProvider
from test_brain import _clicks, _live
import test_providers
from test_providers import cfg_with, collect, sse

mock = test_providers.mock  # the fixture that answers HTTP requests in memory


class CutProvider(FakeProvider):
    """Streams the first script and reports, like a real adapter, that the
    reply stopped at the token limit."""

    async def stream(self, messages, **kw):
        async for piece in super().stream(messages, **kw):
            yield piece
        if len(self.calls) == 1:
            self.timing.truncated = True


class Cutting(FakeProvider):
    """Streams each scripted reply, and reports the reply cut at the token
    limit for the calls named in `cut_calls` (0-based, like a real adapter
    whose finish chunk says length)."""

    def __init__(self, script, cut_calls):
        super().__init__(script=script)
        self.cut_calls = set(cut_calls)

    async def stream(self, messages, **kw):
        async for piece in super().stream(messages, **kw):
            yield piece
        if len(self.calls) - 1 in self.cut_calls:
            self.timing.truncated = True


def _run(script, *, cut=True):
    brain, _, backend, _ = _live(script, max_turns=2)
    brain.provider = (CutProvider if cut else FakeProvider)(script=[script, 'done "ok"\n'])
    logged = []
    log = brain._log
    brain._log = lambda kind, **kw: (logged.append((kind, kw)), log(kind, **kw))
    asyncio.run(brain.run("click the button"))
    return brain, backend, logged


def _cut_brain(script, cut_calls, **cfg):
    brain, _, backend, _ = _live(
        "",
        decider=FakeDecider({"risk": 0, "step_done": 0.99}),
        early_done_threshold=None,
        **cfg,
    )
    brain.provider = Cutting(script, cut_calls)
    return brain, backend


def turn_of(call) -> str:
    """The "Turn N of M" the planner was told in that call."""
    text = call["messages"][1].content
    return text[text.rindex("Turn ") :].split(".")[0]


def test_the_finished_line_runs_and_the_cut_line_does_not():
    brain, backend, logged = _run("click 640 300\nclick 640 3")
    assert _clicks(backend) == 1
    assert ("reply_cut", {"turn": 1, "raw": "click 640 3"}) in logged
    told = brain.provider.calls[1]["messages"][1].content
    assert "cut off at the token limit" in told and "'click 640 3' did not run" in told
    assert "no valid command lines" not in told


def test_a_reply_cut_before_any_newline_runs_nothing():
    brain, backend, _ = _run("click 640 3")
    assert _clicks(backend) == 0
    told = brain.provider.calls[1]["messages"][1].content
    assert "cut off at the token limit" in told and "no valid command lines" not in told


def test_a_finished_reply_still_runs_its_unterminated_last_line():
    _, backend, logged = _run("click 640 300\nclick 640 3", cut=False)
    assert _clicks(backend) == 2
    assert not any(kind == "reply_cut" for kind, _ in logged)


# ------------------------------------------------------- the plan is retried


def test_a_plan_cut_before_any_line_ran_is_planned_once_more():
    """0.2.7: a reply that stopped at the token limit with no line of it out
    is not a finished turn: the same turn is planned once more, before
    anything of the plan executes."""
    brain, backend = _cut_brain(["click 640 3", "click 640 300\n", 'done "ok"\n'], cut_calls=[0], max_turns=3)
    result = asyncio.run(brain.run("click the button"))
    assert result.status == "done", result.error
    assert _clicks(backend) == 1  # the cut half-line never ran; the re-plan's click did
    assert [turn_of(c) for c in brain.provider.calls] == [
        "Turn 1 of 3",
        "Turn 1 of 3",
        "Turn 2 of 3",
    ]  # the re-plan was the same turn, not a new one
    told = brain.provider.calls[1]["messages"][1].content
    assert "cut off at the token limit" in told and "'click 640 3' did not run" in told


def test_the_cut_retry_is_bounded_to_once_per_turn():
    """Every reply cut before a line ran: each turn gets one re-plan, then it
    counts against the limit — no endless retry loop, nothing ever runs."""
    brain, backend = _cut_brain(["click 640 3"], cut_calls=[0, 1, 2, 3], max_turns=2)
    result = asyncio.run(brain.run("click the button"))
    assert result.status == "max_turns" and result.turns == 2
    assert _clicks(backend) == 0
    assert [turn_of(c) for c in brain.provider.calls] == [
        "Turn 1 of 2",
        "Turn 1 of 2",
        "Turn 2 of 2",
        "Turn 2 of 2",
    ]


def test_a_cut_plan_whose_lines_ran_is_never_replanned():
    """The finished lines of a cut reply already ran: planning the turn again
    could only repeat them (duplicate actions), so the cut note rides the
    next prompt instead and the run goes on."""
    brain, backend = _cut_brain(
        ["click 640 300\nclick 640 3", "click 640 300\n", 'done "ok"\n'], cut_calls=[0], max_turns=3
    )
    result = asyncio.run(brain.run("click the button"))
    assert result.status == "done", result.error
    assert _clicks(backend) == 2  # one per turn, never the cut half-line
    assert [turn_of(c) for c in brain.provider.calls] == [
        "Turn 1 of 3",
        "Turn 2 of 3",
        "Turn 3 of 3",
    ]  # no same-turn re-plan after a line ran
    told = brain.provider.calls[1]["messages"][1].content
    assert "cut off at the token limit" in told and "'click 640 3' did not run" in told


def test_a_say_cut_off_with_the_plan_is_said_once_on_the_retry():
    """A say held back as a possible answer is not lost with the cut line:
    nothing of the plan went out, so the re-plan says it again, exactly
    once."""
    brain, backend = _cut_brain(
        ['say "It saves the file"\nclick 640 3', 'say "It saves the file"\ndone "answered"\n'],
        cut_calls=[0],
        max_turns=3,
    )
    result = asyncio.run(brain.run("what does this button do"))
    assert result.status == "done", result.error
    assert brain.said == ["It saves the file"]  # said once, on the re-plan
    assert [turn_of(c) for c in brain.provider.calls] == ["Turn 1 of 3", "Turn 1 of 3"]


# ------------------------------------------------- each adapter reports the cut


@pytest.mark.parametrize(
    "spec, env, events",
    [
        (
            "anthropic:claude-haiku-5-5",
            {"ANTHROPIC_API_KEY": "k"},
            [
                {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "click 1 2\nclick 6"}},
                {"type": "message_delta", "delta": {"stop_reason": "{stop}"}, "usage": {"output_tokens": 9}},
                {"type": "message_stop"},
            ],
        ),
        (
            "openrouter:some/model",
            {"OPENROUTER_API_KEY": "k"},
            [
                {"choices": [{"delta": {"content": "click 1 2\nclick 6"}}]},
                {"choices": [{"delta": {}, "finish_reason": "{stop}"}]},
            ],
        ),
        (
            "gemini:gemini-3.1-flash-lite",
            {"GEMINI_API_KEY": "g"},
            [
                {"candidates": [{"content": {"parts": [{"text": "click 1 2\nclick 6"}]}}]},
                {"candidates": [{"content": {"parts": []}, "finishReason": "{stop}"}]},
            ],
        ),
    ],
)
@pytest.mark.parametrize("at_limit", [True, False])
def test_adapters_say_when_the_reply_stopped_at_the_limit(mock, monkeypatch, spec, env, events, at_limit):
    limit = {"anthropic": "max_tokens", "openrouter": "length", "gemini": "MAX_TOKENS"}[spec.split(":")[0]]
    normal = {"anthropic": "end_turn", "openrouter": "stop", "gemini": "STOP"}[spec.split(":")[0]]
    stop = limit if at_limit else normal
    filled = [_fill(e, stop) for e in events]
    mock(lambda r: sse(filled))
    p = get_provider(spec, cfg_with(monkeypatch, **env))
    assert "".join(collect(p)) == "click 1 2\nclick 6"
    assert p.timing.truncated is at_limit


def _fill(value, stop):
    if isinstance(value, dict):
        return {k: _fill(v, stop) for k, v in value.items()}
    if isinstance(value, list):
        return [_fill(v, stop) for v in value]
    return stop if value == "{stop}" else value
