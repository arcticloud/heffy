"""026-B5: in Drive the model acts through the acting tools, a question back
keeps the person in the same task, and a plain answer is the answer card.

Every network peer here is a fake HTTP server on 127.0.0.1 returning recorded
provider-format responses (tests/fixtures/providers). No real key is used and
any other connection fails the test.
"""

from __future__ import annotations

import asyncio
import json
import socket
import threading
from types import SimpleNamespace
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

from brain_host import as_brain_host
from test_server import ack, client, frame, send, until

from heffy.act.executor import Executor
from heffy.act.quartz import DryRunBackend
from heffy.brain import Brain, BrainConfig
from heffy.capture.ring import FrameRing
from heffy.clock import SessionClock
from heffy.config import Config
from heffy.decide.acting_tools import acting_tools, is_question_request, looks_like_question
from heffy.decide.fake import FakeDecider
from heffy.providers import get_provider
from heffy.providers._tools import tool_call_line
from heffy.safety.gate import SafetyGate
from heffy.safety.killswitch import KillSwitch
from heffy.server.session import HEADER
from heffy.types import DisplayGeometry, Frame

FIXTURES = Path(__file__).parent / "fixtures" / "providers"
DISPLAY = DisplayGeometry(1, 0, 0, 1280, 831, 1.0)
QUESTION = "Слушаю. Что сделать?"
ANSWER = "The capital of France is Paris."
FOLLOW_UP = "напиши hello в блокноте"
ORIGINAL = "сделай запись в блокноте"


def fixture(name: str) -> bytes:
    return (FIXTURES / name).read_text(encoding="utf-8").encode("utf-8")


def anthropic_tool_calls(*calls: tuple[str, dict]) -> bytes:
    """An Anthropic SSE reply with the given tool_use calls, in order."""
    events: list[str] = []

    def event(name: str, data: dict) -> None:
        events.append(f"event: {name}\ndata: {json.dumps(data, ensure_ascii=False)}\n\n")

    event(
        "message_start",
        {
            "type": "message_start",
            "message": {
                "id": "msg_progress_phrases",
                "type": "message",
                "role": "assistant",
                "model": "claude-haiku-5-5",
                "content": [],
                "usage": {"input_tokens": 1000, "output_tokens": 1},
            },
        },
    )
    for index, (name, arguments) in enumerate(calls):
        event(
            "content_block_start",
            {
                "type": "content_block_start",
                "index": index,
                "content_block": {"type": "tool_use", "id": f"toolu_{index}", "name": name, "input": {}},
            },
        )
        event(
            "content_block_delta",
            {
                "type": "content_block_delta",
                "index": index,
                "delta": {"type": "input_json_delta", "partial_json": json.dumps(arguments, ensure_ascii=False)},
            },
        )
        event("content_block_stop", {"type": "content_block_stop", "index": index})
    event(
        "message_delta", {"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 30}}
    )
    event("message_stop", {"type": "message_stop"})
    return "".join(events).encode("utf-8")


def _loopback(address) -> bool:
    host = address[0] if isinstance(address, tuple) else address
    return host in ("127.0.0.1", "::1", "localhost")


def _local_socket(sock, address) -> bool:
    af_unix = getattr(socket, "AF_UNIX", None)
    return af_unix is not None and getattr(sock, "family", None) == af_unix and isinstance(address, (str, bytes))


@pytest.fixture
def offline(monkeypatch):
    """Block every connection and name lookup that is not loopback or a local unix socket."""
    real_connect, real_gai = socket.socket.connect, socket.getaddrinfo
    blocked: list = []

    def connect(self, address):
        if not _local_socket(self, address) and not _loopback(address):
            blocked.append(address)
            raise OSError(f"network blocked in test: {address}")
        return real_connect(self, address)

    def getaddrinfo(host, *a, **kw):
        h = host.decode() if isinstance(host, bytes) else host
        if h is not None and not _loopback((h,)):
            blocked.append(h)
            raise socket.gaierror(f"name lookup blocked in test: {h}")
        return real_gai(host, *a, **kw)

    monkeypatch.setattr(socket.socket, "connect", connect)
    monkeypatch.setattr(socket, "getaddrinfo", getaddrinfo)
    return blocked


@pytest.mark.skipif(not hasattr(socket, "AF_UNIX"), reason="AF_UNIX sockets are not available on this platform")
def test_offline_allows_local_sockets_and_blocks_network(offline, tmp_path):
    if hasattr(socket, "AF_UNIX"):
        path = tmp_path / "ws"
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
            server.bind(str(path))
            server.listen(1)
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
                client.connect(str(path))
                assert offline == []

    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as client:
        with pytest.raises(OSError, match="network blocked"):
            client.connect(("203.0.113.9", 80))
    assert offline == [("203.0.113.9", 80)]

    with pytest.raises(socket.gaierror, match="name lookup blocked"):
        socket.getaddrinfo("example.invalid", 80)
    assert offline == [("203.0.113.9", 80), "example.invalid"]


class FakeProviderServer:
    """Loopback HTTP server that answers each POST with the next recorded SSE
    response and records every request body."""

    def __init__(self):
        self.requests: list[dict] = []
        self.replies: list[bytes] = []
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                n = int(self.headers.get("content-length") or 0)
                raw = self.rfile.read(n) if n else b""
                body = json.loads(raw) if raw else None
                outer.requests.append({"path": self.path, "headers": dict(self.headers), "body": body})
                data = outer.replies.pop(0) if len(outer.replies) > 1 else outer.replies[0]
                if data == b"HTTP400":  # 026-B5: an endpoint that refuses the request
                    data = json.dumps({"error": {"message": "tools are not supported by this model"}}).encode()
                    self.send_response(400)
                    self.send_header("content-type", "application/json")
                    self.send_header("content-length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                    return
                self.send_response(200)
                self.send_header("content-type", "text/event-stream")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *a):
                pass

        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.httpd.server_address[1]}"
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()


