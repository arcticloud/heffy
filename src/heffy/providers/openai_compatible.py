"""OpenAI-compatible Chat Completions streaming: Ollama, LM Studio, vLLM, any
server that speaks /v1/chat/completions. OpenRouter subclasses this."""

from __future__ import annotations

import json
from typing import AsyncIterator, Sequence
from urllib.parse import urlsplit

from ..commands import model_space
from ..config import _is_loopback
from ..redact import redact_provider_text
from ._http import sse_json
from ._tools import openai_tool_defs, tool_call_line
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

OLLAMA_PORT = 11434
# Thinking off on Ollama. /v1/chat/completions reads `reasoning_effort`
# ("none" turns thinking off; GPT-OSS maps it to "low"); the native /api/chat
# reads `think`. Ollama ignores fields it does not know, so both are sent and
# whichever this Ollama version reads takes effect.
OLLAMA_THINK_OFF = {"reasoning_effort": "none", "think": False}


def build_payload(model: str, messages: list[Message], images: Sequence[Frame], max_tokens: int) -> dict:
    out: list[dict] = [{"role": m.role, "content": m.content} for m in messages]
    if images:
        if not out or out[-1]["role"] != "user":
            out.append({"role": "user", "content": ""})
        text = out[-1]["content"]
        parts: list[dict] = [{"type": "image_url", "image_url": {"url": f.data_url()}} for f in images]
        if text:
            parts.append({"type": "text", "text": text})
        out[-1]["content"] = parts
    return {
        "model": model,
        "messages": out,
        "stream": True,
        "max_tokens": max_tokens,
        "temperature": 0.2,
        "stream_options": {"include_usage": True},
    }


