"""Acting tools and the acting-first instruction for Drive mode.

In Drive the planner sends these tools with every request. The model does the
task by calling them; plain text is kept for an answer to a question the user
asked, and a question back to the user keeps the conversation going.
"""

from __future__ import annotations

import re
from functools import lru_cache
from typing import Sequence

from ..types import ToolSpec

# 026-B5 review: the tools are built for the space the model writes points
# in. Gemini models (and other norm1000 adapters) point on the 0-1000 grid,
# not in pixels: the descriptions say so and the grid bounds the numbers.
_COORD_SPACES = {
    "pixels": "Screenshot pixel coordinate (origin top-left).",
    "norm1000": "Point on the 0-1000 grid of the screenshot (x from the left, y from the top).",
}
_GRID = 1000


def _schema(properties: dict, required: list[str] | None = None) -> dict:
    return {"type": "object", "properties": properties, "required": required or []}


def _coord(schema: dict, coord_text: str, bounded: bool) -> dict:
    """One integer argument that names a place or a size on the screen."""
    out = {**schema, "description": coord_text}
    if bounded:
        out["minimum"], out["maximum"] = 0, _GRID
    return out


def _acting_tools(space: str) -> tuple[ToolSpec, ...]:
    """One tool per common command plus `act` for the rest of the grammar and
    `ask_user` for a question back to the person. Argument names and order
    match the command line grammar (heffy.commands)."""
    coord = _COORD_SPACES.get(space, _COORD_SPACES["pixels"])
    bounded = space == "norm1000"
    grid = f"grid units (0-{_GRID})" if bounded else "pixels"

    def at() -> dict:
        return _coord({"type": "integer"}, coord, bounded)

    def span() -> dict:
        return _coord({"type": "integer"}, f"Width of the region in {grid}.", bounded)

    return (
        ToolSpec("click", "Click on the screen at X Y.", _schema({"x": at(), "y": at()}, ["x", "y"])),
        ToolSpec("double", "Double-click on the screen at X Y.", _schema({"x": at(), "y": at()}, ["x", "y"])),
        ToolSpec("move", "Move the mouse pointer to X Y.", _schema({"x": at(), "y": at()}, ["x", "y"])),
        ToolSpec(
            "drag",
            "Drag from X1 Y1 to X2 Y2.",
            _schema({"x1": at(), "y1": at(), "x2": at(), "y2": at()}, ["x1", "y1", "x2", "y2"]),
        ),
        ToolSpec(
            "scroll",
            "Scroll at X Y by DX DY (an amount, not a place; DY > 0 scrolls down).",
            _schema(
                {"x": at(), "y": at(), "dx": {"type": "integer"}, "dy": {"type": "integer"}},
                ["x", "y", "dx", "dy"],
            ),
        ),
        ToolSpec(
            "type",
            "Type text into the focused field (\\n for a new line).",
            _schema({"text": {"type": "string"}}, ["text"]),
        ),
        ToolSpec(
            "press",
            "Press one key or a chord such as ctrl+l, ctrl+shift+t or return.",
            _schema({"keys": {"type": "string"}}, ["keys"]),
        ),
        ToolSpec(
            "open",
            "Open an app, a folder or a web link by name or address.",
            _schema({"target": {"type": "string"}}, ["target"]),
        ),
        ToolSpec(
            "wait",
            "Wait for milliseconds (at most 10000) before the next step.",
            _schema({"ms": {"type": "integer"}}, ["ms"]),
        ),
        ToolSpec(
            "inspect",
            "Zoom into the screen region X Y W H for a closer look next turn.",
            _schema({"x": at(), "y": at(), "w": span(), "h": span()}, ["x", "y", "w", "h"]),
        ),
        ToolSpec(
            "say",
            "Say a short reply to the user while working.",
            _schema({"text": {"type": "string"}}, ["text"]),
        ),
        ToolSpec(
            "note",
            "Remember a short note for later turns.",
            _schema({"text": {"type": "string"}}, ["text"]),
        ),
        ToolSpec(
            "done",
            "Finish the task with a short summary of what was done.",
            _schema({"summary": {"type": "string"}}, ["summary"]),
        ),
        ToolSpec(
            "ask_user",
            "Ask the user one short question when you truly cannot continue without their answer.",
            _schema({"question": {"type": "string"}}, ["question"]),
        ),
        ToolSpec(
            "act",
            "Run Heffy command lines exactly as listed in the instructions (drawing, hold/release, copy, task, or any other command).",
            _schema(
                {
                    "lines": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "One command line per item.",
                    }
                },
                ["lines"],
            ),
        ),
    )