@pytest.fixture
def server():
    s = FakeProviderServer()
    yield s
    s.close()


PROVIDERS = {
    "anthropic": {
        "spec": "anthropic:claude-haiku-5-5",
        "env": {"ANTHROPIC_API_KEY": "test-anthropic-key-not-real"},
        "base_env": "HEFFY_ANTHROPIC_BASE_URL",
        "prefix": "",
        "tool_names": ("click", "type", "done", "ask_user", "act"),
    },
    "openai": {
        "spec": "openai:gpt-6-luna",
        "env": {"OPENAI_API_KEY": "test-openai-key-not-real"},
        "base_env": "HEFFY_OPENAI_BASE_URL",
        "prefix": "/v1",
        "tool_names": ("click", "type", "done", "ask_user", "act"),
    },
    "gemini": {
        "spec": "gemini:gemini-3.1-flash-lite",
        "env": {"GEMINI_API_KEY": "test-gemini-key-not-real"},
        "base_env": "HEFFY_GEMINI_BASE_URL",
        "prefix": "/v1beta",
        "tool_names": ("click", "type", "done", "ask_user", "act"),
    },
    # An arbitrary local model behind an OpenAI-compatible Chat Completions
    # endpoint: tools are offered until the endpoint itself refuses them.
    "compatible": {
        "spec": "openai-compatible:qwen2.5-vl:7b-instruct",
        "env": {},
        "base_env": "HEFFY_OPENAI_COMPATIBLE_BASE_URL",
        "prefix": "/v1",
        "tool_names": ("click", "type", "done", "ask_user", "act"),
    },
}


def configure(monkeypatch, server, name: str) -> None:
    p = PROVIDERS[name]
    for k, v in p["env"].items():
        monkeypatch.setenv(k, v)
    monkeypatch.setenv(p["base_env"], server.url + p["prefix"])


def make_brain(monkeypatch, server, name: str):
    configure(monkeypatch, server, name)
    as_brain_host(monkeypatch, "windows")
    clock = SessionClock()
    ring = FrameRing()
    ring.push(Frame(b"\xff\xd8jpeg", 1280, 831, clock.now(), display=DISPLAY))
    backend = DryRunBackend()
    ks = KillSwitch()
    decider = FakeDecider({"risk": 0, "step_done": 0.9})
    provider = get_provider(PROVIDERS[name]["spec"], Config())
    brain = Brain(
        provider=provider,
        decider=decider,
        ring=ring,
        executor=Executor(backend, clock, ks),
        gate=SafetyGate(decider, platform="windows"),
        clock=clock,
        killswitch=ks,
        config=BrainConfig(
            dry_run=False,
            max_turns=4,
            platform="windows",
            app_response_timeout_s=0.02,
            early_done_threshold=None,
        ),
        printer=lambda _msg: None,
    )
    run = brain.executor.execute

    async def execute(cmd, fr):
        res = await run(cmd, fr)
        if cmd.verb not in ("say", "done", "note", "task", "wait"):
            brain.ring.push(
                Frame(
                    b"\xff\xd8moved" + bytes([brain.ring.seq % 250]), 1280, 831, brain.ring.newest().t, display=DISPLAY
                )
            )
        return res

    brain.executor.execute = execute
    return brain, backend


def body_text(request: dict) -> str:
    return json.dumps(request["body"], ensure_ascii=False)


def tool_names(request: dict, name: str) -> list[str]:
    body = request["body"]
    if name == "anthropic":
        return [t["name"] for t in body.get("tools") or []]
    if name == "openai":
        return [t["name"] for t in body.get("tools") or []]
    decls = []
    for group in body.get("tools") or []:
        decls.extend(d.get("name") for d in group.get("functionDeclarations") or [])
    return decls


# ------------------------------------------------------------------ unit checks
def test_acting_tools_cover_click_type_done_and_ask_user():
    names = {t.name for t in acting_tools()}
    assert {"click", "type", "press", "open", "done", "ask_user", "act"} <= names
    assert looks_like_question("Слушаю. Что сделать?") and looks_like_question("Which one?")
    assert not looks_like_question("The capital of France is Paris.")
    assert tool_call_line("ask_user", '{"question": "Which file?"}') == 'say "Which file?"'
    assert tool_call_line("ask_user", {"question": "Which file"}, []) == 'say "Which file?"'
    assert tool_call_line("press", '{"keys": "ctrl+l"}') == "press ctrl+l"
    assert tool_call_line("act", '{"lines": ["click 1 2", "wait 50"]}') == "click 1 2\nwait 50"


# 026-B5 review, finding 11: the tools speak the session's coordinate space.
def test_acting_tools_speak_the_session_coordinate_space():
    pixels = acting_tools("pixels")
    grid = acting_tools("norm1000")

    def by_name(tools):
        return {t.name: t for t in tools}

    click = by_name(grid)["click"]
    x = click.parameters["properties"]["x"]
    assert "0-1000 grid" in x["description"] and x["maximum"] == 1000 and x["minimum"] == 0
    plain = by_name(pixels)["click"].parameters["properties"]["x"]
    assert "pixel" in plain["description"] and "maximum" not in plain
    # Scrolling is an amount, never a place: no grid, no pixels in its wording.
    assert "amount" in by_name(grid)["scroll"].description
    assert "amount" in by_name(pixels)["scroll"].description
    assert "pixel" not in by_name(pixels)["scroll"].description
    assert by_name(pixels)["click"].description == by_name(grid)["click"].description


