"""Tool calls are yielded as soon as they are complete, not after the whole
stream ends: the first call goes out before the second one's deltas arrive."""

from __future__ import annotations

import asyncio
import json

from heffy.decide.fake import FakeDecider
from heffy.providers import openai_compatible, openai_responses
from heffy.providers.base import Message, StreamTiming, ToolSpec
from heffy.providers.fake import FakeProvider
from heffy.providers.openai_compatible import OpenAICompatibleProvider
from test_brain import _clicks, _live

CLICK = ToolSpec(
    "click",
    "Click at a point",
    {"type": "object", "properties": {"x": {"type": "integer"}, "y": {"type": "integer"}}, "required": ["x", "y"]},
)
TYPE = ToolSpec(
    "type",
    "Type text",
    {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]},
)
DONE = ToolSpec(
    "done",
    "Finish the task",
    {"type": "object", "properties": {"summary": {"type": "string"}}},
)


def tc(index, name=None, args=None, call_id=None):
    fn = {}
    if name is not None:
        fn["name"] = name
    if args is not None:
        fn["arguments"] = args
    out = {"index": index, "function": fn}
    if call_id:
        out["id"] = call_id
        out["type"] = "function"
    return {"choices": [{"delta": {"tool_calls": [out]}}]}


def finish(reason):
    return {"choices": [{"delta": {}, "finish_reason": reason}]}


def usage(prompt=10, completion=5):
    return {"choices": [], "usage": {"prompt_tokens": prompt, "completion_tokens": completion}}


def run_chat(events, tools, monkeypatch):
    log: list[tuple] = []
    provider = OpenAICompatibleProvider("m", None, "http://127.0.0.1:9/v1")

    async def fake_sse_json(url, *, headers, payload, timing=None, base_url="", model_spec=""):
        for i, ev in enumerate(events):
            log.append(("event", i))
            yield ev

    monkeypatch.setattr(openai_compatible, "sse_json", fake_sse_json)

    async def go():
        out = []
        async for chunk in provider.stream([Message("user", "hi")], tools=tools):
            log.append(("chunk", chunk))
            out.append(chunk)
        return out

    out = asyncio.run(go())
    return provider, out, log


def test_first_call_is_yielded_before_the_second_calls_deltas(monkeypatch):
    events = [
        tc(0, "click", '{"x": 120, ', "call_1"),
        tc(0, None, '"y": 340}'),
        tc(1, "type", '{"te', "call_2"),
        tc(1, None, 'xt": "hi"}'),
        finish("tool_calls"),
        usage(),
    ]
    p, out, log = run_chat(events, [CLICK, TYPE], monkeypatch)
    assert out == ["\nclick 120 340\n", '\ntype "hi"\n']
    first = log.index(("chunk", "\nclick 120 340\n"))
    assert first < log.index(("event", 2))
    assert log.index(("chunk", '\ntype "hi"\n')) < log.index(("event", 4))
    assert p.timing.input_tokens == 10 and p.timing.output_tokens == 5
    assert p.produced is True


def test_single_call_is_yielded_before_the_usage_event(monkeypatch):
    events = [
        tc(0, "click", '{"x": 1, ', "call_1"),
        tc(0, None, '"y": 2}'),
        finish("tool_calls"),
        usage(),
    ]
    p, out, log = run_chat(events, [CLICK], monkeypatch)
    assert out == ["\nclick 1 2\n"]
    emitted = log.index(("chunk", "\nclick 1 2\n"))
    assert emitted < log.index(("event", 2))
    assert emitted < log.index(("event", 3))
    assert p.timing.output_tokens == 5


def test_truncated_second_call_is_dropped_and_the_first_is_kept(monkeypatch):
    events = [
        tc(0, "click", '{"x": 1, "y": 2}', "call_1"),
        tc(1, "type", '{"text": "hel', "call_2"),
        finish("length"),
        usage(),
    ]
    p, out, _ = run_chat(events, [CLICK, TYPE], monkeypatch)
    assert out == ["\nclick 1 2\n"]
    assert p.timing.truncated is True


def test_a_single_call_cut_at_the_limit_is_not_yielded_empty(monkeypatch):
    events = [
        tc(0, "done", '{"summary": "finis', "call_1"),
        finish("length"),
    ]
    p, out, _ = run_chat(events, [DONE], monkeypatch)
    assert out == []
    assert p.timing.truncated is True
    assert p.produced is False


def test_deltas_after_a_sent_index_are_ignored(monkeypatch):
    events = [
        tc(0, "click", '{"x": 1, "y": 2}', "call_1"),
        tc(0, None, "\n  "),
        tc(0, None, '{"x": 9, "y": 9}'),
        finish("tool_calls"),
        usage(),
    ]
    _, out, _ = run_chat(events, [CLICK], monkeypatch)
    assert out == ["\nclick 1 2\n"]


