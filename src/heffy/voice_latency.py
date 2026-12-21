"""Per-request voice latency: eight session-clock timestamps, nothing else.

One VoiceLatency per request (a talk-key recording, a wake word request, an
instant or direct open), kept in memory for the whole request even when
session logging is off. The only data it ever holds is the eight marks below
and a random request id: no words, no transcript, no screen content, no
secret. When session logging is on (`log_sessions`), every mark is mirrored
best effort to the run log as one `voice_latency` event; a logging failure
never touches the request itself.
"""

from __future__ import annotations

import math
import uuid
from contextlib import contextmanager
from contextvars import ContextVar
from typing import Iterator

# The eight marks of one request, in the order they happen. The event fields
# carry the same names with a `_ts` suffix; mark() is called with the name
# without it (and the `_ts` form is accepted too).
MARKS = (
    "speech_end",  # the person stopped speaking (the wake/early detector knows the moment)
    "endpoint",  # the recording is over: the keys were released or the endpointer cut it
    "transcript",  # the words are final
    "first_token",  # the planner's first token
    "first_tool",  # the first line that acts
    "action_start",  # the instant or direct open's lines leave for the client
    "action_done",  # the run finished (done, stopped or failed)
    "verify",  # the screen shows it happened
)
# speech_end may be refined later (an early guess corrected by the final
# detection); every other mark keeps its first value.
UPDATABLE = "speech_end"

_current: ContextVar["VoiceLatency | None"] = ContextVar("voice_latency", default=None)


def current() -> "VoiceLatency | None":
    """This task's collector, or None when no request is bound here."""
    return _current.get()


@contextmanager
def bind(trace: "VoiceLatency") -> Iterator["VoiceLatency"]:
    """Scope `trace` to this block. A task created inside the block copies
    the context, so marks made across `await` points and in child tasks land
    in their own request's collector and never in another request's."""
    token = _current.set(trace)
    try:
        yield trace
    finally:
        _current.reset(token)


def mark(key, ts=None) -> None:
    """Mark `key` on this task's collector; with no collector bound, nothing."""
    trace = _current.get()
    if trace is not None:
        trace.mark(key, ts)


def _plain_number(value) -> bool:
    """A real, finite number: bool is an int subclass, so it is excluded."""
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


class VoiceLatency:
    """The timing marks of one request.

    `session` needs a `clock.now()` (session seconds) and a `telemetry`
    attribute (None when session logging is off).
    """

    def __init__(self, session):
        self.session = session
        self.request_id = "vl_" + uuid.uuid4().hex
        self._marks: dict[str, float] = {}

    def mark(self, key, ts=None) -> None:
        """Record one of the eight marks. `ts` None means now on the session
        clock; a value that is not a plain number is ignored; a repeated mark
        keeps the first value (speech_end excepted: it may be updated)."""
        if not isinstance(key, str):
            return
        name = key[:-3] if key.endswith("_ts") and key[:-3] in MARKS else key
        if name not in MARKS:
            return  # no arbitrary keys: only the eight fixed marks exist
        when = self.session.clock.now() if ts is None else ts
        if not _plain_number(when):
            return  # never an error: a bad mark is dropped, the request goes on
        if name in self._marks and name != UPDATABLE:
            return  # first write wins
        self._marks[name] = float(when)
        self._emit()

    def retry_endpoint(self) -> None:
        """The try that owned this collector was not the request (only the
        name, or fillers): drop its endpoint and speech_end, so the next
        wake endpoint owns them. No other mark is touched."""
        self._marks.pop("endpoint", None)
        self._marks.pop("speech_end", None)

    def fields(self) -> dict:
        """The eight marks as event fields; None where a mark was never set."""
        return {name + "_ts": self._marks.get(name) for name in MARKS}

    def _emit(self) -> None:
        """Best effort mirror to the run log (only when log_sessions is on)."""
        try:
            telemetry = getattr(self.session, "telemetry", None)
            if telemetry is not None:
                telemetry.event(
                    "voice_latency",
                    request_id=self.request_id,
                    **{k: None if v is None else round(v, 4) for k, v in self.fields().items()},
                )
        except Exception:
            pass  # timing marks must never break a request