# 026-B5 review, finding 10: an unfinished tool call is rejected, never run
# with empty arguments (a truncated `done` must not complete the task).
def test_malformed_and_argumentless_tool_calls_are_rejected():
    tools = acting_tools()
    assert tool_call_line("done", '{"summary": "ok"}', tools) == 'done "ok"'
    assert tool_call_line("done", "", tools) == ""
    assert tool_call_line("done", '{"summary": ', tools) == ""
    assert tool_call_line("done", '{"summary": "  "}', tools) == ""
    assert tool_call_line("done", "null", tools) == ""
    assert tool_call_line("click", '{"x": 0, "y": 40}', tools) == "click 0 40"
    assert tool_call_line("click", '{"x": 40}', tools) == ""
    assert tool_call_line("ask_user", "{}", tools) == ""
    assert tool_call_line("act", "{}", tools) == ""
    assert tool_call_line("act", '{"lines": ["click 1 2"]}', tools) == "click 1 2"


# 026-B5 review round 2, finding 10: the legacy line argument goes through
# the same required-field validation; a bare done without a summary is rejected.
def test_legacy_line_argument_and_bare_done_are_rejected():
    tools = acting_tools()
    assert tool_call_line("done", '{"line": "done"}', tools) == ""
    assert tool_call_line("done", '{"line": "done \\"\\""}', tools) == ""
    assert tool_call_line("done", '{"command": "done"}', tools) == ""
    assert tool_call_line("act", '{"line": "done"}', tools) == ""
    assert tool_call_line("done", '{"line": "done \\"saved\\""}', tools) == 'done "saved"'
    assert tool_call_line("click", '{"line": "click 1 2"}', tools) == "click 1 2"
    assert tool_call_line("click", '{"line": "click 1"}', tools) == ""
    # 026-B5 fix round 3, finding 10: act with lines goes through the same
    # grammar check; a bare done without a summary is rejected, a full done
    # with its summary still runs.
    assert tool_call_line("act", '{"lines": ["done"]}', tools) == ""
    assert tool_call_line("act", '{"lines": ["done"]}', []) == ""
    assert tool_call_line("act", '{"lines": ["click 1 2", "done"]}', tools) == ""
    assert tool_call_line("act", '{"lines": ["done \\"\\""]}', tools) == ""
    assert tool_call_line("act", '{"lines": ["click 1 2", "done \\"saved\\""]}', tools) == ('click 1 2\ndone "saved"')
    assert tool_call_line("act", '{"lines": ["click 1 2"]}', tools) == "click 1 2"


# 026-B5 review, finding 8: a request phrased as a question is still a task.
def test_an_action_request_pharsed_as_a_question_is_not_a_question():
    assert not is_question_request("Can you open Notepad?")
    assert not is_question_request("Could you please close the window")
    assert not is_question_request("Можешь открыть блокнот и написать hello?")
    # 026-B5 review round 2, finding 8: an action verb in any phrasing makes
    # the request a task, delete included.
    assert not is_question_request("Can you delete that file?")
    assert not is_question_request("I want you to delete that file")
    assert not is_question_request("Пожалуйста, удали тот файл?")
    assert is_question_request("what is the capital of France")
    assert is_question_request("can you tell me the capital of France")
    assert is_question_request("Можешь подсказать, сколько стоит билет?")


# 026-B5 fix round 3, finding 8: the classifier is inverted. Factual only for
# requests that ask for information; every polite "can you / could you /
# would you / please / will you + verb" and every other request is an action
# unless it asks for information.
@pytest.mark.parametrize(
    ("text", "factual"),
    [
        ("archive this email", False),
        ("Can you archive this email?", False),
        ("delete that file", False),
        ("Can you delete that file?", False),
        ("open Notepad", False),
        ("send it", False),
        ("move it to Done", False),
        ("rename the file", False),
        ("reply to him", False),
        ("mute the tab", False),
        ("Could you please archive this email?", False),
        ("would you move it to Done", False),
        ("will you send it", False),
        ("please rename the file", False),
        ("можешь заархивировать письмо", False),
        ("удали этот файл", False),
        ("Можешь удалить тот файл?", False),
        ("пожалуйста, переименуй файл", False),
        ("puedes archivar este correo", False),
        ("puedes borrar ese archivo", False),
        ("por favor abre Notepad", False),
        ("can you tell me the time", True),
        ("what is on my screen", True),
        ("что тут написано", True),
        ("what is the capital of France", True),
        ("what's on my screen", True),
        ("who wrote this", True),
        ("where is the settings window", True),
        ("how many files are open", True),
        ("is the window maximized", True),
        ("does this app save automatically", True),
        ("did the message send", True),
        ("tell me what is on my screen", True),
        ("explain what this button does", True),
        ("describe the window on the left", True),
        ("could you tell me the time", True),
        ("would you explain this error", True),
        ("please tell me the time", True),
        ("можешь подсказать, который час", True),
        ("что это за окно", True),
        ("сколько сейчас времени", True),
        ("qué hora es", True),
        ("qué hay en mi pantalla", True),
        ("puedes decirme la hora", True),
        ("dime qué hora es", True),
        ("explica qué hace este botón", True),
    ],
)
def test_inverted_classifier_factual_only_for_information_requests(text, factual):
    assert is_question_request(text) is factual, text


# 026-B5 fix round 3, finding 8: "Can you archive this email?" is an action.
# Prose with no action is retried with the feedback, never shown as an
# answer card, and the next reply acts.
def test_can_you_archive_this_email_retries_prose_as_an_action(offline, server, monkeypatch):
    server.replies = [fixture("anthropic_answer.sse"), fixture("anthropic_tool_use.sse")]
    brain, backend = make_brain(monkeypatch, server, "anthropic")
    result = asyncio.run(brain.run("Can you archive this email?"))
    assert result.status == "done", result.error
    assert result.summary == "Clicked and typed hello"
    assert brain.said == [], "prose while acting is never an answer card"
    assert len(server.requests) == 2, "the action request was retried, not answered"
    assert "no valid command lines" in body_text(server.requests[1])
    assert sum(e.kind == "mouse_down" for e in backend.posted) == 1
    assert offline == []


