"""`local:<model>`: the vision model Heffy runs itself (local_vision.py).

The planner prompt goes to the runner as to any OpenAI-compatible server,
with one change. A small model writes the plan well but guesses coordinates
badly inside a long prompt (Heffy's prompt: 13 of 25 controls hit with
Qwen3-VL 2B); asked alone, "point to the center of the Save button", it hits
22 of 25 (REPORT-ALT-OFFLINE.md). So here the model names what it clicks,
`click "Save button"`, and each named target is found with that short
question on the last full screenshot (never on an `inspect` zoom, whose
grid is not the screen's) before the line reaches the brain as an ordinary
`click X Y` on the 0-1000 grid. Lines with numbers pass as written.

Anything that may change the screen (a click, a scroll, typing, a key, a
wait) leaves every later named target to be found on the screenshot from
before it. So a named line after one of those ends the turn, and so does
a named click or double click itself: the rest of the plan is dropped and
the next turn plans again from a new screenshot. A target that is not
found ends the turn too, so a later `done` cannot finish a task whose
click never happened.

The runner is the brain's own child on 127.0.0.1; every connection to it is
checked to end at that process (local_vision.owned_transport). Nothing here
goes to the network.
"""

from __future__ import annotations

import json
import re
from typing import AsyncIterator, Sequence

import httpx

from .. import local_vision
from ..commands import NORM1000
from ..redact import redact_provider_text
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec
from .openai_compatible import build_payload

# The operating prompt's lines that take a target by name here, and the
# Guide prompt's. Matched exactly: tests/test_local_vision_provider.py fails
# if brain/prompt.py changes one of them.
OPERATE_LINES = {
    "click X Y [left|right|middle] [xN]": 'click "target"            (name it in a few words; click "target" right, click "target" x2)',
    "double X Y\n": 'double "target"\n',
    "move X Y\n": 'move "target"\n',
}
GUIDE_LINES = {
    'point X Y "label"         ': 'point "target" "label"   ',
    'step K X Y "label"        ': 'step K "target" "label"  ',
}
NOTE = (
    "\nTargets on this computer: write the target's name in quotes instead of X Y "
    '(click "Save button", double "Budget.xlsx", move "File menu"); Heffy finds it on the screenshot. '
    "Use the words shown on the screen. Write numbers only for scroll, drag, inspect and drawings.\n"
)
GUIDE_NOTE = (
    "\nTargets on this computer: point and step take the target's name in quotes instead of X Y "
    '(point "Save button" "Save here"); Heffy finds it on the screenshot.\n'
)

# A named target; numbers the model wrote before the name too are ignored.
_TARGET = re.compile(
    r'^(?P<verb>click|double|move)\s+(?:-?\d+(?:\.\d+)?\s+-?\d+(?:\.\d+)?\s+)?"(?P<target>[^"]{1,120})"(?P<rest>.*)$',
    re.I,
)
_NUMBERS = re.compile(r"^(?P<verb>click|double|move)\s+(?P<xy>-?\d+(?:\.\d+)?\s+-?\d+(?:\.\d+)?)(?P<rest>.*)$", re.I)
_OPTION = re.compile(r"^(left|right|middle|x[1-3])$", re.I)
# The first word of a line that may change what is on the screen.
CHANGES_SCREEN = frozenset(
    {"open", "click", "double", "drag", "scroll", "type", "press", "hold", "release", "focus", "wait"}
)


def options(verb: str, rest: str) -> str:
    """The click options a small model meant, from what follows X Y: bare
    left, right, middle and x1-x3 only. It often copies the prompt's
    template ("[left] [x1]") or repeats numbers; that is dropped, never read
    as a right click."""
    if verb.lower() != "click":
        return ""
    words = [w for w in rest.split() if _OPTION.match(w)]
    return "".join(" " + w.lower() for w in words[:2])


_GUIDE_POINT = re.compile(r'^point\s+"(?P<target>[^"]{1,120})"(?P<rest>\s+".*)$', re.I)
_STEP = re.compile(r'^step\s+(?P<k>\d{1,2})\s+"(?P<target>[^"]{1,120})"(?P<rest>.*)$', re.I)


def local_prompt(system: str) -> str:
    """The planner prompt with targets by name (unchanged if it is not one
    of Heffy's planner prompts)."""
    guide = system.startswith("You are Heffy in Guide mode")
    lines = GUIDE_LINES if guide else OPERATE_LINES
    if not any(old in system for old in lines):
        return system
    for old, new in lines.items():
        system = system.replace(old, new, 1)
    head, sep, rest = system.partition("\nHow to ")
    return head + (GUIDE_NOTE if guide else NOTE) + sep + rest if sep else system + (GUIDE_NOTE if guide else NOTE)


def _target(line: str, guide: bool) -> tuple[str, str] | None:
    """(target, template with {xy}) for a line naming its target, else None."""
    text = line.strip()
    if guide:
        if m := _GUIDE_POINT.match(text):
            return m["target"], "point {xy}" + m["rest"]
        if m := _STEP.match(text):
            return m["target"], f"step {m['k']} {{xy}}" + m["rest"]
        return None
    if m := _TARGET.match(text):
        return m["target"], f"{m['verb'].lower()} {{xy}}" + options(m["verb"], m["rest"])
    return None


