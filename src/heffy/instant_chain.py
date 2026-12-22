"""Find the locally runnable commands at the start of a spoken request."""

from __future__ import annotations

import re
from collections.abc import Callable, Iterator

from . import instant
from .audio.early_words import has_quote, opposed
from .decide.local import harmless_lead, risky

_QUOTED = re.compile(r'"[^"]*"|“[^”]*”|„[^“”]*[“”]|«[^»]*»|‘[^’]*’|(?<!\w)\'[^\']*\'(?!\w)')
_CLAUSE_BREAK = re.compile(
    r"[,;!?]+|(?<!\w)\.|\.(?!\w)|"
    r"\b(?:and\s+then|after\s+that|and|then|а\s+потом|и\s+потом|а\s+затем|после\s+этого|и|потом|затем)\b|\Z",
    re.I,
)
_MAX_COMMANDS = 8


def _clauses(text: str) -> Iterator[tuple[int, str]]:
    # Hide quotes without changing offsets into the original sentence.
    masked = _QUOTED.sub(lambda m: " " * len(m[0]), text)
    start = 0
    for separator in _CLAUSE_BREAK.finditer(masked):
        raw = text[start : separator.start()]
        if clause := raw.strip():
            yield start + len(raw) - len(raw.lstrip()), clause
        start = separator.end()


def _key(command: str) -> str:
    return command.strip(" .,!?:;…").casefold()


def _distinct(commands: list[str], command: str) -> bool:
    return not commands or _key(commands[-1]) != _key(command)


def _dangerous(clause: str) -> bool:
    return risky(clause) and not harmless_lead(clause)


def leading(text: str, matcher: Callable[[str], instant.Intent | None]) -> tuple[list[str], str]:
    """Return the instant commands in order and the original words still to plan."""
    if matcher(text) is not None:
        if opposed(_QUOTED.sub(" ", text)):
            return [], text
        return [text], ""

    commands: list[str] = []
    # Keep the last command pending in case the next clause completes its name.
    previous = ""
    previous_start = previous_end = 0
    previous_open = False
    verb = None
    rest_start = len(text)
    for start, clause in _clauses(text):
        if opposed(_QUOTED.sub(" ", clause)):
            return [], text
        dangerous = _dangerous(clause)

        command = clause
        intent = matcher(clause)
        if intent is None and previous_open and not dangerous:
            joined = previous + text[previous_end:start] + clause
            combined = matcher(joined)
            if combined is not None and combined.kind == "open" and instant.clear_target(combined, combined.text):
                if len(commands) == _MAX_COMMANDS and _distinct(commands, joined):
                    return commands, text[previous_start:]
                previous = joined
                previous_end = start + len(clause)
                verb = instant.open_head(joined)
                continue

        if intent is None and verb and not has_quote(clause) and len(clause.split()) <= 4:
            said = f"{verb} {clause}"
            inherited = matcher(said)
            if inherited is not None and inherited.kind == "open" and instant.clear_target(inherited, clause):
                command = said
                intent = inherited
                if intent.text.startswith(("https://", "http://")):
                    # A resolved site name can contain a risk word (пинтерест).
                    dangerous = _dangerous(command)

        if dangerous:
            rest_start = start
            break

        if previous and _distinct(commands, previous):
            commands.append(previous)
        previous = ""
        if intent is None or (len(commands) == _MAX_COMMANDS and _distinct(commands, command)):
            rest_start = start
            break
        previous = command
        previous_start, previous_end = start, start + len(clause)
        previous_open = intent.kind == "open"
        verb = instant.open_head(command) if previous_open else None

    if previous and _distinct(commands, previous):
        commands.append(previous)
    return commands, text[rest_start:] if commands else text