# 026-B5 review round 2, finding 7, and fix round 3: ask_user ends the turn
# for good; the commands the model wrote after it in the same reply never
# run and the drop is logged. This holds whether the request is an action or
# a factual question.
@pytest.mark.parametrize("name", ["anthropic"])
@pytest.mark.parametrize("request_text", ["open the report and pick the file", "what is on my screen"])
def test_commands_after_ask_user_in_the_same_reply_never_run_and_are_logged(
    offline, server, monkeypatch, name, request_text
):
    server.replies = [fixture(f"{name}_ask_then_click.sse")]
    brain, backend = make_brain(monkeypatch, server, name)
    events = []
    brain.telemetry = SimpleNamespace(event=lambda t, **kw: events.append((t, kw)))
    result = asyncio.run(brain.run(request_text))
    assert result.status == "asked", result.error
    assert result.summary == "Which file should I open?"
    assert result.turns == 1
    assert backend.posted == [], "the click written after ask_user never runs"
    assert [t.command for t in result.timings] == ['say "Which file should I open?"']
    assert any(t == "after_ask" and "click 60 40" in str(kw) for t, kw in events), events
    assert len(server.requests) == 1, "the question ends the turn: no second planner request"
    assert offline == []


# 026-B5 review round 2, finding 8: "Can you delete that file?" is a task;
# prose is retried as an action, and the dangerous action still asks first.
def test_delete_request_phrased_as_a_question_retries_prose_and_confirms_the_dangerous_action(
    offline, server, monkeypatch
):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "macos")
    server.replies = [fixture("anthropic_answer.sse"), fixture("anthropic_delete_tool_use.sse")]

    async def run():
        async with client("drive", platform="macos", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="Can you delete that file?")
            q = await until(ws, "confirm.request")
            assert q["summary"].startswith("press "), q
            # The first prose reply was retried as an action (no answer card,
            # a second planner request with the feedback).
            assert len(server.requests) == 2, len(server.requests)
            assert "no valid command lines" in body_text(server.requests[1])
            await send(ws, "confirm.reply", confirm_id=q["confirm_id"], approved=False)
            await _wait_job_done(s)

    asyncio.run(run())
    assert offline == []


# 026-B5 review round 2, finding 9: the brain tags say as progress, question
# or answer in the protocol; the client does not infer it from punctuation.
def test_say_kind_is_tagged_by_the_brain_in_the_protocol(offline, server, monkeypatch):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "windows")

    async def question():
        server.replies = [fixture("anthropic_question.sse")]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text=ORIGINAL)
            said = await until(ws, "say")
            assert said["kind"] == "question" and said["text"] == QUESTION
            assert isinstance(said["task_id"], int)
            assert isinstance(said["question_id"], str) and said["question_id"]
            assert "local" not in said
            say_cmd = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, say_cmd)

    async def progress_say():
        server.replies = [fixture("anthropic_progress_then_done.sse")]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="open Notepad and write hello")
            said = await until(ws, "say")
            assert said["kind"] == "progress" and said["text"] == "Opening Notepad"
            assert isinstance(said["task_id"], int) and "question_id" not in said
            for _ in range(4):
                c = (await until(ws, "computer.commands"))["cmds"][0]
                await ack(ws, c)
                if c["line"].startswith("done "):
                    break
            await until(ws, "task.updated", state="done")
            assert s.followup_window is None

    async def answer_say():
        server.replies = [fixture("anthropic_answer.sse")]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="what is the capital of France")
            said = await until(ws, "say")
            assert said["kind"] == "answer" and said["text"] == ANSWER
            assert isinstance(said["task_id"], int) and "question_id" not in said
            say_cmd = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, say_cmd)

    asyncio.run(question())
    asyncio.run(progress_say())
    asyncio.run(answer_say())
    assert offline == []


# 026-B5 fix round 3, finding 9: on a factual request an earlier say such as
# "Let me check" is progress (never an answer card); only the final say right
# before done is the answer.
def test_factual_task_progress_say_is_progress_and_final_say_before_done_is_answer(offline, server, monkeypatch):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "windows")

    async def run():
        server.replies = [fixture("anthropic_progress_answer_done.sse")]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="what is the capital of France")
            first = await until(ws, "say")
            assert first["kind"] == "progress" and first["text"] == "Let me check"
            assert "question_id" not in first
            c = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, c)
            second = await until(ws, "say")
            assert second["kind"] == "answer" and second["text"] == ANSWER
            assert "question_id" not in second
            for _ in range(4):
                c = (await until(ws, "computer.commands"))["cmds"][0]
                await ack(ws, c)
                if c["line"].startswith("done "):
                    break
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    assert offline == []


def test_final_say_filler_before_done_is_progress(offline, server, monkeypatch):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "windows")

    async def run():
        server.replies = [
            anthropic_tool_calls(
                ("say", {"text": "Let me check"}),
                ("done", {"summary": "Answered the question"}),
            )
        ]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="what is the capital of France")
            said = await until(ws, "say")
            assert said["kind"] == "progress" and said["text"] == "Let me check"
            assert "question_id" not in said
            for _ in range(4):
                c = (await until(ws, "computer.commands"))["cmds"][0]
                await ack(ws, c)
                if c["line"].startswith("done "):
                    break
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    assert offline == []


def test_final_say_russian_filler_before_done_is_progress(offline, server, monkeypatch):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "windows")

    async def run():
        server.replies = [
            anthropic_tool_calls(
                ("say", {"text": "Сейчас посмотрю."}),
                ("done", {"summary": "Answered the question"}),
            )
        ]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="какая погода")
            said = await until(ws, "say")
            assert said["kind"] == "progress" and said["text"] == "Сейчас посмотрю."
            assert "question_id" not in said
            for _ in range(4):
                c = (await until(ws, "computer.commands"))["cmds"][0]
                await ack(ws, c)
                if c["line"].startswith("done "):
                    break
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    assert offline == []


