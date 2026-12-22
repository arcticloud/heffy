"""Stream text commands from the OpenAI Responses SSE endpoint."""

import base64
import json
import os

import httpx

from .. import net
from ._http import _safe_error_text
from ._tools import openai_responses_tool_defs, tool_call_line
from .base import Frame, Message, ProviderError, StreamTiming, parse_retry_after


def image_part(frame: Frame):
    data = base64.b64encode(frame.jpeg).decode("ascii")
    return {"type": "input_image", "image_url": "data:image/jpeg;base64," + data}


def inputs(messages, images):
    items = [{"role": m.role, "content": m.content} for m in messages]
    if images:
        if not items or items[-1]["role"] != "user":
            items.append({"role": "user", "content": ""})
        text = items[-1]["content"]
        parts = [{"type": "input_text", "text": text}] if text else []
        items[-1]["content"] = parts + [image_part(f) for f in images]
    return items


class OpenAIResponses:
    supports_images = True
    supports_audio_in = False
    supports_tools = True

    def __init__(self, model="gpt-6-luna", *, api_key=None, base_url="https://api.openai.com/v1"):
        self.model = model
        self.name = f"openai:{model}"
        self.api_key = api_key
        self.base_url = base_url.rstrip("/")

    async def stream(self, messages: list[Message], *, images=(), tools=(), max_tokens=800):
        self.timing = StreamTiming()
        body = {
            "model": self.model,
            "input": inputs(messages, images),
            "stream": True,
            "store": False,
            "max_output_tokens": max_tokens,
        }
        if tools:
            body["tools"] = openai_responses_tool_defs(tools)
        key = self.api_key or os.environ.get("OPENAI_API_KEY")
        if not key:
            raise ProviderError("no OpenAI API key (set OPENAI_API_KEY)")
        calls: dict[str, dict] = {}
        sent: set[str] = set()

        def call_slot(key_id: str, event: dict, name: str = "") -> dict:
            slot = calls.get(key_id)
            if slot is None:
                index = event.get("output_index")
                slot = calls[key_id] = {
                    "name": "",
                    "arguments": "",
                    "index": index if isinstance(index, int) else len(calls),
                    "done": False,
                }
            if name:
                slot["name"] = name
            return slot

        def emit(key_id: str) -> str:
            if key_id in sent:
                return ""
            slot = calls.get(key_id)
            if not slot or not slot["name"]:
                return ""
            line = tool_call_line(slot["name"], slot["arguments"] or "{}", tools)
            if not line.strip():
                return ""
            sent.add(key_id)
            self.timing.mark_token()
            return f"\n{line}\n"

        def in_order() -> list[str]:
            return sorted(calls, key=lambda key_id: calls[key_id]["index"])

        def ready() -> list[str]:
            # Lines go out in output_index order: a finished call waits for
            # every earlier one (a server may interleave parallel calls).
            out = []
            for key_id in in_order():
                if key_id in sent:
                    continue
                if not (calls[key_id]["done"] and calls[key_id]["name"]):
                    break
                out.append(emit(key_id))
            return [text for text in out if text]

        def flush() -> list[str]:
            out = [emit(key_id) for key_id in in_order()]
            calls.clear()
            return [text for text in out if text]

        async with net.async_client(self.base_url, timeout=60) as client:
            async with client.stream(
                "POST",
                f"{self.base_url}/responses",
                headers={"Authorization": f"Bearer {key}"},
                json=body,
            ) as response:
                self.timing.mark_headers()
                host = httpx.URL(self.base_url).host
                if not response.is_success:
                    # The body says why (invalid_api_key, model_not_found,
                    # rate_limit_exceeded); keys are scrubbed from it.
                    reason = _safe_error_text(await response.aread(), limit=200)
                    raise ProviderError(
                        f"HTTP {response.status_code} from {host}" + (f": {reason}" if reason else ""),
                        status=response.status_code,
                        retry_after=parse_retry_after(response.headers.get("retry-after")),
                    )
                saw_event = False
                async for line in response.aiter_lines():
                    if not line.startswith("data:"):
                        continue
                    data = line[5:].strip()
                    if data == "[DONE]":
                        for text in flush():
                            yield text
                        self.timing.mark_done()
                        return
                    try:
                        event = json.loads(data)
                    except json.JSONDecodeError:
                        raise ProviderError(f"{host} sent a reply that is not valid JSON") from None
                    saw_event = True
                    kind = event.get("type") if isinstance(event, dict) else None
                    if kind == "response.output_text.delta":
                        self.timing.mark_token()
                        yield event["delta"]
                    elif kind == "response.output_item.added":
                        item = event.get("item") or {}
                        if isinstance(item, dict) and item.get("type") == "function_call":
                            key_id = str(item.get("id") or event.get("output_index") or len(calls))
                            slot = call_slot(key_id, event, str(item.get("name") or ""))
                            if isinstance(item.get("arguments"), str):
                                slot["arguments"] = item["arguments"]
                    elif kind == "response.function_call_arguments.delta":
                        key_id = str(event.get("item_id") or event.get("output_index") or len(calls))
                        slot = call_slot(key_id, event)
                        if isinstance(event.get("delta"), str):
                            slot["arguments"] += event["delta"]
                    elif kind == "response.function_call_arguments.done":
                        key_id = str(event.get("item_id") or event.get("output_index") or len(calls))
                        slot = call_slot(key_id, event)
                        if isinstance(event.get("arguments"), str) and event["arguments"]:
                            slot["arguments"] = event["arguments"]
                        slot["done"] = True
                        for text in ready():
                            yield text
                    elif kind == "response.output_item.done":
                        item = event.get("item") or {}
                        if isinstance(item, dict) and item.get("type") == "function_call":
                            key_id = str(item.get("id") or event.get("output_index") or len(calls))
                            slot = call_slot(key_id, event, str(item.get("name") or ""))
                            if isinstance(item.get("arguments"), str):
                                slot["arguments"] = item["arguments"]
                            slot["done"] = True
                            for text in ready():
                                yield text
                    elif kind == "response.completed":
                        for text in flush():
                            yield text
                        self.timing.mark_done()
                        usage = event["response"].get("usage") or {}
                        self.timing.input_tokens = usage.get("input_tokens")
                        self.timing.output_tokens = usage.get("output_tokens")
                        return
                    elif kind in (
                        "error",
                        "response.failed",
                        "response.incomplete",
                        "response.refusal.done",
                    ):
                        raise ProviderError(f"OpenAI Responses: {kind}" + _event_reason(event))
                if not saw_event:
                    kind = response.headers.get("content-type", "").split(";")[0] or "no content type"
                    raise ProviderError(f"{host} sent no stream events (reply type {kind})")
                raise ProviderError("Responses stream ended prematurely")


def _event_reason(event: dict) -> str:
    """ ": <code>: <message>" of an error event, scrubbed, or ""."""
    err = event.get("error")
    if not isinstance(err, dict):
        response = event.get("response")
        err = response.get("error") or response.get("incomplete_details") if isinstance(response, dict) else None
    if not isinstance(err, dict):
        return ""
    text = _safe_error_text(json.dumps({"error": err}).encode(), limit=200)
    return f": {text}" if text else ""


def create(model, config):
    return OpenAIResponses(
        model,
        api_key=config.api_key("openai"),
        base_url=config.base_url("openai") or "https://api.openai.com/v1",
    )
