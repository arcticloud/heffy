"""027-i18n-core: the language layer, the Russian tables and their guard rails."""

from __future__ import annotations

import json
import re

import pytest

from i18n_helpers import (
    chunks,
    holes,
    js_text,
    load_layer_js,
    merged,
    node_available,
    ru_files,
    run_node,
)

needs_node = pytest.mark.skipif(not node_available(), reason="needs node")


def _node(js: str, tmp_path) -> str:
    src = load_layer_js()
    prelude = (
        "const assert = require('assert');\n"
        "const src = " + json.dumps(src) + ";\n"
        "const makeI18n = new Function(src + '\\nreturn makeI18n;')();\n"
    )
    return run_node(prelude + js, tmp_path)


@needs_node
def test_en_never_translates(tmp_path):
    out = _node(
        """
const l = makeI18n({"Back": "Назад"}, "en");
assert.strictEqual(l.tr("Back"), "Back");
assert.deepStrictEqual(l.missing, []);
assert.strictEqual(l.f("Connected: {0}", "x"), "Connected: x");
assert.deepStrictEqual(l.nodes("A {x} B", { x: "Z" }), ["A ", "Z", " B"]);
process.stdout.write("ok");
""",
        tmp_path,
    )
    assert out == "ok"


@needs_node
def test_ru_translates_and_falls_back_safely(tmp_path):
    out = _node(
        """
const l = makeI18n({"Back": "Назад"}, "ru");
assert.strictEqual(l.tr("Back"), "Назад");
assert.strictEqual(l.tr("Unknown sentence"), "Unknown sentence");
assert.deepStrictEqual(l.missing, ["Unknown sentence"]);
const cyr = "Привет, мир";
assert.strictEqual(l.tr(cyr), cyr);
assert.strictEqual(l.tr(""), "");
assert.strictEqual(l.tr(null), null);
assert.strictEqual(l.tr(undefined), undefined);
assert.strictEqual(l.tr(5), 5);
const obj = { a: 1 };
assert.strictEqual(l.tr(obj), obj);
assert.deepStrictEqual(l.missing, ["Unknown sentence"]);
assert.strictEqual(l.tr("constructor"), "constructor");
assert.strictEqual(l.tr("__proto__"), "__proto__");
process.stdout.write("ok");
""",
        tmp_path,
    )
    assert out == "ok"


@needs_node
def test_patterns_need_enough_fixed_text_and_the_most_specific_wins(tmp_path):
    out = _node(
        """
const l = makeI18n({
  "Heffy connected to {0}": "Heffy подключён к {0}",
  "{0} sent {1} to the server": "{1} отправлено: {0}",
  "Hi {0}": "Привет, {0}",
  "Connected: {0}": "Подключено: {0}",
}, "ru");
assert.strictEqual(l.tr("Heffy connected to gpt-6"), "Heffy подключён к gpt-6");
assert.strictEqual(l.tr("Anna sent Hello to the server"), "Hello отправлено: Anna");
assert.strictEqual(l.tr("Hi Anna"), "Hi Anna");
assert.strictEqual(l.tr("Connected: x"), "Connected: x");
assert.strictEqual(l.f("Connected: {0}", "x"), "Подключено: x");
const long = "Heffy connected to " + "x".repeat(382);
assert.strictEqual(long.length, 401);
assert.strictEqual(l.tr(long), long);
const s = makeI18n({
  "Heffy cannot connect to {0}": "A {0}",
  "Heffy cannot connect to {0} because {1}": "B {0} {1}",
}, "ru");
assert.strictEqual(s.tr("Heffy cannot connect to the server because it is off"), "B the server it is off");
assert.strictEqual(s.tr("Heffy cannot connect to gpt"), "A gpt");
process.stdout.write("ok");
""",
        tmp_path,
    )
    assert out == "ok"


@needs_node
def test_f_fills_the_translated_template_and_keeps_dollars_literal(tmp_path):
    out = _node(
        """
const table = {
  "Connected: {0}": "Подключено: {0}",
  "A {0} B {1}": "{1} и {0}",
  "Only {0}": "Только {0}",
};
const l = makeI18n(table, "ru");
const e = makeI18n(table, "en");
assert.strictEqual(l.f("A {0} B {1}", "x", "y"), "y и x");
assert.strictEqual(l.f("A {0} B {1}", "x"), "{1} и x");
assert.strictEqual(l.f("Only {0}", "x", "extra", "more"), "Только x");
assert.strictEqual(e.f("A {0} B {1}", "x", "y"), "A x B y");
assert.strictEqual(l.f("Connected: {0}", "$&x"), "Подключено: $&x");
process.stdout.write("ok");
""",
        tmp_path,
    )
    assert out == "ok"