def test_final_say_with_digit_before_done_is_answer(offline, server, monkeypatch):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "windows")

    async def run():
        answer = "The meeting is at 3 pm."
        server.replies = [
            anthropic_tool_calls(
                ("say", {"text": answer}),
                ("done", {"summary": "Answered the question"}),
            )
        ]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="what time is the meeting")
            said = await until(ws, "say")
            assert said["kind"] == "answer" and said["text"] == answer
            assert "question_id" not in said
            for _ in range(4):
                c = (await until(ws, "computer.commands"))["cmds"][0]
                await ack(ws, c)
                if c["line"].startswith("done "):
                    break
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    assert offline == []


def test_final_say_question_back_before_done_stays_question(offline, server, monkeypatch):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "windows")

    async def run():
        server.replies = [
            anthropic_tool_calls(
                ("say", {"text": "Let me check?"}),
                ("done", {"summary": "Asked the person"}),
            )
        ]
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            await send(ws, "input.text.append", text="what is the capital of France")
            said = await until(ws, "say")
            assert said["kind"] == "question" and said["text"] == "Let me check?"
            assert isinstance(said.get("question_id"), str) and said["question_id"]
            say_cmd = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, say_cmd)

    asyncio.run(run())
    assert offline == []


def test_answer_text_ignores_short_replies_and_progress_phrases():
    from heffy.brain.loop import _is_answer_text

    assert not _is_answer_text("Let me check")
    assert not _is_answer_text("let me check the calendar")
    assert not _is_answer_text("Сейчас посмотрю.")
    assert not _is_answer_text("Paris.")
    assert _is_answer_text("The meeting is at 3 pm.")
    assert _is_answer_text("Room 4")


# ------------------------------------------------- acting + ask_user in one turn
@pytest.mark.parametrize("name", ["anthropic"])
def test_actions_then_a_question_end_the_turn_for_the_answer(offline, server, monkeypatch, name):
    # 026-B5 review, finding 7: the click runs, then the model's question
    # ends the task for good: no further planner turn races the microphone.
    server.replies = [fixture(f"{name}_act_then_ask.sse")]
    brain, backend = make_brain(monkeypatch, server, name)
    result = asyncio.run(brain.run("open the report and pick the file"))
    assert result.status == "asked", result.error
    assert result.summary == "Which file should I open?"
    assert result.turns == 1
    assert sum(e.kind == "mouse_down" for e in backend.posted) == 1
    assert brain.said == ["Which file should I open?"]
    assert len(server.requests) == 1, "the question ends the turn: no second planner request"
    assert offline == []


# ---------------------------------------- tools an endpoint refuses are detected
@pytest.mark.parametrize("name", ["compatible"])
def test_an_endpoint_that_refuses_tools_plans_in_plain_commands(offline, server, monkeypatch, name):
    # 026-B5 review, finding 12: the request with tools fails with a 400, the
    # same request without them is answered, and the provider remembers.
    server.replies = [b"HTTP400", fixture(f"{name}_question.sse")]
    brain, backend = make_brain(monkeypatch, server, name)
    provider = brain.provider
    result = asyncio.run(brain.run("open Notepad and write hello"))
    assert result.status == "asked", result.error
    assert result.summary == QUESTION
    assert provider.tools_ok is False and provider.supports_tools is False
    first, second = server.requests
    assert "tools" in first["body"] and "tools" not in second["body"]
    # The next turn plans without offering tools again, in the plain command
    # grammar the compatible endpoint always understood.
    server.replies = [fixture(f"{name}_commands.sse")]
    result = asyncio.run(brain.run("open Notepad and write hello again"))
    assert result.status == "done", result.error
    assert result.summary == "Clicked and typed hello"
    (third,) = server.requests[2:]
    assert "tools" not in third["body"], third["body"]
    assert "Acting tools" not in body_text(third)
    assert offline == []


# ---------------------------------------------------- tool_use acts, no answer
@pytest.mark.parametrize("name", ["anthropic", "openai", "gemini"])
def test_tool_use_dispatches_actions_and_no_answer_text(offline, server, monkeypatch, name):
    server.replies = [fixture(f"{name}_tool_use.sse")]
    brain, backend = make_brain(monkeypatch, server, name)
    result = asyncio.run(brain.run("open Notepad and type hello"))
    assert result.status == "done", result.error
    assert result.summary == "Clicked and typed hello"
    assert brain.said == [], "an acting reply is not an answer card"
    assert "".join(e.text or "" for e in backend.posted if e.kind == "unicode") == "hello"
    assert sum(e.kind == "mouse_down" for e in backend.posted) == 1
    commands = [t.command for t in result.timings]
    click_line = "click 76 33 left" if name == "gemini" else "click 60 40"
    assert commands == [click_line, 'type "hello"', 'done "Clicked and typed hello"']
    # The request carried the acting tools and the acting-first instruction.
    (request,) = server.requests
    assert set(PROVIDERS[name]["tool_names"]) <= set(tool_names(request, name))
    assert "Acting tools" in body_text(request) and "Do the task with the tools now" in body_text(request)
    if name == "anthropic":
        assert request["body"]["tool_choice"] == {"type": "auto"}
    if name == "gemini":
        assert request["body"]["toolConfig"] == {"functionCallingConfig": {"mode": "AUTO"}}
    assert offline == []


# ------------------------------------------ question back keeps listening, no answer
@pytest.mark.parametrize("name", ["anthropic", "openai", "gemini"])
def test_question_back_is_spoken_as_a_question_not_an_answer(offline, server, monkeypatch, name):
    server.replies = [fixture(f"{name}_question.sse")]
    brain, backend = make_brain(monkeypatch, server, name)
    result = asyncio.run(brain.run("open Notepad and write hello"))
    assert result.status == "asked", result.error
    assert result.summary == QUESTION
    assert result.turns == 1
    assert backend.posted == [], "a question back is not an action"
    assert brain.said == [QUESTION]
    assert [t.command for t in result.timings] == [f'say "{QUESTION}"']
    # The tools went with this request too (the model chose plain text).
    (request,) = server.requests
    assert set(PROVIDERS[name]["tool_names"]) <= set(tool_names(request, name))
    assert offline == []