@lru_cache(maxsize=4)
def acting_tools(space: str = "pixels") -> tuple[ToolSpec, ...]:
    """The acting tools for the space the model writes points in (026-B5
    review): Gemini and the other norm1000 adapters get the 0-1000 grid, not
    pixel descriptions."""
    return _acting_tools(space if space in _COORD_SPACES else "pixels")


TOOLS_INSTRUCTION = """

Acting tools (this session acts on the screen):
- Do the task with the tools now. Click, type, press keys, open apps and finish with done; the request already says what to do, so never answer it with a question about what to do.
- Use plain text with no tool call only when the person asked a question instead of giving a task (what, why, how, explain, who, when, where, how many, translate, summarize). Then give the full answer as plain text.
- If you truly cannot go on without the person's answer, call ask_user with one short question, or write only that question ending with "?". Do not ask what to do when the request is already clear.
"""


# 026-B5 fix round 3, finding 8: the classifier is inverted. A request is
# factual ONLY when it asks for information: it starts with a question word
# (what/who/when/where/why/how/which/is/are/was/does/do/did...) or an
# information verb (tell me/explain/describe/what's...), and a question-word
# request names no action verb aimed at something on screen. Everything else
# is an action request. Every polite "can you / could you / would you /
# please / will you + verb" is an action request whatever the verb, unless
# the verb asks for information (tell/say/explain/describe/remind...).
_POLITE_LEADS = tuple(
    sorted(
        {
            # English
            "could you please",
            "can you please",
            "would you please",
            "will you please",
            "could you",
            "can you",
            "would you",
            "will you",
            "please",
            "would you mind",
            "do you mind",
            # Russian
            "не мог бы ты",
            "не мог бы",
            "мог бы ты",
            "мог бы",
            "можешь ли ты",
            "можешь ли",
            "можешь ты",
            "ты можешь",
            "ты не мог бы",
            "можешь",
            "пожалуйста",
            "будь добр",
            "будьте добры",
            "сделай одолжение",
            # Spanish
            "me podrías",
            "me podrias",
            "me puedes por favor",
            "me puedes",
            "podrías",
            "podrias",
            "puedes",
            "por favor",
        },
        key=len,
        reverse=True,
    )
)
_INFO_VERBS = frozenset(
    {
        # English: tell/say/explain/describe/remind...
        "tell",
        "say",
        "explain",
        "describe",
        "remind",
        "summarize",
        "summarise",
        "translate",
        "define",
        "compare",
        # Russian
        "скажи",
        "скажите",
        "сказать",
        "подскажи",
        "подскажите",
        "подсказать",
        "расскажи",
        "расскажите",
        "рассказать",
        "объясни",
        "объясните",
        "объяснить",
        "опиши",
        "опишите",
        "описать",
        "переведи",
        "переведите",
        "перевести",
        "напомни",
        "напомните",
        "напомнить",
        "определи",
        "определить",
        "сравни",
        "сравнить",
        # Spanish
        "dime",
        "decir",
        "decirme",
        "di",
        "explica",
        "explícame",
        "explicame",
        "explicar",
        "descríbeme",
        "describeme",
        "describir",
        "cuenta",
        "cuéntame",
        "cuentame",
        "contar",
        "recuérdame",
        "recuerdame",
        "recordar",
        "resume",
        "resumir",
        "traduce",
        "traducir",
        "definir",
        "compara",
        "comparar",
    }
)
# Words a request that asks for information starts with.
_QUESTION_WORDS = frozenset(
    {
        # English
        "what",
        "what's",
        "whats",
        "who",
        "who's",
        "whom",
        "whose",
        "when",
        "where",
        "where's",
        "why",
        "how",
        "how's",
        "which",
        "is",
        "are",
        "was",
        "were",
        "does",
        "do",
        "did",
        "can",
        "could",
        "would",
        "will",
        "should",
        "may",
        "might",
        "has",
        "have",
        "had",
        # Russian
        "что",
        "кто",
        "кого",
        "кому",
        "кем",
        "как",
        "почему",
        "зачем",
        "где",
        "куда",
        "откуда",
        "когда",
        "какой",
        "какая",
        "какое",
        "какие",
        "каких",
        "какую",
        "каков",
        "сколько",
        "чем",
        "чего",
        "отчего",
        "чей",
        "чья",
        "чьё",
        "чье",
        "разве",
        "неужели",
        # Spanish
        "qué",
        "que",
        "quién",
        "quien",
        "quiénes",
        "quienes",
        "cuándo",
        "cuando",
        "dónde",
        "donde",
        "cómo",
        "como",
        "cuál",
        "cual",
        "cuáles",
        "cuales",
        "cuánto",
        "cuanto",
        "cuánta",
        "cuanta",
        "cuántos",
        "cuantos",
        "cuántas",
        "cuantas",
        "es",
        "son",
        "está",
        "esta",
        "están",
        "estan",
        "hay",
        "será",
        "sera",
    }
)
# Multi-word question / information starts (matched as a phrase prefix).
_QUESTION_PREFIXES = (
    "what's",
    "who's",
    "how's",
    "where's",
    "when's",
    "why's",
    "what is",
    "how many",
    "how much",
    "is there",
    "are there",
    "por qué",
    "por que",
    "в чём",
    "в чем",
    "можно ли",
    "есть ли",
    "что за",
)
_ACTION_VERBS = frozenset(
    {
        # English
        "open",
        "launch",
        "start",
        "run",
        "close",
        "quit",
        "exit",
        "click",
        "press",
        "tap",
        "type",
        "write",
        "enter",
        "paste",
        "copy",
        "cut",
        "scroll",
        "move",
        "drag",
        "switch",
        "find",
        "search",
        "play",
        "pause",
        "stop",
        "mute",
        "unmute",
        "maximize",
        "minimize",
        "restore",
        "save",
        "print",
        "send",
        "delete",
        "remove",
        "erase",
        "create",
        "make",
        "rename",
        "edit",
        "replace",
        "insert",
        "install",
        "uninstall",
        "download",
        "upload",
        "set",
        "change",
        "turn",
        "go",
        "navigate",
        "zoom",
        "select",
        "clear",
        "fill",
        "submit",
        "restart",
        "bring",
        "focus",
        "check",
        "sort",
        "filter",
        "reply",
        "forward",
        "share",
        "post",
        "publish",
        "archive",
        "trash",
        "empty",
        "organize",
        "mark",
        "label",
        "flag",
        "refresh",
        "reload",
        # Russian: imperative and infinitive
        "открой",
        "откройте",
        "открыть",
        "запусти",
        "запустите",
        "запустить",
        "нажми",
        "нажмите",
        "нажать",
        "напиши",
        "напишите",
        "написать",
        "напечатай",
        "напечатать",
        "набери",
        "набрать",
        "включи",
        "включить",
        "выключи",
        "выключить",
        "закрой",
        "закройте",
        "закрыть",
        "найди",
        "найти",
        "скопируй",
        "скопировать",
        "вставь",
        "вставить",
        "удали",
        "удалить",
        "убери",
        "убрать",
        "сотри",
        "стереть",
        "отправь",
        "отправить",
        "сохрани",
        "сохранить",
        "пролистай",
        "пролистать",
        "прокрути",
        "прокрутить",
        "поставь",
        "поставить",
        "переключи",
        "переключить",
        "сверни",
        "свернуть",
        "разверни",
        "развернуть",
        "скинь",
        "прислать",
        "создай",
        "создать",
        "измени",
        "изменить",
        "переименуй",
        "переименовать",
        "заархивируй",
        "заархивировать",
        "архивируй",
        "архивировать",
        "перемести",
        "переместить",
        "ответь",
        "ответить",
        "заглуши",
        "заглушить",
        # Spanish: imperative and infinitive
        "abre",
        "abrir",
        "cierra",
        "cerrar",
        "borra",
        "borrar",
        "elimina",
        "eliminar",
        "archiva",
        "archivar",
        "envía",
        "envia",
        "enviar",
        "manda",
        "mandar",
        "mueve",
        "mover",
        "renombra",
        "renombrar",
        "responde",
        "responder",
        "silencia",
        "silenciar",
        "copia",
        "copiar",
        "pega",
        "pegar",
        "escribe",
        "escribir",
        "busca",
        "buscar",
        "reproduce",
        "reproducir",
        "pausa",
        "pausar",
        "detén",
        "detener",
        "selecciona",
        "seleccionar",
        "cambia",
        "cambiar",
        "guarda",
        "guardar",
        "imprime",
        "imprimir",
        "instala",
        "instalar",
        "comparte",
        "compartir",
        "publica",
        "publicar",
    }
)


