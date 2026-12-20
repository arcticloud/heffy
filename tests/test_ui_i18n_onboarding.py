"""027-ru-onboarding: the Russian table for the first-run flow.

The first-run window (PageKind::Onboarding) talks in Russian through the
onboarding table: the window chrome, the welcome line, the voice step (the
voice test, the wake word rows, every wakeStepState text), the ready step
(the companions, the practice run, the final rows) and readyLine's sentence
templates. The brain turns and the consent strings belong to the other two
tasks and are not here.

`readyLine` is rewritten with LX.f templates, so a Node check runs the old
and the new code for the six mode/wake combinations and compares the
English output byte for byte.
"""

from __future__ import annotations

import json
import re

import pytest

from i18n_helpers import (
    APP_JS,
    chunks,
    js_text,
    merged,
    node_available,
    ru_files,
    run_node,
)

needs_node = pytest.mark.skipif(not node_available(), reason="needs node")

# Reference Russian from the task file, keyed exactly as the JSON block
# there (the values below are pasted verbatim from TASK-027-ru-onboarding).
REFERENCE: dict[str, str] = {
    "Brain": "Мозг",
    "Share and access": "Доступ",
    "Voice and mode": "Голос и режим",
    "Change this answer": "Изменить ответ",
    "Hi, I’m Heffy.": "Привет, я Heffy.",
    "Tell me what you need, and I’ll click and type in your apps for you.": "Скажите, что вам нужно, а нажимать кнопки и печатать в ваших приложениях буду я.",
    "All set. Try me now.": "Всё готово. Попробуйте меня.",
    "You are on the Demo model, a scripted example. It can open apps, but pick a real model before you ask me to do anything else.": "Сейчас выбрана демо-модель: она выполняет заготовленный сценарий. Приложения она открыть может, но для всего остального выберите настоящую модель.",
    "Say “{0}, open Notepad.” ": "Скажите: «{0}, открой Блокнот». ",
    "Hold {0} and say “open Notepad.” ": "Удерживайте {0} и скажите: «Открой Блокнот». ",
    "I open it, and Work in Notepad in the panel lets me act inside it.": "Я его открою, а кнопка «Работать в: Блокнот» в панели позволит мне действовать внутри него.",
    "I can open it for you. For other tasks, I’ll show what I would do.": "Я могу его открыть. Остальные задачи я буду только показывать.",
    "In {0}, say “{1}, scroll down.” Or hold {2} and tell me what to do there.": "В приложении {0} скажите: «{1}, прокрути вниз». Или удерживайте {2} и скажите, что мне там делать.",
    "In {0}, hold {1} and tell me what to do there.": "В приложении {0} удерживайте {1} и скажите, что мне там делать.",
    "Say “{0}, where is the search box?”": "Скажите: «{0}, где строка поиска?»",
    "Hold {0} and ask where something is.": "Удерживайте {0} и спросите, где что находится.",
    " I will point, and you click.": " Я покажу, а нажмёте вы.",
    "Say “{0}, open Notepad.” Or hold {1} and talk.": "Скажите: «{0}, открой Блокнот». Или удерживайте {1} и говорите.",
    "Hold {0} and talk, in any app.": "Удерживайте {0} и говорите в любом приложении.",
    "Detect automatically": "Определять автоматически",
    "English": "Английский",
    "Spanish": "Испанский",
    "French": "Французский",
    "German": "Немецкий",
    "Portuguese (Brazil)": "Португальский (Бразилия)",
    "Arabic": "Арабский",
    "Hindi": "Хинди",
    "Chinese": "Китайский",
    "Japanese": "Японский",
    "Korean": "Корейский",
    "Russian": "Русский",
}

# The screens' main sentences: every one of these is shown somewhere in the
# region and must have a Russian value in one of the tables (onboarding or
# common, through merged()). Keyed English -> Russian used by this task.
SCREEN_SENTENCES = {
    "All set. Try me now.": "Всё готово. Попробуйте меня.",
    "Try your voice": "Попробуйте голос",
    "Advanced": "Расширенные настройки",
    "Who flies next to your pointer? You can change it later in Settings.": "Кто летает рядом с указателем? Позже спутника можно сменить в Настройках.",
    "No companion": "Без спутника",
    "Press Esc twice to stop everything, any time.": "Дважды нажмите Esc, чтобы остановить всё, в любой момент.",
    "Open Heffy when I sign in": "Запускать Heffy при входе в Windows",
    "Also speak replies": "Также озвучивать ответы",
    "Remember my recent tasks": "Помнить мои недавние задачи",
    # These three come through merged() (common.json owns them already).
    "Set up later": "Настроить позже",
    "Back": "Назад",
    "Ready": "Готово",
}


