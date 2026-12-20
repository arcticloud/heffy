"""027-ru-consent: Russian for the consent, confirmation and mode screens.

The table `ui/i18n/ru/consent.json` maps each English sentence of the
disclosure step, the confirmation cards, the mode picker and Settings >
General to its Russian. The reference values are pinned here exactly; the
English path through `LX.f` / `LX.tr` must stay byte-identical to the base
`sendingText` / `goesText`, which the Node check compares against the base
functions kept below.
"""

from __future__ import annotations

import json
import re

import pytest

from i18n_helpers import (
    js_text,
    load_layer_js,
    merged,
    node_available,
    ru_files,
    run_node,
)

needs_node = pytest.mark.skipif(not node_available(), reason="needs node")

REFERENCE = {
    "Nothing leaves your PC until you agree.": "Пока вы не согласитесь, с вашего компьютера ничего не уходит.",
    "Heffy reads your screen, your voice and the text of the app you are using on this PC only, while it is running.": (
        "Пока Heffy работает, он смотрит на ваш экран, слушает ваш голос и читает текст из приложения, которым вы "
        "пользуетесь. Всё это остаётся на этом компьютере."
    ),
    "Heffy sends your screen and the text of the app you are using to {0}, while it is running. Your voice stays on this PC.": (
        "Пока Heffy работает, ваш экран и текст из приложения, которым вы пользуетесь, уходят в {0}. Голос остаётся "
        "на этом компьютере."
    ),
    "Heffy sends your screen, your voice and the text of the app you are using to {0}, while it is running.": (
        "Пока Heffy работает, ваш экран, ваш голос и текст из приложения, которым вы пользуетесь, уходят в {0}."
    ),
    "I understand": "Я понимаю",
    "Heffy asks first": "Heffy спрашивает разрешения",
    "Don’t send": "Не отправлять",
    "Allow": "Разрешить",
    "No answer counts as No.": "Если вы не ответите, это будет отказом.",
    "Keep the file’s values": "Оставить значения из файла",
    "Use the safer values": "Взять безопасные значения",
    "Ask before sending, deleting, paying or entering a password": (
        "Спрашивать перед отправкой, удалением, оплатой и вводом пароля"
    ),
    "Everything else runs without asking. Off: Heffy never asks.": (
        "Всё остальное выполняется без вопросов. Если выключить, Heffy не будет спрашивать никогда."
    ),
    "I open apps, folders and links for you. Inside an app I only show what I would do, until you let me work in it.": (
        "Я открываю приложения, папки и ссылки. Внутри приложения я только показываю, что собираюсь делать, пока вы не "
        "разрешите мне в нём работать."
    ),
    "I need your OK once to act on your screen. Finish setup, or press Do it in the panel. Until then, I only show what I would do.": (
        "Мне нужно ваше согласие, один раз, чтобы действовать на вашем экране. Завершите настройку или нажмите "
        "«Сделай» в панели. А пока я только показываю, что собираюсь делать."
    ),
    "The Demo model is a scripted example, not a real model. Pick a real model before you ask me to do things.": (
        "Демо-модель выполняет заготовленный сценарий и не является настоящей моделью. Прежде чем просить меня что-то "
        "делать, выберите настоящую модель."
    ),
}


def test_the_consent_table_has_the_reference_entries():
    table = ru_files()["consent"]
    for key, value in REFERENCE.items():
        assert key in table, f"consent.json is missing {key!r}"
        assert table[key] == value, f"{key!r} is not the reference Russian"


def test_the_disclosure_in_english_is_unchanged():
    js = js_text()
    assert (
        "LX.f('Heffy sends your screen and the text of the app you are using to {0}, while it is running. Your voice stays on this PC.'"
        in js
    )
    assert (
        "LX.f('Heffy sends your screen, your voice and the text of the app you are using to {0}, while it is running.'"
        in js
    )
    assert (
        "Heffy reads your screen, your voice and the text of the app you are using on this PC only, while it is running."
        in js
    )
    assert "go('voice', 'I understand')" in js
    assert "LX.tr('Read the whole text first')" in js
    assert "LX.f('Sending {0} to {1}', LX.tr(what), listWords(r)) + LX.tr(stays)" in js
    assert "LX.f('Shared with {0} when you ask: {1}', listWords(r), LX.tr(what)) + LX.tr(stays)" in js
    assert (
        "LX.f(active ? 'Private: {0} only, sending to {1}' : 'Private: {0} only, goes to {1}', s.private_app, listWords(r))"
        in js
    )


