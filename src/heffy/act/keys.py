"""Key names -> macOS virtual key codes (ANSI layout) and modifier flags.

Pure data, no pyobjc import, so the parser and tests can use it anywhere.
"""

from __future__ import annotations

import sys

KEY_CODES: dict[str, int] = {
    # letters
    "a": 0,
    "s": 1,
    "d": 2,
    "f": 3,
    "h": 4,
    "g": 5,
    "z": 6,
    "x": 7,
    "c": 8,
    "v": 9,
    "b": 11,
    "q": 12,
    "w": 13,
    "e": 14,
    "r": 15,
    "y": 16,
    "t": 17,
    "o": 31,
    "u": 32,
    "i": 34,
    "p": 35,
    "l": 37,
    "j": 38,
    "k": 40,
    "n": 45,
    "m": 46,
    # digits
    "1": 18,
    "2": 19,
    "3": 20,
    "4": 21,
    "6": 22,
    "5": 23,
    "9": 25,
    "7": 26,
    "8": 28,
    "0": 29,
    # punctuation
    "=": 24,
    "+": 24,
    "-": 27,
    "]": 30,
    "[": 33,
    "'": 39,
    ";": 41,
    "\\": 42,
    ",": 43,
    "/": 44,
    ".": 47,
    "`": 50,
    # named keys
    "return": 36,
    "tab": 48,
    "space": 49,
    "delete": 51,
    "escape": 53,
    "forwarddelete": 117,
    "home": 115,
    "end": 119,
    "pageup": 116,
    "pagedown": 121,
    "left": 123,
    "right": 124,
    "down": 125,
    "up": 126,
    "help": 114,
    "capslock": 57,
    "f1": 122,
    "f2": 120,
    "f3": 99,
    "f4": 118,
    "f5": 96,
    "f6": 97,
    "f7": 98,
    "f8": 100,
    "f9": 101,
    "f10": 109,
    "f11": 103,
    "f12": 111,
    "volumeup": 72,
    "volumedown": 73,
    "mute": 74,
    # modifiers
    "cmd": 55,
    "shift": 56,
    "option": 58,
    "control": 59,
    "fn": 63,
    "rightcmd": 54,
    "rightshift": 60,
    "rightoption": 61,
    "rightcontrol": 62,
}

ALIASES: dict[str, str] = {
    "command": "cmd",
    "meta": "cmd",
    "super": "cmd",
    "win": "cmd",
    "⌘": "cmd",
    "rightwin": "rightcmd",
    "rightalt": "rightoption",
    "rightctrl": "rightcontrol",
    "alt": "option",
    "opt": "option",
    "⌥": "option",
    "ctrl": "control",
    "ctl": "control",
    "⌃": "control",
    "⇧": "shift",
    "enter": "return",
    "ret": "return",
    "↩": "return",
    "esc": "escape",
    "backspace": "delete",
    "bksp": "delete",
    "del": "forwarddelete",
    "pgup": "pageup",
    "pgdn": "pagedown",
    "page_up": "pageup",
    "page_down": "pagedown",
    "arrowleft": "left",
    "arrowright": "right",
    "arrowup": "up",
    "arrowdown": "down",
    "spacebar": "space",
    "minus": "-",
    "equal": "=",
    "equals": "=",
    "comma": ",",
    "period": ".",
    "slash": "/",
    "backslash": "\\",
    "semicolon": ";",
    "quote": "'",
    "backtick": "`",
    "grave": "`",
    "plus": "+",
}

MODIFIER_FLAGS: dict[str, int] = {
    "shift": 0x00020000,
    "control": 0x00040000,
    "option": 0x00080000,
    "cmd": 0x00100000,
    "fn": 0x00800000,
    "rightshift": 0x00020000,
    "rightcontrol": 0x00040000,
    "rightoption": 0x00080000,
    "rightcmd": 0x00100000,
}

