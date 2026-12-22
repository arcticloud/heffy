"""027-ru-notices: Russian for every panel notice sentence and button label.

`NOTICE_TABLE` in `ui/app.js` is pinned by other tests and stays English: the
panel passes each finished sentence and link label through the translation
layer, so `ui/i18n/ru/notices.json` is all the notices need. These tests check
that every notice key has a Russian value (common.json counts), that sentence
values keep their holes and final stop, that no dead key sits in the notices
file, and run the real `noticeView` and language layer together in Node on
the real table.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

import pytest

from i18n_helpers import (
    holes,
    load_layer_js,
    merged,
    node_available,
    notice_keys,
    ru_files,
    run_node,
)
from test_notice_table import SAMPLES as NOTICE_SAMPLES

ROOT = Path(__file__).resolve().parents[1]
APP_JS = ROOT / "clients" / "windows-app" / "ui" / "app.js"

needs_node = pytest.mark.skipif(not node_available(), reason="needs node")

BLOCK_HEAD = "  // Every notice the panel shows goes through this table"
BLOCK_TAIL = (
    "\n  /* 026-B1-messages end */\n\n  // ---------------------------------------------------------------- Panel"
)

NOTICE_SUFFIX = """
function rowIndex(raw) {
  const n = String(raw == null ? '' : raw);
  for (let i = 0; i < NOTICE_TABLE.length; i++) {
    if (n.match(new RegExp(NOTICE_TABLE[i].re))) return i;
  }
  return -1;
}
return { noticeView: noticeView, rowIndex: rowIndex, rows: NOTICE_TABLE.length };
"""


def notice_block() -> str:
    """The NOTICE_TABLE block, extracted the way tests/test_notice_table.py does."""
    js = APP_JS.read_text(encoding="utf-8")
    start = js.index(BLOCK_HEAD)
    end = js.index(BLOCK_TAIL, start)
    return js[start : end + len(BLOCK_TAIL) - len("\n  /* 026-B1-messages end */")]


def _run_notices(raws: list[str]) -> dict:
    """Run the real noticeView and the i18n layer together in Node."""
    files = ru_files()
    table: dict[str, str] = {}
    for stem in ("common", "onboarding", "brain", "consent", "notices", "panel", "messages", "settings"):
        table.update(files.get(stem, {}))
    code = (
        "const blockCode = " + json.dumps(notice_block()) + ";\n"
        "const layerSrc = " + json.dumps(load_layer_js()) + ";\n"
        "const table = " + json.dumps(table, ensure_ascii=False) + ";\n"
        "const spec = " + json.dumps({"raws": raws}, ensure_ascii=False) + ";\n"
        "const send = (m) => {};\n"
        "const openUrl = (u) => {};\n"
        "const api = new Function('send', 'openUrl', blockCode + '\\n' + "
        + json.dumps(NOTICE_SUFFIX)
        + ")(send, openUrl);\n"
        "const makeI18n = new Function(layerSrc + '\\nreturn makeI18n;')();\n"
        "const l = makeI18n(table, 'ru');\n"
        "const out = spec.raws.map((raw) => {\n"
        "  const nv = api.noticeView(raw);\n"
        "  return { raw: raw, row: api.rowIndex(raw), hide: nv.hide, en: nv.text, enLabel: nv.label,\n"
        "           ru: l.tr(nv.text), ruLabel: nv.label ? l.tr(nv.label) : '' };\n"
        "});\n"
        "process.stdout.write(JSON.stringify({ rows: api.rows, out: out, missing: l.missing }));\n"
    )
    return json.loads(run_node(code))


def test_every_notice_has_a_russian_sentence_and_label():
    table = merged()
    keys = notice_keys()
    missing = sorted(k for k in keys if not isinstance(table.get(k), str) or not table[k].strip())
    assert not missing, f"missing notice translations ({len(missing)}):\n" + "\n".join(missing)


def test_notice_values_keep_their_holes_and_end_in_a_stop():
    notices = ru_files()["notices"]
    assert notices, "notices.json is empty"
    for key, value in notices.items():
        if key.endswith((".", "!", "?")):
            assert value.endswith((".", "!", "?", "»")) or re.search(r"\{\d+\}$", value), (key, value)
            assert value[-1] in {key[-1], "»"} or re.search(r"\{\d+\}$", value), (key, value)
        assert holes(value) == holes(key), (key, value)
    for key in (
        "Heffy needs a {0} key to use this model.",
        "Heffy cannot think right now: {0}.",
        "The key for {1} is not saved, so Heffy turns your voice into text on this PC now.",
        "{0} cannot be the talk shortcut: {1}.",
        "Heffy stopped because it heard “stop” after its name{0}.",
    ):
        assert key in notices, key
        assert holes(notices[key]) == holes(key), key


def test_no_dead_notice_keys():
    notices = ru_files()["notices"]
    live = notice_keys()
    dead = sorted(set(notices) - live)
    assert not dead, f"keys in notices.json that are not notice rows: {dead}"


@needs_node
def test_notice_view_and_layer_speak_russian():
    got = _run_notices(
        [
            "Heffy has no OpenAI key yet.",
            "Heffy has no Fireworks key yet.",
            "Heffy can\u2019t think right now: Key not accepted",
            "Copied",
        ]
    )
    by_raw = {item["raw"]: item for item in got["out"]}
    openai = by_raw["Heffy has no OpenAI key yet."]
    assert openai["en"] == "Heffy needs an OpenAI key to use this model.", openai
    assert openai["ru"] == "Чтобы пользоваться этой моделью, Heffy нужен ключ OpenAI.", openai
    assert openai["ruLabel"] == "Добавить ключ OpenAI", openai
    fireworks = by_raw["Heffy has no Fireworks key yet."]
    assert fireworks["en"] == "Heffy needs a Fireworks key to use this model.", fireworks
    assert fireworks["ru"] == "Чтобы пользоваться этой моделью, Heffy нужен ключ Fireworks.", fireworks
    assert fireworks["ruLabel"] == "Добавить ключ", fireworks
    cant = by_raw["Heffy can\u2019t think right now: Key not accepted"]
    assert cant["en"] == "Heffy cannot think right now: Key not accepted.", cant
    assert cant["ru"] == "Сейчас Heffy не может думать: Key not accepted.", cant
    assert cant["ruLabel"] == "Настроить модель", cant
    copied = by_raw["Copied"]
    assert copied["en"] == "Answer copied to the clipboard.", copied
    assert copied["ru"] == "Ответ скопирован в буфер обмена.", copied


@needs_node
def test_print_forty_notice_rows():
    raws = [raw for raw, _ in NOTICE_SAMPLES]
    got = _run_notices(raws)
    seen: set[int] = set()
    lines: list[str] = []
    for item in got["out"]:
        if item["hide"] or item["row"] < 0 or item["row"] in seen:
            continue
        seen.add(item["row"])
        label = f"  [{item['enLabel']} -> {item['ruLabel']}]" if item["enLabel"] else ""
        lines.append(f"{item['row']:3} {item['en']}{label}\n    {item['ru']}")
        if len(seen) == 40:
            break
    print("\n40 notice rows (English -> Russian):")
    for line in lines:
        print(line)