def test_interleaved_calls_are_all_yielded_in_index_order(monkeypatch):
    events = [
        tc(0, "type", '{"te', "call_1"),
        tc(1, "click", '{"x": 1, "y": 2}', "call_2"),
        tc(0, None, 'xt": "hi"}'),
        finish("tool_calls"),
        usage(),
    ]
    _, out, log = run_chat(events, [CLICK, TYPE], monkeypatch)
    assert out == ['\ntype "hi"\n', "\nclick 1 2\n"]
    assert log.index(("chunk", "\nclick 1 2\n")) < log.index(("event", 3))


def test_a_later_call_is_yielded_at_its_own_arguments_after_the_earlier_one(monkeypatch):
    events = [
        tc(0, "click", '{"x": 1, "y": 2}', "call_1"),
        tc(1, "type", '{"te', "call_2"),
        tc(1, None, 'xt": "hi"}'),
        finish("tool_calls"),
        usage(),
    ]
    _, out, log = run_chat(events, [CLICK, TYPE], monkeypatch)
    assert out == ["\nclick 1 2\n", '\ntype "hi"\n']
    assert log.index(("chunk", "\nclick 1 2\n")) < log.index(("event", 1))
    assert log.index(("chunk", '\ntype "hi"\n')) < log.index(("event", 3))


# --------------------------------------------------------------- Responses


class FakeResponse:
    is_success = True
    status_code = 200
    headers = {"content-type": "text/event-stream"}

    def __init__(self, events, log):
        self.events = events
        self.log = log

    async def aiter_lines(self):
        for i, ev in enumerate(self.events):
            self.log.append(("event", i))
            if ev == "[DONE]":
                yield "data: [DONE]"
            else:
                yield "data: " + json.dumps(ev)

    async def __aenter__(self):
        return self

    async def __aexit__(self, *a):
        return False


class FakeClient:
    def __init__(self, events, log):
        self.response = FakeResponse(events, log)

    def stream(self, method, url, headers=None, json=None):
        return self.response

    async def __aenter__(self):
        return self

    async def __aexit__(self, *a):
        return False


def run_responses(events, tools, monkeypatch):
    log: list[tuple] = []
    monkeypatch.setattr(openai_responses.net, "async_client", lambda *a, **k: FakeClient(events, log))
    provider = openai_responses.OpenAIResponses("m", api_key="test-key", base_url="http://127.0.0.1:9/v1")

    async def go():
        out = []
        async for chunk in provider.stream([Message("user", "hi")], tools=tools):
            log.append(("chunk", chunk))
            out.append(chunk)
        return out

    out = asyncio.run(go())
    return provider, out, log


def test_responses_yields_a_call_at_arguments_done_once(monkeypatch):
    events = [
        {
            "type": "response.output_item.added",
            "output_index": 0,
            "item": {"type": "function_call", "id": "call_1", "name": "click", "arguments": ""},
        },
        {"type": "response.function_call_arguments.delta", "item_id": "call_1", "delta": '{"x": 120, '},
        {"type": "response.function_call_arguments.delta", "item_id": "call_1", "delta": '"y": 340}'},
        {
            "type": "response.function_call_arguments.done",
            "item_id": "call_1",
            "arguments": '{"x": 120, "y": 340}',
        },
        {
            "type": "response.output_item.done",
            "output_index": 0,
            "item": {"type": "function_call", "id": "call_1", "name": "click", "arguments": '{"x": 120, "y": 340}'},
        },
        {
            "type": "response.output_item.added",
            "output_index": 1,
            "item": {"type": "function_call", "id": "call_2", "name": "type", "arguments": ""},
        },
        {"type": "response.function_call_arguments.done", "item_id": "call_2", "arguments": '{"text": "hi"}'},
        {
            "type": "response.output_item.done",
            "output_index": 1,
            "item": {"type": "function_call", "id": "call_2", "name": "type", "arguments": '{"text": "hi"}'},
        },
        {"type": "response.completed", "response": {"usage": {"input_tokens": 11, "output_tokens": 4}}},
    ]
    p, out, log = run_responses(events, [CLICK, TYPE], monkeypatch)
    assert out == ["\nclick 120 340\n", '\ntype "hi"\n']
    assert log.index(("chunk", "\nclick 120 340\n")) < log.index(("event", 5))
    assert log.index(("chunk", '\ntype "hi"\n')) < log.index(("event", 8))
    assert p.timing.input_tokens == 11 and p.timing.output_tokens == 4


