"""027-ru-panel: the Russian table for the panel window and the update cards.

The panel is the small window people see all day: the status line and its
pill words, the "I can't think" card, the ask field, the answer card, Recent,
the Live chip, the update cards and the Updates group in Settings. These
tests pin the Russian table (`ui/i18n/ru/panel.json`), prove the English path
still renders byte for byte the same text through the panel's real code, and
check the Russian path through the same code with the real language layer.

The reference entries come from the task file and are asserted verbatim.
The Node tests (skipped without node) run `app.js` in a fake DOM, the same
trick as tests/test_notice_table.py's RENDER_DRIVER, feeding the panel a
view without changes, a view per `cant_think` fix, an update in each phase
(including a declined one, the folded line and an error), the first-check
notice and both answer cards, and comparing the visible text with the base
strings stored below. A second render with `ui/i18n.js` and the merged table
as the Russian page checks the translated results and that none of the
panel's own English strings is left in `I18N.missing`.
"""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path

import pytest

from i18n_helpers import js_text, merged, node_available, ru_files

needs_node = pytest.mark.skipif(not node_available(), reason="needs node")

ROOT = Path(__file__).resolve().parents[1]
APP_JS = ROOT / "clients" / "windows-app" / "ui" / "app.js"
UI_DIR = ROOT / "clients" / "windows-app" / "ui"

# The reference Russian the task file pins, verbatim.
REFERENCE: dict[str, str] = {
    "Keep Heffy up to date?": "Следить за обновлениями?",
    "Heffy can check GitHub once a day for a new version and download it. Nothing is checked until you say yes. An update installs when you quit Heffy, after Windows asks you. GitHub only sees your internet address, never what you say or do in Heffy.": "Раз в сутки Heffy может заглядывать на GitHub, искать новую версию и скачивать её. Пока вы не согласитесь, ничего не проверяется. Обновление устанавливается, когда вы закрываете Heffy, и только после запроса Windows. GitHub видит лишь ваш интернет-адрес, но не то, что вы говорите и делаете в Heffy.",
    "Turn on": "Включить",
    "Updates": "Обновления",
    "It installs when you quit Heffy. If you want it now, press Restart. Windows asks for permission first, and your settings stay as they are.": "Обновление установится, когда вы закроете Heffy. Если нужно сейчас, нажмите «Перезапустить». Windows сначала спросит разрешения, а ваши настройки сохранятся.",
    "Restart": "Перезапустить",
    "Update ready": "Обновление готово",
    "Restart now": "Перезапустить сейчас",
    "Update did not finish": "Обновление не завершилось",
    "Update failed": "Не удалось обновить",
    "Update not installed": "Обновление не установлено",
    "The update was not installed": "Обновление не было установлено",
    "Windows asked for permission last time and did not get it, so Heffy waits until you press Restart.": "В прошлый раз Windows спросила разрешения, но не получила его, поэтому Heffy ждёт, пока вы нажмёте «Перезапустить».",
    "A new Heffy is out": "Вышла новая версия Heffy",
    "Heffy could not finish the update.": "Завершить обновление не удалось.",
    "Waiting for you": "Жду вашего ответа",
    "Heffy can’t think right now.": "Сейчас Heffy не может думать.",
    "Answer from the AI model": "Ответ ИИ-модели",
    "Written by the AI model, not by Heffy": "Написано ИИ-моделью, а не Heffy",
    "Heffy wrote this on this PC. No AI model was asked.": "Это написал сам Heffy на этом компьютере, ИИ-модель не спрашивали.",
    "Copied": "Скопировано",
    "Dismiss": "Скрыть",
}

