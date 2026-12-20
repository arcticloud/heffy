#!/usr/bin/env python3
"""Fake model server for the Heffy Windows Sandbox end-to-end check.

It runs on 127.0.0.1 only and uses the Python standard library alone, so the
sandbox can start it with Heffy's own bundled python.exe.

One port answers two protocols:

  POST /v1/messages          Anthropic Messages API (streaming SSE, Haiku shape)
  POST /v1/chat/completions  OpenAI-compatible Chat Completions (streaming SSE or JSON)

Heffy's planner reads short command lines from the model. For the task
"open Notepad and write hello" the server replays the recorded plan, one line
per assistant turn:

  turn 1: open "Notepad"
  turn 2: type "hello"
  turn 3: done "I opened Notepad and typed hello."

The turn comes from the planner's request context ("Turn N of M."), which
the brain sends in the user message on every call. When a request carries no
such line, the number of assistant messages already in the request is used
instead (the multi-turn history shape). The server holds no state between
turns and a retried request gets the same line.

Other endpoints: GET /health, GET /requests, GET /v1/models.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

SCRIPT = [
    'open "Notepad"\n',
    'type "hello"\n',
    'done "I opened Notepad and typed hello."\n',
]
DEFAULT_MODEL = "claude-haiku-5-5"
TURN_LINE = re.compile(r"\bTurn\s+(\d+)\s+of\s+\d+")


def assistant_turns(messages) -> int:
    """How many assistant replies the request already carries."""
    count = 0
    for message in messages or []:
        if isinstance(message, dict) and str(message.get("role", "")).lower() == "assistant":
            count += 1
    return count


def turn_index(messages) -> int:
    """The 0-based planner turn for this request.

    The brain sends one system and one user message per planner turn and
    writes "Turn N of M." in the user context, so that line is the turn.
    A request without it falls back to the count of assistant messages.
    """
    for message in reversed(messages or []):
        if isinstance(message, dict) and str(message.get("role", "")).lower() == "user":
            found = TURN_LINE.search(text_of(message.get("content")))
            if found:
                return max(0, int(found.group(1)) - 1)
    return assistant_turns(messages)


def reply_for(messages) -> str:
    """The scripted reply for this turn."""
    index = min(turn_index(messages), len(SCRIPT) - 1)
    return SCRIPT[index]


def reply_chunks(text: str) -> list[str]:
    """Split a reply into stream chunks, at least one per command line."""
    parts = text.splitlines(keepends=True)
    return parts or [text]


def text_of(content) -> str:
    """Plain text of a message content (a string or a list of blocks)."""
    if isinstance(content, str):
        return content
    out = []
    if isinstance(content, list):
        for block in content:
            if isinstance(block, dict) and block.get("type") == "text" and isinstance(block.get("text"), str):
                out.append(block["text"])
    return "\n".join(out)


def last_user_text(messages) -> str:
    for message in reversed(messages or []):
        if isinstance(message, dict) and str(message.get("role", "")).lower() == "user":
            return text_of(message.get("content"))[:300]
    return ""


class State:
    """Requests seen so far, and the optional JSONL log of them."""

    def __init__(self, log_file: str | Path | None = None, expect_key: str = ""):
        self.lock = threading.Lock()
        self.requests: list[dict] = []
        self.expect_key = (expect_key or "").strip()
        self.log_file = Path(log_file) if log_file else None
        if self.log_file is not None:
            self.log_file.parent.mkdir(parents=True, exist_ok=True)

    def record(self, entry: dict) -> int:
        with self.lock:
            self.requests.append(entry)
            index = len(self.requests)
            if self.log_file is not None:
                with open(self.log_file, "a", encoding="utf-8") as handle:
                    handle.write(json.dumps(entry, ensure_ascii=False) + "\n")
        return index

    def snapshot(self) -> list[dict]:
        with self.lock:
            return list(self.requests)


class FakeHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "heffy-fake-anthropic/1.0"

    # ------------------------------------------------------------- helpers
    @property
    def state(self) -> State:
        return self.server.state  # type: ignore[attr-defined]

    def log_message(self, fmt: str, *args) -> None:  # noqa: A002 - stdlib signature
        # Quiet by default: every line would go to the sandbox console.
        return

    def _read_json(self) -> dict | None:
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = 0
        raw = self.rfile.read(length) if length > 0 else b""
        try:
            payload = json.loads(raw.decode("utf-8")) if raw else {}
        except (UnicodeDecodeError, ValueError):
            return None
        return payload if isinstance(payload, dict) else None

    def _send_json(self, status: int, obj: dict) -> None:
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = True

    def _key_from_request(self, anthropic: bool) -> tuple[str, str]:
        """(how the key arrived, the key itself or an empty string)."""
        if anthropic:
            key = self.headers.get("x-api-key", "") or ""
            if key:
                return "x-api-key", key
        auth = self.headers.get("Authorization", "") or ""
        if auth.lower().startswith("bearer "):
            return "authorization", auth[7:].strip()
        return ("x-api-key" if anthropic else "authorization"), ""

    def _authorized(self, anthropic: bool) -> tuple[bool, str, bool]:
        kind, key = self._key_from_request(anthropic)
        present = bool(key)
        if not present:
            return False, kind, False
        if self.state.expect_key:
            return key == self.state.expect_key, kind, True
        return True, kind, True

    def _sse_begin(self) -> None:
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()

    def _write(self, data: str) -> None:
        self.wfile.write(data.encode("utf-8"))
        self.wfile.flush()

    # ------------------------------------------------------------- routes
    def do_GET(self) -> None:  # noqa: N802 - stdlib name
        path = urlsplit(self.path).path.rstrip("/") or "/"
        if path == "/health":
            self._send_json(
                200,
                {
                    "ok": True,
                    "requests": len(self.state.snapshot()),
                    "script": SCRIPT,
                    "expect_key": bool(self.state.expect_key),
                },
            )
            return
        if path == "/requests":
            self._send_json(200, {"requests": self.state.snapshot()})
            return
        if path in ("/v1/models", "/models"):
            self._send_json(
                200,
                {"object": "list", "data": [{"id": DEFAULT_MODEL, "object": "model", "type": "model"}]},
            )
            return
        self._send_json(404, {"error": {"type": "not_found_error", "message": "no such path"}})

    def do_POST(self) -> None:  # noqa: N802 - stdlib name
        path = urlsplit(self.path).path.rstrip("/") or "/"
        if path == "/v1/messages":
            self._messages()
            return
        if path == "/v1/chat/completions":
            self._chat_completions()
            return
        self._send_json(404, {"error": {"type": "not_found_error", "message": "no such path"}})

    def _messages(self) -> None:
        payload = self._read_json()
        if payload is None:
            self._send_json(400, {"type": "error", "error": {"type": "invalid_request_error", "message": "bad JSON"}})
            return
        ok, auth_kind, key_present = self._authorized(anthropic=True)
        messages = payload.get("messages") or []
        reply = reply_for(messages)
        turns = assistant_turns(messages)
        index = self.state.record(
            {
                "time": time.time(),
                "path": "/v1/messages",
                "protocol": "anthropic",
                "model": str(payload.get("model") or ""),
                "auth": auth_kind,
                "key_present": key_present,
                "key_ok": ok,
                "turns": turns,
                "turn_index": turn_index(messages),
                "reply": reply,
                "task": last_user_text(messages),
            }
        )
        if not ok:
            self._send_json(
                401,
                {
                    "type": "error",
                    "error": {"type": "authentication_error", "message": f"invalid x-api-key (request {index})"},
                },
            )
            return
        model = str(payload.get("model") or DEFAULT_MODEL)
        message_id = "msg_fake_" + uuid.uuid4().hex[:12]
        self._sse_begin()
        self._write(
            "event: message_start\n"
            + "data: "
            + json.dumps(
                {
                    "type": "message_start",
                    "message": {
                        "id": message_id,
                        "type": "message",
                        "role": "assistant",
                        "model": model,
                        "content": [],
                        "stop_reason": None,
                        "stop_sequence": None,
                        "usage": {"input_tokens": 128, "output_tokens": 0},
                    },
                }
            )
            + "\n\n"
        )
        self._write(
            "event: content_block_start\n"
            + "data: "
            + json.dumps({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})
            + "\n\n"
        )
        for part in reply_chunks(reply):
            self._write(
                "event: content_block_delta\n"
                + "data: "
                + json.dumps({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": part}})
                + "\n\n"
            )
        self._write(
            "event: content_block_stop\n" + "data: " + json.dumps({"type": "content_block_stop", "index": 0}) + "\n\n"
        )
        self._write(
            "event: message_delta\n"
            + "data: "
            + json.dumps(
                {
                    "type": "message_delta",
                    "delta": {"stop_reason": "end_turn", "stop_sequence": None},
                    "usage": {"output_tokens": max(1, len(reply.split()))},
                }
            )
            + "\n\n"
        )
        self._write("event: message_stop\ndata: " + json.dumps({"type": "message_stop"}) + "\n\n")
        self.close_connection = True

    def _chat_completions(self) -> None:
        payload = self._read_json()
        if payload is None:
            self._send_json(400, {"error": {"message": "bad JSON", "type": "invalid_request_error"}})
            return
        ok, auth_kind, key_present = self._authorized(anthropic=False)
        messages = payload.get("messages") or []
        reply = reply_for(messages)
        turns = assistant_turns(messages)
        index = self.state.record(
            {
                "time": time.time(),
                "path": "/v1/chat/completions",
                "protocol": "openai",
                "model": str(payload.get("model") or ""),
                "auth": auth_kind,
                "key_present": key_present,
                "key_ok": ok,
                "turns": turns,
                "turn_index": turn_index(messages),
                "reply": reply,
                "stream": bool(payload.get("stream")),
                "task": last_user_text(messages),
            }
        )
        if not ok:
            self._send_json(
                401, {"error": {"message": f"invalid api key (request {index})", "type": "invalid_request_error"}}
            )
            return
        model = str(payload.get("model") or DEFAULT_MODEL)
        created = int(time.time())
        completion_id = "chatcmpl-fake-" + uuid.uuid4().hex[:10]
        if not payload.get("stream"):
            self._send_json(
                200,
                {
                    "id": completion_id,
                    "object": "chat.completion",
                    "created": created,
                    "model": model,
                    "choices": [
                        {"index": 0, "message": {"role": "assistant", "content": reply}, "finish_reason": "stop"}
                    ],
                    "usage": {"prompt_tokens": 128, "completion_tokens": 12, "total_tokens": 140},
                },
            )
            return
        self._sse_begin()

        def chunk(delta: dict | None, finish: str | None = None, choices: bool = True) -> None:
            obj = {
                "id": completion_id,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model,
                "choices": ([{"index": 0, "delta": delta or {}, "finish_reason": finish}] if choices else []),
            }
            self._write("data: " + json.dumps(obj, ensure_ascii=False) + "\n\n")

        chunk({"role": "assistant", "content": ""})
        for part in reply_chunks(reply):
            chunk({"content": part})
        chunk({}, finish="stop")
        final = {
            "id": completion_id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [],
            "usage": {"prompt_tokens": 128, "completion_tokens": 12, "total_tokens": 140},
        }
        self._write("data: " + json.dumps(final, ensure_ascii=False) + "\n\n")
        self._write("data: [DONE]\n\n")
        self.close_connection = True


class FakeServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address: tuple[str, int], log_file: str | Path | None = None, expect_key: str = ""):
        super().__init__(address, FakeHandler)
        self.state = State(log_file=log_file, expect_key=expect_key)


def make_server(
    port: int = 8787, host: str = "127.0.0.1", log_file: str | Path | None = None, expect_key: str = ""
) -> FakeServer:
    """A server bound to `host:port` (port 0 picks a free port)."""
    if host not in ("127.0.0.1", "localhost", "::1"):
        raise ValueError("the fake server answers loopback only")
    return FakeServer((host, port), log_file=log_file, expect_key=expect_key)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Fake Anthropic/OpenAI-compatible model server for the Heffy sandbox check"
    )
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8787)
    parser.add_argument("--log-file", default="", help="write one JSON line per request to this file")
    parser.add_argument("--expect-key", default="", help="accept only this API key (empty: any non-empty key)")
    parser.add_argument("--port-file", default="", help="write the bound port here once listening")
    args = parser.parse_args(argv)
    server = make_server(args.port, args.host, log_file=args.log_file or None, expect_key=args.expect_key)
    host, port = server.server_address[0], server.server_address[1]
    if args.port_file:
        Path(args.port_file).write_text(str(port), encoding="utf-8")
    print(f"fake_anthropic listening on http://{host}:{port} (script: {len(SCRIPT)} turns)", flush=True)
    try:
        server.serve_forever(poll_interval=0.2)
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