def test_reference_keys_are_in_the_onboarding_table():
    table = ru_files()["onboarding"]
    for key, value in REFERENCE.items():
        assert table.get(key) == value, f"{key!r} -> {table.get(key)!r} (want {value!r})"


def test_every_reference_key_really_exists_in_app_js():
    """A key that matches nothing in app.js is dead (the shared test fails on it)."""
    js = js_text()
    files = ru_files()
    for key in files.get("onboarding", {}):
        for piece in chunks(key):
            assert piece in js, f"onboarding: {key!r}: {piece!r} is not in app.js"


def test_the_main_sentences_have_russian_values():
    got = merged()
    for key, value in SCREEN_SENTENCES.items():
        assert key in got, f"{key!r} has no Russian value in any table"
        assert got[key] == value, f"{key!r} -> {got[key]!r} (want {value!r})"


def test_ready_line_templates_are_lx_f_calls_in_app_js():
    js = js_text()
    for template in (
        "Say “{0}, open Notepad.” ",
        "Hold {0} and say “open Notepad.” ",
        "In {0}, say “{1}, scroll down.” Or hold {2} and tell me what to do there.",
        "In {0}, hold {1} and tell me what to do there.",
        "Say “{0}, where is the search box?”",
        "Hold {0} and ask where something is.",
        "Say “{0}, open Notepad.” Or hold {1} and talk.",
        "Hold {0} and talk, in any app.",
    ):
        assert f"LX.f('{template}'" in js, f"readyLine must build {template!r} through LX.f"
    for sentence in (
        "I open it, and Work in Notepad in the panel lets me act inside it.",
        "I can open it for you. For other tasks, I’ll show what I would do.",
        " I will point, and you click.",
    ):
        assert f"LX.tr('{sentence}')" in js, f"readyLine must build {sentence!r} through LX.tr"


def test_no_tu_and_the_consent_button_names_are_kept():
    files = ru_files()
    word = re.compile(r"(?<![А-Яа-яЁё])ты(?![А-Яа-яЁё])|(?<![А-Яа-яЁё])тебя(?![А-Яа-яЁё])")
    for stem, table in files.items():
        for key, value in table.items():
            assert not word.search(value), f"{stem}: {key!r} -> {value!r} uses ты/тебя"
    # The consent task owns the button names; once it lands, merged() must
    # still carry them under the glossary's names.
    merged_table = merged()
    if "Finish" in merged_table:
        assert merged_table["Finish"] == "Завершить"
    if "I understand" in merged_table:
        assert merged_table["I understand"] == "Я понимаю"


# ---------------------------------------------------------------------------
# readyLine keeps its English output (the six mode / wake combinations).


def _ready_line_sources() -> tuple[str, str]:
    """The new (LX.f) readyLine text from app.js and a plain-English twin.

    The plain twin is the function as it was before the translation rewrite,
    with every LX.f("...", a, b) collapsed back to string concatenation, so
    running both on the six combinations proves the English never changed.
    """
    js = APP_JS.read_text(encoding="utf-8")
    head = js.index("  function readyLine(s, talk) {") + len("  function readyLine(s, talk) {")
    tail = js.index("\n  }", head)
    body = js[head:tail]
    if "LX" not in body:
        raise AssertionError("readyLine no longer uses LX.f: test needs updating with it")
    return body


def _old_ready_line_body() -> str:
    """The base readyLine, the concatenation version, as a function body."""
    return """
    const name = s.wake_word || 'Heffy';
    const r = runsAs(s);
    const app = sharedApp(s);
    const ask = s.wake_on ? 'Say \\u201c' + name + ', open Notepad.\\u201d ' : 'Hold ' + talk + ' and say \\u201copen Notepad.\\u201d ';
    if (r.mode === 'launch') return ask + 'I open it, and Work in Notepad in the panel lets me act inside it.';
    if (r.mode === 'dry-run') return ask + 'I can open it for you. For other tasks, I\\u2019ll show what I would do.';
    if (r.mode === 'background') return 'In ' + app + ', ' + (s.wake_on ? 'say \\u201c' + name + ', scroll down.\\u201d Or hold ' + talk + ' and tell me what to do there.' : 'hold ' + talk + ' and tell me what to do there.');
    if (r.mode === 'guide') return (s.wake_on ? 'Say \\u201c' + name + ', where is the search box?\\u201d' : 'Hold ' + talk + ' and ask where something is.') + ' I will point, and you click.';
    return s.wake_on ? 'Say \\u201c' + name + ', open Notepad.\\u201d Or hold ' + talk + ' and talk.' : 'Hold ' + talk + ' and talk, in any app.';
"""