# The strings this region really shows: the "I can't think" card, the pill
# words the page itself writes (the words in common.json count there), the
# ask field, the answer card, Recent, the Live chip and its sentences, the
# outcome line, the time units, the update cards and the Updates group rows.
# Built from the region's code (UpdateCard, Panel, UpdatesGroup, lastChecked,
# liveState, duration, ago, the step times and the outcome strings).
MAIN = [
    # the "I can't think" card (problem painter)
    "Heffy can’t think right now.",
    "Heffy can’t open its data folder.",
    "Heffy could not write to its data folder. ",
    "Press Repair access to give yourself access again. Windows will ask for permission once.",
    "Heffy is starting on this PC.",
    "Heffy is not running.",
    "Not verified: Heffy did not start this program.",
    "Repair access",
    "Connect a model",
    "Pick another model",
    "Open Settings",
    "Retry",
    "Your request is saved.",
    "Settings and History still work.",
    # the pill and status words
    "Ready",
    "Not connected",
    "Starting",
    "Port busy",
    "Not running",
    "Stopped",
    "Waiting for you",
    "Thinking",
    "Working",
    "Listening",
    "Testing the name",
    "Listening to you",
    "Listening for “{0}”",
    "Microphone on: listening while you hold the talk key.",
    "Microphone on: listening for “{0}”, nothing is kept.",
    "Microphone on: {0}",
    "{0}. Microphone on: listening for “{1}”, nothing is kept.",
    "{0}. Microphone on: {1}",
    "heard the name, listening to the request.",
    "listening for “{0}”",
    # the ask field
    "Ask Heffy to do something",
    "Ask Heffy",
    "Talk",
    "Talk: hold {0}",
    "Hold to talk from any app. Instant commands need no model: {0}.",
    "Heard",
    # the answer card
    "From Heffy",
    "Answer from the AI model",
    "Written by the AI model, not by Heffy",
    "Heffy wrote this on this PC. No AI model was asked.",
    "Copied",
    "Dismiss",
    "Insert",
    "Types the answer into the field you were in, through the safety checks, in the current mode.",
    "Copy",
    # Recent, the task line, the Live chip, the foot
    "Open History",
    "Quit Heffy",
    "History",
    "Did not finish",
    "Stop task",
    "Stop",
    "Live mode",
    "Live is on: talk while it watches and acts. Click to stop.",
    "Live: talk while it watches and acts",
    # the liveState() sentences
    "Live talk needs a model.",
    "Live talk needs a {0} key.",
    "Live talk needs an {0} key.",
    "Add {0} key",
    "Live talk is ready.",
    # the Dry-run outcome line and its reasons
    "Do it for real",
    "Lets me act inside {0} while you keep working. Settings → General changes it.",
    "Switches to Do it and does it on your screen",
    "To do it for real, I need one app to work in.",
    "Pick the app",
    "The Demo model only shows. Pick a real model to do it for real.",
    "Change model",
    # the time units
    "{0} s",
    "{0} min",
    "{0} h",
    "{0} m",
    "in {0} s",
    "{0} MB",
    # the update cards
    "Keep Heffy up to date?",
    "Heffy can check GitHub once a day for a new version and download it. Nothing is checked until you say yes. An update installs when you quit Heffy, after Windows asks you. GitHub only sees your internet address, never what you say or do in Heffy.",
    "No thanks",
    "Turn on",
    "Updates",
    "It installs when you quit Heffy. If you want it now, press Restart. Windows asks for permission first, and your settings stay as they are.",
    "Later",
    "Restart",
    "Update ready",
    "Restart now",
    "Update did not finish",
    "Update failed",
    "Update not installed",
    "The update was not installed",
    "Heffy {0} is ready to install",
    "Heffy {0} installs when you press Restart.",
    "Heffy {0} installs when you quit.",
    "Heffy {0} is downloaded and checked. It installs when you press Restart.",
    "Heffy {0} is downloaded and checked. It installs when you quit Heffy.",
    "Installing Heffy {0}.",
    "Downloading Heffy {0} ({1}). You can keep working.",
    "Checking GitHub for a new version…",
    "Checking the downloaded update again…",
    "Heffy has not checked for updates yet.",
    "Last checked {0} at {1}.",
    "Last checked on {0}.",
    "Windows asked for permission last time and did not get it, so Heffy waits until you press Restart.",
    "A new Heffy is out",
    "Heffy could not finish the update.",
    "Retry",
    "Check again",
    # the Updates group (Settings > System > Updates)
    "Check now",
    "Checking…",
    "What’s new",
    "Last update result",
    "Repair installation",
    "Update automatically",
    "Once a day Heffy downloads a new version from GitHub. It installs only when you quit Heffy or press Restart.",
    "Automatic updates stay off until you answer Heffy’s notice in the panel or turn them on here.",
    "Releases",
    "Every version with its notes and SHA256SUMS.",
    "Heffy is running as administrator, so it does not check for or install updates. Start Heffy normally to update it.",
    "This copy was not installed with the Heffy installer, so it cannot update itself. Check now still tells you when a new version is out.",
    "Heffy installs an update only when it is signed with Heffy’s own key and every byte matches what that key signed.",
    "Open releases",
]


def test_reference_entries_are_verbatim():
    table = ru_files()["panel"]
    for key, value in REFERENCE.items():
        assert table.get(key) == value, f"panel.json must pin {key!r} verbatim"


