"""Acting tools for the command-line brain.

The brain drives models with Heffy's command grammar. In acting modes it also
sends the same actions as native tools, so a model that prefers tool calls
(Anthropic, OpenAI, Gemini) acts on the screen instead of answering in chat.
A tool call comes back as Heffy command line(s), which then go through the
same parser and safety gate as text lines.
"""

from __future__ import annotations

import json
from typing import Any, Sequence

from ..commands import Command, parse_line, quote
from .base import ToolSpec

# Tool arguments that already hold a whole command line.
_LINE_ARGS = ("line", "command")
# Verbs whose string argument is a key name, not quoted text.
_RAW_ARGS = {"press": {"keys", "key"}, "hold": {"key"}, "release": {"key"}}


def anthropic_tools(tools: Sequence[ToolSpec]) -> list[dict]:
    """Tool definitions in the Anthropic Messages API format."""
    return [
        {
            "name": t.name,
            "description": t.description,
            "input_schema": t.parameters or {"type": "object", "properties": {}},
        }
        for t in tools
    ]


def openai_tool_defs(tools: Sequence[ToolSpec]) -> list[dict]:
    """Tool definitions in the OpenAI Chat Completions / Responses format."""
    return [
        {
            "type": "function",
            "function": {
                "name": t.name,
                "description": t.description,
                "parameters": t.parameters or {"type": "object", "properties": {}},
            },
        }
        for t in tools
    ]


def openai_responses_tool_defs(tools: Sequence[ToolSpec]) -> list[dict]:
    """Tool definitions in the OpenAI Responses API format."""
    return [
        {
            "type": "function",
            "name": t.name,
            "description": t.description,
            "parameters": t.parameters or {"type": "object", "properties": {}},
        }
        for t in tools
    ]


def _gemini_schema(value: Any) -> Any:
    """JSON Schema as Gemini's function declarations read it (uppercase types,
    only the fields it accepts)."""
    if isinstance(value, list):
        return [_gemini_schema(v) for v in value]
    if not isinstance(value, dict):
        return value
    out: dict[str, Any] = {}
    for key in ("type", "description", "properties", "required", "items", "enum", "minimum", "maximum"):
        if key not in value:
            continue
        item = value[key]
        if key == "type" and isinstance(item, str):
            out[key] = item.upper()
        elif key == "properties" and isinstance(item, dict):
            out[key] = {name: _gemini_schema(s) for name, s in item.items()}
        else:
            out[key] = _gemini_schema(item)
    return out


def gemini_tools(tools: Sequence[ToolSpec]) -> list[dict]:
    """Tool definitions for Gemini `tools[].functionDeclarations`."""
    return [
        {
            "functionDeclarations": [
                {
                    "name": t.name,
                    "description": t.description,
                    "parameters": _gemini_schema(t.parameters or {"type": "object", "properties": {}}),
                }
                for t in tools
            ]
        }
    ]


def _arg(verb: str, key: str, value: Any) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, float) and value.is_integer():
        return str(int(value))
    if isinstance(value, (int, float)):
        return str(value)
    if key in _RAW_ARGS.get(verb, set()):
        return str(value)
    return quote(str(value))


def _legacy_line(text: str) -> str:
    """A command line a model passed under the legacy `line`/`command`
    argument instead of the tool's declared fields. It goes through the same
    command-grammar validation as any line: a bare `done` without a summary
    (or any malformed line) is rejected (026-B5 review round 2, finding 10)."""
    raw = str(text).strip()
    lines = [part.strip() for part in raw.splitlines() if part.strip()]
    if not lines:
        return ""
    for part in lines:
        parsed = parse_line(part)
        if not isinstance(parsed, Command):
            return ""
        if parsed.verb == "done" and not str(parsed.args.get("text") or "").strip():
            return ""
    return raw


def tool_call_line(name: str, arguments: str | dict, tools: Sequence[ToolSpec] = ()) -> str:
    """One command line (or several, joined by newlines) for a function call:
    the verb, then its arguments in the order the tool declares them (numbers
    bare, text quoted). `ask_user` becomes a `say` line ending with '?', so the
    question reaches the person the same way a written question does.

    A call the model did not finish writing (malformed JSON, a required
    argument missing) is rejected: an empty line. It never runs with empty
    arguments — a truncated `done` must not complete the task (026-B5
    review, finding 10); the planner gets a turn to write it again."""
    name = str(name).strip()
    if isinstance(arguments, dict):
        args: dict[str, Any] = arguments
    else:
        try:
            parsed = json.loads(arguments) if str(arguments).strip() else {}
        except (json.JSONDecodeError, TypeError):
            return ""  # malformed arguments: rejected, never run empty
        if not isinstance(parsed, dict):
            return ""
        args = parsed
    if name == "ask_user":
        question = args.get("question") or args.get("text") or args.get("message") or args.get("line") or ""
        if not isinstance(question, str):
            question = str(question)
        question = " ".join(question.split())
        if question and not question.endswith(("?", "？")):
            question += "?"
        return f"say {quote(question)}" if question else ""  # no question: rejected
    if name == "act":
        lines = args.get("lines")
        if isinstance(lines, list):
            joined = "\n".join(str(item).strip() for item in lines if isinstance(item, str) and item.strip())
            # The same grammar check as the legacy line argument: a bare
            # `done` without its summary (or a malformed line) rejects the
            # call (026-B5 fix round 3, finding 10).
            return _legacy_line(joined)
        for key in _LINE_ARGS:
            if isinstance(args.get(key), str) and len(args) == 1:
                return _legacy_line(args[key])
        return ""  # act with nothing to run: rejected
    for key in _LINE_ARGS:
        if isinstance(args.get(key), str) and len(args) == 1:
            return _legacy_line(args[key])
    spec = next((t for t in tools if t.name == name), None)
    if spec is not None:
        # A required argument is missing (or an empty text): rejected. Zero is
        # a real value (a click on the very top-left).
        required = [
            r
            for r in spec.parameters.get("required") or []
            if args.get(r) is None or (isinstance(args[r], str) and not args[r].strip())
        ]
        if required:
            return ""
    order = list((spec.parameters.get("properties") or {}) if spec else ())
    order += [k for k in args if k not in order]
    parts = [name] + [_arg(name, k, args[k]) for k in order if k in args and args[k] is not None]
    return " ".join(parts)
