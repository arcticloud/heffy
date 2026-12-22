"""S13: one canonical name per key between the brain and its clients.

The gate read `delete` and `del` as the Delete key (forward delete) on a
Windows brain, while the Windows client pressed Backspace for `delete` and
refused `del`, `ret`, `bksp`, `opt`, `super`, `command` and `meta`: the
person confirmed one key and another was pressed. Now the brain resolves
every alias once and sends the canonical line; protocol/keys.v1.json holds
the table that this file and clients/windows/src/keys.rs both walk."""

from __future__ import annotations

import asyncio
import json
import re
from pathlib import Path

import pytest
from brain_host import as_brain_host
from test_server import ack, client, send

from heffy.act import keys
from heffy.commands import Command, parse_line, wire_line
from heffy.providers.fake import FakeProvider
from heffy.server.dispatch import confirm_summary

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / keys.KEYS_FIXTURE
SWIFT = ROOT / "app" / "Sources" / "HeffyCore" / "Keys.swift"


def table() -> dict:
    return json.loads(FIXTURE.read_text(encoding="utf-8"))


def wire(text: str) -> str:
    c = parse_line(text)
    assert isinstance(c, Command), c
    return wire_line(c)


def test_the_shared_fixture_is_what_keys_py_says():
    """Regenerate with:
    python -c "import json; from heffy.act.keys import key_table;
    open('protocol/keys.v1.json','w',encoding='utf-8',newline='\\n').write(
    json.dumps(key_table(), ensure_ascii=False, indent=2) + '\\n')"
    """
    assert table() == json.loads(json.dumps(keys.key_table()))


@pytest.mark.parametrize("host", ["macos", "windows"])
def test_every_name_goes_to_the_client_as_its_canonical_wire_name(host, monkeypatch):
    as_brain_host(monkeypatch, host)
    t = table()
    words = t["windows_words"] if host == "windows" else {}
    not_on_mac = set(t["not_on_mac"]) if host == "macos" else set()
    for name, canonical in [*t["aliases"].items(), *((k, k) for k in t["keys"])]:
        canonical = words.get(name, canonical)
        if name in ("+", "`"):
            # `press +` alone is not a line (`cmd++` is tested below); the
            # parser drops backticks as code formatting, so that key is
            # written `backtick` or `grave`.
            continue
        if canonical in not_on_mac:
            rejected = parse_line(f"press {name}")
            assert not isinstance(rejected, Command)
            assert f"unknown key in '{name}'" in rejected.reason
            rejected = parse_line(f"press shift+{name}")
            assert not isinstance(rejected, Command)
            assert "unknown key in" in rejected.reason
            continue
        if canonical in keys.MODIFIERS:
            assert wire(f"press {name}") == f"press {t['keys'][canonical]}", name
        else:
            # In a combo, so "," is a key, not a separator.
            assert wire(f"press shift+{name}") == f"press shift+{t['keys'][canonical]}", name
        if canonical in keys.MODIFIERS:
            assert wire(f"hold {name}") == f"hold {t['keys'][canonical]}", name
            assert wire(f"release {name}") == f"release {t['keys'][canonical]}", name


def test_media_keys_work_on_windows_and_mac_refuses_them(monkeypatch):
    media = ("playpause", "nexttrack", "prevtrack", "mediastop")
    assert table()["not_on_mac"] == sorted(media)
    as_brain_host(monkeypatch, "windows")
    for name in media:
        assert wire(f"press {name}") == f"press {name}"
        assert wire(f"hold {name}") == f"hold {name}"
        assert wire(f"release {name}") == f"release {name}"
    as_brain_host(monkeypatch, "macos")
    for name in media:
        for line in (f"press {name}", f"press shift+{name}", f"hold {name}", f"release {name}"):
            rejected = parse_line(line)
            assert not isinstance(rejected, Command), line
            assert "unknown key" in rejected.reason, line