def test_reference_covers_no_key_from_common():
    common = ru_files()["common"]
    for key in REFERENCE:
        assert key not in common, f"{key!r} belongs to common.json, not panel.json"


def test_main_strings_have_a_russian_value():
    table = merged()
    missing = [s for s in MAIN if table.get(s) in (None, s)]
    assert not missing, f"no Russian for: {missing}"


def test_main_keys_live_in_the_panel_region_of_app_js():
    js = js_text()
    for key in MAIN:
        if key in ru_files()["common"]:
            continue
        for piece in _chunks_local(key):
            assert piece in js, f"{key!r}: {piece!r} is not in app.js"


def test_every_key_holds_press_restart_names_the_button():
    table = ru_files()["panel"]
    for key, value in table.items():
        if "press Restart" in key:
            assert "«Перезапустить»" in value, f"{key!r} must name «Перезапустить»"


def test_restart_stays_an_imperative_and_windows_is_kept():
    table = ru_files()["panel"]
    assert table["Restart"] == "Перезапустить"
    assert table["Restart now"] == "Перезапустить сейчас"
    # Every update sentence that names Windows says Windows in Russian too.
    for key in MAIN:
        if "Windows" in key:
            assert "Windows" in table.get(key, ""), f"{key!r} must keep Windows"


def test_pill_words_are_not_duplicated_from_common():
    # The generic words live in common.json; only the panel's own words here.
    common = ru_files()["common"]
    for word in ("Ready", "Listening", "Working", "Stopped", "Not connected", "Not running", "Today", "Yesterday"):
        assert word in common, f"{word!r} should be in common.json"
        assert word not in ru_files()["panel"], f"{word!r} is common.json's"


def test_english_path_is_untouched():
    got = _run_panel([view for _, view in BASE_VIEWS])
    results = got["results"]
    assert len(results) == len(BASE_VIEWS)
    for (name, _), result in zip(BASE_VIEWS, results):
        expected = BASE_SNAPSHOTS[name]
        assert result == expected, (
            f"English panel text changed for {name!r}:\n"
            f"expected: {json.dumps(expected, ensure_ascii=False)}\n"
            f"got:      {json.dumps(result, ensure_ascii=False)}"
        )


def test_direct_sinks_and_assembled_sentences_are_wrapped():
    js = js_text()
    for needle in (
        "statusText.title = LX.tr(full);",
        "statusText.setAttribute('aria-label', LX.tr(full));",
        "live.title = v.live_on ? LX.tr('Live is on: talk while it watches and acts. Click to stop.') : LX.tr('Live: talk while it watches and acts');",
        "mic.setAttribute('aria-label', v.listening ? LX.tr('Listening') : LX.f('Talk: hold {0}', talk));",
        "answerHead.title = v.answer_local ? LX.tr('Heffy wrote this on this PC. No AI model was asked.') : LX.tr('Written by the AI model, not by Heffy');",
        "workBtn.title = o && o.button ? LX.f('Lets me act inside {0} while you keep working. Settings → General changes it.', o.name) : '';",
        "realBtn.title = LX.tr('Switches to Do it and does it on your screen');",
        "setText(outWhy, LX.tr(why[0]) + ' ');",
    ):
        assert needle in js, f"missing translation wrapper: {needle!r}"