def test_responses_yields_at_output_item_done_without_arguments_done(monkeypatch):
    events = [
        {
            "type": "response.output_item.added",
            "output_index": 0,
            "item": {"type": "function_call", "id": "call_1", "name": "click", "arguments": ""},
        },
        {"type": "response.function_call_arguments.delta", "item_id": "call_1", "delta": '{"x": 1, "y": 2}'},
        {
            "type": "response.output_item.done",
            "output_index": 0,
            "item": {"type": "function_call", "id": "call_1", "name": "click", "arguments": '{"x": 1, "y": 2}'},
        },
        {
            "type": "response.output_item.added",
            "output_index": 1,
            "item": {"type": "function_call", "id": "call_2", "name": "type", "arguments": ""},
        },
        {"type": "response.function_call_arguments.done", "item_id": "call_2", "arguments": '{"text": "a"}'},
        {"type": "response.completed", "response": {"usage": {}}},
    ]
    _, out, log = run_responses(events, [CLICK, TYPE], monkeypatch)
    assert out == ["\nclick 1 2\n", '\ntype "a"\n']
    assert log.index(("chunk", "\nclick 1 2\n")) < log.index(("event", 3))
    assert log.index(("chunk", '\ntype "a"\n')) < log.index(("event", 5))


def added(index, call_id, name):
    item = {"type": "function_call", "id": call_id, "name": name, "arguments": ""}
    return {"type": "response.output_item.added", "output_index": index, "item": item}


def args_done(index, call_id, args):
    return {
        "type": "response.function_call_arguments.done",
        "output_index": index,
        "item_id": call_id,
        "arguments": args,
    }


COMPLETED = {"type": "response.completed", "response": {"usage": {}}}


def test_responses_interleaved_calls_are_yielded_in_index_order(monkeypatch):
    events = [
        added(0, "call_1", "type"),
        {"type": "response.function_call_arguments.delta", "item_id": "call_1", "delta": '{"te'},
        added(1, "call_2", "click"),
        args_done(1, "call_2", '{"x": 1, "y": 2}'),
        args_done(0, "call_1", '{"text": "hi"}'),
        COMPLETED,
    ]
    _, out, log = run_responses(events, [CLICK, TYPE], monkeypatch)
    assert out == ['\ntype "hi"\n', "\nclick 1 2\n"]
    assert log.index(("chunk", "\nclick 1 2\n")) < log.index(("event", 5))


def test_responses_order_follows_output_index_not_arrival(monkeypatch):
    events = [
        added(1, "call_2", "click"),
        added(0, "call_1", "type"),
        args_done(1, "call_2", '{"x": 1, "y": 2}'),
        args_done(0, "call_1", '{"text": "hi"}'),
        COMPLETED,
    ]
    _, out, _ = run_responses(events, [CLICK, TYPE], monkeypatch)
    assert out == ['\ntype "hi"\n', "\nclick 1 2\n"]


def test_responses_a_call_is_yielded_early_while_a_later_one_is_still_open(monkeypatch):
    events = [
        added(0, "call_1", "click"),
        added(1, "call_2", "type"),
        args_done(0, "call_1", '{"x": 1, "y": 2}'),
        args_done(1, "call_2", '{"text": "hi"}'),
        COMPLETED,
    ]
    _, out, log = run_responses(events, [CLICK, TYPE], monkeypatch)
    assert out == ["\nclick 1 2\n", '\ntype "hi"\n']
    assert log.index(("chunk", "\nclick 1 2\n")) < log.index(("event", 3))
    assert log.index(("chunk", '\ntype "hi"\n')) < log.index(("event", 4))


# -------------------------------------------------- brain: cut with no text


class SilentCutThen(FakeProvider):
    """First reply ends with no text at the token limit; later replies are normal."""

    def __init__(self, script):
        super().__init__(script=script)
        self.streams = 0

    async def stream(self, messages, **kw):
        self.streams += 1
        self.timing = StreamTiming()
        self.calls.append({"messages": messages, "images": 0})
        if self.streams == 1:
            self.timing.truncated = True
            return
        self.timing.mark_headers()
        for piece in self.scripts[min(self.streams - 2, len(self.scripts) - 1)]:
            self.timing.mark_token()
            yield piece
        self.timing.mark_done()


def turn_of(call) -> str:
    text = call["messages"][1].content
    return text[text.rindex("Turn ") :].split(".")[0]


def test_a_reply_cut_with_nothing_written_takes_the_replan_branch():
    brain, _, backend, _ = _live(
        "",
        decider=FakeDecider({"risk": 0, "step_done": 0.99}),
        early_done_threshold=None,
        max_turns=3,
    )
    brain.provider = SilentCutThen(["click 640 300\n", 'done "ok"\n'])
    result = asyncio.run(brain.run("click the button"))
    assert result.status == "done", result.error
    assert _clicks(backend) == 1
    assert [turn_of(c) for c in brain.provider.calls] == ["Turn 1 of 3", "Turn 1 of 3", "Turn 2 of 3"]
    told = brain.provider.calls[1]["messages"][1].content
    assert "cut off at the token limit" in told
    assert "no valid command lines" not in told
