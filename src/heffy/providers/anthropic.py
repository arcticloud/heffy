"""Anthropic Messages API (streaming SSE) over httpx."""

from __future__ import annotations

from typing import AsyncIterator, Sequence

from ._http import sse_json
from ._tools import anthropic_tools, tool_call_line
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

API_VERSION = "2023-06-01"


def build_payload(
    model: str,
    messages: list[Message],
    images: Sequence[Frame],
    max_tokens: int,
    tools: Sequence[ToolSpec] = (),
    tool_choice: str = "auto",
) -> dict:
    system = "\n\n".join(m.content for m in messages if m.role == "system")
    convo: list[dict] = []
    for m in messages:
        if m.role == "system":
            continue
        convo.append({"role": m.role, "content": [{"type": "text", "text": m.content}]})
    if images:
        if not convo or convo[-1]["role"] != "user":
            convo.append({"role": "user", "content": []})
        blocks = [
            {"type": "image", "source": {"type": "base64", "media_type": f.mime, "data": f.b64()}} for f in images
        ]
        # Images before the text of the last user turn, as Anthropic recommends.
        convo[-1]["content"] = blocks + convo[-1]["content"]
    payload = {"model": model, "max_tokens": max_tokens, "messages": convo, "stream": True}
    if system:
        payload["system"] = system
    if tools:
        payload["tools"] = anthropic_tools(tools)
        payload["tool_choice"] = {"type": tool_choice}
    return payload


class AnthropicProvider:
    supports_images = True
    supports_audio_in = False
    supports_tools = True

    def __init__(self, model: str, api_key: str | None, base_url: str):
        self.model = model
        self.name = f"anthropic:{model}"
        self._key = api_key
        self.base_url = base_url
        self.timing = StreamTiming()

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        if not self._key:
            raise ProviderError("no Anthropic API key (set ANTHROPIC_API_KEY)")
        self.timing = StreamTiming()
        headers = {"x-api-key": self._key, "anthropic-version": API_VERSION, "content-type": "application/json"}
        payload = build_payload(self.model, messages, images, max_tokens, tools)
        blocks: dict[int, dict] = {}

        def tool_lines(block: dict) -> str:
            name = block.get("name") or ""
            raw = block.get("json") or ""
            arguments: str | dict = raw if raw.strip() else (block.get("input") or {})
            line = tool_call_line(name, arguments, tools) if name else ""
            return f"\n{line}\n" if line.strip() else ""

        async for ev in sse_json(
            f"{self.base_url}/messages",
            headers=headers,
            payload=payload,
            timing=self.timing,
            base_url=self.base_url,
            model_spec=self.name,
        ):
            kind = ev.get("type")
            if kind == "content_block_start":
                block = ev.get("content_block")
                if isinstance(block, dict) and block.get("type") == "tool_use":
                    idx = ev.get("index", len(blocks))
                    blocks[idx] = {
                        "type": "tool_use",
                        "name": block.get("name") or "",
                        "json": "",
                        "input": block.get("input") if isinstance(block.get("input"), dict) else {},
                    }
                elif isinstance(block, dict) and block.get("type") == "text" and block.get("text"):
                    text = block["text"]
                    if isinstance(text, str) and text:
                        self.timing.mark_token()
                        yield text
            elif kind == "content_block_delta":
                delta = ev.get("delta")
                if not isinstance(delta, dict):
                    raise ProviderError("Anthropic sent an invalid content block delta")
                if delta.get("type") == "input_json_delta":
                    block = blocks.get(ev.get("index"))
                    if block is None or block.get("type") != "tool_use":
                        raise ProviderError("Anthropic sent an invalid content block delta")
                    partial = delta.get("partial_json")
                    if not isinstance(partial, str):
                        raise ProviderError("Anthropic sent an invalid content block delta")
                    block["json"] += partial
                    continue
                if delta.get("type") != "text_delta":
                    continue
                text = delta.get("text")
                if not isinstance(text, str):
                    raise ProviderError("Anthropic sent an invalid content block delta")
                if text:
                    self.timing.mark_token()
                    yield text
            elif kind == "content_block_stop":
                block = blocks.pop(ev.get("index"), None)
                if block is not None and block.get("type") == "tool_use":
                    lines = tool_lines(block)
                    if lines:
                        self.timing.mark_token()
                        yield lines
            elif kind == "message_start":
                usage = ev.get("message", {}).get("usage", {})
                self.timing.input_tokens = usage.get("input_tokens")
            elif kind == "message_delta":
                self.timing.output_tokens = ev.get("usage", {}).get("output_tokens")
                if (ev.get("delta") or {}).get("stop_reason") == "max_tokens":
                    self.timing.truncated = True
            elif kind == "error":
                raise ProviderError(f"Anthropic error: {ev.get('error', {}).get('type', 'unknown')}")
            elif kind == "message_stop":
                for idx in sorted(blocks):
                    block = blocks[idx]
                    if block.get("type") == "tool_use":
                        lines = tool_lines(block)
                        if lines:
                            self.timing.mark_token()
                            yield lines
                blocks.clear()
                self.timing.mark_done()
                return
        raise ProviderError("Anthropic stream ended before message_stop")


def create(model: str, config) -> AnthropicProvider:
    return AnthropicProvider(model, config.api_key("anthropic"), config.base_url("anthropic"))