# ------------------------------------------------- answer to a question is an answer
@pytest.mark.parametrize("name", ["anthropic", "openai", "gemini"])
def test_factual_answer_to_a_question_is_shown_as_the_answer(offline, server, monkeypatch, name):
    server.replies = [fixture(f"{name}_answer.sse")]
    brain, backend = make_brain(monkeypatch, server, name)
    result = asyncio.run(brain.run("what is the capital of France"))
    assert result.status == "done", result.error
    assert result.summary == ANSWER
    assert brain.said == [ANSWER]
    assert backend.posted == []
    assert [t.command for t in result.timings] == [f'say "{ANSWER}"']
    assert offline == []


def test_ask_user_tool_becomes_a_question_line_with_a_question_mark(offline, server, monkeypatch):
    server.replies = [
        (
            "event: content_block_start\n"
            'data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_ask",'
            '"name":"ask_user","input":{"question":"Which file should I open"}}}\n\n'
            "event: content_block_stop\n"
            'data: {"type":"content_block_stop","index":0}\n\n'
            "event: message_stop\n"
            'data: {"type":"message_stop"}\n\n'
        ).encode()
    ]
    brain, backend = make_brain(monkeypatch, server, "anthropic")
    result = asyncio.run(brain.run("continue"))
    assert result.status == "asked" and result.summary == "Which file should I open?"
    assert brain.said == ["Which file should I open?"]
    assert backend.posted == []
    assert looks_like_question(result.summary)


