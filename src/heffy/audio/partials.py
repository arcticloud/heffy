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
failures in a row. A local model cannot be interrupted once it runs (it holds
one lock), so closing cancels the awaiting task and drops its late result,
and that is the most that can be done.

No logging: what was said never goes into a log.
"""

from __future__ import annotations

import asyncio
import time
from collections.abc import Awaitable, Callable
from dataclasses import dataclass, field

from .stt import STT
from .utterance import clean_transcript, heard_speech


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
    clock: Callable[[], float] = time.monotonic
    _last_start: float | None = field(default=None, init=False, repr=False)
    _last_bytes: int = field(default=0, init=False, repr=False)
    _failures: int = field(default=0, init=False, repr=False)
    _gen: int = field(default=0, init=False, repr=False)
    _closed: bool = field(default=False, init=False, repr=False)
    _task: asyncio.Task | None = field(default=None, init=False, repr=False)

    @property
    def closed(self) -> bool:
        return self._closed

    def poke(self, total_bytes: int) -> None:
        """Called for every microphone chunk with the length of the recording."""
        if self._closed or (self._task is not None and not self._task.done()):
            return
        now = self.clock()
        if self._last_start is not None and now - self._last_start < self.every_s:
            return
        if total_bytes - self._last_bytes < self.min_new_s * self.rate * 2:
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
