"""A ticker that transcribes the recording so far, again and again, while the
person is still speaking.

The microphone loop calls `poke(total_bytes)` for every chunk. When enough
new audio has arrived, nothing else is running and the recording holds
speech, the recording so far is transcribed in the background and the text
goes to `on_partial`. The ticker knows nothing about sessions, wake words or
tasks: whoever owns it decides what a partial transcript means.

Never more than one transcription runs at a time (a slow model skips ticks,
it never queues them), silence is never transcribed, and the ticker closes
itself after `max_audio_s` of audio (cost bound) or `max_failures`
failures in a row. `initial_audio_s` and `min_new_s` bound when runs may
start, and `max_runs` optionally caps the number of runs for one recording.
A local model cannot be interrupted once it runs (it holds one lock), so
closing cancels the awaiting task and drops its late result, and that is the
most that can be done.

No logging: what was said never goes into a log.
"""

from __future__ import annotations

import asyncio
import time
from collections.abc import Awaitable, Callable
from dataclasses import dataclass, field

from .early import partials_are_cloud, partials_enabled
from .stt import STT
from .utterance import clean_transcript, heard_speech

# Approved request audio sent to a hosted vendor: first run after ~0.5 s of
# audio, then at least ~0.45 s apart, one in flight and at most 4 runs.
CLOUD_MAX_AUDIO_S = 12.0
CLOUD_MAX_RUNS = 4
CLOUD_PARTIAL_BOUNDS = {
    "every_s": 0.45,
    "min_new_s": 0.45,
    "initial_audio_s": 0.5,
    "max_runs": CLOUD_MAX_RUNS,
    "max_audio_s": CLOUD_MAX_AUDIO_S,
}


def partial_ticker(config, *, stt: STT, rate: int, snapshot, on_partial, ticker=None, **kw) -> "PartialTicker | None":
    """A bounded PartialTicker for this config's approved request audio, or
    None when `stt_early`/egress forbid partials. Local and cloud tickers both
    use the existing PartialTicker: one call at a time, never on silence,
    closing itself after max_audio_s and max_failures; cloud tickers also get
    CLOUD_PARTIAL_BOUNDS. `ticker` is the constructor to build with (the
    caller's own symbol, so a test can replace it; the default is PartialTicker)."""
    if not partials_enabled(config):
        return None
    if partials_are_cloud(config):
        kw = {**CLOUD_PARTIAL_BOUNDS, **kw}
    return (ticker or PartialTicker)(stt=stt, rate=rate, snapshot=snapshot, on_partial=on_partial, **kw)


@dataclass
class PartialTicker:
    stt: STT
    rate: int
    snapshot: Callable[[], bytes | None]  # the recording so far (a COPY), None when no speech yet
    on_partial: Callable[[str], Awaitable[None]]
    every_s: float = 0.7
    min_new_s: float = 0.35  # new audio since the last run, in seconds
    max_audio_s: float = 12.0  # past this length the ticker closes itself
    max_failures: int = 3
    max_runs: int | None = None  # optional cap on transcription runs for this recording
    initial_audio_s: float = 0.0  # extra audio before the first run (min_new_s still applies)
    clock: Callable[[], float] = time.monotonic
    _last_start: float | None = field(default=None, init=False, repr=False)
    _last_bytes: int = field(default=0, init=False, repr=False)
    _runs: int = field(default=0, init=False, repr=False)
    _failures: int = field(default=0, init=False, repr=False)
    _gen: int = field(default=0, init=False, repr=False)
    _closed: bool = field(default=False, init=False, repr=False)
    _task: asyncio.Task | None = field(default=None, init=False, repr=False)

    @property
    def closed(self) -> bool:
        return self._closed

    def poke(self, total_bytes: int, *, hurry: bool = False) -> None:
        """Called for every microphone chunk with the length of the recording.
        `hurry`: the person paused, so do not wait out the interval."""
        if self._closed or (self._task is not None and not self._task.done()):
            return
        if self.max_runs is not None and self._runs >= self.max_runs:
            return
        now = self.clock()
        if not hurry and self._last_start is not None and now - self._last_start < self.every_s:
            return
        spacing = self.min_new_s if self._last_start is not None else max(self.initial_audio_s, self.min_new_s)
        if not hurry and total_bytes - self._last_bytes < spacing * self.rate * 2:
            return
        pcm = self.snapshot()
        if not pcm or not heard_speech(pcm, self.rate):
            return  # no transcription of silence
        if len(pcm) > self.max_audio_s * self.rate * 2:
            self.close()
            return
        try:
            loop = asyncio.get_running_loop()
        except RuntimeError:
            return  # no event loop (same as EarlyTranscriber): nothing to run
        self._last_start, self._last_bytes = now, total_bytes
        self._runs += 1
        self._task = loop.create_task(self._run(pcm, self._gen))

    async def _run(self, pcm: bytes, gen: int) -> None:
        try:
            text = clean_transcript(await self.stt.transcribe(pcm, self.rate))
        except Exception:  # CancelledError is not an Exception: it passes
            if gen == self._gen and not self._closed:
                self._failures += 1
                if self._failures >= self.max_failures:
                    self._close(cancel=False)  # this very task is ending anyway
            return
        if gen != self._gen or self._closed:
            return  # a late result of a closed ticker never reaches the callback
        self._failures = 0
        if not text:
            return
        try:
            await self.on_partial(text)
        except Exception:
            pass  # the callback owns its error handling; the ticker goes on

    async def settle(self) -> None:
        """Wait for the transcription that is running now, if any."""
        if self._task is not None and not self._task.done():
            await asyncio.wait({self._task})

    def close(self) -> None:
        """Cancel the running transcription and never start another."""
        self._close(cancel=True)

    def _close(self, *, cancel: bool) -> None:
        self._closed = True
        self._gen += 1
        task, self._task = self._task, None
        if task is None:
            return
        if task.done():
            if not task.cancelled():
                task.exception()  # retrieved: no "never retrieved" warning for a failed run
            return
        if cancel and task is not _current_task():
            task.cancel()


def _current_task() -> asyncio.Task | None:
    try:
        return asyncio.current_task()
    except RuntimeError:
        return None
