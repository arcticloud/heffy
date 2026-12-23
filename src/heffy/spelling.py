"""How far two spellings are apart. A speech model writes a name it does not know by ear."""

from __future__ import annotations


def distance(a: str, b: str) -> int:
    """The letters to add, drop or change to make one of the other."""
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]