def test_delete_means_one_key_on_each_side(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    # The word Delete on a Windows keyboard is the Del key: the gate judges
    # forward delete, and the client gets forwarddelete, never "delete".
    assert wire("press delete") == "press forwarddelete"
    assert wire("press del") == "press forwarddelete"
    assert wire("press shift+delete") == "press shift+forwarddelete"
    assert wire("press backspace") == "press backspace"
    assert wire("press bksp") == "press backspace"
    as_brain_host(monkeypatch, "macos")
    # On a Mac the key labelled delete is Backspace.
    assert wire("press cmd+delete") == "press cmd+backspace"
    assert wire("press del") == "press forwarddelete"


def test_plus_goes_as_the_equals_key():
    assert wire("press cmd++") == "press cmd+="
    assert wire("press ctrl+plus") == "press control+="
    assert wire("press cmd+=") == "press cmd+="


def test_no_line_sends_the_word_delete():
    for host_line in ("press delete", "press backspace", "press shift+bksp", "hold del", "release del"):
        assert not re.search(r"(^|[ +])delete($|\+)", wire(host_line)), host_line


def test_other_lines_go_as_written():
    for text in ('type "delete"', "click 4 6", "hold mouse left", "release all", "release mouse"):
        assert wire(text) == parse_line(text).raw


def test_the_question_names_the_key_the_client_presses(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    assert confirm_summary(parse_line("press shift+del"), "", set()) == "press shift+forwarddelete"


def _swift_tables() -> tuple[dict[str, int], dict[str, str]]:
    text = SWIFT.read_text(encoding="utf-8")

    def block(name):
        start = text.index(f"static let {name}")
        return text[text.index("[", start) : text.index("\n    ]", start)]

    unq = lambda s: s.encode().decode("unicode_escape") if "\\" in s else s  # noqa: E731
    codes = {unq(k): int(v) for k, v in re.findall(r'"((?:[^"\\]|\\.)*)":\s*(\d+)', block("codes"))}
    aliases = {unq(k): unq(v) for k, v in re.findall(r'"((?:[^"\\]|\\.)*)":\s*"((?:[^"\\]|\\.)*)"', block("aliases"))}
    return codes, aliases


def test_the_mac_client_reads_every_wire_name_as_the_same_key():
    """The macOS client keeps working: each wire name is a key or an alias in
    Keys.swift, with the Mac key code the brain's table has for it."""
    codes, aliases = _swift_tables()
    assert codes, "Keys.swift tables not found"
    t = table()
    not_on_mac = set(t["not_on_mac"])
    for canonical, wire_name in t["keys"].items():
        if canonical in not_on_mac:
            # macOS has no virtual key code for the media keys: the Mac
            # client must not know them, so its parser answers unknown key.
            assert canonical not in codes and aliases.get(wire_name, wire_name) not in codes, canonical
            continue
        name = aliases.get(wire_name, wire_name)
        assert name in codes, wire_name
        assert codes[name] == keys.KEY_CODES[canonical], (canonical, wire_name)


def test_a_windows_client_gets_the_canonical_line(monkeypatch):
    as_brain_host(monkeypatch, "windows")

    class Planner(FakeProvider):
        async def stream(self, *a, **kw):
            yield 'press del\npress ret\ndone "ok"\n'

    monkeypatch.setattr("heffy.server.session.get_provider", lambda *_: Planner())

    async def run():
        sent = []
        async with client(platform="windows") as (ws, s):
            await send(ws, "input.text.append", text="clear it")
            async with asyncio.timeout(5):
                while len(sent) < 3:
                    e = json.loads(await ws.recv())
                    if e["type"] == "computer.commands":
                        for c in e["data"]["cmds"]:
                            sent.append(c["line"])
                            await ack(ws, c)
                    elif e["type"] == "confirm.request":
                        await send(ws, "confirm.reply", confirm_id=e["data"]["confirm_id"], approved=True)
        return sent

    assert asyncio.run(run())[:2] == ["press forwarddelete", "press return"]