def looks_like_question(text: str) -> bool:
    """True when a reply is a question back to the person (ends with `?`)."""
    t = str(text or "").strip().rstrip("\"'»”’ \t\n")
    return t.endswith(("?", "？", "؟"))


def _normalize(text: str) -> str:
    raw = str(text or "").casefold().replace("’", "'").replace("`", "'")
    raw = re.sub(r"[.,;:!?¡¿\"«»()\[\]\-—–]+", " ", raw)
    return " ".join(raw.split()).strip()


def _words(text: str) -> list[str]:
    return re.findall(r"[^\W\d_]+(?:'[^\W\d_]+)?", str(text or ""), re.UNICODE)


def _starts_phrase(t: str, prefixes: Sequence[str]) -> bool:
    for p in prefixes:
        if t == p or t.startswith(p + " ") or (p.endswith("'s") and t.startswith(p)):
            return True
    return False


def _strip_lead(rest: str, lead: str) -> str | None:
    if rest == lead:
        return ""
    if rest.startswith(lead + " "):
        return rest[len(lead) + 1 :].strip()
    return None


def _has_action_clause(text: str) -> bool:
    """An action verb used as a command aimed at the screen, not merely named
    inside a question ("how many files are open"): at the start of the
    request, after "and/then/please", or behind "can/could/would/will/do you".
    """
    words = _words(_normalize(text))
    for i, w in enumerate(words):
        if w not in _ACTION_VERBS:
            continue
        prev = words[i - 1] if i else ""
        prev2 = words[i - 2] if i >= 2 else ""
        if i == 0 or prev in ("and", "then", "please"):
            return True
        if prev == "you" and prev2 in ("can", "could", "would", "will", "do", "did"):
            return True
    return False


def is_question_request(text: str) -> bool:
    """True when the person's request asks for information (factual), False
    for an action request. A polite request "can you/could you/would you/
    please/will you + verb" is an action whatever the verb, unless the verb
    asks for information (tell/say/explain/describe/remind...). A question
    word with an action verb aimed at the screen is an action too
    (026-B5 fix round 3, finding 8)."""
    t = _normalize(text)
    if not t:
        return False
    rest = t
    polite = False
    while rest:
        stripped = None
        for lead in _POLITE_LEADS:
            after = _strip_lead(rest, lead)
            if after is not None:
                stripped = after
                break
        if stripped is None:
            break
        polite = True
        rest = stripped
    if not rest:
        return False
    words = _words(rest)
    if not words:
        return False
    first = words[0]
    if polite:
        # Only an information verb after the polite lead makes it factual.
        if first in _INFO_VERBS:
            return True
        if _starts_phrase(rest, _QUESTION_PREFIXES) or first in _QUESTION_WORDS:
            return not _has_action_clause(rest)
        return False
    if first in _INFO_VERBS:
        return True
    if _starts_phrase(rest, _QUESTION_PREFIXES) or first in _QUESTION_WORDS:
        return not _has_action_clause(rest)
    return False