@needs_node
def test_russian_path_shows_russian_and_leaves_no_panel_string_missing():
    ru = merged()
    views = [
        {"label": "Ready", "buddy": "idle"},
        {
            "label": "Thinking",
            "buddy": "thinking",
            "task": {
                "id": "t1",
                "title": "Проверить погоду",
                "status": "running",
                "step": "Смотрю прогноз",
                "started_at": 0,
            },
        },
        {"listening": True, "mic_level": 0.5},
        {
            "brain": {"state": "failed", "detail": None},
            "cant_think": {
                "fix": "connect",
                "saved": False,
                "line": "Heffy can’t think right now: another program is using the port Heffy needs.",
            },
        },
        {"answer": "Готово.\n\nВторой абзац.", "answer_local": False},
        {"answer": "Готово: 2 дела.", "answer_local": True},
        {"update": {"phase": "idle", "notice": True}},
        {"update": {"phase": "ready", "version": "0.2.7", "declined": True}},
        {"update": {"phase": "ready", "version": "0.2.7", "declined": True}, "click": "Позже"},
        {
            "update": {
                "phase": "idle",
                "error": True,
                "message": "Heffy could not finish the update.",
                "action": "retry",
            }
        },
        {"update": {"phase": "downloading", "version": "0.2.7", "size": 20971520, "progress": 0.4}},
        {"settings": {"live_provider": "gemini-live:gemini-live-1"}, "keys": [{"env": "GEMINI_API_KEY", "set": True}]},
        {
            "live_on": True,
            "settings": {"live_provider": "gemini-live:gemini-live-1"},
            "keys": [{"env": "GEMINI_API_KEY", "set": True}],
        },
        {
            "brain": {"state": "failed", "detail": None},
            "cant_think": {
                "fix": "brain",
                "saved": False,
                "line": "Heffy can’t think right now: the model is not set up yet.",
            },
        },
    ]
    got = _run_panel(views, lang="ru", table=ru)
    results = got["results"]
    flat = [set(r["texts"]) | set(r["titles"]) for r in results]
    assert "Готово" in flat[0]
    assert "Думаю" in flat[1]
    assert "Слушаю" in flat[2]
    assert "Сейчас Heffy не может думать." in flat[3]
    assert "Подключить модель" in flat[3]
    assert "Ответ ИИ-модели" in flat[4]
    assert "Вставить" in flat[4]
    assert "От Heffy" in flat[5]
    assert "Вставить" not in flat[5]
    assert "Следить за обновлениями?" in flat[6]
    assert "Включить" in flat[6] and "Не надо" in flat[6]
    assert "Обновление готово" in flat[7]
    assert (
        "В прошлый раз Windows спросила разрешения, но не получила его, поэтому Heffy ждёт, пока вы нажмёте «Перезапустить»."
        in flat[7]
    )
    assert "Heffy 0.2.7 установится, когда вы нажмёте «Перезапустить»." in flat[8]
    assert "Перезапустить сейчас" in flat[8]
    assert "Обновление не завершилось" in flat[9] and "Повторить" in flat[9]
    assert "Завершить обновление не удалось." in flat[9]
    assert "Режим Live" in flat[11] and "Live" in flat[11]
    assert "Live включён: говорите, пока он смотрит и действует. Нажмите, чтобы остановить." in flat[12]
    assert "Открыть настройки" in flat[13] and "Выбрать другую модель" in flat[13]
    # Nothing this region shows in English may be listed as missing.
    missing = set(got.get("missing") or [])
    own = set(MAIN) | set(REFERENCE)
    leaked = sorted(s for s in own if s in missing and s not in ru_files()["common"])
    assert not leaked, f"panel strings left untranslated: {leaked}"


