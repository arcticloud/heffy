"""026-B1-messages: the panel's notice table maps every notice.

`NOTICE_TABLE` in `clients/windows-app/ui/app.js` is the one place a raw
notice or error from the controller or the brain becomes what the person
reads: one plain sentence and the one button that fixes it (or none, or
never shown at all). These tests run the table's own code — the same
`noticeView` and `runNoticeAction` the panel calls — in Node, so a row
whose regex matches the wrong text, a button aimed at a screen that does
not exist, or internal wording that slipped through are caught before
they reach the person.

Node runs the actual code; the Rust test `notice_table_snapshot` (src/ui/
page.rs) pins the table's shape. When no Node is installed the checks that
need it are skipped; the static checks below still run.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
APP_JS = ROOT / "clients" / "windows-app" / "ui" / "app.js"

BLOCK_HEAD = "  // Every notice the panel shows goes through this table"
BLOCK_TAIL = (
    "\n  /* 026-B1-messages end */\n\n  // ---------------------------------------------------------------- Panel"
)

TABS = {"general", "models", "voice", "companion", "system"}
# Every `data-anchor` the Settings pages build, plus the key rows built
# from `KEY_NAMES` (one `data-anchor` per env name).
ANCHORS = {"brain", "app", "safety", "keys", "updates", "wake", "spoken", "test-name", "models", "shortcuts"}
KEY_ENVS = {
    "OPENROUTER_API_KEY",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "DEEPSEEK_API_KEY",
    "GROQ_API_KEY",
    "ASSEMBLYAI_API_KEY",
    "DEEPGRAM_API_KEY",
    "CUSTOM_STT_API_KEY",
}
VERBS = {
    "open_connect",
    "retry_brain",
    "repair_home_access",
    "stop",
    "wake_setup",
    "open_onboarding",
    "open_history",
    "mic_privacy",
    "mic_sound",
}


def table() -> list[dict]:
    js = APP_JS.read_text(encoding="utf-8")
    head = js.index("const NOTICE_TABLE = ") + len("const NOTICE_TABLE = ")
    tail = js.index("\n  ];", head)
    return json.loads(js[head:tail] + "]")


def block() -> str:
    js = APP_JS.read_text(encoding="utf-8")
    start = js.index(BLOCK_HEAD)
    end = js.index(BLOCK_TAIL, start)
    return js[start : end + len(BLOCK_TAIL) - len("\n  /* 026-B1-messages end */")]


def run_node(spec: dict) -> dict:
    """Run the table's own noticeView/runNoticeAction in Node."""
    tmp = Path(__file__).parent
    src, driver, spec_file = tmp / "_notice_block.js", tmp / "_notice_driver.js", tmp / "_notice_spec.json"
    src.write_text(block(), encoding="utf-8")
    spec_file.write_text(json.dumps(spec), encoding="utf-8")
    driver.write_text(
        "const fs = require('fs');\n"
        "const spec = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));\n"
        "const blockCode = fs.readFileSync(process.argv[3], 'utf8');\n"
        "const sends = [], urls = [];\n"
        "globalThis.spec = spec; globalThis.sends = sends; globalThis.urls = urls;\n"
        "const send = (m) => sends.push(m);\n"
        "const openUrl = (u) => urls.push(u);\n"
        "const suffix = [\n"
        "  'function rowIndex(raw) {',\n"
        "  '  const n = String(raw == null ? \"\" : raw);',\n"
        "  '  for (let i = 0; i < NOTICE_TABLE.length; i++) {',\n"
        "  '    if (n.match(new RegExp(NOTICE_TABLE[i].re))) return i;',\n"
        "  '  }',\n"
        "  '  return -1;',\n"
        "  '}',\n"
        "  'const out = [];',\n"
        "  'for (const raw of spec.raws) {',\n"
        "  '  const nv = noticeView(raw);',\n"
        "  '  out.push({ raw: raw, row: rowIndex(raw), text: nv.text, action: nv.action,',\n"
        "  '             label: nv.label, hide: nv.hide });',\n"
        "  '}',\n"
        "  'const nav = {};',\n"
        "  'for (const id of spec.actions) {',\n"
        "  '  sends.length = 0; urls.length = 0;',\n"
        "  '  runNoticeAction(id);',\n"
        "  '  nav[id] = { sends: sends.slice(), urls: urls.slice() };',\n"
        "  '}',\n"
        "  'return JSON.stringify({ rows: NOTICE_TABLE.length, out: out, nav: nav });',\n"
        "].join('\\n');\n"
        "const api = new Function('send', 'openUrl', blockCode + '\\n' + suffix)(send, openUrl);\n"
        "process.stdout.write(api);\n",
        encoding="utf-8",
    )
    try:
        out = subprocess.run(
            ["node", str(driver), str(spec_file), str(src)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=120,
        )
    finally:
        for p in (src, driver, spec_file):
            p.unlink(missing_ok=True)
    assert out.returncode == 0, out.stderr
    return json.loads(out.stdout)


RENDER_DRIVER = r"""
const fs = require('fs');
const code = fs.readFileSync(process.argv[2], 'utf8');
const spec = JSON.parse(fs.readFileSync(process.argv[3], 'utf8'));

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
const appEl = new FakeEl('div');
appEl.id = 'app';
document.getElementById = (id) => (id === 'app' ? appEl : null);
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
new Function(code)();

const view = (notices) => ({
  type: 'view',
  settings: {
    text_size: 'default', font: 'system', talk_shortcut: 'Ctrl+Shift+Space',
    wake_word: 'Heffy', mode: 'dry-run', countdown: 5,
  },
  brain: { state: 'ready' },
  ui: {},
  notices,
});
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
const results = [];
for (const raw of spec.raws) {
  sendView(view([raw]));
  const notices = findAll(appEl, (e) => e.classList.contains('p-notice'));
  const buttons = [];
  for (const n of notices) {
    for (const b of findAll(n, (e) => e.tagName === 'button')) {
      posted.length = 0;
      window.event = { isTrusted: true };
      b.dispatchEvent({ type: 'click' });
      window.event = undefined;
      buttons.push({ label: b.textContent, sends: posted.slice() });
    }
  }
  results.push({ notices: notices.length, buttons });
}
let panelResult = null;
if (spec.panel) {
  // The panel's real mode control, with only an Anthropic key saved.
  const panelView = {
    type: 'view',
    settings: {
      text_size: 'default', font: 'system', talk_shortcut: 'Ctrl+Shift+Space',
      open_shortcut: 'Ctrl+Space', wake_word: 'Heffy', mode: 'dry-run', countdown: 5,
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
  posted.length = 0;
  sendView(panelView);
  const renderSends = posted.slice();
  const modeGroups = findAll(appEl, (e) =>
    e.classList.contains('segments') && e.getAttribute('aria-label') === 'Mode');
  const doIt = modeGroups.length
    ? findAll(modeGroups[0], (e) => e.tagName === 'button' && e.textContent === 'Do it')[0] || null
    : null;
  const noticesShown = findAll(appEl, (e) => e.classList.contains('p-notice')).length;
  const confirmCards = findAll(appEl, (e) => e.classList.contains('p-confirm'));
  const confirmHidden = confirmCards.length > 0 && confirmCards.every((e) => e.classList.contains('hidden'));
  posted.length = 0;
  if (doIt) {
    window.event = { isTrusted: true };
    doIt.dispatchEvent({ type: 'click' });
    window.event = undefined;
  }
  panelResult = {
    modeGroups: modeGroups.length,
    found: !!doIt,
    label: doIt ? doIt.textContent : null,
    disabled: doIt ? !!doIt.disabled : null,
    hidden: doIt ? !!doIt.closest('.hidden') : null,
    noticesShown,
    confirmHidden,
    renderSends,
    sends: posted.slice(),
  };
}
process.stdout.write(JSON.stringify(spec.panel ? panelResult : results));
process.exit(0);
"""


def _run_render(spec: dict, suffix: str = "_notice_render"):
    """Run the panel's real app.js in Node against spec."""
    tmp = Path(__file__).parent
    driver, spec_file = tmp / f"{suffix}_driver.js", tmp / f"{suffix}_spec.json"
    spec_file.write_text(json.dumps(spec), encoding="utf-8")
    driver.write_text(RENDER_DRIVER, encoding="utf-8")
    try:
        out = subprocess.run(
            ["node", str(driver), str(APP_JS), str(spec_file)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=120,
        )
    finally:
        for p in (driver, spec_file):
            p.unlink(missing_ok=True)
    assert out.returncode == 0, out.stderr
    return json.loads(out.stdout)


def run_rendered(raws: list[str]) -> list[dict]:
    """Render each raw notice through the panel's real app.js and click its buttons."""
    return _run_render({"raws": raws})


def run_panel_with_anthropic_key() -> dict:
    """Render the panel with only an Anthropic key saved and click Do it."""
    return _run_render({"raws": [], "panel": True}, suffix="_notice_panel")


# One sample per raw text the controller, the shell, the overlay or the
# brain can put in front of the person (the inventory), with what the
# table must make of it. Every row of the table must be matched by at
# least one sample, so a row that can never match is caught too.
SAMPLES: list[tuple[str, dict]] = [
    # hidden: nothing for the person to do
    ("error audio (15 characters)", {"hide": True, "text": "Heffy could not hear you."}),
    ("error transcription (8 characters)", {"hide": True, "text": "Something went wrong."}),
    ("(8 characters)", {"hide": True, "text": "Something went wrong."}),
    ("No speech heard", {"hide": True, "text": "Heffy heard no speech and kept listening."}),
    ("Invalid event or busy session", {"hide": True, "text": "Something went wrong."}),
    # a model that only plans
    (
        "The Demo model only shows what it would do. Switch to Show me, or pick a real model to run tasks.",
        {
            "text": "The Demo model only shows what it would do. Pick a real model to run tasks.",
            "action": "open_connect",
            "label": "Pick a real model",
        },
    ),
    # a model's key is missing (the brain's MissingKey wording)
    (
        "Heffy has no Anthropic key yet. Add it in Settings > Models.",
        {
            "text": "Heffy needs an Anthropic key to use this model.",
            "action": "settings:models:ANTHROPIC_API_KEY",
            "label": "Add Anthropic key",
        },
    ),
    (
        "Heffy has no OpenRouter key yet. Add it in Settings > Models.",
        {
            "text": "Heffy needs an OpenRouter key to use this model.",
            "action": "settings:models:OPENROUTER_API_KEY",
            "label": "Add OpenRouter key",
        },
    ),
    (
        "Heffy has no OpenAI key yet. Add it in Settings > Models.",
        {
            "text": "Heffy needs an OpenAI key to use this model.",
            "action": "settings:models:OPENAI_API_KEY",
            "label": "Add OpenAI key",
        },
    ),
    (
        "Heffy has no Gemini key yet. Add it in Settings > Models.",
        {
            "text": "Heffy needs a Gemini key to use this model.",
            "action": "settings:models:GEMINI_API_KEY",
            "label": "Add Gemini key",
        },
    ),
    (
        "Heffy has no DeepSeek key yet. Add it in Settings > Models.",
        {
            "text": "Heffy needs a DeepSeek key to use this model.",
            "action": "settings:models:DEEPSEEK_API_KEY",
            "label": "Add DeepSeek key",
        },
    ),
    (
        "Heffy has no Groq key yet. Add it in Settings > Models.",
        {
            "text": "Heffy needs a Groq key to use this model.",
            "action": "settings:models:GROQ_API_KEY",
            "label": "Add Groq key",
        },
    ),
    (
        "Heffy has no Mistral key yet. Add it in Settings > Models.",
        {"text": "Heffy needs a Mistral key to use this model.", "action": "settings:models", "label": "Add a key"},
    ),
    # a speech service's key is missing (the _fit() short wordings included)
    (
        "No key for OpenAI speech. See Settings.",
        {
            "text": "Heffy needs an OpenAI speech key to turn your voice into text.",
            "action": "settings:models:OPENAI_API_KEY",
            "label": "Add OpenAI key",
        },
    ),
    (
        "No key for DeepSeek speech. See Settings.",
        {
            "text": "Heffy needs a DeepSeek speech key to turn your voice into text.",
            "action": "settings:models:DEEPSEEK_API_KEY",
            "label": "Add DeepSeek key",
        },
    ),
    (
        "No key for Groq speech. See Settings.",
        {
            "text": "Heffy needs a Groq speech key to turn your voice into text.",
            "action": "settings:models:GROQ_API_KEY",
            "label": "Add Groq key",
        },
    ),
    (
        "No key for Gemini speech. See Settings.",
        {
            "text": "Heffy needs a Gemini speech key to turn your voice into text.",
            "action": "settings:models:GEMINI_API_KEY",
            "label": "Add Gemini key",
        },
    ),
    (
        "No key for AssemblyAI speech. See Settings.",
        {
            "text": "Heffy needs an AssemblyAI speech key to turn your voice into text.",
            "action": "settings:models:ASSEMBLYAI_API_KEY",
            "label": "Add AssemblyAI key",
        },
    ),
    (
        "No key for Deepgram speech. See Settings.",
        {
            "text": "Heffy needs a Deepgram speech key to turn your voice into text.",
            "action": "settings:models:DEEPGRAM_API_KEY",
            "label": "Add Deepgram key",
        },
    ),
    (
        "No DeepSeek speech key. See Settings.",
        {
            "text": "Heffy needs a DeepSeek speech key to turn your voice into text.",
            "action": "settings:models:DEEPSEEK_API_KEY",
            "label": "Add DeepSeek key",
        },
    ),
    (
        "No AssemblyAI speech key. See Settings.",
        {
            "text": "Heffy needs an AssemblyAI speech key to turn your voice into text.",
            "action": "settings:models:ASSEMBLYAI_API_KEY",
            "label": "Add AssemblyAI key",
        },
    ),
    (
        "No Deepgram speech key. See Settings.",
        {
            "text": "Heffy needs a Deepgram speech key to turn your voice into text.",
            "action": "settings:models:DEEPGRAM_API_KEY",
            "label": "Add Deepgram key",
        },
    ),
    (
        "No speech key. See Settings.",
        {
            "text": "Heffy needs the key of your speech server to turn your voice into text.",
            "action": "settings:models:CUSTOM_STT_API_KEY",
            "label": "Add the speech key",
        },
    ),
    (
        "No key for Piper speech. See Settings.",
        {
            "text": "Heffy needs a speech key to turn your voice into text.",
            "action": "settings:voice:models",
            "label": "Open voice settings",
        },
    ),
    (
        "No key for Anthropic: the model refuses to think.",
        {
            "text": "Heffy needs an Anthropic key to use this model.",
            "action": "settings:models:ANTHROPIC_API_KEY",
            "label": "Add Anthropic key",
        },
    ),
    (
        "No key for OpenRouter: the model refuses to think.",
        {
            "text": "Heffy needs an OpenRouter key to use this model.",
            "action": "settings:models:OPENROUTER_API_KEY",
            "label": "Add OpenRouter key",
        },
    ),
    (
        "No key for OpenAI: the model refuses to think.",
        {
            "text": "Heffy needs an OpenAI key to use this model.",
            "action": "settings:models:OPENAI_API_KEY",
            "label": "Add OpenAI key",
        },
    ),
    (
        "No key for Gemini: the model refuses to think.",
        {
            "text": "Heffy needs a Gemini key to use this model.",
            "action": "settings:models:GEMINI_API_KEY",
            "label": "Add Gemini key",
        },
    ),
    (
        "No key for DeepSeek: the model refuses to think.",
        {
            "text": "Heffy needs a DeepSeek key to use this model.",
            "action": "settings:models:DEEPSEEK_API_KEY",
            "label": "Add DeepSeek key",
        },
    ),
    (
        "No key for Groq: the model refuses to think.",
        {
            "text": "Heffy needs a Groq key to use this model.",
            "action": "settings:models:GROQ_API_KEY",
            "label": "Add Groq key",
        },
    ),
    (
        "No key for Mistral. Add it in Settings > Models.",
        {"text": "Heffy needs a Mistral key to use this model.", "action": "settings:models", "label": "Add a key"},
    ),
    # the key of the speech service fell back to the speech model on this PC
    (
        "Speech to text was set to openai:gpt-4o-mini-transcribe, but no OPENAI_API_KEY is saved, so I turn your voice into text on this PC with whisper-small instead. Nothing was sent.",
        {
            "text": "The key for OPENAI_API_KEY is not saved, so Heffy turns your voice into text on this PC now.",
            "action": "settings:models",
            "label": "Open model settings",
        },
    ),
    # Live: every failure the brain sends leads with "Live could not start:"
    (
        "Live could not start: ProviderError: no Gemini API key (set GEMINI_API_KEY)",
        {
            "text": "Live talk needs a Gemini key.",
            "action": "settings:models:GEMINI_API_KEY",
            "label": "Add Gemini key",
        },
    ),
    (
        "Live could not start: ProviderError: no OpenAI API key",
        {
            "text": "Live talk needs an OpenAI key.",
            "action": "settings:models:OPENAI_API_KEY",
            "label": "Add OpenAI key",
        },
    ),
    (
        "Live could not start: httpx.ConnectError: connection refused by the proxy",
        {
            "text": "Live could not start because its connection did not work. Check the network or the Live key in Settings.",
            "action": "settings:models",
            "label": "Open model settings",
        },
    ),
    (
        "Live could not start: live provider 'openai-realtime:gpt-realtime' is not allowed while Heffy runs its model on this PC",
        {
            "text": "Live is not allowed with this brain's settings.",
            "action": "settings:models:brain",
            "label": "Open model settings",
        },
    ),
    (
        "Live could not start: TypeError: cannot read properties of undefined",
        {
            "text": "Live could not start. Check the Live model and its key in Settings.",
            "action": "settings:models",
            "label": "Open model settings",
        },
    ),
    ("live session closed", {"text": "Live stopped because the connection to the brain closed."}),
    ("Stop wake listening before starting Live.", {"text": "Stop listening for the name before starting Live."}),
    (
        "Your voice stays on this PC: Live mode would stream your voice to its model",
        {"text": "Live is off because your voice stays on this computer."},
    ),
    (
        "Live sends your voice to a model on the internet. Pick another brain in Settings > Models to use it.",
        {
            "text": "Live is off because Heffy runs on this PC without sending your voice to a model.",
            "action": "settings:models:brain",
            "label": "Change brain",
        },
    ),
    (
        "Live sends your voice to its model. Turn off local voice in Settings to use it.",
        {
            "text": "Live is off while your voice stays on this PC.",
            "action": "settings:voice:models",
            "label": "Open voice settings",
        },
    ),
    (
        "The brain keeps voice on this computer: Live is off.",
        {"text": "Live is off because this brain keeps your voice on this PC."},
    ),
    # copy and insert
    ("Copied", {"text": "Answer copied to the clipboard."}),
    ("Could not copy: the clipboard is closed", {"text": "Heffy could not copy the answer. Try Copy again."}),
    ("Inserted", {"text": "Heffy typed the answer into your app."}),
    ("Insert did not run", {"text": "Heffy could not type the answer."}),
    ("Dry run: planned, nothing typed", {"text": "Heffy only planned the typing, so nothing was typed."}),
    # a request while a task runs
    (
        "Stop the task first: Heffy does not change the app while the agent acts on the screen or Live is on.",
        {"text": "Stop the running task first, then try again.", "action": "stop", "label": "Stop task"},
    ),
    # speech models
    (
        'Unknown speech model "x:y"',
        {
            "text": "Heffy could not find that speech model.",
            "action": "settings:voice:models",
            "label": "Open speech settings",
        },
    ),
    ("Unknown mode 'nope'", {"text": "That choice is not available."}),
    ("Unknown start mode 'nope'", {"text": "That choice is not available."}),
    (
        "Wait for the speech model being downloaded or removed first.",
        {"text": "Wait for the speech model to finish first."},
    ),
    (
        "There is no speech model left on this PC. Download one in Settings > Voice.",
        {
            "text": "Heffy cannot hear you until you download a speech model.",
            "action": "settings:voice:models",
            "label": "Download a speech model",
        },
    ),
    (
        "Speech to text did not work, and no speech model is on this PC to use instead. Download one in Settings → Voice.",
        {
            "text": "Speech to text did not work, and Heffy has no speech model on this PC to use instead.",
            "action": "settings:voice:models",
            "label": "Download a speech model",
        },
    ),
    (
        "I can’t hear you yet: whisper-small is still downloading.",
        {"text": "The speech model is still downloading. Heffy will hear you when it is ready."},
    ),
    (
        "I can’t hear you yet: the speech model whisper-small is not on this PC.",
        {
            "text": "Heffy cannot hear you yet because the speech model whisper-small is not on this PC.",
            "action": "settings:voice:models",
            "label": "Choose a speech model",
        },
    ),
    (
        "Heffy uses the model on this PC now. Pick another brain in Settings, then remove it.",
        {
            "text": "Heffy uses the model on this PC now. Pick another brain in Settings, then remove it.",
            "action": "settings:models:brain",
            "label": "Open model settings",
        },
    ),
    # settings and modes
    ("Settings were not saved: the file is read-only", {"text": "Heffy could not save the settings. Try again."}),
    ("Heffy cannot connect Ollama.", {"text": "Heffy could not connect to Ollama."}),
    (
        "That model name has spaces or other characters a model name cannot have.",
        {"text": "That model name is not valid.", "action": "open_connect", "label": "Change model"},
    ),
    (
        "Turn on Drive in Settings first: it moves your mouse and types.",
        {
            "text": "Allow Drive mode in Settings first, because it moves your mouse and types for you.",
            "action": "settings:general:safety",
            "label": "Allow Drive mode",
        },
    ),
    (
        "I do the tasks you ask for now. I still ask before deleting, sending, paying, passwords, settings, installing or running commands.",
        {
            "text": "Heffy does tasks now and still asks before deleting, sending, paying, passwords, settings, installing or running commands."
        },
    ),
    (
        "I can now work in the app you shared. I still ask before risky steps.",
        {"text": "Heffy can now work in the app you shared and still asks before risky steps."},
    ),
    (
        "Background mode is on. Choose an app in Settings so Heffy can work inside it.",
        {
            "text": "Background mode is on. Pick an app in Settings so Heffy can work inside it.",
            "action": "settings:general:app",
            "label": "Pick an app",
        },
    ),
    (
        "I work inside Notepad now. Settings → General changes it.",
        {"text": "Heffy works inside Notepad now.", "action": "settings:general:app", "label": "Change app"},
    ),
    (
        "Your speech server has a new address, so its old key was removed. Save the key for the new server.",
        {
            "text": "Heffy removed the old key because your speech server has a new address.",
            "action": "settings:models:CUSTOM_STT_API_KEY",
            "label": "Save the key",
        },
    ),
    # the brain
    ("Heffy stopped; starting it again (1 of 2).", {"text": "Heffy stopped and is starting again."}),
    (
        "Heffy keeps stopping. Fix the problem above, then press Retry.",
        {"text": "Heffy keeps stopping. Press Retry to start it again.", "action": "retry_brain", "label": "Retry"},
    ),
    (
        "Heffy's memory file was not written by this Heffy (changed outside it, or kept by an older version), so memory starts empty.",
        {
            "text": "Heffy started with empty memory because the memory file came from an older version or was changed outside Heffy."
        },
    ),
    (
        "Heffy's routines file was not written by this Heffy, so your saved routines start empty.",
        {"text": "Heffy started with empty saved routines because the routines file came from another version."},
    ),
    (
        "Heffy's settings file was changed outside Heffy. Heffy kept the values you set in Heffy for: drive_consent.",
        {"text": "Your settings file was changed outside Heffy, so Heffy kept the values you chose."},
    ),
    (
        "Another program holds Heffy's start-up lock, so Heffy started anyway.",
        {"text": "Another program briefly blocked Heffy's start, so Heffy started anyway."},
    ),
    (
        "Not connected to the brain.",
        {"text": "Heffy is not connected to its brain yet.", "action": "retry_brain", "label": "Retry"},
    ),
    (
        "Heffy can’t think right now: Heffy has no Anthropic key yet. Add it in Settings > Models. Paste a working key to fix it.",
        {
            "text": "Heffy cannot think right now: Heffy has no Anthropic key yet. Add it in Settings > Models. Paste a working key to fix it.",
            "action": "open_connect",
            "label": "Set up the model",
        },
    ),
    # the microphone and the name
    (
        "Your microphone is muted in Windows, so Heffy cannot hear its name.",
        {
            "text": "Windows has your microphone muted, so Heffy cannot hear its name.",
            "action": "mic_sound",
            "label": "Open sound settings",
        },
    ),
    (
        "No sound from the microphone: Heffy cannot hear its name.",
        {
            "text": "No sound is coming from your microphone, so Heffy cannot hear its name.",
            "action": "mic_sound",
            "label": "Check microphone",
        },
    ),
    (
        "The microphone stopped, so Heffy no longer listens for its name.",
        {
            "text": "Your microphone stopped, so Heffy stopped listening for its name.",
            "action": "wake_setup",
            "label": "Try again",
        },
    ),
    (
        "Your microphone is muted in Windows. Unmute it to talk to Heffy.",
        {
            "text": "Windows has your microphone muted, so Heffy cannot hear you.",
            "action": "mic_sound",
            "label": "Open sound settings",
        },
    ),
    (
        "Could not start the microphone: access denied",
        {"text": "Heffy could not open your microphone.", "action": "mic_privacy", "label": "Open microphone settings"},
    ),
    (
        "Microphone unavailable: the mic is in use",
        {"text": "Heffy could not open your microphone.", "action": "mic_privacy", "label": "Open microphone settings"},
    ),
    (
        "Heffy is testing its name. Wait for the result or press Cancel.",
        {"text": "Heffy is testing its name. Wait for the result or press Cancel."},
    ),
    (
        "Heffy cannot listen for its name: The brain did not start listening for the name in time.",
        {
            "text": "Heffy cannot listen for its name: The brain did not start listening for the name in time..",
            "action": "settings:voice:test-name",
            "label": "Check the name",
        },
    ),
    # what a task leaves behind
    (
        "Heffy is not taking screenshots: the desktop is switched to another user. Until it can see the screen safely it refuses every click and keystroke the agent asks for; the task goes on by itself when it can, or press Stop.",
        {
            "text": "Heffy stopped clicking and typing because it cannot see the screen safely.",
            "action": "stop",
            "label": "Stop task",
        },
    ),
    ("Speech recognized. Task did not start.", {"text": "Heffy heard you, but the task did not start."}),
    (
        "Heard stop. Could not stop the task.",
        {"text": "Heffy heard “stop,” but could not stop the task.", "action": "stop", "label": "Stop task"},
    ),
    ("That task is no longer in History.", {"text": "That task is no longer in History."}),
    # push to talk
    ("Too long (120 s). Say it in parts.", {"text": "That was too long. Say it in shorter parts."}),
    ("Over 120 s. Say it in parts.", {"text": "That was too long. Say it in shorter parts."}),
    (
        "That was 130 s of speech; DeepSeek transcribes at most 120 s at a time. Nothing was sent. Say it in shorter parts, or type it.",
        {"text": "That was too long. Say it in shorter parts."},
    ),
    ("Still transcribing, try again", {"text": "Heffy is still finishing that request. Try again in a moment."}),
    (
        "Heffy is still finishing that request.",
        {"text": "Heffy is still finishing that request. Try again in a moment."},
    ),
    ("No audio: hold the talk keys", {"text": "Hold the talk keys while you speak."}),
    ("Hold the talk keys while you speak.", {"text": "Hold the talk keys while you speak."}),
    (
        "Private mode inserts only into the shared app. Pick it in Settings.",
        {
            "text": "Heffy can only type into the app you shared.",
            "action": "settings:general:app",
            "label": "Pick the app",
        },
    ),
    ("“open the page” did not run: the site is down", {"text": "Heffy could not run that request: the site is down."}),
    (
        "Stopped: “stop” was heard after the name. This computer was playing sound at the time, so it may have come from a video or a call. That is 3 spoken stops in the last 10 minutes.",
        {
            "text": "Heffy stopped because it heard “stop” after its name. This computer was playing sound at the time, so it may have come from a video or a call. That is 3 spoken stops in the last 10 minutes."
        },
    ),
    # how a task can end
    (
        "Stopped after 12 turns without finishing",
        {"text": "Heffy stopped after many steps without finishing the task."},
    ),
    ("Stopped after 1 turn without finishing", {"text": "Heffy stopped after many steps without finishing the task."}),
    (
        "Stopped: the same actions kept repeating without progress",
        {"text": "Heffy stopped because the same steps kept repeating without progress."},
    ),
    ("Task exceeded its time limit", {"text": "The task took too long and stopped."}),
    ("Task exceeded its time limit.", {"text": "The task took too long and stopped."}),
    ("Task failed: the browser closed before the model could act", {"text": "The task failed before it finished."}),
    ("Task stopped: the person stopped it", {"text": "Heffy stopped the task."}),
    (
        "Task ended without verification: no check ran",
        {"text": "Heffy could not confirm the task finished, so it stopped."},
    ),
    ("Model call failed (gpt-4o-mini): HTTP 503", {"text": "The model could not answer, so the task stopped."}),
    (
        "Stop the current task first. Heffy closes to install the update.",
        {"text": "Stop the task, then try the update again.", "action": "stop", "label": "Stop task"},
    ),
    ("Could not start the preview: the screen did not change", {"text": "Heffy could not show what it planned."}),
    (
        "Unknown speech model",
        {
            "text": "Heffy could not find that speech model.",
            "action": "settings:voice:models",
            "label": "Open speech settings",
        },
    ),
    ("Unknown operation 'wake.test'", {"text": "That choice is not available."}),
    # shortcuts
    (
        "Hold Ctrl+Shift+Space to talk: Ctrl+Space switches the keyboard language on this PC.",
        {
            "text": "Ctrl+Space switches the keyboard language on this PC, so hold Ctrl+Shift+Space to talk.",
            "action": "settings:system:shortcuts",
            "label": "Change shortcut",
        },
    ),
    (
        "Ctrl+Space can't be the talk shortcut: another program holds it.",
        {
            "text": "Ctrl+Space cannot be the talk shortcut: another program holds it.",
            "action": "settings:system:shortcuts",
            "label": "Change shortcut",
        },
    ),
    (
        "Ctrl+Alt+Del can't open Heffy: Windows reserves it.",
        {
            "text": "Ctrl+Alt+Del cannot open Heffy: Windows reserves it.",
            "action": "settings:system:shortcuts",
            "label": "Change shortcut",
        },
    ),
    (
        "Ctrl+Space is set for both talking and opening Heffy. Choose two different keys.",
        {
            "text": "That key is set for both talking and opening Heffy. Choose two different keys.",
            "action": "settings:system:shortcuts",
            "label": "Change shortcuts",
        },
    ),
]

# What every action id a row names must post to the shell or open.
NAVIGATION = {
    "open_connect": {"sends": [{"type": "open_connect"}]},
    "retry_brain": {"sends": [{"type": "retry_brain"}]},
    "stop": {"sends": [{"type": "stop"}]},
    "wake_setup": {"sends": [{"type": "wake_setup"}]},
    "open_onboarding": {"sends": [{"type": "open_onboarding"}]},
    "open_history": {"sends": [{"type": "open_history"}]},
    "mic_privacy": {"urls": ["ms-settings:privacy-microphone"]},
    "mic_sound": {"urls": ["ms-settings:sound"]},
}


def test_the_table_is_well_formed():
    rows = table()
    assert len(rows) >= 90, rows
    for row in rows:
        re.compile(row["re"])  # the regex must at least be a regex
        text = row["text"]
        assert text.endswith(".") or text.endswith(("$1", "$2")), row
        for n in re.findall(r"\$(\d+)", text + (row.get("label") or "")):
            assert re.compile(row["re"]).groups >= int(n), ("capture without a group", row)
        action = row["action"]
        if action is not None:
            assert isinstance(action, str) and " " not in action, row
            label = row.get("label", "")
            assert label.strip(), row
        for key in ("text", "label"):
            s = row.get(key) or ""
            for word in ("error audio", "characters", "dry-run", "None", "Traceback", "Exception", "stack"):
                assert word not in s, (key, word, row)


def test_every_button_aims_at_a_screen_that_exists():
    for row in table():
        action = row["action"]
        if not action:
            continue
        if action.startswith("settings:"):
            parts = action.split(":")
            assert parts[1] in TABS, row
            if len(parts) > 2:
                anchor = parts[2]
                assert anchor in ANCHORS or anchor in KEY_ENVS, row
            continue
        assert action in VERBS, row


def test_the_table_maps_every_notice_the_way_the_panel_will():
    if shutil.which("node") is None:  # pragma: no cover - Node is on the owner's PC
        pytest.skip("node is not installed, so the table's own code cannot run")
    raws = [raw for raw, _ in SAMPLES]
    want = {raw: want for raw, want in SAMPLES}
    got = run_node({"raws": raws, "actions": []})
    assert got["rows"] == len(table())
    hit_rows = set()
    for item in got["out"]:
        assert item["row"] >= 0, f"no row matches {item['raw']!r}"
        hit_rows.add(item["row"])
        expect = want[item["raw"]]
        assert item["hide"] == expect.get("hide", False), item
        assert item["text"] == expect["text"], (item["raw"], item["text"], expect["text"])
        assert item["action"] == expect.get("action"), item
        assert item["label"] == expect.get("label", ""), item
    missed = [table()[i]["re"] for i in range(len(table())) if i not in hit_rows]
    assert not missed, f"table rows no sample reaches: {missed}"


def test_hidden_notices_never_reach_the_panel():
    if shutil.which("node") is None:  # pragma: no cover
        pytest.skip("node is not installed, so the table's own code cannot run")
    raws = [
        "error audio (15 characters)",
        "(8 characters)",
        "No speech heard",
        "error transcription (8 characters)",
        "Invalid event or busy session",
    ]
    got = run_node({"raws": raws, "actions": []})
    for item in got["out"]:
        assert item["hide"] is True, item


def test_every_button_posts_the_message_that_acts():
    if shutil.which("node") is None:  # pragma: no cover
        pytest.skip("node is not installed, so the table's own code cannot run")
    actions = sorted({row["action"] for row in table() if row["action"]})
    got = run_node({"raws": [], "actions": actions})
    for action, nav in got["nav"].items():
        if action.startswith("settings:"):
            assert nav["sends"] == [{"type": "open_settings_at", "tab": action[len("settings:") :]}], (action, nav)
            continue
        want = NAVIGATION[action]
        assert nav["sends"] == want.get("sends", []), (action, nav)
        assert nav["urls"] == want.get("urls", []), (action, nav)


def test_an_unmatched_notice_is_one_plain_sentence_with_open_settings():
    """No raw internal wording reaches the person: an unmatched notice gets
    the generic sentence and a button that opens Settings (the pill mapper
    in contracts.rs shows the same sentence)."""
    if shutil.which("node") is None:  # pragma: no cover
        pytest.skip("node is not installed, so the table's own code cannot run")
    raws = [
        "ValueError: boom at line 3",
        "Traceback (most recent call last): File x.py",
        "Heffy has no key to check this model.",
        "internal state: not set up",
    ]
    got = run_node({"raws": raws, "actions": ["settings:general"]})
    for item in got["out"]:
        assert item["row"] == -1, item
        assert item["hide"] is False, item
        assert item["text"] == "Heffy ran into an unexpected problem.", item
        assert item["action"] == "settings:general", item
        assert item["label"] == "Open settings", item
    assert got["nav"]["settings:general"] == {"sends": [{"type": "open_settings_at", "tab": "general"}], "urls": []}


def test_a_task_failure_that_mentions_a_proxy_is_never_a_live_failure():
    """The Live rows only match errors that lead with 'Live could not start:'."""
    if shutil.which("node") is None:  # pragma: no cover
        pytest.skip("node is not installed, so the table's own code cannot run")
    raws = [
        "Task failed: the proxy of the company network refused the connection",
        "Task failed: scrolling is not allowed on this page",
        "“scroll down” did not run: the proxy refused",
        "Live could not start: httpx.ConnectError: refused by proxy",
    ]
    got = run_node({"raws": raws, "actions": []})
    texts = [item["text"] for item in got["out"]]
    assert texts[0] == "The task failed before it finished.", texts
    assert texts[1] == "The task failed before it finished.", texts
    assert texts[2] == "Heffy could not run that request: the proxy refused.", texts
    assert texts[3].startswith("Live could not start because its connection"), texts


def rendered_rows() -> list[dict]:
    """One rendered panel result per NOTICE_TABLE row, with its sample raw."""
    samples = run_node({"raws": [raw for raw, _ in SAMPLES], "actions": []})
    rows = table()
    by_row: dict[int, dict] = {}
    for item in samples["out"]:
        by_row.setdefault(item["row"], item)
    assert set(by_row) == set(range(len(rows))), "every table row needs a sample to render"
    entries = [by_row[i] for i in range(len(rows))]
    rendered = run_rendered([item["raw"] for item in entries])
    return [{"index": i, "row": rows[i], "expect": entries[i], "rendered": rendered[i]} for i in range(len(rows))]


def test_every_notice_row_renders_at_most_one_button_with_its_table_label():
    """The panel's own draw code builds the notice DOM: one notice for a
    visible row, none for a hidden row, and at most one button whose label is
    the row's label."""
    if shutil.which("node") is None:  # pragma: no cover
        pytest.skip("node is not installed, so the panel's own code cannot run")
    for item in rendered_rows():
        row, expect, got = item["row"], item["expect"], item["rendered"]
        where = (item["index"], row["re"], expect["raw"])
        assert expect["action"] == row.get("action"), where
        assert expect["label"] == row.get("label", ""), where
        assert expect["hide"] == bool(row.get("hide")), where
        if expect["hide"]:
            assert got["notices"] == 0, where
        else:
            assert got["notices"] == 1, where
        assert len(got["buttons"]) <= 1, where
        if not expect["action"]:
            assert got["buttons"] == [], where
        else:
            assert len(got["buttons"]) == 1, where
            assert got["buttons"][0]["label"] == row["label"], where


def test_clicking_a_rendered_notice_button_posts_what_run_notice_action_posts():
    """Clicking the button the panel renders sends the same message as
    runNoticeAction, and a settings action names a tab and anchor that exist."""
    if shutil.which("node") is None:  # pragma: no cover
        pytest.skip("node is not installed, so the panel's own code cannot run")
    items = rendered_rows()
    actions = sorted({item["row"]["action"] for item in items if item["row"].get("action")})
    reference = run_node({"raws": [], "actions": actions})["nav"]
    for item in items:
        row = item["row"]
        action = row.get("action")
        if not action:
            continue
        where = (item["index"], row["re"], item["expect"]["raw"])
        buttons = item["rendered"]["buttons"]
        assert len(buttons) == 1, where
        sends = buttons[0]["sends"]
        nav = reference[action]
        want = nav["sends"] + [{"type": "ui_open_url", "url": url} for url in nav["urls"]]
        assert sends == want, (where, action, sends, want)
        if action.startswith("settings:"):
            parts = action[len("settings:") :].split(":")
            assert parts[0] in TABS, (where, action)
            if len(parts) > 1:
                assert parts[1] in ANCHORS or parts[1] in KEY_ENVS, (where, action)


def test_panel_do_it_click_posts_choose_start_mode_for_anthropic_only():
    """With only an Anthropic key saved, the real panel shows no notice or
    question, and clicking its Do it control posts choose_start_mode drive
    once, with no extra click."""
    if shutil.which("node") is None:  # pragma: no cover
        pytest.skip("node is not installed, so the panel's own code cannot run")
    got = run_panel_with_anthropic_key()
    assert got["found"], got
    assert got["modeGroups"] == 1, got
    assert got["hidden"] is False, got
    assert got["disabled"] is False, got
    assert got["noticesShown"] == 0, got
    assert got["confirmHidden"] is True, got
    assert [m for m in got["renderSends"] if m.get("type") == "ui_error"] == [], got
    assert got["sends"] == [{"type": "choose_start_mode", "mode": "drive"}], got
