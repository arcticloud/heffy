"""Energy VAD with adaptive noise floor and hangover. Pure Python.

The utterance ends after `hangover_ms` of silence. A steady sound below the
speech level (a fan or a hum close to the mic) is not silence to an energy
gate, so on its own it would keep the utterance open until it stops or
`max_utterance_s`. Noise escape: once the sound after the speech has stayed
at least `noise_escape_db` under its loudest part and within
`noise_steady_db` of one level for `noise_escape_ms`, the utterance ends
anyway. Speech rises and falls by more than that from syllable to syllable,
so it is never taken for that noise.
A shorter hangover was measured and dropped: below 500 ms it cut off words
said after a short pause (docs/benchmarks.md, end-of-speech replay).
"""

from __future__ import annotations

import array
import math
from dataclasses import dataclass, field


def rms_dbfs(pcm: bytes) -> float:
    s = array.array("h")
    s.frombytes(pcm[: len(pcm) // 2 * 2])
    if not s:
        return -120.0
    acc = sum(x * x for x in s) / len(s)
    if acc <= 0:
        return -120.0
    return 20 * math.log10(math.sqrt(acc) / 32768.0)


@dataclass
class VADEvent:
    kind: str  # start | speech | end
    pcm: bytes = b""  # whole utterance so far (speech) or final (end)
    t: float = 0.0  # seconds since stream start


@dataclass
class EnergyVAD:
    rate: int = 16000
    margin_db: float = 12.0  # above the noise floor
    min_db: float = -45.0  # absolute floor for speech
    start_ms: int = 90  # speech needed to open
    hangover_ms: int = 500  # silence needed to close
    noise_escape_ms: int = 750  # steady noise this long after speech closes too (0: off)
    noise_escape_db: float = 10.0  # at least this far below the loudest speech
    noise_steady_db: float = 6.0  # and within this range of levels the whole time
    max_utterance_s: float = 20.0
    noise_db: float = -60.0
    # Adaptive endpoint: a clear, natural request ends after `short_hangover_ms`
    # of silence; a quiet, steady or otherwise uncertain one waits up to the
    # full `hangover_ms`. Off by default: every existing caller keeps the plain
    # hangover it configured (500 ms default).
    adaptive: bool = False
    short_hangover_ms: int = 750
    short_min_speech_ms: int = 250  # a tiny fragment alone is uncertain, not a complete phrase
    short_speech_ms: int = 650  # longest uninterrupted loud run that counts as short and steady
    max_speech_ms: int = 2500  # longest natural (varied or paused) speech that may still end short
    clear_db: float = -30.0  # speech below this is soft: uncertain, waits longer
    soft_drop_db: float = 10.0  # a syllable this far under the loudest breaks a loud run
    separated_ms: int = 200  # a pause this long separates the next voiced part as its own tail
    _voiced_samples: int = 0
    _silent_samples: int = 0
    _steady_samples: int = 0  # how long the sound has been steady and quiet
    _steady_lo: float = 0.0  # the range of levels in that run
    _steady_hi: float = 0.0
    _peak_db: float = -120.0  # loudest chunk of this utterance
    _speech_samples: int = 0  # voiced samples of this utterance so far
    _loud_samples: int = 0  # current run of loud voiced samples
    _longest_loud_samples: int = 0  # longest such run in this utterance
    _in_tail: bool = False  # current voiced part began after a pause
    _tail_peak_db: float = -120.0  # loudest chunk of that part
    _active: bool = False
    _buf: bytearray = field(default_factory=bytearray)
    _pre: list[bytes] = field(default_factory=list)
    _total_samples: int = 0

    @property
    def _t(self) -> float:
        return self._total_samples / self.rate

    def feed(self, pcm: bytes, *, emit_speech: bool = True) -> list[VADEvent]:
        """Process every sample. Callers can skip the growing speech snapshot between partials."""
        # Count PCM16 samples so fractional milliseconds survive across chunks.
        if not pcm:
            return []
        samples = len(pcm) // 2
        self._total_samples += samples
        db = rms_dbfs(pcm)
        voiced = db > max(self.min_db, self.noise_db + self.margin_db)
        if not voiced and not self._active:
            self.noise_db = 0.95 * self.noise_db + 0.05 * db
        out: list[VADEvent] = []
        if not self._active:
            self._pre = (self._pre + [pcm])[-10:]
            if voiced:
                if self._voiced_samples == 0:
                    # A fresh onset: start its adaptive speech statistics here.
                    self._speech_samples = 0
                    self._loud_samples = 0
                    self._longest_loud_samples = 0
                    self._peak_db = db
                else:
                    self._peak_db = max(self._peak_db, db)
                self._speech_samples += samples
                self._loud(db, samples)
                self._voiced_samples += samples
            else:
                self._voiced_samples = 0
                self._peak_db = -120.0
            if self._voiced_samples * 1000 >= self.start_ms * self.rate:
                self._active = True
                self._silent_samples = 0
                self._steady_samples = 0
                self._in_tail = False
                self._tail_peak_db = -120.0
                self._buf = bytearray(b"".join(self._pre))
                out.append(VADEvent("start", t=self._t))
            return out
        self._buf.extend(pcm)
        gap = self._silent_samples
        if voiced:
            self._peak_db = max(self._peak_db, db)
            self._speech_samples += samples
            self._loud(db, samples)
            if gap * 1000 >= self.separated_ms * self.rate:
                self._in_tail = True
                self._tail_peak_db = db
            elif self._in_tail:
                self._tail_peak_db = max(self._tail_peak_db, db)
        else:
            self._loud_samples = 0
        self._silent_samples = 0 if voiced else gap + samples
        self._steady(db, voiced, samples)
        if emit_speech:
            out.append(VADEvent("speech", bytes(self._buf), self._t))
        escaped = self.noise_escape_ms > 0 and self._steady_samples * 1000 >= self.noise_escape_ms * self.rate
        if escaped:
            # That steady sound is the room now: the next request has to rise
            # above it, and the noise alone opens nothing.
            self.noise_db = max(self.noise_db, self._steady_hi)
        silent_ms = self._silent_samples * 1000 / self.rate
        adaptive_end = (
            self.adaptive and self._short_complete() and silent_ms >= min(self.short_hangover_ms, self.hangover_ms)
        )
        if (
            silent_ms >= self.hangover_ms
            or adaptive_end
            or escaped
            or len(self._buf) / 2 / self.rate >= self.max_utterance_s
        ):
            out.append(VADEvent("end", bytes(self._buf), self._t))
            self._active = False
            self._voiced_samples = 0
            self._speech_samples = 0
            self._loud_samples = 0
            self._longest_loud_samples = 0
            self._in_tail = False
            self._tail_peak_db = -120.0
            self._peak_db = -120.0
            self._buf = bytearray()
            self._pre = []
        return out

    def _loud(self, db: float, samples: int) -> None:
        """A loud voiced chunk is near the peak (not a quiet syllable valley or
        the room); quiet valleys and pauses break a sustained loud run, so
        varied speech up to `max_speech_ms` stays eligible while a long steady
        tone does not."""
        if db >= max(self.clear_db, self._peak_db - self.soft_drop_db):
            self._loud_samples += samples
            self._longest_loud_samples = max(self._longest_loud_samples, self._loud_samples)
        else:
            self._loud_samples = 0

    def _short_complete(self) -> bool:
        """True when the utterance that just paused is a clear, natural
        phrase: short enough, with strong peaks, no long steady loud run, and
        no quiet word/tail after a pause. A quiet utterance, a steady long
        sound, or a quiet separated tail keeps the full hangover so resumed
        words and soft endings are kept."""
        speech_ms = self._speech_samples * 1000 / self.rate
        loud_ms = self._longest_loud_samples * 1000 / self.rate
        quiet_tail = self._in_tail and self._tail_peak_db < self.clear_db
        return (
            not quiet_tail
            and self._peak_db >= self.clear_db
            and self.short_min_speech_ms <= speech_ms <= self.max_speech_ms
            and loud_ms <= self.short_speech_ms
        )

    def utterance(self) -> bytes:
        """The open utterance so far (pre-roll included), or b"" between utterances."""
        return bytes(self._buf) if self._active else b""

    def _steady(self, db: float, voiced: bool, samples: int) -> None:
        """Track the run of quiet, steady sound (see the module doc). Silence
        neither extends nor breaks it: the hangover handles silence."""
        if not voiced:
            return
        if db > self._peak_db - self.noise_escape_db:
            self._steady_samples = 0  # speech-loud: not noise
            return
        lo, hi = min(self._steady_lo, db), max(self._steady_hi, db)
        if self._steady_samples and hi - lo <= self.noise_steady_db:
            self._steady_lo, self._steady_hi = lo, hi
            self._steady_samples += samples
        else:  # the first quiet chunk, or the level moved: a new run starts here
            self._steady_lo = self._steady_hi = db
            self._steady_samples = samples

    def flush(self) -> list[VADEvent]:
        if self._active and self._buf:
            self._active = False
            pcm, self._buf = bytes(self._buf), bytearray()
            return [VADEvent("end", pcm, self._t)]
        return []
