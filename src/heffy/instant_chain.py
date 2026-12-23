"""Find the locally runnable commands at the start of a spoken request."""

from __future__ import annotations

import re
from collections.abc import Callable, Iterator

from . import instant, instant_tidy
from .audio.early_words import has_quote, opposed
from .decide.local import harmless_lead, risky
from .sites import searching

_QUOTED = re.compile(r'"[^"]*"|“[^”]*”|„[^“”]*[“”]|«[^»]*»|‘[^’]*’|(?<!\w)\'[^\']*\'(?!\w)')
_CLAUSE_BREAK = re.compile(
    r"[,;!?]+|(?<!\w)\.|\.(?!\w)|"
    r"\b(?:and\s+then|after\s+that|and|then|а\s+потом|и\s+потом|а\s+затем|после\s+этого|и|потом|затем)\b|\Z",
    re.I,
)
_THEN = re.compile(r"then|after|потом|затем|после", re.I)
# "Открой Википедию. Ой, нет, лучше открой Пинтерест": the person takes back what was said before these words.
_NO = re.compile(
    r"(?:(?:ой|ох|ай|упс|блин|а|oh|oops|sorry|извини)\s+)*"
    r"(?:нет|не\s+то|не\s+туда|не\s+так|погоди|подожди|вернее|точнее|no|nope|wait|hold\s+on|i\s+mean|actually)"
    r"(?:\s+(?:нет|не\s+то|no|wait|sorry|погоди|подожди))*",
    re.I,
)
_RATHER = re.compile(
    r"(?:(?:ой|нет|а|давай|oh|no|or|actually)\s+)*(?:лучше|вернее|точнее|то\s+есть|rather|better|i\s+mean)\s+(?=\S)",
    re.I,
)
_INSTEAD = re.compile(r"\s+(?:instead|rather|лучше|вместо\s+(?:этого|него|нее|неё|них))(?=[\s.!…]*$)", re.I)
# Why the person asks, not a refusal: "сделай погромче, не слышно", "zoom in, I can't read this".
_WHY = re.compile(
    r"(?:(?:а\s+то|потому\s+что|я|мне|нам|тут|здесь|там|совсем|вообще|почти|ничего|because|cause|i|we)\s+)*"
    r"(?:не\s+(?:слышно|слышу|видно|вижу|разобрать|расслышать|помещается|влезает)|"
    r"(?:can['’]?t|cannot|can\s+not|couldn['’]?t)\s+(?:hear|see|read))"
    r"(?:\s+(?:ничего|текст|буквы|it|this|that|anything|a\s+thing|the\s+text))?",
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


def _distinct(commands: list[str], command: str, opens: bool) -> bool:
    """An open said twice in a row is one open; any other command said twice runs twice."""
    return not opens or not commands or _key(commands[-1]) != _key(command)


def _dangerous(clause: str) -> bool:
    return risky(clause) and not harmless_lead(clause)


def _next_command(text: str, whole: instant.Intent, matcher) -> tuple[int, int] | None:
    """Where the words to search for or to type end and another command begins ("search YouTube for jazz and then
    open Calculator"): (end of the first, start of the second). None when all of the words belong to it."""
    if not (whole.kind == "type" or (whole.kind == "open" and searching(whole.text))):
        return None
    masked = _QUOTED.sub(lambda m: " " * len(m[0]), text)
    for start, clause in list(_clauses(text))[1:]:
        gap = max((s for s in _CLAUSE_BREAK.finditer(masked, 0, start) if s[0]), key=lambda s: s.end())
        if whole.kind == "type" and not _THEN.search(gap[0]):
            continue  # "type tea, new tab": as likely the text itself
        first = matcher(text[: gap.start()].rstrip())
        if first is not None and first.kind == whole.kind and matcher(clause) is not None:
            return gap.start(), start
    return None


def _corrected(text: str) -> tuple[str, str] | None:
    """(what was taken back, what is meant) in a sentence the person corrects on the way; None when nothing is."""
    found = back_to = None
    for start, clause in _clauses(text):
        if _NO.fullmatch(clause):
            back_to = start if back_to is None else back_to
            continue
        rather = _RATHER.match(clause)
        if back_to is not None or rather is not None:
            found = text[: start if back_to is None else back_to], text[start + (rather.end() if rather else 0) :]
        back_to = None
    if found is None:
        cut = _INSTEAD.search(text)
        return ("", text[: cut.start()] + text[cut.end() :]) if cut is not None else None
    return found[0], _INSTEAD.sub("", found[1])


def _meant(text: str, matcher: Callable[[str], instant.Intent | None]) -> list[str]:
    """The commands of a corrected sentence, without the ones taken back; empty when something needs a model, or when
    the words may be a text to type or to search for."""
    if has_quote(text) or (cut := _corrected(text)) is None:
        return []
    before, after = cut
    verb = None
    if not instant_tidy.empty_clause(before):
        taken_back, left = leading(before, matcher)
        last = matcher(taken_back[-1]) if taken_back and not left else None
        if last is None or last.kind == "type" or (last.kind == "open" and searching(last.text)):
            return []
        verb = instant.open_head(taken_back[-1])
    commands, rest = leading(after, matcher)
    if commands:
        return [] if rest else commands
    if verb is None or opposed(after) or len(after.split()) > 4:
        return []  # "Открой Википедию, нет, Пинтерест": the verb of the sentence still holds
    said = f"{verb} {after}"
    found = matcher(said)
    return [said] if found is not None and found.kind == "open" and instant.clear_target(found, after) else []


def leading(text: str, matcher: Callable[[str], instant.Intent | None]) -> tuple[list[str], str]:
    """Return the instant commands in order and the original words still to plan."""
    if meant := _meant(text, matcher):
        return meant, ""
    if (whole := matcher(text)) is not None:
        if opposed(_QUOTED.sub(" ", text)) and not whole.rule:  # "ничего не слышно" is a shortcut as it is
            return [], text
        if (cut := _next_command(text, whole, matcher)) is not None:
            commands, rest = leading(text[cut[1] :], matcher)
            return ([text[: cut[0]].rstrip(), *commands], rest) if commands else ([text], "")
        return [text], ""

    text = instant_tidy.without_please(text)
    commands: list[str] = []
    # Keep the last command pending in case the next clause completes its name.
    previous = ""
    previous_start = previous_end = 0
    previous_open = False
    verb = None
    rest_start = len(text)
    for start, clause in _clauses(text):
        why = _WHY.fullmatch(clause.strip(" .!…")) is not None
        if not why and opposed(_QUOTED.sub(" ", clause)):
            return [], text
        if why or instant_tidy.empty_clause(clause):
            if previous:
                previous_end = start + len(clause)  # "Привет, ...", "..., спасибо": nothing to do
            continue
        dangerous = _dangerous(clause)

        both = None if dangerous else instant_tidy.in_browser(clause)
        if both is not None and matcher(clause) is None and all(matcher(one) is not None for one in both):
            # "Open Pinterest in Edge": Edge, then the site.
            room = [c for c in (previous, *both) if c]
            if len(commands) + len(room) <= _MAX_COMMANDS:
                for one, opens in ((previous, previous_open), (both[0], True)):
                    if one and _distinct(commands, one, opens):
                        commands.append(one)
                previous, previous_open = both[1], True
                previous_start, previous_end = start, start + len(clause)
                verb = instant.open_head(previous)
                continue

        command = clause
        intent = matcher(clause)
        if (
            intent is None
            and previous_open
            and previous
            and not dangerous
            and (found := instant_tidy.search_after(previous, clause)) is not None
            and (search := matcher(found)) is not None
        ):
            # "Go to Pinterest and find cats": the search page itself, not the front page before it.
            if instant.is_browser(matcher(previous).text) and _distinct(commands, previous, True):
                commands.append(previous)
            previous, command, intent = "", found, search
        if intent is None and previous_open and not dangerous:
            joined = previous + text[previous_end:start] + clause
            combined = matcher(joined)
            if combined is not None and combined.kind == "open" and instant.clear_target(combined, combined.text):
                if len(commands) == _MAX_COMMANDS and _distinct(commands, joined, True):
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

        if previous and _distinct(commands, previous, previous_open):
            commands.append(previous)
        previous = ""
        if intent is None or (len(commands) == _MAX_COMMANDS and _distinct(commands, command, intent.kind == "open")):
            rest_start = start
            break
        previous = command
        previous_start, previous_end = start, start + len(clause)
        previous_open = intent.kind == "open"
        verb = instant.open_head(command) if previous_open else None

    if previous and _distinct(commands, previous, previous_open):
        commands.append(previous)
    return commands, text[rest_start:] if commands else text