def tidy(line: str, guide: bool) -> str:
    """A click, double or move with numbers, without the template words a
    small model copies after them; any other line as written."""
    m = None if guide else _NUMBERS.match(line.strip())
    if m is None:
        return line
    return f"{m['verb'].lower()} {' '.join(m['xy'].split())}" + options(m["verb"], m["rest"])


class LocalVisionProvider:
    supports_images = True
    supports_audio_in = False
    vendor = local_vision.VENDOR
    coordinate_space = NORM1000

    def __init__(self, model: str, *, server=None):
        self.model = local_vision.spec_model(model)
        self.name = f"{self.vendor}:{self.model}"
        self._server = server  # tests: a Server already started
        self.timing = StreamTiming()
        self.grounded: list[tuple[str, tuple[int, int] | None]] = []
        self._ended = False  # this turn is over: the rest of the plan is dropped
        self._changed = False  # a line of this turn may have changed the screen

    async def server(self) -> local_vision.Server:
        if self._server is not None:
            return self._server
        import asyncio

        try:
            return await asyncio.to_thread(local_vision.server, self.model)
        except local_vision.LocalVisionError as exc:
            raise ProviderError(str(exc)) from exc

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        srv = await self.server()
        self.timing = StreamTiming()
        self.grounded = []
        msgs = list(messages)
        guide = False
        if msgs and msgs[0].role == "system":
            guide = msgs[0].content.startswith("You are Heffy in Guide mode")
            msgs[0] = Message("system", local_prompt(msgs[0].content))
        payload = build_payload(self.model, msgs, images, max_tokens)
        shot = screen_shot(images)
        pending = ""
        self._ended = False
        self._changed = False
        try:
            async with srv.client().stream("POST", f"{srv.url}/v1/chat/completions", json=payload) as resp:
                self.timing.mark_headers()
                if resp.status_code >= 400:
                    body = (await resp.aread()).decode("utf-8", "replace")
                    raise ProviderError(
                        f"The local model answered HTTP {resp.status_code}: {redact_provider_text(body)[:200]}"
                    )
                async for raw in resp.aiter_lines():
                    if not raw.startswith("data:"):
                        continue
                    data = raw[5:].strip()
                    if not data or data == "[DONE]":
                        continue
                    try:
                        ev = json.loads(data)
                    except json.JSONDecodeError:
                        continue
                    if "error" in ev:
                        raise ProviderError(f"local model error: {redact_provider_text(str(ev['error']))[:200]}")
                    for choice in ev.get("choices") or []:
                        pending += (choice.get("delta") or {}).get("content") or ""
                    while "\n" in pending and not self._ended:
                        line, pending = pending.split("\n", 1)
                        async for out in self._line(srv, line, shot, guide):
                            yield out
                    if self._ended:
                        break  # closing the stream stops the model writing
                    usage = ev.get("usage")
                    if usage:
                        self.timing.input_tokens = usage.get("prompt_tokens")
                        self.timing.output_tokens = usage.get("completion_tokens")
            if pending.strip() and not self._ended:
                async for out in self._line(srv, pending, shot, guide):
                    yield out
        except (local_vision.NotOurs, local_vision.LocalVisionError) as exc:
            raise ProviderError(str(exc)) from exc
        except httpx.HTTPError as exc:
            raise ProviderError(f"The local model stopped answering ({type(exc).__name__}).") from exc
        self.timing.mark_done()

    async def _line(self, srv, line: str, shot: str, guide: bool) -> AsyncIterator[str]:
        found = _target(line, guide) if shot else None
        if found is None:
            if line.strip():
                self.timing.mark_token()
                if not guide and line.split(None, 1)[0].lower() in CHANGES_SCREEN:
                    self._changed = True
            yield tidy(line, guide) + "\n"
            return
        if not guide and self._changed:
            # The screen is not the screenshot any more: plan again from a new one.
            self._ended = True
            return
        target, template = found
        point = await local_vision.ground(srv, shot, target)
        self.grounded.append((target, point))
        self.timing.mark_token()
        if point is None:
            # Not on this screen: the next turn says so and gets a new screenshot.
            # Nothing after it runs: a `done` must not finish the task.
            yield f'note "{target} was not found on the screen"\n'
            self._ended = not guide
            return
        # Not str.format: the label after it is the screen's words, braces and all.
        yield template.replace("{xy}", f"{point[0]} {point[1]}", 1) + "\n"
        if not guide and template.split(" ", 1)[0] in ("click", "double"):
            self._ended = True


def screen_shot(images: Sequence[Frame]) -> str:
    """The last full screenshot's data URL: the brain puts `inspect` zooms
    after the screenshots, and their grid is not the screen's."""
    for f in reversed(images):
        if not (getattr(f, "label", "") or "").startswith("inspect"):
            return f.data_url()
    return ""


def create(model: str, config) -> LocalVisionProvider:
    return LocalVisionProvider(model)