@needs_node
def test_nodes_keep_slots_and_follow_the_russian_order(tmp_path):
    out = _node(
        """
const table = {
  "A {x} B": "Б {x} А",
  "X {x} Y": "{x} после Y",
};
const obj = { node: 1 };
const en = makeI18n(table, "en");
const ru = makeI18n(table, "ru");
assert.deepStrictEqual(en.nodes("A {x} B", { x: obj }), ["A ", obj, " B"]);
assert.deepStrictEqual(ru.nodes("A {x} B", { x: obj }), ["Б ", obj, " А"]);
assert.deepStrictEqual(ru.nodes("X {x} Y", { x: obj }), [obj, " после Y"]);
assert.deepStrictEqual(ru.nodes("A {x} B", {}), ["Б ", " А"]);
assert.deepStrictEqual(ru.nodes("A {x} B"), ["Б ", " А"]);
assert.deepStrictEqual(en.nodes("A {x} B", {}), ["A ", " B"]);
process.stdout.write("ok");
""",
        tmp_path,
    )
    assert out == "ok"


@needs_node
def test_raw_strings_and_odd_tables_never_throw(tmp_path):
    out = _node(
        """
const l = makeI18n({"Back": "Назад"}, "ru");
const raw = l.raw("English");
const t = l.tr(raw);
assert.strictEqual(typeof t, "object");
assert.ok(t instanceof String);
assert.strictEqual(String(t), "English");
assert.strictEqual(t, raw);
assert.deepStrictEqual(l.missing, []);
const odd = [
  null,
  undefined,
  5,
  "text",
  [],
  ["x"],
  { "a": 1, "": "x", "b": "", "c": null, "d": [], "e": {} },
  { "Back": "Назад" },
];
for (const table of odd) {
  const m = makeI18n(table, "ru");
  assert.strictEqual(typeof m.tr("Back"), "string");
  m.f("Connected: {0}", "x");
  m.nodes("A {x} B", {});
}
assert.strictEqual(makeI18n({"a": 1, "": "x", "b": ""}, "ru").tr("Back"), "Back");
process.stdout.write("ok");
""",
        tmp_path,
    )
    assert out == "ok"


EXPECTED_FILES = {
    "common",
    "onboarding",
    "brain",
    "consent",
    "notices",
    "panel",
    "messages",
    "settings",
    "models",
    "voice",
}


def test_the_table_files_are_flat_objects_of_non_empty_strings():
    files = ru_files()
    assert set(files) == EXPECTED_FILES
    for stem, table in files.items():
        assert isinstance(table, dict), stem
        for k, v in table.items():
            assert isinstance(k, str) and k, (stem, k)
            assert isinstance(v, str) and v, (stem, k, v)


def test_no_key_is_in_two_files_and_both_sides_have_the_same_holes():
    files = ru_files()
    seen: dict[str, str] = {}
    for stem, table in files.items():
        for k, v in table.items():
            assert k not in seen, f"{k!r} is in {seen[k]} and {stem}"
            seen[k] = stem
            assert set(holes(k)) == set(holes(v)), f"{stem}: {k!r} -> {v!r}"
    assert sum(len(t) for t in files.values()) == len(merged())


def test_values_have_no_dashes_or_braces_and_latin_values_keep_the_key():
    cyr = re.compile(r"[\u0400-\u04FF]")
    for stem, table in ru_files().items():
        for k, v in table.items():
            assert "—" not in v and "–" not in v and "{{" not in v, (stem, k, v)
            if not cyr.search(v):
                assert v == k, f"{stem}: a value with no Cyrillic letter must equal its key: {k!r} -> {v!r}"


def test_no_stale_keys_in_the_checked_files():
    js = js_text()
    files = ru_files()
    for stem in ("common", "onboarding", "brain", "consent", "panel", "settings"):
        for key in files.get(stem, {}):
            for piece in chunks(key):
                assert piece in js, f"{stem}: {key!r}: {piece!r} is not in app.js"


def test_app_js_keeps_the_alias_and_the_four_sinks():
    js = js_text()
    assert "const LX = typeof I18N !== 'undefined' ? I18N :" in js
    assert "const TRANSLATED_ATTRS = new Set(['title', 'aria-label', 'placeholder', 'alt']);" in js
    assert "else if (k === 'text') el.textContent = LX.tr(v);" in js
    assert "else el.setAttribute(k, v === true ? '' : TRANSLATED_ATTRS.has(k) ? LX.tr(v) : v);" in js
    assert (
        "el.append(k instanceof Node ? k : document.createTextNode(typeof k === 'string' ? LX.tr(k) : String(k)));"
        in js
    )
    assert "const setText = (el, t) => { const s = LX.tr(t); if (el.textContent !== s) el.textContent = s; };" in js
    assert "{{" not in load_layer_js()
