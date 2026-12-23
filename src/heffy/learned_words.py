"""Remember the words a person uses for short commands in a local file.

Each store reads once and keeps lookups and usage updates in memory.
Changes use atomic replacement, with the last writer winning.
"""

from __future__ import annotations

import json
import os
import re
import tempfile
import time
from contextlib import suppress
from pathlib import Path

from .app_notes import _while_shared
from .decide.local import risky
from .home import mkdir_private
from .instant_everyday import _norm

FILE_NAME = "learned-words.json"
MAX_ENTRIES = 300
MAX_CHARS = 120
_RULE = re.compile(r"[a-z0-9_]{1,40}")


def _valid_rule(rule: object) -> bool:
    return isinstance(rule, str) and _RULE.fullmatch(rule) is not None


def _most_recent(words: dict[str, tuple[str, float]]) -> dict[str, tuple[str, float]]:
    ordered = sorted(words.items(), key=lambda item: item[1][1])
    return dict(ordered[-MAX_ENTRIES:])


def _read_words(path: Path) -> dict[str, tuple[str, float]]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict) or type(raw.get("version")) is not int or raw["version"] != 1:
        raise ValueError("unknown learned words format")
    rows = raw.get("words")
    if not isinstance(rows, list):
        raise ValueError("missing learned words list")

    words: dict[str, tuple[str, float]] = {}
    for row in rows:
        if not isinstance(row, dict):
            continue
        said, rule, used = row.get("said"), row.get("rule"), row.get("used")
        if not isinstance(said, str) or not 0 < len(said) <= MAX_CHARS or not said.isprintable():
            continue
        if said != said.strip():
            continue
        if not _valid_rule(rule) or type(used) not in (int, float) or not 0 <= used < float("inf"):
            continue
        if said not in words or used >= words[said][1]:
            words.pop(said, None)
            words[said] = rule, used
    return _most_recent(words)


class LearnedWords:
    def __init__(self, path: str | Path):
        self.path = Path(path).expanduser()
        try:
            self._words = _read_words(self.path)
        except (OSError, ValueError, RecursionError):
            self._words = {}

    @classmethod
    def in_data_dir(cls, data_dir: str | Path) -> LearnedWords:
        return cls(Path(data_dir).expanduser() / FILE_NAME)

    def find(self, text: str) -> str | None:
        entry = self._words.get(_norm(text))
        return entry[0] if entry else None

    def learn(self, text: str, rule: str) -> bool:
        said = _norm(text)
        if not 0 < len(said) <= MAX_CHARS or not _valid_rule(rule) or risky(text):
            return False
        words = self._words.copy()
        previous = words.pop(said, None)
        words[said] = (previous[0] if previous else rule, time.time())
        return self._save(_most_recent(words))

    def used(self, text: str) -> None:
        said = _norm(text)
        if entry := self._words.pop(said, None):
            self._words[said] = entry[0], time.time()

    def forget(self, text: str) -> bool:
        said = _norm(text)
        if said not in self._words:
            return False
        words = self._words.copy()
        del words[said]
        return self._save(words)

    def clear(self) -> None:
        self._words = {}
        with suppress(OSError):  # a folder that cannot be changed: nothing is used from it any more
            _while_shared(lambda: self.path.unlink(missing_ok=True))

    def _save(self, words: dict[str, tuple[str, float]]) -> bool:
        rows = [{"said": said, "rule": rule, "used": used} for said, (rule, used) in words.items()]
        try:
            mkdir_private(self.path.parent)
            fd, tmp = tempfile.mkstemp(dir=self.path.parent, prefix=self.path.name + ".", suffix=".tmp")
            try:
                with os.fdopen(fd, "w", encoding="utf-8") as fh:
                    json.dump({"version": 1, "words": rows}, fh, ensure_ascii=False, indent=2)
                _while_shared(lambda: os.replace(tmp, self.path))
            except BaseException:
                Path(tmp).unlink(missing_ok=True)
                raise
        except OSError:
            return False
        self._words = words
        return True