# 026-B5 fix round 4, finding 7: a question longer than the display cap is
# still a question back. The cap cuts only what is shown; the click the
# model wrote after ask_user never runs and the task waits for the answer.
def test_long_ask_user_tool_stops_the_click_after_it(offline, server, monkeypatch):
    question = "Which file should I open " + "x" * (5_000 - len("Which file should I open ") - 1) + "?"
    assert len(question) == 5_000

    def event(kind: str, body: dict) -> str:
        return f"event: {kind}\ndata: {json.dumps(body)}\n\n"

    ask = json.dumps({"question": question})
    sse = "".join(
        [
            event(
                "message_start",
                {
                    "type": "message_start",
                    "message": {
                        "id": "msg_long_ask",
                        "type": "message",
                        "role": "assistant",
                        "content": [],
                        "usage": {"input_tokens": 1200, "output_tokens": 1},
                    },
                },
            ),
            event(
                "content_block_start",
                {
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {"type": "tool_use", "id": "toolu_ask", "name": "ask_user", "input": {}},
                },
            ),
            event(
                "content_block_delta",
                {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": ask}},
            ),
            event("content_block_stop", {"type": "content_block_stop", "index": 0}),
            event(
                "content_block_start",
                {
                    "type": "content_block_start",
                    "index": 1,
                    "content_block": {"type": "tool_use", "id": "toolu_click", "name": "click", "input": {}},
                },
            ),
            event(
                "content_block_delta",
                {
                    "type": "content_block_delta",
                    "index": 1,
                    "delta": {"type": "input_json_delta", "partial_json": '{"x": 60, "y": 40}'},
                },
            ),
            event("content_block_stop", {"type": "content_block_stop", "index": 1}),
            event(
                "message_delta",
                {"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 40}},
            ),
            event("message_stop", {"type": "message_stop"}),
        ]
    ).encode()
    server.replies = [sse]
    brain, backend = make_brain(monkeypatch, server, "anthropic")
    events = []
    brain.telemetry = SimpleNamespace(event=lambda t, **kw: events.append((t, kw)))
    result = asyncio.run(brain.run("open the report and pick the file"))
    assert result.status == "asked", result.error
    assert backend.posted == [], "the click written after the long ask_user never runs"
    assert result.turns == 1
    assert len(brain.said) == 1 and brain.said[0].startswith("Which file should I open ")
    assert brain.said[0] != question, "the displayed question is capped"
    assert any(t == "after_ask" and "click 60 40" in str(kw) for t, kw in events), events
    assert len(server.requests) == 1, "the question ends the turn: no second planner request"
    assert offline == []


# ---------------------------------------- follow-up answer continues the same task
#
# 026-B5 review round 2: the answer is its own follow-up recording (origin
# follow_up, bound to the task, the open question and one recording, media
# kind 4), it continues the SAME active task without the task reaching done
# before the answer, and cancel/Stop/timeout/bindings obey the strict rules.

SPEECH = b"\x00\x10\x00\xf0" * 40  # not silence: the fake transcriber hears it


def _wait_job_done(s):
    async def wait():
        async with asyncio.timeout(3):
            while s.job is not None and not s.job.done():
                await asyncio.sleep(0.01)
            if s.followup_task is not None:
                await s.followup_task

    return wait()


async def _wait_until(predicate):
    async with asyncio.timeout(3):
        while not predicate():
            await asyncio.sleep(0.01)


def _binding(task_id, question_id, recording_id="rec-1"):
    return {
        "origin": "follow_up",
        "task_id": task_id,
        "question_id": question_id,
        "recording_id": recording_id,
    }


async def _ask_question(ws, s, original=ORIGINAL):
    """The original request in Drive; the model asks back and the answer
    window is open. The task stays ACTIVE (not done) while it waits."""
    await send(ws, "input.text.append", text=original)
    said = await until(ws, "say")
    assert said["text"] == QUESTION
    assert said["kind"] == "question"
    assert isinstance(said.get("question_id"), str) and said["question_id"]
    task_id = said["task_id"]
    say_cmd = (await until(ws, "computer.commands"))["cmds"][0]
    assert say_cmd["line"] == f'say "{QUESTION}"'
    await ack(ws, say_cmd)
    await _wait_job_done(s)
    assert s.tasks.get(task_id).status == "active", "the task waits for the answer, not done"
    assert s.followup_window is not None and s.followup_window["task_id"] == task_id
    assert s.followup_window["question_id"] == said["question_id"]
    return task_id, said["question_id"]


def _setup_drive(monkeypatch, server):
    configure(monkeypatch, server, "anthropic")
    as_brain_host(monkeypatch, "windows")


async def _ack_continuation(ws, task_id, expect_commands=3):
    seq = 18
    for _ in range(expect_commands):
        c = (await until(ws, "computer.commands"))["cmds"][0]
        await ack(ws, c)
        await ws.send(frame(seq, "red" if seq % 2 else "blue"))
        await send(ws, "media.frame.meta", seq=seq, display=7)
        seq += 1
    return await until(ws, "task.updated", state="done", task_id=task_id)


# 026-B5 review round 2, finding 1: follow-up audio is NEVER the trusted
# push-to-talk path. It carries origin follow_up, bound to task and question,
# through client, server and gate, keeps confirmations on like wake audio,
# and wake.stop does not clear the window into push to talk.
@pytest.mark.parametrize("name", ["anthropic"])
def test_follow_up_audio_keeps_origin_follow_up_and_is_never_push_to_talk(offline, server, monkeypatch, name):
    server.replies = [fixture("anthropic_question.sse"), fixture("anthropic_tool_use.sse")]
    _setup_drive(monkeypatch, server)

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            task_id, question_id = await _ask_question(ws, s)
            # The gate of the ACTUAL continuation gets origin follow_up like
            # wake audio: confirmations on even when the user turned them off.
            s.confirmations = False
            seen_origins = []
            real_brain = s.brain

            def record_origins(*args, **kwargs):
                b = real_brain(*args, **kwargs)
                if kwargs.get("origin") == "follow_up":
                    seen_origins.append((b.origin, b.gate.origin, b.gate.confirmations))
                return b

            monkeypatch.setattr(s, "brain", record_origins)
            # wake.stop during the microphone handoff must not clear it.
            await send(ws, "wake.stop")
            await asyncio.sleep(0.05)
            assert s.followup_window is not None, "wake.stop never clears the answer window"
            assert s.followup_window["question_id"] == question_id
            binding = _binding(task_id, question_id, "rec-origin")
            await send(ws, "input.followup.start", **binding)
            await ws.send(HEADER.pack(4, 0.5, 1) + SPEECH)
            await send(ws, "input.followup.end", **binding)
            done = await _ack_continuation(ws, task_id)
            assert done["title"] == ORIGINAL, "the same task continues"
            assert seen_origins == [("follow_up", "follow_up", True)], seen_origins

    asyncio.run(run())
    assert len(server.requests) == 2
    assert "continues the same task" in body_text(server.requests[1])
    assert offline == []


# 026-B5 review round 2, finding 1: a dangerous follow-up answer is asked
# first ("Heard: ...") like wake audio, and nothing runs before the yes.
def test_a_dangerous_follow_up_answer_is_asked_first_like_wake_audio(offline, server, monkeypatch):
    server.replies = [fixture("anthropic_question.sse")]
    _setup_drive(monkeypatch, server)

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            task_id, question_id = await _ask_question(ws, s)
            s.cfg.stt = "fake:delete"
            binding = _binding(task_id, question_id, "rec-danger")
            await send(ws, "input.followup.start", **binding)
            await ws.send(HEADER.pack(4, 0.5, 1) + SPEECH)
            await send(ws, "input.followup.end", **binding)
            q = await until(ws, "confirm.request")
            assert q["summary"] == "Heard: delete"
            assert len(server.requests) == 1, "nothing was planned before the person said yes"
            await send(ws, "confirm.reply", confirm_id=q["confirm_id"], approved=False)
            await _wait_until(lambda: s.followup_window is None and s.followup_answer is None)
            assert len(server.requests) == 1

    asyncio.run(run())
    assert offline == []


# 026-B5 review round 2, finding 2: Stop sends an explicit cancel/discard,
# not AudioEnd; the server drops buffered PCM and any early transcription,
# and nothing is submitted.
def test_stop_cancels_discards_the_recording_and_early_transcription(offline, server, monkeypatch):
    server.replies = [fixture("anthropic_question.sse")]
    _setup_drive(monkeypatch, server)

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            task_id, question_id = await _ask_question(ws, s)
            binding = _binding(task_id, question_id, "rec-stop")
            await send(ws, "input.followup.start", **binding)
            await ws.send(HEADER.pack(4, 0.5, 1) + SPEECH)
            await _wait_until(
                lambda: s.followup_recording is not None and len(s.followup_recording["pcm"]) == len(SPEECH)
            )
            early = SimpleNamespace(cancelled=False)
            early.cancel = lambda: setattr(early, "cancelled", True)
            s.followup_recording["early"] = early
            # The app's Stop sends this cancel (never input.audio.end).
            await send(ws, "input.followup.cancel", reason="stopped", **binding)
            await _wait_until(lambda: s.followup_recording is None and s.followup_window is None)
            assert early.cancelled, "the early transcription of that recording is dropped"
            assert s.followup_answer is None and s.followup_task is None
            assert s.tasks.get(task_id).status == "active"

    asyncio.run(run())
    assert len(server.requests) == 1, "nothing of the cancelled recording was submitted"
    assert offline == []


# 026-B5 review round 2, finding 3: the follow-up timeout sends an explicit
# cancel/discard (not AudioEnd); the server drops buffered PCM and any early
# transcription, and nothing is submitted.
def test_follow_up_timeout_cancel_drops_buffered_pcm_and_early_transcription(offline, server, monkeypatch):
    server.replies = [fixture("anthropic_question.sse")]
    _setup_drive(monkeypatch, server)

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            task_id, question_id = await _ask_question(ws, s)
            binding = _binding(task_id, question_id, "rec-timeout")
            await send(ws, "input.followup.start", **binding)
            await ws.send(HEADER.pack(4, 0.5, 1) + SPEECH)
            await _wait_until(
                lambda: s.followup_recording is not None and len(s.followup_recording["pcm"]) == len(SPEECH)
            )
            early = SimpleNamespace(cancelled=False)
            early.cancel = lambda: setattr(early, "cancelled", True)
            s.followup_recording["early"] = early
            await send(ws, "input.followup.cancel", reason="timeout", **binding)
            await _wait_until(lambda: s.followup_recording is None and s.followup_window is None)
            assert early.cancelled, "buffered PCM and early transcription are dropped on timeout"
            assert s.followup_answer is None and s.followup_task is None
            # A late end with the old binding cannot submit anything.
            await send(ws, "input.followup.end", **binding)
            await asyncio.sleep(0.05)
            assert s.followup_task is None

    asyncio.run(run())
    assert len(server.requests) == 1, "the timed-out recording was not submitted"
    assert offline == []


# 026-B5 review round 2, finding 6: the continuation token is bound to one
# question and one recording, single-use, invalidated on Stop/timeout/any new
# task; ordinary push-to-talk audio cannot claim it.
def test_continuation_token_is_bound_single_use_and_invalidated(offline, server, monkeypatch):
    server.replies = [fixture("anthropic_question.sse")]
    _setup_drive(monkeypatch, server)

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            task_id, question_id = await _ask_question(ws, s)
            # Wrong task or question cannot start the recording.
            assert not s.followup_start(task_id, "other-question", "r1")
            assert not s.followup_start(task_id + 99, question_id, "r1")
            assert s.followup_start(task_id, question_id, "r1")
            assert not s.followup_start(task_id, question_id, "r2"), "only one recording at a time"
            # Ordinary push-to-talk audio (kind 2) never enters the follow-up
            # recording and cannot claim the continuation.
            await ws.send(HEADER.pack(2, 0.5, 1) + SPEECH)
            await _wait_until(lambda: len(s.audio) >= len(SPEECH))
            assert len(s.followup_recording["pcm"]) == 0
            # Follow-up audio is kind 4 only.
            await ws.send(HEADER.pack(4, 0.5, 2) + SPEECH)
            await _wait_until(
                lambda: s.followup_recording is not None and len(s.followup_recording["pcm"]) == len(SPEECH)
            )
            # A mismatched end binding is rejected and discards the recording.
            await send(
                ws,
                "input.followup.end",
                origin="follow_up",
                task_id=task_id,
                question_id=question_id,
                recording_id="wrong",
            )
            await _wait_until(lambda: s.followup_window is None and s.followup_recording is None)
            assert s.followup_task is None
            assert not s.followup_start(task_id, question_id, "r3")
            # A fresh question, answered once: claimed once, never again.
            q2 = s.followup_begin(task_id, "Which colour?", ORIGINAL)
            assert q2 and q2 != question_id
            assert not s.followup_start(task_id, question_id, "r4"), "an old question id is dead"
            assert s.followup_start(task_id, q2, "r4")
            called = []

            async def fake_heard(text, *, title=None, origin="wake"):
                ctx = s.followup_claim_answer()
                called.append((text, origin, ctx is not None))

            monkeypatch.setattr(s, "wake_heard_request", fake_heard)
            await ws.send(HEADER.pack(4, 0.5, 3) + SPEECH)
            await _wait_until(
                lambda: s.followup_recording is not None and len(s.followup_recording["pcm"]) == len(SPEECH)
            )
            await send(ws, "input.followup.end", **_binding(task_id, q2, "r4"))
            await _wait_until(lambda: len(called) == 1)
            assert called == [("search", "follow_up", True)]
            await send(ws, "input.followup.end", **_binding(task_id, q2, "r4"))
            await asyncio.sleep(0.05)
            assert len(called) == 1, "the token is single-use"
            assert not s.followup_start(task_id, q2, "r5")
            # Any new task invalidates an open question/token.
            q3 = s.followup_begin(task_id, "One more?", "prior")
            assert q3
            s.audio.clear()

            async def no_plan(b, t, routine=None):
                return None

            monkeypatch.setattr(s, "plan", no_plan)
            await s.start("another request")
            await asyncio.sleep(0)
            assert s.followup_window is None and s.followup_answer is None
            assert not s.followup_start(task_id, q3, "r6")

    asyncio.run(run())
    assert offline == []


# 026-B5 review round 2, finding 13: the answer continues the SAME task
# without the task reaching done before the answer.
@pytest.mark.parametrize("name", ["anthropic"])
def test_follow_up_answer_continues_the_same_task_without_done_before_it(offline, server, monkeypatch, name):
    server.replies = [fixture(f"{name}_question.sse"), fixture(f"{name}_tool_use.sse")]
    _setup_drive(monkeypatch, server)

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            s.cfg.provider = "anthropic:claude-haiku-5-5"
            s.cfg.app_response_timeout_s = 0.02
            task_id, question_id = await _ask_question(ws, s)
            # Before the answer: same task still active, NOT done; no done event.
            assert s.tasks.get(task_id).status == "active"
            binding = _binding(task_id, question_id, "rec-continue")
            await send(ws, "input.followup.start", **binding)
            await ws.send(HEADER.pack(4, 0.5, 1) + SPEECH)
            await send(ws, "input.followup.end", **binding)
            done = await _ack_continuation(ws, task_id)
            assert done["task_id"] == task_id and done["title"] == ORIGINAL
            assert s.tasks.get(task_id).status == "done"

    asyncio.run(run())
    assert len(server.requests) == 2
    second = server.requests[1]
    context = body_text(second)
    assert "continues the same task" in context
    assert ORIGINAL in context and QUESTION in context and "search" in context
    assert offline == []