# The English path: the panel's real code in Node, with the fake DOM of
# tests/test_notice_table.py's RENDER_DRIVER (a small copy, kept in sync by
# hand), rendering the same views as the base version did and comparing the
# visible text with the strings stored below. The driver runs app.js with no
# I18N layer (the LX fallback keeps every text English), exactly like the
# shared Node tests load it. With `spec.lang = 'ru'` it also loads ui/i18n.js
# and the table as the Russian page.
PANEL_DRIVER = r"""
const fs = require('fs');
const code = fs.readFileSync(process.argv[2], 'utf8');
const spec = JSON.parse(fs.readFileSync(process.argv[3], 'utf8'));
const layer = process.argv[4] ? fs.readFileSync(process.argv[4], 'utf8') : '';

class FakeNode {}
class FakeText extends FakeNode {
  constructor(t) { super(); this._t = String(t); }
  get textContent() { return this._t; }
  set textContent(v) { this._t = String(v); }
}
class ClassList {
  constructor() { this.set = new Set(); }
  add(...c) { for (const x of c) this.set.add(x); }
  remove(...c) { for (const x of c) this.set.delete(x); }
  toggle(c, force) {
    const on = force === undefined ? !this.set.has(c) : !!force;
    if (on) this.set.add(c); else this.set.delete(c);
    return on;
  }
  contains(c) { return this.set.has(c); }
  toString() { return [...this.set].join(' '); }
}
class FakeEl extends FakeNode {
  constructor(tag) {
    super();
    this.tagName = String(tag).toLowerCase();
    this.children = [];
    this.parentNode = null;
    this.classList = new ClassList();
    this.style = { setProperty() {} };
    this.dataset = {};
    this.attrs = {};
    this.listeners = {};
    this._text = '';
    this._html = '';
    this.disabled = false;
    this.value = '';
    this.title = '';
    this.id = '';
    this.isConnected = true;
    this.scrollTop = 0;
    this.scrollHeight = 0;
  }
  get className() { return this.classList.toString(); }
  set className(v) { this.classList.set = new Set(String(v || '').split(/\s+/).filter(Boolean)); }
  get textContent() {
    return this.children.length ? this.children.map((c) => c.textContent).join('') : this._text;
  }
  set textContent(v) { this._text = String(v == null ? '' : v); this.children = []; }
  get innerHTML() { return this._html; }
  set innerHTML(v) {
    this._html = String(v);
    this.children = [];
    const re = /<([a-zA-Z0-9]+)([^>]*)>/g;
    let m;
    while ((m = re.exec(this._html))) {
      const el = new FakeEl(m[1]);
      const cm = /class="([^"]*)"/.exec(m[2]);
      if (cm) el.className = cm[1];
      this.children.push(el);
    }
  }
  append(...kids) {
    for (const k of kids) {
      if (k == null) continue;
      const node = k instanceof FakeNode ? k : new FakeText(k);
      node.parentNode = this;
      this.children.push(node);
    }
  }
  appendChild(k) { this.append(k); return k; }
  replaceChildren(...kids) { this.children = []; this._text = ''; this.append(...kids); }
  setAttribute(k, v) {
    this.attrs[k] = String(v);
    if (k === 'class') this.className = v;
    if (k === 'id') this.id = String(v);
    if (k === 'title') this.title = String(v);
    if (k === 'lang') this.lang = String(v);
  }
  getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; }
  removeAttribute(k) { delete this.attrs[k]; }
  addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
  removeEventListener(type, fn) {
    if (this.listeners[type]) this.listeners[type] = this.listeners[type].filter((f) => f !== fn);
  }
  dispatchEvent(ev) {
    ev.target = ev.target || this;
    ev.currentTarget = this;
    ev.preventDefault = ev.preventDefault || (() => {});
    ev.stopPropagation = ev.stopPropagation || (() => {});
    for (const fn of (this.listeners[ev.type] || []).slice()) fn(ev);
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  querySelectorAll(sel) {
    const out = [];
    const match = (e) => {
      if (!(e instanceof FakeEl)) return false;
      if (sel.startsWith('.')) return e.classList.contains(sel.slice(1));
      if (sel.startsWith('#')) return e.id === sel.slice(1);
      if (sel.startsWith('[')) {
        const m = /^\[([^=\]]+)="([^"]*)"\]$/.exec(sel);
        return !!m && e.attrs[m[1]] === m[2];
      }
      return e.tagName === sel.toLowerCase();
    };
    const walk = (e) => { for (const c of e.children) { if (match(c)) out.push(c); walk(c); } };
    walk(this);
    return out;
  }
  closest(sel) {
    let e = this;
    while (e) { if (e instanceof FakeEl && e.matches(sel)) return e; e = e.parentNode; }
    return null;
  }
  matches(sel) {
    return sel.split(',').some((s) => {
      s = s.trim();
      return this.tagName === s.toLowerCase() || (s.startsWith('.') && this.classList.contains(s.slice(1)));
    });
  }
  focus() {}
  blur() {}
  select() {}
  setPointerCapture() {}
  scrollIntoView() {}
  getBoundingClientRect() { return { top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
  animate() { return { finished: Promise.resolve(), cancel() {} }; }
  get firstChild() { return this.children[0] || null; }
  get lastChild() { return this.children[this.children.length - 1] || null; }
  remove() { if (this.parentNode) this.parentNode.children = this.parentNode.children.filter((c) => c !== this); }
  get offsetWidth() { return 100; }
  get offsetHeight() { return 20; }
  get clientWidth() { return 100; }
  get clientHeight() { return 20; }
}

globalThis.Node = FakeNode;
class NoopObserver { observe() {} unobserve() {} disconnect() {} }
globalThis.ResizeObserver = NoopObserver;
globalThis.IntersectionObserver = NoopObserver;
globalThis.MutationObserver = NoopObserver;
const document = {
  documentElement: new FakeEl('html'),
  body: new FakeEl('body'),
  createElement: (t) => new FakeEl(t),
  createElementNS: (ns, t) => new FakeEl(t),
  createTextNode: (t) => new FakeText(t),
  addEventListener() {},
  removeEventListener() {},
  querySelector: () => null,
  querySelectorAll: () => [],
};
document.documentElement.dataset.page = 'panel';
document.documentElement.lang = spec.lang || 'en';
const appEl = new FakeEl('div');
appEl.id = 'app';
document.getElementById = (id) => {
  if (id === 'app') return appEl;
  if (id === 'companion-data') return new FakeText('{}');
  if (id === 'i18n-data') return new FakeText(JSON.stringify(spec.table || {}));
  return null;
};
const winListeners = {};
const posted = [];
const window = {
  chrome: {
    webview: {
      addEventListener: (t, fn) => { (winListeners[t] ||= []).push(fn); },
      postMessage: (o) => posted.push(o),
    },
  },
  addEventListener: (t, fn) => { (winListeners[t] ||= []).push(fn); },
  removeEventListener() {},
  matchMedia: () => ({ matches: false, addEventListener() {}, addListener() {} }),
  screen: { availHeight: 800, width: 1920, height: 1080 },
  innerWidth: 800,
  innerHeight: 600,
  devicePixelRatio: 1,
  setTimeout: (fn, ms) => {
    const t = setTimeout(fn, ms);
    if (t.unref) t.unref();
    return t;
  },
  clearTimeout,
  setInterval: (fn, ms) => {
    const t = setInterval(fn, ms);
    if (t.unref) t.unref();
    return t;
  },
  clearInterval,
  requestAnimationFrame: (fn) => {
    const t = setTimeout(() => fn(Date.now()), 0);
    if (t.unref) t.unref();
    return t;
  },
  cancelAnimationFrame: clearTimeout,
  Event: class { constructor(t) { this.type = t; } },
  CustomEvent: class { constructor(t, o) { this.type = t; this.detail = o && o.detail; } },
  dispatchEvent(ev) { for (const fn of (winListeners[ev.type] || []).slice()) fn(ev); },
  location: { href: '', search: '' },
  getComputedStyle: () => ({ getPropertyValue: () => '', color: '', backgroundColor: '' }),
};
globalThis.window = window;
globalThis.document = document;
globalThis.CustomEvent = window.CustomEvent;
globalThis.Event = window.Event;
globalThis.requestAnimationFrame = window.requestAnimationFrame;
globalThis.cancelAnimationFrame = window.cancelAnimationFrame;
globalThis.getComputedStyle = window.getComputedStyle;
globalThis.navigator = { userAgent: 'node', platform: 'linux' };
globalThis.location = window.location;
new Function(layer + '\n' + code + '\n' + (layer ? 'globalThis.__I18N = I18N;' : ''))();

const sendView = (v) => { for (const fn of winListeners.message || []) fn({ data: v }); };
function findAll(root, pred, out = []) {
  for (const c of root.children) {
    if (c instanceof FakeEl) {
      if (pred(c)) out.push(c);
      findAll(c, pred, out);
    }
  }
  return out;
}
// Every text the panel shows: text nodes and directly set textContent,
// skipping any subtree hidden with the `hidden` class.
const collect = (root) => {
  const out = [];
  const walk = (e) => {
    if (e instanceof FakeText) { if (e.textContent) out.push(e.textContent); return; }
    if (e.classList && e.classList.contains('hidden')) return;
    if (e._text) out.push(e._text);
    for (const c of e.children) walk(c);
  };
  walk(root);
  return out;
};
const snapshot = () => {
  const rows = collect(appEl);
  const titles = [];
  for (const e of findAll(appEl, (x) => x instanceof FakeEl)) {
    if (e.classList.contains('hidden')) continue;
    let p = e.parentNode;
    let hidden = false;
    while (p) { if (p instanceof FakeEl && p.classList.contains('hidden')) { hidden = true; break; } p = p.parentNode; }
    if (hidden) continue;
    if (e.title) titles.push(e.title);
    if (e.attrs['aria-label']) titles.push(e.attrs['aria-label']);
    if (e.getAttribute && e.getAttribute('placeholder')) titles.push('placeholder:' + e.getAttribute('placeholder'));
  }
  return { texts: rows, titles };
};

const base = {
  type: 'view',
  settings: {
    text_size: 'default', font: 'system', talk_shortcut: { ctrl: true, shift: false, alt: false, win: false, vk: 32 },
    open_shortcut: { ctrl: false, shift: true, alt: true, win: false, vk: 32 }, wake_word: 'Heffy', mode: 'dry-run', countdown: 5,
    provider: 'anthropic:claude-haiku-5-5', live_provider: 'gemini-live:gemini-4-live',
    capture_mode: 'full', voice_local: false,
  },
  brain: { state: 'ready' },
  buddy: 'idle', label: 'Ready', mode: 'dry-run', live_on: false, listening: false,
  mic_level: 0, task: null, confirm: null, answer: null, recent: [],
  connect: {}, wake: {}, wake_test: {}, speech_models: [], update: {}, version: '0.2.5',
  keys: [{ env: 'ANTHROPIC_API_KEY', set: true }],
  ui: {},
  notices: [],
};

const results = [];
for (const patch of spec.views) {
  const view = Object.assign({}, base, patch);
  if (patch.settings) view.settings = Object.assign({}, base.settings, patch.settings);
  sendView(view);
  if (patch.click) {
    const btns = findAll(appEl, (e) => e.tagName === 'button' && e.textContent === patch.click && !e.classList.contains('hidden'));
    if (btns.length) { window.event = { isTrusted: true }; btns[0].dispatchEvent({ type: 'click' }); window.event = undefined; }
  }
  results.push(snapshot());
}
const missing = globalThis.__I18N ? globalThis.__I18N.missing.slice() : [];
process.stdout.write(JSON.stringify({ results, missing }));
process.exit(0);
"""


