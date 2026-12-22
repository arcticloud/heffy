// Heffy's language layer. English is the source text and the key: a string the
// table does not know is shown exactly as written. See TASK-027-i18n-COMMON.md.
'use strict';

function makeI18n(table, lang) {
  const exact = new Map();
  const patterns = [];
  const missing = [];
  const holeRe = () => /\{(\d+)\}/g;
  const literalLength = (key) => key.replace(holeRe(), '').length;
  const quote = (s) => s.replace(/[.*+?^$()|[\]\\{}]/g, '\\$&');
  const entries = table && typeof table === 'object' ? Object.entries(table) : [];
  for (const [key, value] of entries) {
    if (typeof value !== 'string' || !key || !value) continue;
    exact.set(key, value);
    // A key with holes can also match text built at run time, but only when
    // enough fixed words surround the holes that nobody's own text matches by
    // accident.
    if (key.search(holeRe()) >= 0 && literalLength(key) >= 12) {
      const parts = key.split(/\{(\d+)\}/);
      const slots = [];
      let src = '^';
      parts.forEach((p, i) => {
        if (i % 2) { src += '([\\s\\S]+?)'; slots.push(Number(p)); } else src += quote(p);
      });
      patterns.push({ re: new RegExp(src + '$'), slots, to: value, weight: literalLength(key) });
    }
  }
  // The most specific pattern (the most fixed characters) first.
  patterns.sort((a, b) => b.weight - a.weight);

  const fill = (template, args) => template.replace(holeRe(), (hole, i) => (args[Number(i)] === undefined ? hole : String(args[Number(i)])));
  const note = (s) => {
    if (lang === 'en' || missing.length >= 500 || !/[A-Za-z]{3}/.test(s) || /[\u0400-\u04FF]/.test(s) || missing.includes(s)) return;
    missing.push(s);
  };
  const lookup = (template) => {
    if (typeof template !== 'string' || lang === 'en') return template;
    const hit = exact.get(template);
    if (hit !== undefined) return hit;
    note(template);
    return template;
  };

  function tr(text) {
    if (typeof text !== 'string' || text === '' || lang === 'en') return text;
    const hit = exact.get(text);
    if (hit !== undefined) return hit;
    if (text.length <= 400) {
      for (const p of patterns) {
        const m = p.re.exec(text);
        if (!m) continue;
        const args = [];
        p.slots.forEach((n, g) => { args[n] = m[g + 1]; });
        return fill(p.to, args);
      }
    }
    note(text);
    return text;
  }
  function f(template, ...args) {
    const t = lookup(template);
    return typeof t === 'string' ? fill(t, args) : t;
  }
  function nodes(template, slots) {
    const t = lookup(template);
    const out = [];
    String(t).split(/\{([A-Za-z][\w-]*)\}/).forEach((part, i) => {
      if (i % 2 === 0) { if (part) out.push(part); }
      else if (slots && Object.prototype.hasOwnProperty.call(slots, part)) out.push(slots[part]);
    });
    return out;
  }
  // A string that is never translated (a language's own name). `tr` and the
  // sinks leave a String object alone because it is not `typeof 'string'`.
  const raw = (text) => new String(text);
  return { lang, tr, f, nodes, raw, missing };
}

const I18N = (() => {
  if (typeof document === 'undefined') return makeI18n({}, 'en');
  let table = {};
  try {
    table = JSON.parse(document.getElementById('i18n-data').textContent) || {};
  } catch (e) {
    table = {};
  }
  return makeI18n(table, document.documentElement.lang || 'en');
})();