MODIFIERS = frozenset(MODIFIER_FLAGS)

# S13: one name per key between the brain and its clients. The parser
# resolves every alias once (normalize_key), and the brain sends the
# canonical line to the client (commands.wire_line), never the model's
# spelling. On the wire each key goes by its canonical name, except two a
# client could read as another key: the Backspace key (canonical "delete",
# the Mac's label for it) goes as "backspace", and "+" (the = key, Mac code
# 24, as "=") goes as "=". Every client reads these names: Keys.swift (the
# Mac) has both, keys.rs (Windows) too. The whole table is in
# protocol/keys.v1.json, which the Python and the Rust tests both read.
WIRE_NAMES: dict[str, str] = {"delete": "backspace", "+": "="}
# The word the model may write for a key, read by the brain's OS: on Windows
# "Delete" is the Del key (forward delete); on a Mac it is the key labelled
# delete, which is Backspace. Never sent to a client as "delete".
WINDOWS_WORDS: dict[str, str] = {"delete": "forwarddelete"}
# Keys a Windows client has no virtual key for.
NOT_ON_WINDOWS = frozenset({"fn"})
# Keys macOS has no virtual key code for: the media keys of Windows and
# Linux clients. On a Mac the brain refuses them as unknown keys.
NOT_ON_MAC = frozenset({"mediastop", "nexttrack", "playpause", "prevtrack"})
KEY_NAMES = frozenset(KEY_CODES) | NOT_ON_MAC
KEYS_FIXTURE = "protocol/keys.v1.json"


def wire_name(key: str) -> str:
    """The name `key` (canonical) goes by in a line sent to a client."""
    return WIRE_NAMES.get(key, key)


def key_table() -> dict:
    """protocol/keys.v1.json: every canonical key with its wire name, every
    alias with the canonical key it names, and the Windows-only words."""
    return {
        "about": (
            "Key names between the Heffy brain and its clients (S13). The brain resolves "
            "every alias once and sends each key by its wire name. Generated from "
            "src/heffy/act/keys.py; tests/test_key_names.py and clients/windows/src/keys.rs "
            "both read it."
        ),
        "keys": {k: wire_name(k) for k in sorted(KEY_NAMES)},
        "aliases": dict(sorted(ALIASES.items())),
        "windows_words": dict(sorted(WINDOWS_WORDS.items())),
        "not_on_windows": sorted(NOT_ON_WINDOWS),
        "not_on_mac": sorted(NOT_ON_MAC),
    }


def normalize_key(name: str) -> str | None:
    """Return the canonical key name, or None if unknown."""
    k = name.strip().lower()
    if not k:
        return None
    if len(k) == 1 and k in KEY_CODES:
        return k
    # Keep the internal Quartz names stable across platforms. On Windows
    # the literal Delete key is forward delete, while Backspace remains 0x08.
    if sys.platform == "win32" and k in WINDOWS_WORDS:
        return WINDOWS_WORDS[k]
    k = ALIASES.get(k, k)
    if k in NOT_ON_MAC and sys.platform == "darwin":
        return None
    return k if k in KEY_NAMES else None


def parse_combo(combo: str) -> list[str] | None:
    """ "cmd+shift+t" -> ["cmd", "shift", "t"]; None if any key is unknown."""
    text = combo.strip()
    if text == "+":
        return None
    parts = [p for p in text.replace(" ", "").split("+")]
    # "cmd++" means cmd and "+"; treat empty trailing part as "+"
    if parts and parts[-1] == "" and text.endswith("++"):
        parts = parts[:-2] + ["+"]
    keys: list[str] = []
    for p in parts:
        if not p:
            return None
        n = normalize_key(p)
        if n is None:
            return None
        keys.append(n)
    return keys or None


def flags_for(keys: list[str] | set[str]) -> int:
    f = 0
    for k in keys:
        f |= MODIFIER_FLAGS.get(k, 0)
    return f