def _run_panel(views: list[dict], app_js: Path | None = None, *, lang: str = "en", table: dict | None = None) -> dict:
    tmp = Path(__file__).parent
    driver, spec_file = tmp / "_panel_driver.js", tmp / "_panel_spec.json"
    spec = {"views": views, "lang": lang, "table": table or {}}
    spec_file.write_text(json.dumps(spec), encoding="utf-8")
    driver.write_text(PANEL_DRIVER, encoding="utf-8")
    layer = UI_DIR / "i18n.js"
    cmd = ["node", str(driver), str(app_js or APP_JS), str(spec_file)]
    if lang == "ru":
        cmd.append(str(layer))
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", timeout=120)
    finally:
        for p in (driver, spec_file):
            p.unlink(missing_ok=True)
    assert out.returncode == 0, out.stderr
    return json.loads(out.stdout)


def _flat(res: dict) -> set[str]:
    out = set(res["texts"]) | set(res["titles"])
    return {t for t in out if t.strip()}


def _chunks_local(key: str) -> list[str]:
    return [p.strip() for p in re.split(r"\{\d+\}", key) if len(p.strip()) >= 3]


def _update(**kw):
    base = {
        "phase": "idle",
        "version": "",
        "size": 0,
        "progress": None,
        "message": "",
        "error": False,
        "last_check": 0,
        "notes_url": "",
        "releases_url": "",
        "notice": False,
        "can_install": True,
        "admin": False,
        "declined": False,
    }
    base.update(kw)
    return base