@needs_node
def test_ready_line_keeps_its_english_output(tmp_path):
    body = _ready_line_sources()
    runs_as = """
  function runsAs(s) {
    const m = s.mode || 'dry-run';
    if (m === 'background' && !sharedApp(s)) return { mode: 'launch', why: '' };
    if (m === 'drive' && !s.drive_consent) return { mode: 'dry-run', why: '' };
    return { mode: m, why: '' };
  }
  const sharedApp = (s) => (s.capture_mode === 'private' && String(s.private_app || '').trim()) || '';
"""
    lx_en = """
  const LX = { lang: 'en', missing: [],
    tr: (s) => s,
    f: (t, ...a) => String(t).replace(/\\{(\\d+)\\}/g, (m, i) => (a[+i] === undefined ? m : a[+i])),
    nodes: (t, slots) => String(t).split(/\\{([A-Za-z][\\w-]*)\\}/).map((p, i) => (i % 2 ? (slots || {})[p] : p)).filter((p) => p !== '' && p != null),
    raw: (s) => new String(s) };
"""
    js = (
        lx_en
        + runs_as
        + "  function readyLine(s, talk) {"
        + body
        + "\n  }\n"
        + "  function oldReadyLine(s, talk) {"
        + _old_ready_line_body()
        + "\n  }\n"
        + """
  const cases = [
    { mode: 'launch', wake_on: true }, { mode: 'launch', wake_on: false },
    { mode: 'drive', drive_consent: true, wake_on: true }, { mode: 'drive', drive_consent: true, wake_on: false },
    { mode: 'background', capture_mode: 'private', private_app: 'Notepad', wake_on: true },
    { mode: 'background', capture_mode: 'private', private_app: 'Notepad', wake_on: false },
    { mode: 'guide', wake_on: true }, { mode: 'guide', wake_on: false },
    { mode: 'dry-run', wake_on: true }, { mode: 'dry-run', wake_on: false },
  ];
  const assert = require('assert');
  for (const c of cases) {
    const s = Object.assign({ wake_word: 'Heffy', drive_consent: false, capture_mode: 'full', private_app: null }, c);
    const now = readyLine(s, 'Ctrl+Space');
    const was = oldReadyLine(s, 'Ctrl+Space');
    assert.strictEqual(now, was, c.mode + (c.wake_on ? '+wake' : '+keys') + ': ' + JSON.stringify({now, was}));
  }
  process.stdout.write('ok');
"""
    )
    assert run_node(js, tmp_path) == "ok"


@needs_node
def test_ready_line_russian_uses_the_reference_templates(tmp_path):
    """With the ru table loaded, readyLine speaks the reference Russian."""
    body = _ready_line_sources()
    table = ru_files()["onboarding"]
    runs_as = """
  function runsAs(s) {
    const m = s.mode || 'dry-run';
    if (m === 'background' && !sharedApp(s)) return { mode: 'launch', why: '' };
    if (m === 'drive' && !s.drive_consent) return { mode: 'dry-run', why: '' };
    return { mode: m, why: '' };
  }
  const sharedApp = (s) => (s.capture_mode === 'private' && String(s.private_app || '').trim()) || '';
"""
    js = (
        "const src = require('fs').readFileSync("
        + json.dumps(str(APP_JS.parent / "i18n.js"))
        + ", 'utf8');\n"
        "const makeI18n = new Function(src + '\\nreturn makeI18n;')();\n"
        "const LX = makeI18n("
        + json.dumps(table)
        + ", 'ru');\n"
        + runs_as
        + "  function readyLine(s, talk) {"
        + body
        + "\n  }\n"
        + """
  const assert = require('assert');
  const wake = { wake_word: 'Heffy', drive_consent: false, capture_mode: 'full', private_app: null };
  const notepad = Object.assign({}, wake, { mode: 'background', capture_mode: 'private', private_app: 'Notepad' });
  assert.strictEqual(readyLine(Object.assign({}, wake, { mode: 'launch', wake_on: true }), 'Ctrl+Space'),
    'Скажите: «Heffy, открой Блокнот». Я его открою, а кнопка «Работать в: Блокнот» в панели позволит мне действовать внутри него.');
  assert.strictEqual(readyLine(Object.assign({}, wake, { mode: 'launch', wake_on: false }), 'Ctrl+Space'),
    'Удерживайте Ctrl+Space и скажите: «Открой Блокнот». Я его открою, а кнопка «Работать в: Блокнот» в панели позволит мне действовать внутри него.');
  assert.strictEqual(readyLine(Object.assign({}, wake, { mode: 'guide', wake_on: true }), 'Ctrl+Space'),
    'Скажите: «Heffy, где строка поиска?» Я покажу, а нажмёте вы.');
  assert.strictEqual(readyLine(Object.assign({}, notepad, { wake_on: false }), 'Ctrl+Space'),
    'В приложении Notepad удерживайте Ctrl+Space и скажите, что мне там делать.');
  process.stdout.write('ok');
"""
    )
    assert run_node(js, tmp_path) == "ok"