class OpenAICompatibleProvider:
    supports_images = True
    supports_audio_in = False
    supports_tools = True
    vendor = "openai-compatible"
    # 026-B5 review, finding 12: tools are offered until the endpoint itself
    # refuses them (None = untested, False = this server cannot take them).
    # An arbitrary local model behind a compatible URL keeps working through
    # the plain command grammar.
    tools_ok: bool | None = None

    def __init__(
        self,
        model: str,
        api_key: str | None,
        base_url: str,
        vendor: str | None = None,
        think_off: bool = False,
        reasoning_effort: str = "",
    ):
        if vendor:
            self.vendor = vendor
        # Ollama thinking models spend seconds thinking before the first
        # command line; off unless config keeps it on (is_ollama, create).
        self.think_off = think_off
        # Config reasoning_effort, only from create() below: the OpenRouter,
        # DeepSeek and Vercel subclasses build their own and never send it.
        self.reasoning_effort = reasoning_effort.strip()
        self.model = model
        self.name = f"{self.vendor}:{model}"
        self._key = api_key
        self.base_url = base_url
        self.timing = StreamTiming()
        self.coordinate_space = model_space(model)

    def headers(self) -> dict[str, str]:
        h = {"content-type": "application/json"}
        if self._key:
            h["authorization"] = f"Bearer {self._key}"
        return h

    def payload(self, messages: list[Message], images: Sequence[Frame], max_tokens: int) -> dict:
        p = build_payload(self.model, messages, images, max_tokens)
        if self.think_off:
            p.update(OLLAMA_THINK_OFF)
        elif self.reasoning_effort:
            p["reasoning_effort"] = self.reasoning_effort
        return p

    def _chat(self, payload: dict, tools: Sequence[ToolSpec]):
        """One streamed request: the model's text, then its tool calls as
        command lines. Sets `self.produced` once anything was yielded, so a
        caller can tell a refusal at the start from a broken stream."""

        async def gen():
            calls: dict[int, dict[str, str]] = {}
            sent: set[int] = set()

            def _emit(call: dict[str, str]) -> str:
                if not call["name"]:
                    return ""
                line = tool_call_line(call["name"], call["arguments"], tools)
                if not line.strip():
                    return ""
                self.produced = True
                self.timing.mark_token()
                return f"\n{line}\n"

            async for ev in sse_json(
                f"{self.base_url}/chat/completions",
                headers=self.headers(),
                payload=payload,
                timing=self.timing,
                base_url=self.base_url,
                model_spec=self.name,
            ):
                if "error" in ev:
                    err = ev["error"]
                    msg = err.get("message", "") if isinstance(err, dict) else str(err)
                    raise ProviderError(f"{self.vendor} error: {redact_provider_text(msg)[:200]}")
                for choice in ev.get("choices") or []:
                    delta = choice.get("delta") or {}
                    text = delta.get("content")
                    if text:
                        self.produced = True
                        self.timing.mark_token()
                        yield text
                    for tc in delta.get("tool_calls") or []:
                        idx = int(tc.get("index", len(calls)))
                        # Any lower index not sent yet is complete now, so
                        # the order of command lines stays by index.
                        for i in sorted(calls):
                            if i < idx and i not in sent:
                                sent.add(i)
                                chunk = _emit(calls[i])
                                if chunk:
                                    yield chunk
                        if idx in sent:
                            continue
                        slot = calls.setdefault(idx, {"name": "", "arguments": ""})
                        fn = tc.get("function") or {}
                        if fn.get("name"):
                            slot["name"] += fn["name"]
                        if fn.get("arguments"):
                            slot["arguments"] += fn["arguments"]
                        if slot["name"] and _is_json_object(slot["arguments"]):
                            sent.add(idx)
                            chunk = _emit(slot)
                            if chunk:
                                yield chunk
                    if choice.get("finish_reason") == "length":
                        self.timing.truncated = True
                usage = ev.get("usage")
                if usage:
                    self.timing.input_tokens = usage.get("prompt_tokens")
                    self.timing.output_tokens = usage.get("completion_tokens")
            truncated = self.timing.truncated
            for i, call in sorted(calls.items()):
                if i in sent:
                    continue
                # A call cut at the token limit never became valid JSON: skip
                # it rather than run it with empty arguments.
                if truncated and not _is_json_object(call["arguments"]):
                    continue
                sent.add(i)
                chunk = _emit(call)
                if chunk:
                    yield chunk

        return gen()

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        if not self.base_url:
            raise ProviderError(f"no base URL for {self.vendor}")
        self.produced = False
        self.timing = StreamTiming()
        payload = self.payload(messages, images, max_tokens)
        sent_tools = bool(tools) and self.tools_ok is not False
        if sent_tools:
            payload["tools"] = openai_tool_defs(tools)
            payload["tool_choice"] = "auto"
        try:
            async for text in self._chat(payload, tools):
                yield text
        except ProviderError as first:
            # 026-B5 review, finding 12: a compatible endpoint that refuses
            # the request with tools (an arbitrary local model, an old
            # server) gets the request again without them, once, and the
            # rest of this task plans in the plain command grammar.
            retryable = sent_tools and self.tools_ok is None and not self.produced and _looks_like_refusal(str(first))
            if not retryable:
                raise
            self.tools_ok = False
            self.supports_tools = False
            self.timing = StreamTiming()
            self.produced = False
            try:
                async for text in self._chat(self.payload(messages, images, max_tokens), tools):
                    yield text
            except ProviderError:
                raise first from None
        self.timing.mark_done()


def _is_json_object(text: str) -> bool:
    """True when `text` is a complete JSON object; cheap guard before parsing."""
    if not text.rstrip().endswith("}"):
        return False
    try:
        return isinstance(json.loads(text), dict)
    except (ValueError, TypeError):
        return False


def _looks_like_refusal(error: str) -> bool:
    """The endpoint rejected the request itself (HTTP 4xx), or named tools
    as the problem. A 5xx or a dropped connection is not evidence."""
    low = error.lower()
    if "http 4" in low and "http 408" not in low and "http 429" not in low:
        return True
    return ("tool" in low or "function" in low) and any(
        w in low for w in ("not support", "unsupported", "unknown", "unrecognized", "invalid", "denied", "not allowed")
    )


def is_ollama(vendor: str, base_url: str) -> bool:
    """The `ollama:` spec, or any compatible spec at Ollama's port on this Mac."""
    if vendor == "ollama":
        return True
    try:
        parts = urlsplit(base_url)
        return parts.port == OLLAMA_PORT and _is_loopback(parts.hostname)
    except ValueError:
        return False


def create(model: str, config, vendor: str = "openai-compatible") -> OpenAICompatibleProvider:
    key_vendor = vendor if vendor in config.key_envs else "openai-compatible"
    base_url = config.base_url(vendor)
    think_off = is_ollama(vendor, base_url) and not config.ollama_think(model)
    return OpenAICompatibleProvider(
        model,
        config.api_key(key_vendor),
        base_url,
        vendor=vendor,
        think_off=think_off,
        reasoning_effort=config.reasoning_effort,
    )