BASE_VIEWS: list[tuple[str, dict]] = [
    ("idle", {}),
    ("listening", {"listening": True, "mic_level": 0.5}),
    (
        "cant_connect",
        {
            "brain": {"state": "failed", "detail": None},
            "cant_think": {
                "fix": "connect",
                "saved": True,
                "line": "Heffy can’t think right now: another program is using the port Heffy needs.",
            },
        },
    ),
    (
        "cant_retry",
        {
            "brain": {"state": "failed", "detail": None},
            "cant_think": {
                "fix": "retry",
                "saved": False,
                "line": "Heffy can’t think right now: LM Studio is closed, so the model cannot run.",
            },
        },
    ),
    (
        "cant_brain",
        {
            "brain": {"state": "failed", "detail": None},
            "cant_think": {
                "fix": "brain",
                "saved": False,
                "line": "Heffy can’t think right now: the model is not set up yet.",
            },
        },
    ),
    ("update_checking", {"update": _update(phase="checking")}),
    ("update_downloading", {"update": _update(phase="downloading", version="0.2.6", size=20971520, progress=0.4)}),
    ("update_verifying", {"update": _update(phase="verifying", version="0.2.6", size=20971520, progress=1)}),
    ("update_ready", {"update": _update(phase="ready", version="0.2.6", size=20971520, progress=1)}),
    ("update_declined", {"update": _update(phase="ready", version="0.2.6", declined=True)}),
    ("update_declined_folded", {"update": _update(phase="ready", version="0.2.6", declined=True), "click": "Later"}),
    ("update_installing", {"update": _update(phase="installing", version="0.2.6", progress=1)}),
    ("update_error", {"update": _update(error=True, message="Heffy could not finish the update.", action="retry")}),
    (
        "update_open",
        {"update": _update(message="Heffy 0.2.6 is out. Get it from the releases page.", action="open_releases")},
    ),
    ("update_notice", {"update": _update(notice=True)}),
    ("answer_model", {"answer": "First paragraph.\n\nSecond paragraph.", "answer_local": False}),
    ("answer_local", {"answer": "Done: 2 things.", "answer_local": True}),
    (
        "live_off",
        {"settings": {"live_provider": "gemini-live:gemini-live-1"}, "keys": [{"env": "GEMINI_API_KEY", "set": True}]},
    ),
    (
        "live_on",
        {
            "live_on": True,
            "settings": {"live_provider": "gemini-live:gemini-live-1"},
            "keys": [{"env": "GEMINI_API_KEY", "set": True}],
        },
    ),
]

