"""How fast this machine is, for tests that hold a search to a few milliseconds.

A cap in milliseconds is right for one machine only: GitHub hands out runners
of different speeds, and the slower ones went over a cap that no pattern had
broken. So the cap of such a test goes up by as much as the regex engine is
slower here than on the desktop PC the caps were checked on, and never down.
"""

from __future__ import annotations

import re
import time

# Our own yardstick: a search shaped like the deny patterns, which finds nothing.
_SEARCH = re.compile(r"\b(?:curl|wget|iwr)\b[^|\n]*\|\s*sh\b").search
_TEXT = "scroll down, please " * 3000
_USUAL_MS = 0.95


def slower() -> float:
    """How many times slower the regex engine is here; 1.0 on a faster machine."""
    best = float("inf")
    for _ in range(25):
        start = time.perf_counter()
        _SEARCH(_TEXT)
        best = min(best, time.perf_counter() - start)
    return max(1.0, best * 1000 / _USUAL_MS)


def over(ms: float, cap_ms: float) -> bool:
    """Whether a search took longer than its cap allows on this machine."""
    return ms > cap_ms and ms > cap_ms * slower()