def test_the_consent_values_keep_the_names_and_numbers():
    table = ru_files()["consent"]
    for key, value in table.items():
        for token in ("12", "15", "Esc"):
            if token in key:
                assert token in value, f"{key!r} lost {token!r}"
    assert table["Don’t send"] == "Не отправлять"
    cyr = r"[\u0400-\u04FF]"
    word_ty = re.compile(rf"(?<!{cyr})ты(?!{cyr})|(?<!{cyr})тебя(?!{cyr})")
    for key, value in table.items():
        assert not word_ty.search(value), f"{key!r} uses ты/тебя: {value!r}"


BASE_FUNCS = """  function listWords(a) {
    if (a.length <= 1) return a.join('');
    return a.slice(0, -1).join(', ') + ' and ' + a[a.length - 1];
  }
  function recipients(s, live) {
    const out = [];
    const add = (c) => { if (c && !out.includes(c)) out.push(c); };
    // Keep it on this PC: no key, no cloud speech and no Live (brainhost).
    if (providerOf(s.provider).vendor === 'local') return out;
    add(providerOf(s.provider).preset ? providerOf(s.provider).preset.co : (providerOf(s.provider).vendor === 'fake' ? null : providerOf(s.provider).vendor));
    // A DeepSeek brain with no key for the picked service turns speech into
    // text itself (speech_by_model): the voice goes to DeepSeek, named above.
    if (!s.voice_local && !(V && V.speech_by_model)) {
      // Where the voice goes: the speech-to-text service picked in Settings > Voice.
      const sv = sttVendor(s.stt);
      const svc = STT_SERVICES.find((x) => x.v === sv);
      if (svc) add(svc.v === 'gemini' ? 'Google' : svc.t);
      else if (sv === CUSTOM_STT) add('your own speech server');
      else if (String(s.stt).startsWith('openai')) add('OpenAI');
    }
    if (live) add(String(s.live_provider).startsWith('gemini') ? 'Google' : 'OpenAI');
    return out;
  }
  function sendingText(v) {
    const s = v.settings;
    const r = recipients(s, v.live_on);
    const active = !!(v.task || v.listening || v.live_on);
    const stays = s.voice_local ? '; your voice stays on this PC' : '';
    if (s.capture_mode === 'private') {
      const app = s.private_app;
      if (!app) return 'Private mode: pick an app to share in Settings';
      if (!r.length) return 'Private: only ' + app + ', and it stays on this PC';
      return active ? 'Private: sending only ' + app + ' to ' + listWords(r) + stays
        : 'Private: ' + app + ' only, shared with ' + listWords(r) + ' when you ask' + stays;
    }
    if (!r.length) return 'Your screen, voice and app text stay on this PC';
    const what = s.voice_local ? 'your screen and app text' : 'your screen, voice and app text';
    return active ? 'Sending ' + what + ' to ' + listWords(r) + stays : 'Shared with ' + listWords(r) + ' when you ask: ' + what + stays;
  }
  // The same, in a few words for the panel's foot; a click shows the sentence above.
  function goesText(v) {
    const s = v.settings;
    const r = recipients(s, v.live_on);
    const active = !!(v.task || v.listening || v.live_on);
    if (s.capture_mode === 'private') {
      if (!s.private_app) return 'Private mode: pick an app in Settings';
      if (!r.length) return 'Private: ' + s.private_app + ' only, on this PC';
      return 'Private: ' + s.private_app + ' only, ' + (active ? 'sending' : 'goes') + ' to ' + listWords(r);
    }
    if (!r.length) return 'Everything stays on this PC';
    return (active ? 'Sending to ' : 'Goes to ') + listWords(r);
  }
"""