# Filled from the base version of app.js (origin/arcticloud/027-integration)
# by running the same driver against it; every string the panel showed then.
BASE_SNAPSHOTS = json.loads(
    r"""{"idle": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "listening": {"texts": ["Heffy", "Listening", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Sending to Anthropic"], "titles": ["Microphone on: listening while you hold the talk key.", "Microphone on: listening while you hold the talk key.", "Settings", "Settings", "Listening", "Ask Heffy", "placeholder:Ask Heffy to do something", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "cant_connect": {"texts": ["Heffy", "Not running", "Heffy can\u2019t think right now.", "Another program is using the port Heffy needs.", "Connect a model", "Your request is saved.", "Settings and History still work."], "titles": ["Not running", "Not running", "Settings", "Settings", "History", "History", "Quit Heffy", "Quit Heffy"]}, "cant_retry": {"texts": ["Heffy", "Not running", "Heffy can\u2019t think right now.", "LM Studio is closed, so the model cannot run.", "Retry", "Pick another model", "Settings and History still work."], "titles": ["Not running", "Not running", "Settings", "Settings", "History", "History", "Quit Heffy", "Quit Heffy"]}, "cant_brain": {"texts": ["Heffy", "Not running", "Heffy can\u2019t think right now.", "The model is not set up yet.", "Open Settings", "Pick another model", "Settings and History still work."], "titles": ["Not running", "Not running", "Settings", "Settings", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_checking": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_downloading": {"texts": ["Heffy", "Update 0.2.6", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["See the update in Settings", "Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_verifying": {"texts": ["Heffy", "Update 0.2.6", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["See the update in Settings", "Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_ready": {"texts": ["Heffy", "Update 0.2.6", "Ready", "Ctrl+Space", "Heffy 0.2.6 is ready to install", "It installs when you quit Heffy. If you want it now, press Restart. Windows asks for permission first, and your settings stay as they are.", "Later", "Restart", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Restart Heffy to install the update", "Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Update ready", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_declined": {"texts": ["Heffy", "Update 0.2.6", "Ready", "Ctrl+Space", "Heffy 0.2.6 is ready to install", "Windows asked for permission last time and did not get it, so Heffy waits until you press Restart.", "Later", "Restart", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Restart Heffy to install the update", "Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Update ready", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_declined_folded": {"texts": ["Heffy", "Update 0.2.6", "Ready", "Ctrl+Space", "Heffy 0.2.6 installs when you press Restart.", "Restart now", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Restart Heffy to install the update", "Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_installing": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_error": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Update did not finish", "Heffy could not finish the update.", "Retry", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Update failed", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_open": {"texts": ["Heffy", "Ready", "Ctrl+Space", "A new Heffy is out", "Heffy 0.2.6 is out. Get it from the releases page.", "Open releases", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Update failed", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "update_notice": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Keep Heffy up to date?", "Heffy can check GitHub once a day for a new version and download it. Nothing is checked until you say yes. An update installs when you quit Heffy, after Windows asks you. GitHub only sees your internet address, never what you say or do in Heffy.", "No thanks", "Turn on", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Updates", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "answer_model": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Answer from the AI model", "Dismiss", "First paragraph.\n\nSecond paragraph.", "Copy", "Insert", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "Written by the AI model, not by Heffy", "Types the answer into the field you were in, through the safety checks, in the current mode.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "answer_local": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "From Heffy", "Dismiss", "Done: 2 things.", "Copy", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "Heffy wrote this on this PC. No AI model was asked.", "History", "History", "Quit Heffy", "Quit Heffy"]}, "live_off": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Live", "Goes to Anthropic"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "Live: talk while it watches and acts", "Live mode", "History", "History", "Quit Heffy", "Quit Heffy"]}, "live_on": {"texts": ["Heffy", "Ready", "Ctrl+Space", "Show me", "Do it", "More modes", "Shows what it would do. It still opens apps, folders and links you ask for directly.", "Live", "Sending to Anthropic and Google"], "titles": ["Ready", "Ready", "Settings", "Settings", "Talk: hold Ctrl+Space", "Ask Heffy", "placeholder:Ask Heffy to do something", "Hold to talk from any app. Instant commands need no model: scroll down, next tab, zoom in, open Edge, again.", "Mode", "Shows what it would do. Nothing is clicked until you press Do it for real.", "Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.", "Live is on: talk while it watches and acts. Click to stop.", "Live mode", "History", "History", "Quit Heffy", "Quit Heffy"]}}"""
)