@needs_node
def test_sending_and_goes_text_match_the_base_in_english_and_translate_in_russian(tmp_path):
    app = js_text()
    table = ru_files()["consent"]
    script = r"""
const assert = require('assert');
const makeI18n = new Function(__LAYER__ + '\nreturn makeI18n;')();
const app = __APP__;
const a = app.indexOf('  function listWords(a) {');
const b = app.indexOf('  const nowS = () => Date.now() / 1000;', a);
assert.ok(a > 0 && b > a, 'the listWords..goesText block is in app.js');
const cur = app.slice(a, b);
const base = __BASE__;
const table = __TABLE__;
const PRESET = { openrouter: 'OpenRouter' };
const providerOf = (spec) => {
  const i = String(spec || '').indexOf(':');
  const vendor = i < 0 ? spec : spec.slice(0, i);
  return { vendor, model: i < 0 ? '' : spec.slice(i + 1), preset: PRESET[vendor] ? { co: PRESET[vendor] } : null };
};
const sttVendor = (spec) => String(spec || '').split(':')[0];
const STT_SERVICES = [
  { v: 'groq', t: 'Groq' }, { v: 'assemblyai', t: 'AssemblyAI' }, { v: 'deepgram', t: 'Deepgram' },
  { v: 'gemini', t: 'Gemini' }, { v: 'openai', t: 'OpenAI' },
];
const CUSTOM_STT = 'custom-stt';
function make(block, lang) {
  const LX = makeI18n(lang === 'ru' ? table : {}, lang);
  const V = {};
  const fn = new Function('LX', 'V', 'providerOf', 'sttVendor', 'STT_SERVICES', 'CUSTOM_STT',
    block + '\nreturn { sendingText, goesText, listWords, recipients };');
  return { api: fn(LX, V, providerOf, sttVendor, STT_SERVICES, CUSTOM_STT), LX };
}
const SETTINGS = {
  provider: 'openrouter:google/gemini-3.1-flash-lite',
  voice_local: false,
  stt: 'openai:gpt-4o-mini-transcribe',
  capture_mode: 'full',
  private_app: null,
  live_on: false,
};
const cases = [];
for (const voice_local of [false, true]) {
  for (const remote of [true, false]) {
    for (const priv of [false, true]) {
      for (const active of [false, true]) {
        cases.push({
          name: [voice_local, remote, priv, active].join('-'),
          settings: Object.assign({}, SETTINGS, {
            voice_local,
            provider: remote ? SETTINGS.provider : 'local',
            capture_mode: priv ? 'private' : 'full',
            private_app: priv ? 'Notepad' : null,
          }),
          active,
        });
      }
    }
  }
}
cases.push({ name: 'private-no-app', settings: Object.assign({}, SETTINGS, { capture_mode: 'private', private_app: '' }), active: false });
cases.push({ name: 'custom-stt-active', settings: Object.assign({}, SETTINGS, { stt: 'custom-stt:http://x' }), active: true });
cases.push({ name: 'custom-stt-idle', settings: Object.assign({}, SETTINGS, { stt: 'custom-stt:http://x' }), active: false });
cases.push({ name: 'three-recipients', settings: Object.assign({}, SETTINGS, { stt: 'gemini:gemini-3.5-flash-lite', live_on: true }), active: true });
const enBase = make(base, 'en');
const enCur = make(cur, 'en');
const ruCur = make(cur, 'ru');
for (const c of cases) {
  const v = { settings: c.settings, live_on: !!c.settings.live_on, task: c.active ? { id: 't' } : null, listening: false };
  assert.strictEqual(enBase.api.sendingText(v), enCur.api.sendingText(v), 'English sendingText changed: ' + c.name);
  assert.strictEqual(enBase.api.goesText(v), enCur.api.goesText(v), 'English goesText changed: ' + c.name);
  assert.strictEqual(enCur.api.sendingText(v), enBase.api.sendingText(v), 'English stays identical');
  const ruSend = ruCur.api.sendingText(v);
  const ruGoes = ruCur.api.goesText(v);
  assert.match(ruSend, /[\u0400-\u04FF]/, 'Russian sendingText is not Russian: ' + c.name + ' -> ' + ruSend);
  assert.match(ruGoes, /[\u0400-\u04FF]/, 'Russian goesText is not Russian: ' + c.name + ' -> ' + ruGoes);
}
assert.deepStrictEqual(ruCur.LX.missing, [], 'every string of the block is in the table');
assert.deepStrictEqual(enCur.LX.missing, []);
process.stdout.write('ok');
"""
    script = (
        script.replace("__LAYER__", json.dumps(load_layer_js()))
        .replace("__APP__", json.dumps(app))
        .replace("__BASE__", json.dumps(BASE_FUNCS))
        .replace("__TABLE__", json.dumps(table, ensure_ascii=False))
    )
    assert run_node(script, tmp_path) == "ok"


SUMMARY_NOTE_KEYS = {
    "Say yes or no, or click.": "Скажите «да» или «нет» или нажмите кнопку.",
    "Click Allow. Voice can’t approve this.": "Нажмите «Разрешить». Голосом это подтвердить нельзя.",
}


def test_the_confirmation_note_lines_are_translated():
    table = ru_files()["consent"]
    for key, value in SUMMARY_NOTE_KEYS.items():
        assert table.get(key) == value


def test_the_table_merges_without_clashing_with_common():
    files = ru_files()
    assert len(files["consent"]) > 0
    assert set(files["consent"]) <= set(merged())
