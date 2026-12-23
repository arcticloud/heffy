// Heffy: the panel, settings, history and onboarding pages.
// Plain modern JS, no build step. The shell posts {"type":"view", ...AppView,
// "ui": {...}}; the page posts UiAction JSON (contracts.rs) and a few ui_*
// messages of its own (src/ui/page.rs). Text from the view is only ever set
// with textContent; innerHTML is used for the static icons below.
'use strict';
(() => {
  const PAGE = document.documentElement.dataset.page;
  const WV = window.chrome && window.chrome.webview;
  // The language layer (ui/i18n.js is inlined before this script). Without it
  // (the Node tests load this file alone) every text stays English.
  const LX = typeof I18N !== 'undefined' ? I18N : {
    lang: 'en', missing: [],
    tr: (s) => s,
    f: (s, ...a) => String(s).replace(/\{(\d+)\}/g, (m, i) => (a[+i] === undefined ? m : a[+i])),
    nodes: (s, slots) => String(s).split(/\{([A-Za-z][\w-]*)\}/).map((p, i) => (i % 2 ? (slots || {})[p] : p)).filter((p) => p !== '' && p != null),
    raw: (s) => new String(s),
  };
  const TRANSLATED_ATTRS = new Set(['title', 'aria-label', 'placeholder', 'alt']);
  // What changes the agent's own safety (settings, keys, mode, the screen
  // sharing consent) goes only from a person's own input event: never from
  // an event a script made (isTrusted false) or from no event at all.
  // The voice step: setting up the wake word and checking a speech key.
  // The model step: picking the ChatGPT plan, signing in, forgetting a
  // server, and a check that carries a key or switches the model.
  const GUARDED = new Set(['save_settings', 'save_key', 'delete_key', 'set_mode', 'accept_disclosure',
    'use_subscription', 'connect_login', 'remove_custom', 'wake_setup', 'check_stt', 'restart_to_update', 'update_notice', 'check_updates', 'repair_home_access',
    /* 026-L6-diag-ui start */ 'export_diagnostics' /* 026-L6-diag-ui end */]);
  const guarded = (o) => GUARDED.has(o.type) || (o.type === 'connect_check' && (o.ping !== false || !!o.key));
  const byPerson = () => { const e = window.event; return !!(e && e.isTrusted); };
  const post = (o) => { if (WV) WV.postMessage(o); else console.log('->', JSON.stringify(o)); };
  const send = (o) => {
    if (guarded(o) && !byPerson()) { post({ type: 'ui_error', message: 'ignored ' + o.type + ': not from a real click or key' }); return; }
    post(o);
  };
  const root = document.getElementById('app');
  const report = (m) => send({ type: 'ui_error', message: String(m).slice(0, 500) });
  window.addEventListener('error', (e) => report(e.message + ' at ' + e.lineno + ':' + e.colno));
  window.addEventListener('unhandledrejection', (e) => report(e.reason));
  let V = null;
  let painted = false;
  const updaters = [];
  const on = (fn) => { updaters.push(fn); if (V) fn(V); return fn; };
  function render() {
    for (const f of updaters) {
      try { f(V); } catch (e) { report(e && e.stack || e); }
    }
  }

  // ---------------------------------------------------------------- DOM

  function h(tag, props, ...kids) {
    const el = document.createElement(tag);
    if (props) {
      for (const [k, v] of Object.entries(props)) {
        if (v == null || v === false) continue;
        if (k === 'class') el.className = v;
        else if (k === 'text') el.textContent = LX.tr(v);
        else if (k === 'style') for (const [p, x] of Object.entries(v)) el.style.setProperty(p, x);
        else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
        else if (k === 'value') el.value = v;
        else el.setAttribute(k, v === true ? '' : TRANSLATED_ATTRS.has(k) ? LX.tr(v) : v);
      }
    }
    for (const k of kids.flat(Infinity)) {
      if (k == null || k === false) continue;
      el.append(k instanceof Node ? k : document.createTextNode(typeof k === 'string' ? LX.tr(k) : String(k)));
    }
    return el;
  }
  const show = (el, yes) => el.classList.toggle('hidden', !yes);
  const setText = (el, t) => { const s = LX.tr(t); if (el.textContent !== s) el.textContent = s; };

  const I = {
    gear: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><circle cx="8" cy="8" r="2.2"/><path d="M8 1.5v1.6M8 12.9v1.6M14.5 8h-1.6M3.1 8H1.5M12.6 3.4l-1.1 1.1M4.5 11.5l-1.1 1.1M12.6 12.6l-1.1-1.1M4.5 4.5L3.4 3.4" stroke-linecap="round"/><circle cx="8" cy="8" r="4.6"/></svg>',
    mic: '<svg viewBox="0 0 16 16" fill="currentColor"><rect x="5.2" y="1.2" width="5.6" height="9" rx="2.8"/><path d="M3 7.6a5 5 0 0 0 10 0" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M8 12.6v2.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>',
    check: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 8.5l3 3 6-7"/></svg>',
    x: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M4.5 4.5l7 7M11.5 4.5l-7 7"/></svg>',
    warn: '<svg viewBox="0 0 16 16"><path d="M7.13 2.2a1 1 0 0 1 1.74 0l5.9 10.3a1 1 0 0 1-.87 1.5H2.1a1 1 0 0 1-.87-1.5z" fill="currentColor"/><path d="M8 6v3.6" stroke="var(--warn-ink, #fff)" stroke-width="1.6" stroke-linecap="round"/><circle cx="8" cy="11.6" r="0.95" fill="var(--warn-ink, #fff)"/></svg>',
    keyboard: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><rect x="1.5" y="4" width="13" height="8.5" rx="1.8"/><path d="M4 7h.01M6.5 7h.01M9 7h.01M11.5 7h.01M5 9.8h6" stroke-linecap="round" stroke-width="1.6"/></svg>',
    info: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="8" cy="8" r="6.3"/><path d="M8 7.3v4"/><circle cx="8" cy="4.9" r="0.4" fill="currentColor"/></svg>',
    cpu: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="4" y="4" width="8" height="8" rx="1.5"/><path d="M6.3 1.8V4M9.7 1.8V4M6.3 12v2.2M9.7 12v2.2M1.8 6.3H4M1.8 9.7H4M12 6.3h2.2M12 9.7h2.2" stroke-linecap="round"/></svg>',
    key: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="5.3" cy="10.7" r="3"/><path d="M7.5 8.5l6-6M11.2 4.8l1.6 1.6M9.6 6.4l1.3 1.3"/></svg>',
    shield: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M8 1.3l5.4 2v4.3c0 3.2-2.3 6-5.4 7-3.1-1-5.4-3.8-5.4-7V3.3z"/></svg>',
    command: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="4.2" width="13" height="7.6" rx="1.8"/><path d="M4.2 8h7.6" stroke-linecap="round"/></svg>',
    search: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><circle cx="7" cy="7" r="4.6"/><path d="M10.5 10.5l3.6 3.6"/></svg>',
    play: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M4.5 2.8v10.4c0 .6.7 1 1.2.6l8-5.2a.7.7 0 0 0 0-1.2l-8-5.2c-.5-.4-1.2 0-1.2.6z"/></svg>',
    back: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10 3L5 8l5 5"/></svg>',
    download: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2v8.5M4.5 7.3L8 10.8l3.5-3.5M2.5 13.5h11"/></svg>',
    monitor: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="1.5" y="2.3" width="13" height="9" rx="1.6"/><path d="M5.5 14h5M8 11.3V14" stroke-linecap="round"/></svg>',
    hand: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M5.6 2.2c.6 0 1 .4 1 1V7h.6V2.1c0-.6.4-1 1-1s1 .4 1 1V7h.6V2.9c0-.6.4-1 1-1s1 .4 1 1V8l.6-1c.3-.5 1-.7 1.5-.4.5.3.6.9.3 1.4l-2.3 4.2A4.5 4.5 0 0 1 9 14.8H8a4 4 0 0 1-4-4V3.2c0-.6.4-1 1-1z"/></svg>',
    lock: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M4.5 7V5.2a3.5 3.5 0 0 1 7 0V7h.3c.7 0 1.2.5 1.2 1.2v5c0 .7-.5 1.3-1.2 1.3H4.2c-.7 0-1.2-.6-1.2-1.3v-5C3 7.5 3.5 7 4.2 7zm1.6 0h3.8V5.2a1.9 1.9 0 0 0-3.8 0z"/></svg>',
    clock: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="8" cy="8" r="6.2"/><path d="M8 4.6V8l2.3 1.6"/></svg>',
    bolt: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"><path d="M9.2 1.5L3.6 9h4l-.8 5.5L12.4 7h-4l.8-5.5z"/></svg>',
    eye: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8 12.1 12.5 8 12.5 1.5 8 1.5 8z"/><circle cx="8" cy="8" r="2"/></svg>',
    left: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13 8H3M7 4L3 8l4 4"/></svg>',
    arrow: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3 8h10M9 4l4 4-4 4"/></svg>',
    plan: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"><rect x="1.8" y="3.5" width="12.4" height="9" rx="1.8"/><path d="M1.8 6.6h12.4M4.4 10h2.6" stroke-linecap="round"/></svg>',
    plane: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M1.2 6.9L14.6 1.6 11.3 14.4 7.9 10.9 6.4 14.2 5.7 9.6z"/><path d="M5.7 9.6l8.9-8-6.7 9.3" fill="none" stroke="rgba(0,0,0,.35)" stroke-width=".9" stroke-linejoin="round"/></svg>',
    sliders: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2 4.5h7M12.5 4.5H14M2 11.5h2M7.5 11.5H14"/><circle cx="10.8" cy="4.5" r="1.7"/><circle cx="5.8" cy="11.5" r="1.7"/></svg>',
    type: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M1.8 13l3.4-9.5h.6L9.2 13M3 9.8h5"/><path d="M10.6 8.2c.5-.6 1.2-.9 2-.9 1.2 0 1.9.7 1.9 1.9V13M14.5 10.4h-1.9c-1.1 0-1.8.6-1.8 1.4 0 .8.6 1.3 1.5 1.3 1 0 2.2-.7 2.2-2"/></svg>',
    stop: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="8" cy="8" r="6.2"/><rect x="5.6" y="5.6" width="4.8" height="4.8" rx=".8" fill="currentColor" stroke="none"/></svg>',
    power: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M8 1.8v6"/><path d="M4.6 4a5.4 5.4 0 1 0 6.8 0"/></svg>',
    cursor: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"><path d="M3 2l9.6 5.4-4.1 1.1-2 3.9z"/></svg>',
    pen: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M10.8 2.4l2.8 2.8-7.9 7.9-3.5.7.7-3.5z"/><path d="M9.3 3.9l2.8 2.8"/></svg>',
    globe: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><circle cx="8" cy="8" r="6.2"/><path d="M1.8 8h12.4M8 1.8c1.7 1.7 2.5 3.8 2.5 6.2S9.7 12.5 8 14.2C6.3 12.5 5.5 10.4 5.5 8S6.3 3.5 8 1.8z"/></svg>',
    chev: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M6 3.5L10.5 8 6 12.5"/></svg>',
    chevdown: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 6L8 10.5 12.5 6"/></svg>',
    pencil: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M11 2.6l2.4 2.4-7.6 7.6-3 .6.6-3z"/></svg>',
    person: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="8" cy="5.4" r="2.8"/><path d="M2.6 14c.6-2.7 2.8-4.3 5.4-4.3s4.8 1.6 5.4 4.3" stroke-linecap="round"/></svg>',
    ext: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M9 2.5h4.5V7M13.5 2.5L7.5 8.5M12 10v2.5c0 .6-.4 1-1 1H3.5c-.6 0-1-.4-1-1V5c0-.6.4-1 1-1H6"/></svg>',
  };
  const icon = (name, cls) => {
    const s = h('span', { class: 'icon' + (cls ? ' ' + cls : ''), 'aria-hidden': 'true' });
    s.innerHTML = I[name] || '';
    return s;
  };
  // The companions and the app mark come from the app as data
  // (companions/*.json, format in companions/README.md) and are drawn here as
  // SVG with the overlay's own motion maths (src/companion/mod.rs).
  const CD = (() => {
    try { return JSON.parse(document.getElementById('companion-data').textContent) || {}; } catch (e) { return {}; }
  })();
  // The picker's order: the family as the design shows it, any other after.
  const ORDER = ['paper-plane', 'paper-crane', 'paper-arrow', 'paw-cat', 'paw-dog', 'paw-gecko', 'hedgehog', 'robot-pincer', 'robot-glove'];
  const rank = (id) => { const i = ORDER.indexOf(id); return i < 0 ? ORDER.length : i; };
  const COMPANIONS = (Array.isArray(CD.companions) ? CD.companions : []).slice().sort((a, b) => rank(a.id) - rank(b.id));
  const companionOf = (id) => COMPANIONS.find((c) => c.id === id) || COMPANIONS[0] || null;
  // The drawings are not in the page: a traced companion weighs 400 to 700
  // KB and WebView2 loads about 1.4 MB of page. Each is asked for once
  // (ui_companion, a built-in id) and comes back over the bridge.
  const ART = new Map();
  const WAITING = new Map();
  function artOf(c, then) {
    if (ART.has(c.id)) return ART.get(c.id);
    if (!WAITING.has(c.id)) {
      WAITING.set(c.id, []);
      send({ type: 'ui_companion', id: c.id });
    }
    WAITING.get(c.id).push(then);
    return null;
  }
  // The plane's poses (a wave, celebrate, sleeping, fly-arc): drawings of
  // the art set, asked for the same way (ui_pose) and drawn still.
  const POSE_ART = new Map();
  const POSE_WAIT = new Map();
  function poseArt(name, then) {
    if (POSE_ART.has(name)) return POSE_ART.get(name);
    if (!POSE_WAIT.has(name)) {
      POSE_WAIT.set(name, []);
      send({ type: 'ui_pose', name });
    }
    POSE_WAIT.get(name).push(then);
    return null;
  }
  function gotPose(m) {
    const p = m.pose;
    if (typeof m.name !== 'string' || !p || !Array.isArray(p.full) || !Array.isArray(p.bounds) || p.bounds.length !== 4) return;
    POSE_ART.set(m.name, p);
    const list = POSE_WAIT.get(m.name) || [];
    POSE_WAIT.delete(m.name);
    for (const then of list) then();
  }
  // A pose in place of a figure: `fallback` (a companion figure or the mark)
  // shows while no pose is wanted, or until the wanted one has arrived. The
  // pose fits `width` CSS pixels, framed on what is drawn.
  function poseFigure(width, fallback) {
    const svg = sv('svg', { class: 'pfig', 'aria-hidden': 'true' });
    const el = h('span', { class: 'pose-wrap' }, svg, fallback.el);
    let want = null, drawn = null;
    const f = {
      el,
      get on() { return !!drawn && drawn === want; },
      set(name) {
        want = name || null;
        const p = want ? poseArt(want, () => { if (want === name) f.set(name); }) : null;
        show(svg, !!p);
        show(fallback.el, !p);
        if (!p || drawn === want) return f;
        drawn = want;
        const [x0, y0, x1, y1] = p.bounds;
        const pad = 0.03 * (x1 - x0);
        const vb = [x0 - pad, y0 - pad, x1 - x0 + 2 * pad, y1 - y0 + 2 * pad];
        svg.setAttribute('viewBox', vb.map((v) => +v.toFixed(1)).join(' '));
        svg.setAttribute('width', String(width));
        svg.setAttribute('height', String(Math.round(width * vb[3] / vb[2])));
        svg.replaceChildren(...p.full.map((l) => sv('g', null, shapeEls(l.shapes))));
        return f;
      },
    };
    return f;
  }
  function gotArt(m) {
    if (typeof m.id !== 'string' || !m.states || typeof m.states !== 'object' || !COMPANIONS.some((c) => c.id === m.id)) return;
    ART.set(m.id, m.states);
    const list = WAITING.get(m.id) || [];
    WAITING.delete(m.id);
    for (const then of list) then();
  }
  const SVGNS = 'http://www.w3.org/2000/svg';
  function sv(tag, attrs, kids) {
    const el = document.createElementNS(SVGNS, tag);
    for (const [k, v] of Object.entries(attrs || {})) if (v != null) el.setAttribute(k, String(v));
    if (kids) el.append(...kids);
    return el;
  }
  const shapeEls = (list) => (list || []).map((s) => sv('path', {
    d: s.d, fill: s.fill || 'none', stroke: s.stroke || null, 'stroke-width': s.stroke ? s.width : null,
    'stroke-linecap': s.stroke ? s.cap || 'butt' : null, 'stroke-linejoin': s.stroke ? s.join || 'miter' : null,
    'stroke-miterlimit': s.stroke ? 4 : null,
  }));
  // The app mark (the plane), drawn for its size like the icons: plainer when small.
  function mark(size) {
    const s = h('span', { class: 'mark', 'aria-hidden': 'true', style: { width: size + 'px', height: size + 'px' } });
    const m = CD.mark;
    if (!m) return s;
    const px = size * (window.devicePixelRatio || 1);
    const box = m.box || [256, 256];
    s.append(sv('svg', { viewBox: '0 0 ' + box[0] + ' ' + box[1], width: size, height: size }, shapeEls(px <= 24 ? m.small : px <= 48 ? m.medium : m.large)));
    return s;
  }

  // Motion: the same tracks, easing and maps as the overlay.
  const FACTOR = new Set(['scale', 'sx', 'sy', 'opacity']);
  function ease(e, u) {
    u = Math.min(1, Math.max(0, u));
    if (e === 'linear') return u;
    if (e === 'out') return 1 - Math.pow(1 - u, 3);
    if (e === 'in') return u * u * u;
    return u < 0.5 ? 4 * u * u * u : 1 - Math.pow(-2 * u + 2, 3) / 2;
  }
  function keysAt(k, t, e) {
    if (t <= k[0][0]) return k[0][1];
    for (let i = 1; i < k.length; i++) {
      if (t <= k[i][0]) return k[i - 1][1] + (k[i][1] - k[i - 1][1]) * ease(e, (t - k[i - 1][0]) / (k[i][0] - k[i - 1][0]));
    }
    return k[k.length - 1][1];
  }
  const jitter = (n) => { const x = Math.sin(n * 12.9898 + 4.1414) * 43758.5453; return x - Math.floor(x); };
  const everyStart = (n, lo, hi) => n * (lo + hi) / 2 + jitter(n) * (hi - lo) / 2;
  function trackValue(tr, t, mic) {
    t -= tr.delay || 0;
    if (tr.wave) {
      const s = tr.wave[0] * Math.sin(2 * Math.PI * (t / tr.wave[1] + tr.wave[2]));
      return FACTOR.has(tr.ch) ? 1 + s : s;
    }
    if (tr.mic) return tr.mic[0] + tr.mic[1] * Math.min(1, Math.max(0, mic));
    const k = tr.keys;
    if (!k || !k.length) return FACTOR.has(tr.ch) ? 1 : 0;
    const d = k[k.length - 1][0];
    if (tr.every) {
      const [lo, hi] = tr.every;
      for (let n = Math.floor(t / ((lo + hi) / 2)); n >= 1; n--) {
        const local = t - everyStart(n, lo, hi);
        if (local >= 0) return keysAt(k, local, tr.ease);
      }
      return k[0][1];
    }
    if (tr.loop) return keysAt(k, ((t % d) + d) % d, tr.ease);
    return keysAt(k, t, tr.ease);
  }
  const affMul = (a, b) => [a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3],
    a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]];
  function motion(tracks, pivot, heading, t, mic) {
    let dx = 0, dy = 0, fwd = 0, rot = 0, sc = 1, sx = 1, sy = 1, op = 1;
    for (const tr of tracks || []) {
      const v = trackValue(tr, t, mic);
      if (!isFinite(v)) continue;
      if (tr.ch === 'x') dx += v; else if (tr.ch === 'y') dy += v; else if (tr.ch === 'fwd') fwd += v; else if (tr.ch === 'rot') rot += v;
      else if (tr.ch === 'scale') sc *= v; else if (tr.ch === 'sx') sx *= v; else if (tr.ch === 'sy') sy *= v; else if (tr.ch === 'opacity') op *= v;
    }
    const hr = heading * Math.PI / 180;
    dx += fwd * Math.cos(hr);
    dy += fwd * Math.sin(hr);
    const r = rot * Math.PI / 180;
    const m = affMul(affMul(affMul([1, 0, 0, 1, -pivot[0], -pivot[1]], [sc * sx, 0, 0, sc * sy, 0, 0]),
      [Math.cos(r), Math.sin(r), -Math.sin(r), Math.cos(r), 0, 0]), [1, 0, 0, 1, pivot[0] + dx, pivot[1] + dy]);
    return [m, Math.min(1, Math.max(0, op))];
  }

  // One live drawing of a companion: `small` picks the cursor-size art, as
  // the overlay does at that size. The pages are dark, so the light rim is on.
  const FIGS = new Set();
  const STILL = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  let frameAsked = false;
  function companionFigure(opts) {
    const o = Object.assign({ id: null, state: 'idle', small: false, width: 96 }, opts);
    const svg = sv('svg', { class: 'cfig', 'aria-hidden': 'true' });
    const el = h('span', { class: 'cfig-wrap' });
    el.append(svg);
    let c = null, layers = [], start = 0, art = null;
    const f = {
      el,
      get id() { return c && c.id; },
      set(id, state) {
        const nc = companionOf(id == null ? (c && c.id) : id);
        const ns = state || o.state;
        if (nc === c && ns === o.state && layers.length) return f;
        c = nc;
        o.state = ns;
        start = performance.now();
        svg.replaceChildren();
        layers = [];
        if (!c) return f;
        svg.setAttribute('viewBox', viewOf().join(' '));
        size();
        // Until the drawings arrive the figure keeps its size, empty.
        const want = c;
        const states = artOf(c, () => { if (c === want && !layers.length) f.set(want.id, o.state); });
        if (!states) return f;
        art = states[o.state] || states.idle;
        for (const l of (o.small ? art.small : art.full)) {
          const g = sv('g', null, shapeEls(l.shapes));
          svg.append(g);
          layers.push({ l, g });
        }
        paint(STILL ? 1.2 : 0);
        if (!STILL) { FIGS.add(f); if (seen) ask(); }
        return f;
      },
      // Width in CSS pixels; the height follows the drawing.
      resize(w) { if (w !== o.width) { o.width = w; size(); } return f; },
      tick(now) { if (seen) paint((now - start) / 1000); return seen; },
    };
    let seen = false;
    // The canvas with room for the motion around it, or `o.crop` (x, y, w, h
    // in canvas units) for a close-up.
    function viewOf() {
      const [bw, bh] = c.box;
      const pad = 0.12 * bw;
      return o.crop || [-pad, -pad, bw + 2 * pad, bh + 2 * pad];
    }
    function size() {
      if (!c) return;
      const v = viewOf();
      svg.setAttribute('width', String(o.width));
      svg.setAttribute('height', String(Math.round(o.width * v[3] / v[2])));
    }
    if (window.IntersectionObserver) {
      new IntersectionObserver((es) => { seen = es[es.length - 1].isIntersecting; if (seen) ask(); }).observe(el);
    } else seen = true;
    function paint(t) {
      const mic = 0.5 + 0.4 * Math.sin(t * 8.3) * Math.sin(t * 2.1);
      const [fig, fop] = motion(art.motion, c.center, c.heading, t, mic);
      for (const { l, g } of layers) {
        const [m, op] = motion(l.motion, l.pivot, c.heading, t, mic);
        const a = affMul(m, fig);
        g.setAttribute('transform', 'matrix(' + a.map((x) => +x.toFixed(3)).join(' ') + ')');
        const v = op * fop;
        g.setAttribute('opacity', v >= 0.999 ? '1' : v.toFixed(3));
      }
    }
    return f.set(o.id, o.state);
  }
  function ask() {
    if (frameAsked || STILL) return;
    frameAsked = true;
    requestAnimationFrame(function frame(now) {
      frameAsked = false;
      // Only while one is on screen: a hidden tab or step costs nothing.
      let any = false;
      for (const f of FIGS) any = f.tick(now) || any;
      if (any) ask();
    });
  }

  // The states the picker can show, in the overlay's words.
  const CSTATES = [
    { v: 'idle', t: 'Idle' }, { v: 'listening', t: 'Listening' }, { v: 'thinking', t: 'Thinking' }, { v: 'acting', t: 'Working' },
    { v: 'asking', t: 'Asking' }, { v: 'done', t: 'Done' }, { v: 'stopped', t: 'Stopped' }, { v: 'error', t: 'Error' },
  ];

  // Settings > Companion and the onboarding step: one card per companion
  // plus "No companion", a large preview that plays every state, and the
  // companion at its real size next to the pointer on a light and a dark
  // window. A pick saves at once and the overlay changes with it.
  function CompanionPicker(compact) {
    const cards = h('div', { class: 'cpick', role: 'radiogroup', 'aria-label': 'Companion' });
    const cardEls = COMPANIONS.map((c) => {
      // The whole canvas: a traced set fills it to the edges, so a tighter
      // crop cuts the tail off.
      const fig = companionFigure({ id: c.id, state: 'idle', width: 130, crop: [0, 0, c.box[0], c.box[1]] });
      const card = h('button', { class: 'ccard', type: 'button', role: 'radio', onclick: () => save({ companion: c.id, show_buddy: true }) },
        h('span', { class: 'art' }, fig.el), h('span', { class: 'nm' }, c.name), h('span', { class: 'ds' }, c.blurb));
      card.addEventListener('mouseenter', () => fig.set(null, 'listening'));
      card.addEventListener('mouseleave', () => fig.set(null, 'idle'));
      cards.append(card);
      return { c, card };
    });
    const none = h('button', { class: 'ccard none', type: 'button', role: 'radio', onclick: () => save({ show_buddy: false }) },
      h('span', { class: 'art' }, h('span', { class: 'empty' })), h('span', { class: 'nm' }, 'No companion'),
      h('span', { class: 'ds' }, 'Nothing next to your pointer. The panel and the tray icon still show what Heffy is doing.'));
    cards.append(none);

    // The preview: the chosen companion, every state in turn until a state is picked.
    const big = companionFigure({ id: null, state: 'idle', width: compact ? 260 : 296 });
    const nearLight = companionFigure({ id: null, state: 'idle', small: true, width: 56 });
    const nearDark = companionFigure({ id: null, state: 'idle', small: true, width: 56 });
    let shown = 'idle', auto = true, timer = null;
    const chips = h('div', { class: 'cstates', role: 'radiogroup', 'aria-label': 'State' });
    const chipEls = CSTATES.map((s) => {
      const b = h('button', { class: 'chip', type: 'button', role: 'radio', onclick: () => { auto = false; showState(s.v); } }, s.t);
      chips.append(b);
      return b;
    });
    const play = link('Play all', () => { auto = true; showState('idle'); });
    function showState(v) {
      shown = v;
      clearTimeout(timer);
      const id = S().companion;
      for (const f of [big, nearLight, nearDark]) f.set(id, v);
      CSTATES.forEach((s, i) => chipEls[i].setAttribute('aria-checked', String(s.v === v)));
      show(play, !auto);
      if (auto && !STILL) timer = setTimeout(() => { if (auto) showState(CSTATES[(CSTATES.findIndex((s) => s.v === shown) + 1) % CSTATES.length].v); }, v === 'done' ? 2600 : 2200);
    }
    const near = (f, cls) => h('div', { class: 'cnear ' + cls }, f.el);
    const stage = h('div', { class: 'cstage' + (compact ? ' compact' : '') },
      h('div', { class: 'big' }, big.el),
      h('div', { class: 'cside' }, h('div', { class: 'cap' }, 'Real size, on a light and a dark window'), near(nearLight, 'light'), near(nearDark, 'dark')));
    const preview = h('div', { class: 'cpreview' }, stage, h('div', { class: 'row', style: { gap: '10px', 'flex-wrap': 'wrap' } }, chips, play));
    on(() => {
      const s = S();
      const off = s.show_buddy === false;
      const cur = off ? null : (companionOf(s.companion) || {}).id;
      for (const { c, card } of cardEls) card.setAttribute('aria-checked', String(c.id === cur));
      none.setAttribute('aria-checked', String(off));
      preview.classList.toggle('off', off);
      // The real size: the companion's length in points, as the overlay draws it.
      const c = companionOf(s.companion);
      if (c) {
        for (const f of [big, nearLight, nearDark]) f.set(c.id, shown);
        const w = Math.round(c.box[0] * (c.size / c.length) * 1.24);
        nearLight.resize(w);
        nearDark.resize(w);
      }
    });
    showState('idle');
    return h('div', { class: 'cpicker' }, cards, preview);
  }

  // The chosen companion in an onboarding picture, at its size on the desktop.
  function heroCompanion(state) {
    const f = companionFigure({ state, small: true, width: 56 });
    on(() => f.set(S().companion));
    return f;
  }


  // ---------------------------------------------------------------- words

  const NAMES = {
    0x08: 'Backspace', 0x09: 'Tab', 0x0D: 'Enter', 0x13: 'Pause', 0x14: 'Caps Lock', 0x1B: 'Esc', 0x20: 'Space',
    0x21: 'Page Up', 0x22: 'Page Down', 0x23: 'End', 0x24: 'Home', 0x25: 'Left', 0x26: 'Up', 0x27: 'Right', 0x28: 'Down',
    0x2C: 'Print Screen', 0x2D: 'Insert', 0x2E: 'Delete', 0x6A: 'Num *', 0x6B: 'Num +', 0x6D: 'Num -', 0x6E: 'Num .',
    0x6F: 'Num /', 0x91: 'Scroll Lock', 0xBA: ';', 0xBB: '=', 0xBC: ',', 0xBD: '-', 0xBE: '.', 0xBF: '/', 0xC0: '`',
    0xDB: '[', 0xDC: '\\', 0xDD: ']', 0xDE: "'",
  };
  function keyName(vk) {
    if ((vk >= 0x30 && vk <= 0x39) || (vk >= 0x41 && vk <= 0x5A)) return String.fromCharCode(vk);
    if (vk >= 0x60 && vk <= 0x69) return 'Num ' + (vk - 0x60);
    if (vk >= 0x70 && vk <= 0x87) return 'F' + (vk - 0x6F);
    return NAMES[vk] || null;
  }
  const MODIFIER_VKS = [16, 17, 18, 91, 92, 160, 161, 162, 163, 164, 165];
  function shortcutParts(s) {
    if (!s) return [];
    const p = [];
    if (s.win) p.push('Win');
    if (s.ctrl) p.push('Ctrl');
    if (s.alt) p.push('Alt');
    if (s.shift) p.push('Shift');
    if (s.vk) p.push(keyName(s.vk) || ('Key ' + s.vk));
    return p;
  }
  const fmtShortcut = (s) => shortcutParts(s).join('+');
  const sameShortcut = (a, b) => a && b && a.vk === b.vk && !!a.ctrl === !!b.ctrl && !!a.shift === !!b.shift && !!a.alt === !!b.alt && !!a.win === !!b.win;
  function partsOf(text) {
    const out = [];
    for (const p of String(text || '').split('+')) {
      if (p === '' && out.length) out[out.length - 1] += '+';
      else out.push(p);
    }
    return out.filter((x) => x !== '');
  }
  function keycaps(parts, cls) {
    const el = h('span', { class: 'keys' });
    parts.forEach((p, i) => {
      if (i) el.append(h('span', { class: 'plus' }, '+'));
      el.append(h('span', { class: 'keycap' + (cls ? ' ' + cls : '') }, p));
    });
    return el;
  }

  const MODES = [
    { v: 'dry-run', t: 'Dry-run', note: 'Shows what it would do. It still opens apps, folders and links you ask for directly.' },
    { v: 'background', t: 'Background', note: 'Opens apps and acts in the one you let it work in, while you keep working. Your pointer stays put.' },
    { v: 'drive', t: 'Drive', note: 'Uses your real mouse and keyboard. Move to take over.' },
    { v: 'guide', t: 'Guide', note: 'Explains, points and draws. It also opens apps, folders and links you ask for directly.' },
  ];
  // `model`: the one suggested until the person picks from the provider's list.
  const PROVIDERS = [
    { v: 'openrouter', t: 'OpenRouter', model: 'google/gemini-3.1-flash-lite', key: 'OPENROUTER_API_KEY', url: 'https://openrouter.ai/keys', host: 'openrouter.ai/keys', co: 'OpenRouter', d: 'One key, many models',
      about: 'One key for models from many companies, with prices shown for each.' },
    { v: 'openai', t: 'OpenAI', model: 'gpt-6-luna', key: 'OPENAI_API_KEY', url: 'https://platform.openai.com/api-keys', host: 'platform.openai.com', co: 'OpenAI', d: 'GPT models',
      about: 'GPT models, billed to your OpenAI API account. This is separate from a ChatGPT plan.' },
    { v: 'anthropic', t: 'Anthropic', model: 'claude-haiku-5-5', key: 'ANTHROPIC_API_KEY', url: 'https://platform.claude.com/keys/api-keys', host: 'platform.claude.com', co: 'Anthropic', d: 'Claude models',
      about: 'Claude models, billed to your Claude Console account. The monthly API credits of Max, Ultra and Team plans are spent here too.' },
    { v: 'gemini', t: 'Gemini', model: 'gemini-3.1-flash-lite', key: 'GEMINI_API_KEY', url: 'https://aistudio.google.com/apikey', host: 'aistudio.google.com', co: 'Google', d: 'Has a free tier',
      about: 'Google\u2019s models, with a key from Google AI Studio.',
      note: 'Google AI Studio has a free tier. On it, Google may use what you send, your screen included, to improve its products.' },
    { v: 'deepseek', t: 'DeepSeek', model: 'deepseek-flash', key: 'DEEPSEEK_API_KEY', url: 'https://platform.deepseek.com/api_keys', host: 'platform.deepseek.com', co: 'DeepSeek', d: 'DeepSeek models',
      about: 'DeepSeek\u2019s models, billed to your DeepSeek account.' },
    { v: 'groq', t: 'Groq', model: 'qwen/qwen3.8-27b', key: 'GROQ_API_KEY', url: 'https://console.groq.com/keys', host: 'console.groq.com', co: 'Groq', d: 'Very fast answers',
      about: 'Open models that answer very fast.',
      note: 'Only Groq\u2019s preview models read images, and Heffy needs one that does. Groq may change or remove preview models at short notice.' },
    { v: 'ollama', t: 'Ollama', model: 'qwen2.5vl:7b', key: null, url: 'https://ollama.com/download', host: 'ollama.com', co: null, d: 'On this PC, no key',
      about: 'A free app that runs open models on this PC. You download each model once in Ollama.' },
    { v: 'lmstudio', t: 'LM Studio', model: 'qwen2.5-vl-7b-instruct', key: null, url: 'https://lmstudio.ai', host: 'lmstudio.ai', co: null, d: 'On this PC, no key',
      about: 'A free app that runs open models on this PC. Load a model in LM Studio and turn on its local server.' },
  ];
  const KEY_NAMES = { OPENROUTER_API_KEY: 'OpenRouter', OPENAI_API_KEY: 'OpenAI', ANTHROPIC_API_KEY: 'Anthropic', GEMINI_API_KEY: 'Gemini', DEEPSEEK_API_KEY: 'DeepSeek', GROQ_API_KEY: 'Groq',
    ASSEMBLYAI_API_KEY: 'AssemblyAI', DEEPGRAM_API_KEY: 'Deepgram', CUSTOM_STT_API_KEY: 'Your speech server' };

  // How to get each provider's key, for setup and Settings alike. One table,
  // strict JSON between the two marks, so the test in src/ui/page.rs reads
  // it: `page` is the page the first step opens (the shell's allowlist has
  // its host), `open` that button's words, `steps` the rest (the first one
  // goes on after the button), `prefix` only where the provider documents
  // one, `money` one line about paying, `credit` what to do when the account
  // has no credit, `list` the grey line in "Which key do you have?",
  // `source` and `checked` where and when the steps were read.
  // KEY_HINTS begin
  const KEY_HINTS = {
    "openrouter": {"name": "OpenRouter", "a": "an OpenRouter", "page": "https://openrouter.ai/keys", "open": "Open openrouter.ai/keys", "steps": ["and sign in, or create an account.", "Create a key. Give it a name, and a credit limit if you want one.", "Copy the key and paste it here. OpenRouter shows the whole key only once."], "prefix": "sk-or-v1-", "money": "Some models are free, with a daily limit. For the others, add credits under Settings, Credits.", "credit": "Add credits on openrouter.ai under Settings, Credits, then press Try again.", "list": "One key for many models, some of them free", "source": "https://openrouter.ai/docs/api/reference/authentication", "checked": "2026-12-17"},
    "openai": {"name": "OpenAI", "a": "an OpenAI", "page": "https://platform.openai.com/api-keys", "open": "Open OpenAI’s API keys page", "steps": ["and sign in. Your first key needs a mobile number for a text check.", "Press Create new secret key, and leave the permissions at All.", "Copy the key and paste it here. OpenAI shows it only once.", "Under Billing, add a payment method and buy credits, at least $5."], "prefix": null, "money": "It works only after you buy credits. ChatGPT Plus does not include API use.", "credit": "Buy credits under Billing on platform.openai.com, then press Try again.", "list": "GPT models, needs paid credits", "source": "https://developers.openai.com/api/docs/quickstart", "checked": "2026-12-17"},
    "anthropic": {"name": "Anthropic", "a": "an Anthropic", "page": "https://platform.claude.com/keys/api-keys", "open": "Open the Claude Console", "steps": ["and sign in, or create an account.", "Press Create key. When it asks where your code runs, choose Somewhere else. The other tiles give no key.", "Name the key. Under Scope, pick a workspace, not Organization.", "Copy the key and paste it here. The Console shows it only once.", "If the account has no credits, buy some under Billing."], "prefix": "sk-ant-", "money": "It works only after you buy credits. A Claude plan does not pay for it, apart from the monthly API credits of Max, Ultra and Team.", "credit": "Buy credits under Billing in the Claude Console, then press Try again.", "list": "Claude models, needs paid credits", "source": "https://platform.claude.com/docs/en/get-api-key", "checked": "2026-12-17"},
    "gemini": {"name": "Gemini", "a": "a Gemini", "page": "https://aistudio.google.com/apikey", "open": "Open Google AI Studio", "steps": ["and sign in with your Google account.", "Accept the terms. A new account gets its first key on the API keys page by itself.", "No key there? Press Create API key and follow the dialog.", "Copy the key and paste it here. A new key can take a minute to start working."], "prefix": null, "money": "Free to start, with daily limits. Paid use needs billing in Google AI Studio.", "credit": "Google says a limit is used up. Wait for the daily reset, or set up billing in Google AI Studio, then press Try again.", "list": "Google’s models, has a free tier", "source": "https://aistudio.google.com/docs/api-key", "checked": "2026-12-17"},
    "deepseek": {"name": "DeepSeek", "a": "a DeepSeek", "page": "https://platform.deepseek.com/api_keys", "open": "Open the DeepSeek platform", "steps": ["and sign in, or create an account.", "On the API Keys page, create a new key.", "Copy the key and paste it here.", "Add money on the Top Up page. The key does not work with an empty balance."], "prefix": null, "money": "There is no free tier. You top up first, and the balance does not expire.", "credit": "Add money on the Top Up page on platform.deepseek.com, then press Try again.", "list": "DeepSeek’s models, you top up first", "source": "https://api-docs.deepseek.com/", "checked": "2026-12-17"},
    "groq": {"name": "Groq", "a": "a Groq", "page": "https://console.groq.com/keys", "open": "Open the Groq console", "steps": ["and sign in, or create an account.", "On the API Keys page, create a new key.", "Copy the key and paste it here."], "prefix": "gsk_", "money": "The free plan needs no payment method and has usage limits.", "credit": "Groq says a limit is used up. Wait a little, or add a payment method in the Groq console, then press Try again.", "list": "Very fast open models, has a free plan", "source": "https://console.groq.com/docs/quickstart", "checked": "2026-12-17"},
    "assemblyai": {"name": "AssemblyAI", "a": "an AssemblyAI", "page": "https://www.assemblyai.com/dashboard/api-keys", "open": "Open the AssemblyAI dashboard", "steps": ["and sign in, or sign up.", "In the sidebar, go to Workspace, Manage, API Keys.", "If a key is listed, copy it. If not, press Create New API Key, name it, press Create and copy it.", "Paste the key here."], "prefix": null, "money": "A new account gets $50 of free credit, no card needed. After that, you add a card and top up.", "credit": "Top up under Workspace, Settings, Billing, then check again.", "list": "Speech to text, $50 of free credit to start", "source": "https://www.assemblyai.com/docs/faq/how-to-get-your-api-key", "checked": "2026-12-17"},
    "deepgram": {"name": "Deepgram", "a": "a Deepgram", "page": "https://console.deepgram.com/", "open": "Open the Deepgram console", "steps": ["and sign in, or sign up.", "Pick your project at the top left, then Settings, API Keys.", "Press Create a New API Key, give it a name and press Create Key.", "Copy the key and paste it here, then press Got it. Deepgram shows it only once."], "prefix": null, "money": "A new account gets $200 of free credit, no card needed. Then you pay as you go.", "credit": "Add a payment method in the Deepgram console, then check again.", "list": "Speech to text, $200 of free credit to start", "source": "https://developers.deepgram.com/docs/create-additional-api-keys", "checked": "2026-12-17"}
  };
  // KEY_HINTS end
  const CUSTOM_LIST = 'A company gateway or your own OpenAI-compatible server';

  // "How to get this key": numbered steps, the first one a button. `fold`:
  // behind "How do I get a key?", open while `open()` says so until the
  // person toggles it. `short`: two steps and "Show all steps".
  function keyHelp(vendor, o) {
    o = o || {};
    const k = KEY_HINTS[vendor];
    if (!k) return null;
    let full = !o.short || k.steps.length <= 3;
    const list = h('ol', { class: 'kh-steps' });
    const more = link('Show all steps', () => { full = true; draw(); }, 'quiet kh-more');
    function draw() {
      list.replaceChildren(...k.steps.slice(0, full ? k.steps.length : 2).map((s, i) => h('li', null, h('span', { class: 'n', 'aria-hidden': 'true' }, i + 1 + '.'),
        h('span', null, i === 0 ? [link([k.open, icon('ext')], () => openUrl(k.page)), ' ', LX.tr(s)] : s))));
      show(more, !full);
    }
    draw();
    const facts = h('div', { class: 'kh-facts' },
      k.prefix ? h('div', null, 'The key starts with ', h('span', { class: 'mono kh-prefix' }, k.prefix), '.') : null,
      k.money ? h('div', null, k.money) : null);
    const body = h('div', { class: 'kh-body' }, list, more, facts);
    if (!o.fold) return h('div', { class: 'kh' }, h('div', { class: 'kh-title' }, 'How to get this key'), body);
    let chosen = null;
    const isOpen = () => (chosen == null ? !!(o.open && o.open()) : chosen);
    const toggle = h('button', { class: 'link quiet kh-toggle', type: 'button', 'aria-expanded': 'false', onclick: () => { chosen = !isOpen(); fold(); } },
      'How do I get a key?', icon('chevdown', 'chev'));
    function fold() { toggle.setAttribute('aria-expanded', String(isOpen())); show(body, isOpen()); }
    on(fold);
    return h('div', { class: 'kh fold' }, toggle, body);
  }

  // Whose key this looks like, by the longest documented prefix it starts
  // with. Only the start of the text is read, and nothing is shown back.
  function keyOwner(typed) {
    let best = null;
    for (const [v, k] of Object.entries(KEY_HINTS)) {
      if (k.prefix && typed.startsWith(k.prefix) && (!best || k.prefix.length > KEY_HINTS[best].prefix.length)) best = v;
    }
    return best;
  }
  // What to do next when a key check failed, from what the check knows:
  // the provider refused the key (and the text looks like another
  // provider's key, or not like this one's), or the account has no credit.
  // Null when the check's own message says it better.
  function keyAdvice(vendor, r, typed) {
    const k = KEY_HINTS[vendor];
    if (!k || !r || r.ok) return null;
    if (r.problem === 'credit') return { text: k.credit };
    if (r.problem !== 'key') return null;
    const owner = typed ? keyOwner(typed) : null;
    const mine = k.prefix && typed && typed.startsWith(k.prefix) ? k.prefix.length : 0;
    if (owner && owner !== vendor && KEY_HINTS[owner].prefix.length > mine) {
      const o = KEY_HINTS[owner];
      return { text: LX.f('This looks like {0} key, because it starts with “{1}”.', LX.tr(o.a), o.prefix), other: owner, then: LX.f(' or paste your {0} key.', k.name) };
    }
    if (k.prefix && typed && !typed.startsWith(k.prefix)) return { text: LX.f('{0} keys start with “{1}”, and this one does not. Copy the whole key again, or make a new one with the steps below.', k.name, k.prefix) };
    return { text: LX.f('{0} did not accept this key. Copy the whole key again, or make a new one with the steps below.', k.name) };
  }
  const LANGUAGES = [
    ['auto', 'Detect automatically'], ['en', 'English'], ['es', 'Spanish'], ['fr', 'French'], ['de', 'German'],
    ['pt', 'Portuguese (Brazil)'], ['ar', 'Arabic'], ['hi', 'Hindi'], ['zh', 'Chinese'], ['ja', 'Japanese'], ['ko', 'Korean'], ['ru', 'Russian'],
  ];
  const CLOUD_VOICES = ['alloy', 'ash', 'ballad', 'coral', 'echo', 'sage', 'shimmer', 'verse'];
  /* 027-live-picker start */
  const LIVE = [
    ['gemini-live:gemini-live-1', 'Gemini Live'],
    ['gemini-duplex:gemini-live-duplex-1', 'Gemini Live, talks and listens at once'],
    ['gemini-live:gemini-4-live', 'Gemini Live (older model)'],
    ['openai-realtime:gpt-realtime', 'OpenAI Realtime'],
  ];
  // One plain sentence under the picker for the choices that need it.
  const LIVE_NOTE = {
    'gemini-duplex:gemini-live-duplex-1': 'It keeps listening while it talks, so you can cut in at any moment. Google bills it by the minute, not by the word.',
    'gemini-live:gemini-4-live': 'The older Gemini Live model. Heffy uses it by itself when the newer one cannot connect.',
  };
  /* 027-live-picker end */
  const INSTANT = ['scroll down', 'next tab', 'zoom in', 'open Edge', 'again'];

  const providerOf = (spec) => {
    const i = String(spec || '').indexOf(':');
    const vendor = i < 0 ? spec : spec.slice(0, i);
    return { vendor, model: i < 0 ? '' : spec.slice(i + 1), preset: PROVIDERS.find((p) => p.v === vendor) || null };
  };
  // The mode a task really runs in, as the shell decides it
  // (`effective_mode` in src/controller/state.rs): Background acts only in
  // the one app shared in Private mode, and with none picked it runs as
  // Dry-run with the launch step, which opens an app, a folder or a link for
  // real; picking Drive is the OK, and the Demo model is a scripted example
  // (the brain's `scripted_ok`). `why` says what keeps the person's mode
  // from running as they picked it.
  const sharedApp = (s) => (s.capture_mode === 'private' && String(s.private_app || '').trim()) || '';
  function runsAs(s) {
    const m = s.mode || 'dry-run';
    if (m === 'background' && !sharedApp(s)) return { mode: 'launch', why: 'I open apps, folders and links for you. Inside an app I only show what I would do, until you let me work in it.' };
    if (m !== 'dry-run' && m !== 'guide' && providerOf(s.provider || '').vendor === 'fake') return { mode: m, why: 'The Demo model is a scripted example, not a real model. Pick a real model before you ask me to do things.' };
    return { mode: m, why: '' };
  }
  // The "All set" example, true to the mode the first task will run in.
  function readyLine(s, talk) {
    const name = s.wake_word || 'Heffy';
    const r = runsAs(s);
    const app = sharedApp(s);
    const ask = s.wake_on ? LX.f('Say \u201c{0}, open Notepad.\u201d ', name) : LX.f('Hold {0} and say \u201copen Notepad.\u201d ', talk);
    if (r.mode === 'launch') return ask + LX.tr('I open it, and Work in Notepad in the panel lets me act inside it.');
    if (r.mode === 'dry-run') return ask + LX.tr('I can open it for you. For other tasks, I’ll show what I would do.');
    if (r.mode === 'background') return s.wake_on ? LX.f('In {0}, say \u201c{1}, scroll down.\u201d Or hold {2} and tell me what to do there.', app, name, talk) : LX.f('In {0}, hold {1} and tell me what to do there.', app, talk);
    if (r.mode === 'guide') return (s.wake_on ? LX.f('Say \u201c{0}, where is the search box?\u201d', name) : LX.f('Hold {0} and ask where something is.', talk)) + LX.tr(' I will point, and you click.');
    return s.wake_on ? LX.f('Say \u201c{0}, open Notepad.\u201d Or hold {1} and talk.', name, talk) : LX.f('Hold {0} and talk, in any app.', talk);
  }
  const modeLine = (s) => runsAs(s).why || (MODES.find((m) => m.v === s.mode) || { note: '' }).note;
  // Live mode streams to its own model, with its own key.
  /* 027-live-picker start */
  const LIVE_KEY = { 'gemini-live': ['GEMINI_API_KEY', 'Gemini'], 'gemini-duplex': ['GEMINI_API_KEY', 'Gemini'], 'openai-realtime': ['OPENAI_API_KEY', 'OpenAI'] };
  /* 027-live-picker end */
  /* 026-B1-messages start */
  // Live talk is its own extra, never a sign that another model is needed.
  function liveState(s) {
    const spec = s.live_provider || '';
    const name = (LIVE.find((x) => x[0] === spec) || [spec, spec])[1];
    const need = LIVE_KEY[providerOf(spec).vendor];
    if (!spec) return { ready: false, name, vendor: null, text: 'Live talk needs a model.', button: null };
    if (need && !keySaved(need[0])) {
      const vendor = need[1];
      /* 027-ru-panel start */
      const template = /^[AEIOU]/.test(vendor) ? 'Live talk needs an {0} key.' : 'Live talk needs a {0} key.';
      return { ready: false, name, vendor, text: LX.f(template, vendor), button: LX.f('Add {0} key', vendor) };
      /* 027-ru-panel end */
    }
    return { ready: true, name, text: 'Live talk is ready.', button: null };
  }
  /* 026-B1-messages end */
  function speechName(spec) {
    const m = ((V && V.speech_models) || []).find((x) => x.spec === spec);
    if (m && m.name) return m.name;
    const [k, v] = String(spec).split(':');
    if (k === 'parakeet') return 'Parakeet ' + (v || '');
    if (k === 'whisper') return 'Whisper ' + String(v || '');
    return spec;
  }
  function speechNote(spec) {
    const m = ((V && V.speech_models) || []).find((x) => x.spec === spec);
    if (m && m.note) return m.note.replace(/\.$/, '');
    return 'Speech to text on this PC';
  }
  const sizeText = (mb) => mb ? (mb >= 1000 ? (mb / 1000).toFixed(1) + ' GB' : Math.round(mb) + ' MB') : '';
  // Another model is being downloaded or removed: one at a time.
  const wakeModel = (v) => (v.wake && v.wake.model) || {};
  const TALK_OPEN = 'Listening, just talk';
  const modelsBusy = (v) => (v.speech_models || []).concat([wakeModel(v)]).some((m) => m.progress != null || m.removing);
  // S22: who gets the audio after the name, and the speech model on this PC
  // to use instead when it goes to a cloud service.
  function wakeAudio(v) {
    const w = (v && v.wake) || {};
    if (!w.audio_to) return null;
    const offer = w.local_offer && ((v.speech_models || []).find((m) => m.spec === w.local_offer) || { name: w.local_offer });
    return h('div', { class: 'wake-audio' + (w.cloud ? ' cloud' : '') }, h('span', null, w.audio_to),
      offer ? button(LX.f('Use {0} on this PC instead', offer.name), 'small', () => save({ voice_local: true, speech_model: w.local_offer })) : null);
  }
  const WAKE_LINE = 'Say \u201CHeffy, open the browser\u201D. A small model on this PC listens for the name, and nothing leaves your computer until you say it.';
  // Everyday words a name may not be made of alone (S24): wake.COMMON_WORDS in the brain.
  const WAKE_COMMON = new Set(['hey', 'hello', 'hiya', 'yes', 'yeah', 'yep', 'yup', 'nope', 'okay', 'alright', 'sure', 'fine', 'good', 'great', 'cool', 'right', 'well', 'stop', 'wait', 'cancel', 'please', 'thanks', 'sorry', 'what', 'why', 'who', 'how', 'where', 'when', 'the', 'and', 'you', 'your', 'this', 'that', 'then', 'there', 'here', 'now', 'just', 'like', 'really', 'maybe', 'not', 'but', 'for', 'all', 'one', 'two', '\u043D\u0435\u0442', '\u0432\u043E\u0442', '\u0442\u0430\u043A', '\u044D\u0442\u043E', '\u043A\u0430\u043A', '\u0447\u0442\u043E', '\u0433\u0434\u0435', '\u043A\u0442\u043E', '\u0442\u0430\u043C', '\u0442\u0443\u0442', '\u0443\u0436\u0435', '\u0435\u0449\u0435', '\u0435\u0449\u0451', '\u043F\u0440\u0438\u0432\u0435\u0442', '\u043F\u043E\u043A\u0430', '\u043E\u043A\u0435\u0439', '\u0430\u0433\u0430', '\u0443\u0433\u0443', '\u0441\u0442\u043E\u043F', '\u0430\u043B\u043B\u043E', '\u0441\u043B\u0443\u0448\u0430\u0439', '\u0441\u043F\u0430\u0441\u0438\u0431\u043E', '\u043F\u043E\u0436\u0430\u043B\u0443\u0439\u0441\u0442\u0430', '\u0434\u0430\u0432\u0430\u0439', '\u043B\u0430\u0434\u043D\u043E', '\u0445\u043E\u0440\u043E\u0448\u043E', '\u043F\u043E\u043D\u044F\u0442\u043D\u043E', '\u043A\u043E\u0440\u043E\u0447\u0435', '\u0431\u043B\u0438\u043D', '\u043C\u043D\u0435', '\u043C\u0435\u043D\u044F', '\u0442\u0435\u0431\u044F', '\u0435\u0433\u043E', '\u043E\u043D\u0430', '\u043E\u043D\u0438', '\u043D\u0430\u0434\u043E', '\u043C\u043E\u0436\u043D\u043E', '\u043D\u0443\u0436\u043D\u043E', '\u0441\u0435\u0439\u0447\u0430\u0441', '\u043F\u043E\u0442\u043E\u043C', '\u0442\u043E\u0436\u0435', '\u043F\u0440\u043E\u0441\u0442\u043E', '\u043E\u0447\u0435\u043D\u044C', '\u0437\u0434\u0435\u0441\u044C', '\u0438\u0437\u0432\u0438\u043D\u0438']);
  // The name as the brain takes it (contracts.rs check_wake_word).
  function checkWakeWord(word) {
    const w = String(word || '').trim().split(/\s+/).filter(Boolean).join(' ');
    const letters = [...w].filter((c) => /\p{L}/u.test(c)).length;
    if (letters < 3 || letters > 20) return { err: 'The name needs 3 to 20 letters.' };
    const parts = w.split(/[ -]/);
    const all = (re) => parts.every((p) => p && re.test(p));
    if (!(all(/^[A-Za-z]+$/) || all(/^[\u0410-\u044F\u0401\u0451]+$/))) return { err: 'Use only Latin or only Cyrillic letters, with a space or hyphen between words.' };
    if (!/[AEIOUYaeiouy\u0410\u0415\u0401\u0418\u041E\u0423\u042B\u042D\u042E\u042F\u0430\u0435\u0451\u0438\u043E\u0443\u044B\u044D\u044E\u044F]/.test(w)) return { err: 'The name needs a vowel, or Heffy cannot hear it.' };
    if (parts.every((p) => WAKE_COMMON.has(p.toLowerCase()))) return { err: 'That word comes up in everyday speech, so Heffy would wake all the time. Pick a name people rarely say.' };
    return { w };
  }
  function listWords(a) {
    if (a.length <= 1) return a.join('');
    return LX.f('{0} and {1}', a.slice(0, -1).join(', '), a[a.length - 1]);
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
      else if (sv === CUSTOM_STT) add(LX.tr('your own speech server'));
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
      if (!app) return LX.f('Private mode: pick an app to share in Settings');
      if (!r.length) return LX.f('Private: only {0}, and it stays on this PC', app);
      return active ? LX.f('Private: sending only {0} to {1}', app, listWords(r)) + LX.tr(stays)
        : LX.f('Private: {0} only, shared with {1} when you ask', app, listWords(r)) + LX.tr(stays);
    }
    if (!r.length) return LX.f('Your screen, voice and app text stay on this PC');
    const what = s.voice_local ? 'your screen and app text' : 'your screen, voice and app text';
    return active ? LX.f('Sending {0} to {1}', LX.tr(what), listWords(r)) + LX.tr(stays)
      : LX.f('Shared with {0} when you ask: {1}', listWords(r), LX.tr(what)) + LX.tr(stays);
  }
  // The same, in a few words for the panel's foot; a click shows the sentence above.
  function goesText(v) {
    const s = v.settings;
    const r = recipients(s, v.live_on);
    const active = !!(v.task || v.listening || v.live_on);
    if (s.capture_mode === 'private') {
      if (!s.private_app) return LX.f('Private mode: pick an app in Settings');
      if (!r.length) return LX.f('Private: {0} only, on this PC', s.private_app);
      return LX.f(active ? 'Private: {0} only, sending to {1}' : 'Private: {0} only, goes to {1}', s.private_app, listWords(r));
    }
    if (!r.length) return LX.f('Everything stays on this PC');
    return LX.f(active ? 'Sending to {0}' : 'Goes to {0}', listWords(r));
  }

  const nowS = () => Date.now() / 1000;
  const pad = (n) => String(n).padStart(2, '0');
  const elapsed = (s) => Math.floor(s / 60) + ':' + pad(Math.floor(s % 60));
  function duration(s) {
    if (s < 10) return LX.f('{0} s', s.toFixed(1));
    if (s < 60) return LX.f('{0} s', Math.round(s));
    if (s < 3600) return LX.f('{0} min', Math.round(s / 60));
    return LX.f('{0} h', Math.round(s / 3600));
  }
  function ago(t) {
    const s = nowS() - t;
    if (s < 3600) return LX.f('{0} m', Math.max(1, Math.floor(s / 60)));
    if (s < 86400) return LX.f('{0} h', Math.floor(s / 3600));
    return new Date(t * 1000).toLocaleDateString(undefined, { weekday: 'short' });
  }
  const clock = (t) => new Date(t * 1000).toLocaleTimeString(LX.lang === 'ru' ? 'ru' : undefined, { hour: '2-digit', minute: '2-digit' });
  function ruPlural(n, one, few, many) {
    const last = n % 10, lastTwo = n % 100;
    return last === 1 && lastTwo !== 11 ? one : last >= 2 && last <= 4 && (lastTwo < 12 || lastTwo > 14) ? few : many;
  }
  function dayOf(t) {
    const d = new Date(t * 1000); const n = new Date();
    const start = new Date(n.getFullYear(), n.getMonth(), n.getDate()).getTime() / 1000;
    if (t >= start) return 'Today';
    if (t >= start - 86400) return 'Yesterday';
    return d.toLocaleDateString(LX.lang === 'ru' ? 'ru' : undefined, { day: 'numeric', month: 'short' });
  }
  const statusGlyph = (st) => (st === 'done' ? 'done' : st === 'working' || st === 'active' ? 'active' : 'failed');
  function glyph(kind) {
    const g = h('span', { class: 'glyph ' + kind, 'aria-hidden': 'true' });
    if (kind === 'done') g.innerHTML = I.check;
    if (kind === 'failed') g.innerHTML = I.x;
    return g;
  }
  const modeTitle = (m) => m === 'direct-open' ? 'Opened directly' : (MODES.find((x) => x.v === m) || { t: m }).t;
  // Tasks that ran on this PC with no AI model (task.updated `local`): the
  // History line and its tooltip.
  const LOCAL_KIND = {
    command: ['On this PC', 'Heffy ran this command itself. No AI model was asked.'],
    routine: ['Saved routine', 'A routine you saved. Heffy ran its commands itself, with no AI model.'],
    answer: ['Heffy\u2019s answer', 'Heffy answered this itself. No AI model was asked.'],
  };

  // Heffy's command list ("what can I say"), in any of its languages: a first
  // line, then "Group: <q>phrase</q>, <q>phrase</q> ..." lines, then a last
  // line. Each group becomes a label over its phrases; words between phrases
  // ("copies what Heffy sees") stay as text. Null when the text is not such
  // a list (a routine list, a saved-routine note): it shows as plain text.
  const QUOTES = { '\u201c': '\u201d', '\u00ab': '\u00bb', '\u201e': '\u201c', '\u300c': '\u300d', '\u2018': '\u2019' };
  const SEPARATOR = /^[\s,;\u060c\u3001\u3002\uff0c\uff1b]*$/;
  // The words after a phrase, without the comma and a short joining word
  // that only led to the next phrase (", and", "\u060c \u0648", ", \u0430").
  const noteText = (t) => t.replace(/[,;\u060c\u3001\uff0c\uff1b]\s*\S{1,3}\s*$/u, '')
    .replace(/^[\s,;\u060c\u3001\uff0c\uff1b]+|[\s,;\u060c\u3001\uff0c\uff1b]+$/gu, '');
  function commandGroup(line) {
    const chars = [...line];
    const at = chars.findIndex((c) => QUOTES[c]);
    if (at < 0) return null;
    const head = chars.slice(0, at).join('').trim();
    if (!/[:\uff1a]$/.test(head) || head.length > 48) return null;
    const open = chars[at], close = QUOTES[open];
    const says = [];
    let text = '', inside = false;
    for (const c of chars.slice(at)) {
      if (!inside && c === open) {
        if (says.length) says[says.length - 1].note = noteText(text);
        text = ''; inside = true;
      } else if (inside && c === close) { says.push({ say: text.trim(), note: '' }); text = ''; inside = false; }
      else text += c;
    }
    if (inside || !says.length) return null;
    says[says.length - 1].note = noteText(text);
    return { label: head.slice(0, -1).trim(), says };
  }
  function commandList(text) {
    const lines = String(text || '').split('\n').map((l) => l.trim()).filter(Boolean);
    const groups = lines.map(commandGroup);
    if (groups.filter(Boolean).length < 3) return null;
    const phrase = (p) => h('span', { class: 'say-phrase' }, p.say);
    return h('div', { class: 'say-list', dir: 'auto' }, ...lines.map((l, i) => {
      const g = groups[i];
      if (!g) return h('p', { class: i ? 'say-foot' : 'say-intro' }, l);
      // Phrases with words of their own ("copies what Heffy sees") get a row
      // each; plain phrases wrap side by side.
      const rows = g.says.some((p) => p.note)
        ? g.says.map((p) => h('div', { class: 'say-line' }, phrase(p), p.note ? h('span', { class: 'say-note' }, p.note) : null))
        : [h('div', { class: 'say-row' }, ...g.says.map(phrase))];
      return h('div', { class: 'say-group' }, h('div', { class: 'say-label' }, g.label), ...rows);
    }));
  }

  // ---------------------------------------------------------------- controls

  function button(label, cls, onclick, attrs) {
    return h('button', Object.assign({ class: 'btn' + (cls ? ' ' + cls : ''), type: 'button', onclick }, attrs || {}), label);
  }
  function link(label, onclick, cls) {
    return h('button', { class: 'link' + (cls ? ' ' + cls : ''), type: 'button', onclick }, label);
  }
  function openUrl(url) { send({ type: 'ui_open_url', url }); }
  function switchEl(label, get, set, disabled) {
    const el = h('button', { class: 'switch', role: 'switch', type: 'button', 'aria-label': label, onclick: () => set(!get()) });
    on(() => {
      el.setAttribute('aria-checked', String(!!get()));
      el.disabled = !!(disabled && disabled());
    });
    return el;
  }
  function segments(label, options, get, set, isDisabled) {
    const el = h('div', { class: 'segments', role: 'radiogroup', 'aria-label': label });
    const btns = options.map((o) => {
      const b = h('button', { type: 'button', role: 'radio', title: o.note || null, onclick: () => { if (!b.disabled) set(o.v); } }, o.t);
      el.append(b);
      return b;
    });
    on(() => {
      const cur = get();
      btns.forEach((b, i) => {
        b.setAttribute('aria-checked', String(options[i].v === cur));
        b.disabled = !!(isDisabled && isDisabled(options[i].v));
        b.title = LX.tr(b.disabled ? (options[i].off || 'Turn on Allow Drive mode in Settings first') : (options[i].note || ''));
      });
    });
    return el;
  }
  function selectEl(label, optionsFn, get, set, cls) {
    const el = h('select', { class: 'field' + (cls ? ' ' + cls : ''), 'aria-label': label, onchange: () => set(el.value) });
    let sig = '';
    on(() => {
      const opts = optionsFn();
      const s = JSON.stringify(opts);
      if (s !== sig) {
        sig = s;
        el.replaceChildren(...opts.map(([v, t]) => h('option', { value: v }, t)));
      }
      const v = get();
      if (document.activeElement !== el && el.value !== v) el.value = v;
    });
    return el;
  }
  function textField(label, get, set, attrs) {
    const el = h('input', Object.assign({ class: 'field', type: 'text', spellcheck: 'false', 'aria-label': label }, attrs || {}));
    el.addEventListener('change', () => set(el.value.trim()));
    el.addEventListener('keydown', (e) => { if (e.key === 'Enter') el.blur(); });
    on(() => { if (document.activeElement !== el) el.value = get() || ''; });
    return el;
  }

  // Settings edits: a local copy, saved whole on every change.
  let DRAFT = null;
  const S = () => DRAFT || (V && V.settings) || {};
  function save(patch) {
    DRAFT = Object.assign({}, S(), patch);
    send({ type: 'save_settings', settings: DRAFT });
    render();
  }

  // A settings row: an optional icon, the title and a line, the control.
  function row(title, desc, ctl, opts) {
    const lbl = h('div', { class: 'lbl' }, h('div', { class: 't' }, title), desc ? h('div', { class: 'd' }, desc) : null);
    return h('div', { class: 'r' + (opts && opts.cls ? ' ' + opts.cls : '') }, opts && opts.icon ? icon(opts.icon, 'ri') : null, lbl, ctl ? h('div', { class: 'ctl' }, ctl) : null);
  }
  function toggleRow(title, desc, key, disabled, ic) {
    const r = row(title, desc, switchEl(title, () => S()[key], (v) => save({ [key]: v }), disabled), { icon: ic });
    if (disabled) on(() => r.classList.toggle('disabled', !!disabled()));
    return r;
  }
  function group(title, ...rows) {
    return h('div', { class: 'group' }, title ? h('h3', null, title) : null, h('div', { class: 'rows' }, rows));
  }

  /* 026-B1-messages start */
  // Every notice the panel shows goes through this table: the raw text comes
  // from the controller or the brain, and each row says what the person reads
  // (one plain sentence, ending in a period) and the one button that fixes it
  // (a specific action id) or null when nothing needs doing. Rows marked
  // "hide" are messages with nothing for the person to do: they are never
  // shown as a banner. The Rust test notice_table_snapshot parses this JSON.
  const NOTICE_TABLE = [
    { "re": "^error audio\\b", "text": "Heffy could not hear you.", "action": null, "hide": true },
    { "re": "^error [a-z_]+ \\(\\d+ characters\\)$", "text": "Something went wrong.", "action": null, "hide": true },
    { "re": "^\\(\\d+ characters\\)$", "text": "Something went wrong.", "action": null, "hide": true },
    { "re": "^No speech heard\\.?$", "text": "Heffy heard no speech and kept listening.", "action": null, "hide": true },
    { "re": "^The Demo model", "text": "The Demo model only shows what it would do. Pick a real model to run tasks.", "action": "open_connect", "label": "Pick a real model" },
    { "re": "^Heffy has no Anthropic key", "text": "Heffy needs an Anthropic key to use this model.", "action": "settings:models:ANTHROPIC_API_KEY", "label": "Add Anthropic key" },
    { "re": "^Heffy has no OpenRouter key", "text": "Heffy needs an OpenRouter key to use this model.", "action": "settings:models:OPENROUTER_API_KEY", "label": "Add OpenRouter key" },
    { "re": "^Heffy has no OpenAI key", "text": "Heffy needs an OpenAI key to use this model.", "action": "settings:models:OPENAI_API_KEY", "label": "Add OpenAI key" },
    { "re": "^Heffy has no Gemini key", "text": "Heffy needs a Gemini key to use this model.", "action": "settings:models:GEMINI_API_KEY", "label": "Add Gemini key" },
    { "re": "^Heffy has no DeepSeek key", "text": "Heffy needs a DeepSeek key to use this model.", "action": "settings:models:DEEPSEEK_API_KEY", "label": "Add DeepSeek key" },
    { "re": "^Heffy has no Groq key", "text": "Heffy needs a Groq key to use this model.", "action": "settings:models:GROQ_API_KEY", "label": "Add Groq key" },
    { "re": "^Heffy has no (.+) key yet\\.", "text": "Heffy needs a $1 key to use this model.", "action": "settings:models", "label": "Add a key" },
    { "re": "^No key for OpenAI speech", "text": "Heffy needs an OpenAI speech key to turn your voice into text.", "action": "settings:models:OPENAI_API_KEY", "label": "Add OpenAI key" },
    { "re": "^No key for DeepSeek speech", "text": "Heffy needs a DeepSeek speech key to turn your voice into text.", "action": "settings:models:DEEPSEEK_API_KEY", "label": "Add DeepSeek key" },
    { "re": "^No key for Groq speech", "text": "Heffy needs a Groq speech key to turn your voice into text.", "action": "settings:models:GROQ_API_KEY", "label": "Add Groq key" },
    { "re": "^No key for Gemini speech", "text": "Heffy needs a Gemini speech key to turn your voice into text.", "action": "settings:models:GEMINI_API_KEY", "label": "Add Gemini key" },
    { "re": "^No key for AssemblyAI speech", "text": "Heffy needs an AssemblyAI speech key to turn your voice into text.", "action": "settings:models:ASSEMBLYAI_API_KEY", "label": "Add AssemblyAI key" },
    { "re": "^No key for Deepgram speech", "text": "Heffy needs a Deepgram speech key to turn your voice into text.", "action": "settings:models:DEEPGRAM_API_KEY", "label": "Add Deepgram key" },
    { "re": "^No key for .+ speech", "text": "Heffy needs a speech key to turn your voice into text.", "action": "settings:voice:models", "label": "Open voice settings" },
    { "re": "^No key for Anthropic\\b", "text": "Heffy needs an Anthropic key to use this model.", "action": "settings:models:ANTHROPIC_API_KEY", "label": "Add Anthropic key" },
    { "re": "^No key for OpenRouter\\b", "text": "Heffy needs an OpenRouter key to use this model.", "action": "settings:models:OPENROUTER_API_KEY", "label": "Add OpenRouter key" },
    { "re": "^No key for OpenAI\\b", "text": "Heffy needs an OpenAI key to use this model.", "action": "settings:models:OPENAI_API_KEY", "label": "Add OpenAI key" },
    { "re": "^No key for Gemini\\b", "text": "Heffy needs a Gemini key to use this model.", "action": "settings:models:GEMINI_API_KEY", "label": "Add Gemini key" },
    { "re": "^No key for DeepSeek\\b", "text": "Heffy needs a DeepSeek key to use this model.", "action": "settings:models:DEEPSEEK_API_KEY", "label": "Add DeepSeek key" },
    { "re": "^No key for Groq\\b", "text": "Heffy needs a Groq key to use this model.", "action": "settings:models:GROQ_API_KEY", "label": "Add Groq key" },
    { "re": "^No key for ([^.]{1,40})\\.", "text": "Heffy needs a $1 key to use this model.", "action": "settings:models", "label": "Add a key" },
    { "re": "^No DeepSeek speech key", "text": "Heffy needs a DeepSeek speech key to turn your voice into text.", "action": "settings:models:DEEPSEEK_API_KEY", "label": "Add DeepSeek key" },
    { "re": "^No AssemblyAI speech key", "text": "Heffy needs an AssemblyAI speech key to turn your voice into text.", "action": "settings:models:ASSEMBLYAI_API_KEY", "label": "Add AssemblyAI key" },
    { "re": "^No Deepgram speech key", "text": "Heffy needs a Deepgram speech key to turn your voice into text.", "action": "settings:models:DEEPGRAM_API_KEY", "label": "Add Deepgram key" },
    { "re": "^No speech key\\. See Settings\\.$", "text": "Heffy needs the key of your speech server to turn your voice into text.", "action": "settings:models:CUSTOM_STT_API_KEY", "label": "Add the speech key" },
    { "re": "^Speech to text was set to (.+), but no (.+) is saved", "text": "The key for $2 is not saved, so Heffy turns your voice into text on this PC now.", "action": "settings:models", "label": "Open model settings" },
    { "re": "^Live could not start: .*[Nn]o Gemini API key", "text": "Live talk needs a Gemini key.", "action": "settings:models:GEMINI_API_KEY", "label": "Add Gemini key" },
    { "re": "^Live could not start: .*no OpenAI API key", "text": "Live talk needs an OpenAI key.", "action": "settings:models:OPENAI_API_KEY", "label": "Add OpenAI key" },
    { "re": "^Live could not start: .*(python-socks|InvalidProxy|ImportError|ConnectError|ConnectionError|TimeoutError|proxy)", "text": "Live could not start because its connection did not work. Check the network or the Live key in Settings.", "action": "settings:models", "label": "Open model settings" },
    { "re": "^Live could not start: .*not allowed", "text": "Live is not allowed with this brain's settings.", "action": "settings:models:brain", "label": "Open model settings" },
    { "re": "^Live could not start:", "text": "Live could not start. Check the Live model and its key in Settings.", "action": "settings:models", "label": "Open model settings" },
    { "re": "^live session closed$", "text": "Live stopped because the connection to the brain closed.", "action": null },
    { "re": "^Stop wake listening before starting Live\\.?$", "text": "Stop listening for the name before starting Live.", "action": null },
    { "re": "^Your voice stays on .+: Live mode would stream", "text": "Live is off because your voice stays on this computer.", "action": null },
    { "re": "^Live sends your voice to a model on the internet", "text": "Live is off because Heffy runs on this PC without sending your voice to a model.", "action": "settings:models:brain", "label": "Change brain" },
    { "re": "^Live sends your voice to its model\\. Turn off local voice", "text": "Live is off while your voice stays on this PC.", "action": "settings:voice:models", "label": "Open voice settings" },
    { "re": "^The brain keeps voice on this computer: Live is off\\.?$", "text": "Live is off because this brain keeps your voice on this PC.", "action": null },
    { "re": "^Copied$", "text": "Answer copied to the clipboard.", "action": null },
    { "re": "^Could not copy", "text": "Heffy could not copy the answer. Try Copy again.", "action": null },
    { "re": "^Inserted$", "text": "Heffy typed the answer into your app.", "action": null },
    { "re": "^Insert did not run$", "text": "Heffy could not type the answer.", "action": null },
    { "re": "^Dry run: planned, nothing typed$", "text": "Heffy only planned the typing, so nothing was typed.", "action": null },
    { "re": "^Stop the task first: Heffy does not change (.+) while", "text": "Stop the running task first, then try again.", "action": "stop", "label": "Stop task" },
    { "re": "^Unknown speech model", "text": "Heffy could not find that speech model.", "action": "settings:voice:models", "label": "Open speech settings" },
    { "re": "^Unknown mode|^Unknown start mode", "text": "That choice is not available.", "action": null },
    { "re": "^Wait for the speech model being downloaded or removed first\\.$", "text": "Wait for the speech model to finish first.", "action": null },
    { "re": "^There is no speech model left on this PC", "text": "Heffy cannot hear you until you download a speech model.", "action": "settings:voice:models", "label": "Download a speech model" },
    { "re": "^Speech to text did not work, and no speech model is on this PC", "text": "Speech to text did not work, and Heffy has no speech model on this PC to use instead.", "action": "settings:voice:models", "label": "Download a speech model" },
    { "re": "^I can\u2019t hear you yet: .+ is still downloading\\.$", "text": "The speech model is still downloading. Heffy will hear you when it is ready.", "action": null },
    { "re": "^I can\u2019t hear you yet: the speech model (.+) is not on this PC", "text": "Heffy cannot hear you yet because the speech model $1 is not on this PC.", "action": "settings:voice:models", "label": "Choose a speech model" },
    { "re": "^Settings were not saved", "text": "Heffy could not save the settings. Try again.", "action": null },
    { "re": "^Heffy uses the model on this PC now\\.", "text": "Heffy uses the model on this PC now. Pick another brain in Settings, then remove it.", "action": "settings:models:brain", "label": "Open model settings" },
    { "re": "^Heffy cannot connect (.+)\\.$", "text": "Heffy could not connect to $1.", "action": null },
    { "re": "^That model name has spaces", "text": "That model name is not valid.", "action": "open_connect", "label": "Change model" },
    { "re": "^Turn on Drive in Settings first", "text": "Allow Drive mode in Settings first, because it moves your mouse and types for you.", "action": "settings:general:safety", "label": "Allow Drive mode" },
    { "re": "^I do the tasks you ask for now\\.", "text": "Heffy does tasks now and still asks before deleting, sending, paying, passwords, settings, installing or running commands.", "action": null },
    { "re": "^I can now work in the app you shared\\.", "text": "Heffy can now work in the app you shared and still asks before risky steps.", "action": null },
    { "re": "^Background mode is on\\. Choose an app in Settings", "text": "Background mode is on. Pick an app in Settings so Heffy can work inside it.", "action": "settings:general:app", "label": "Pick an app" },
    { "re": "^I work inside (.+) now\\. Settings", "text": "Heffy works inside $1 now.", "action": "settings:general:app", "label": "Change app" },
    { "re": "^Your speech server has a new address", "text": "Heffy removed the old key because your speech server has a new address.", "action": "settings:models:CUSTOM_STT_API_KEY", "label": "Save the key" },
    { "re": "^Heffy stopped; starting it again \\(\\d+ of \\d+\\)\\.$", "text": "Heffy stopped and is starting again.", "action": null },
    { "re": "^Heffy keeps stopping\\. Fix the problem above", "text": "Heffy keeps stopping. Press Retry to start it again.", "action": "retry_brain", "label": "Retry" },
    { "re": "^Heffy's memory file was not written", "text": "Heffy started with empty memory because the memory file came from an older version or was changed outside Heffy.", "action": null },
    { "re": "^Heffy's routines file was not written", "text": "Heffy started with empty saved routines because the routines file came from another version.", "action": null },
    { "re": "^Heffy's settings file was changed outside Heffy", "text": "Your settings file was changed outside Heffy, so Heffy kept the values you chose.", "action": null },
    { "re": "^Another program holds Heffy's start-up lock", "text": "Another program briefly blocked Heffy's start, so Heffy started anyway.", "action": null },
    { "re": "^Not connected to the brain\\.?$", "text": "Heffy is not connected to its brain yet.", "action": "retry_brain", "label": "Retry" },
    { "re": "^Your microphone is muted in Windows, so Heffy cannot hear its name\\.?$", "text": "Windows has your microphone muted, so Heffy cannot hear its name.", "action": "mic_sound", "label": "Open sound settings" },
    { "re": "^No sound from the microphone: Heffy cannot hear its name\\.?$", "text": "No sound is coming from your microphone, so Heffy cannot hear its name.", "action": "mic_sound", "label": "Check microphone" },
    { "re": "^The microphone stopped, so Heffy no longer listens for its name\\.?$", "text": "Your microphone stopped, so Heffy stopped listening for its name.", "action": "wake_setup", "label": "Try again" },
    { "re": "^Your microphone is muted in Windows\\. Unmute", "text": "Windows has your microphone muted, so Heffy cannot hear you.", "action": "mic_sound", "label": "Open sound settings" },
    { "re": "^Could not start the microphone|^Microphone unavailable", "text": "Heffy could not open your microphone.", "action": "mic_privacy", "label": "Open microphone settings" },
    { "re": "^Heffy is testing its name\\. Wait", "text": "Heffy is testing its name. Wait for the result or press Cancel.", "action": null },
    { "re": "^Heffy cannot listen for its name: (.+)$", "text": "Heffy cannot listen for its name: $1.", "action": "settings:voice:test-name", "label": "Check the name" },
    { "re": "^Heffy is not taking screenshots: (.+)$", "text": "Heffy stopped clicking and typing because it cannot see the screen safely.", "action": "stop", "label": "Stop task" },
    { "re": "^Speech recognized\\. Task did not start\\.$", "text": "Heffy heard you, but the task did not start.", "action": null },
    { "re": "^Heffy can\u2019t think right now: (.+)$", "text": "Heffy cannot think right now: $1", "action": "open_connect", "label": "Set up the model" },
    { "re": "^Invalid event or busy session$", "text": "Something went wrong.", "action": null, "hide": true },
    { "re": "^That task is no longer in History\\.$", "text": "That task is no longer in History.", "action": null },
    { "re": "^Heard stop\\. Could not stop the task\\.$", "text": "Heffy heard \u201cstop,\u201d but could not stop the task.", "action": "stop", "label": "Stop task" },
    { "re": "^(Too long \\(|Over \\d+ s\\.|That was \\d+ s of speech)", "text": "That was too long. Say it in shorter parts.", "action": null },
    { "re": "^Still transcribing, try again\\.?$|^Heffy is still finishing that request\\.?$", "text": "Heffy is still finishing that request. Try again in a moment.", "action": null },
    { "re": "^No audio: hold the talk keys\\.?$|^Hold the talk keys while you speak\\.?$", "text": "Hold the talk keys while you speak.", "action": null },
    { "re": "^Private mode inserts only into the shared app", "text": "Heffy can only type into the app you shared.", "action": "settings:general:app", "label": "Pick the app" },
    { "re": "^\u201c.*\u201d did not run: (.+)$", "text": "Heffy could not run that request: $1.", "action": null },
    { "re": "^Stopped: \u201cstop\u201d was heard after the name(.*)$", "text": "Heffy stopped because it heard \u201cstop\u201d after its name$1", "action": null },
    { "re": "^Stopped after \\d+ turns? without finishing", "text": "Heffy stopped after many steps without finishing the task.", "action": null },
    { "re": "^Stopped: the same actions kept repeating without progress$", "text": "Heffy stopped because the same steps kept repeating without progress.", "action": null },
    { "re": "^Task exceeded its time limit\\.?$", "text": "The task took too long and stopped.", "action": null },
    { "re": "^Task failed:", "text": "The task failed before it finished.", "action": null },
    { "re": "^Task stopped", "text": "Heffy stopped the task.", "action": null },
    { "re": "^Task ended without verification", "text": "Heffy could not confirm the task finished, so it stopped.", "action": null },
    { "re": "^Model call failed \\(", "text": "The model could not answer, so the task stopped.", "action": null },
    { "re": "^Stop the current task first\\. Heffy closes to install the update\\.$", "text": "Stop the task, then try the update again.", "action": "stop", "label": "Stop task" },
    { "re": "^Could not start the preview", "text": "Heffy could not show what it planned.", "action": null },
    { "re": "^Unknown ", "text": "That choice is not available.", "action": null },
    { "re": "^Hold Ctrl\\+Shift\\+Space to talk", "text": "Ctrl+Space switches the keyboard language on this PC, so hold Ctrl+Shift+Space to talk.", "action": "settings:system:shortcuts", "label": "Change shortcut" },
    { "re": "^(.+) can't be the talk shortcut: (.+)\\.$", "text": "$1 cannot be the talk shortcut: $2.", "action": "settings:system:shortcuts", "label": "Change shortcut" },
    { "re": "^(.+) can't open Heffy: (.+)\\.$", "text": "$1 cannot open Heffy: $2.", "action": "settings:system:shortcuts", "label": "Change shortcut" },
    { "re": "^(.+) is set for both talking and opening Heffy", "text": "That key is set for both talking and opening Heffy. Choose two different keys.", "action": "settings:system:shortcuts", "label": "Change shortcuts" }
  ];
  function noticePeriod(t) {
    const s = String(t == null ? '' : t).trim();
    return /[.!?]$/.test(s) ? s : s + '.';
  }
  function noticeView(raw) {
    const n = String(raw == null ? '' : raw);
    for (const row of NOTICE_TABLE) {
      const m = n.match(new RegExp(row.re));
      if (!m) continue;
      const sub = (s) => String(s || '').replace(/\$(\d+)/g, (_, i) => (m[+i] || '').trim());
      return { hide: !!row.hide, text: noticePeriod(sub(row.text)), action: row.action || null, label: sub(row.label || '') };
    }
    // An unmatched notice is never shown raw: one plain sentence and a way
    // to open Settings, where the person can see what needs doing.
    return { hide: false, text: 'Heffy ran into an unexpected problem.', action: 'settings:general', label: 'Open settings' };
  }
  function runNoticeAction(id) {
    if (!id) return;
    if (id.startsWith('settings:')) { send({ type: 'open_settings_at', tab: id.slice('settings:'.length) }); return; }
    if (id === 'open_connect') { send({ type: 'open_connect' }); return; }
    if (id === 'retry_brain') { send({ type: 'retry_brain' }); return; }
    if (id === 'stop') { send({ type: 'stop' }); return; }
    if (id === 'wake_setup') { send({ type: 'wake_setup' }); return; }
    if (id === 'open_onboarding') { send({ type: 'open_onboarding' }); return; }
    if (id === 'open_history') { send({ type: 'open_history' }); return; }
    if (id === 'mic_privacy') { openUrl('ms-settings:privacy-microphone'); return; }
    if (id === 'mic_sound') { openUrl('ms-settings:sound'); }
  }
  /* 026-B1-messages end */

  // ---------------------------------------------------------------- Panel

  // Settings > Appearance: the text size and font of the panel and the pill.
  const TEXT_SIZES = [{ v: 'small', t: 'Small' }, { v: 'default', t: 'Default' }, { v: 'large', t: 'Large' }, { v: 'xlarge', t: 'Extra large' }];
  const FONTS = [
    { v: 'system', t: 'Segoe UI Variable', d: 'The Windows font' },
    { v: 'atkinson', t: 'Atkinson Hyperlegible', d: 'Letters that never look alike' },
    { v: 'lexend', t: 'Lexend', d: 'Wide and easy to follow' },
    { v: 'source-sans', t: 'Source Sans 3', d: 'Narrow, fits more words' },
  ];
  const sizeOf = (s) => (TEXT_SIZES.some((x) => x.v === (s && s.text_size)) ? s.text_size : 'default');
  const fontOf = (s) => (FONTS.some((x) => x.v === (s && s.font)) ? s.font : 'system');
  function typeClass(el, s) {
    for (const x of TEXT_SIZES) el.classList.toggle('ts-' + x.v, x.v === sizeOf(s));
    for (const x of FONTS) el.classList.toggle('pf-' + x.v, x.v === fontOf(s));
  }
  // The tallest the panel grows: a 1366 x 768 screen above the taskbar, or less.
  const PANEL_MAX = () => Math.max(320, Math.min(696, ((window.screen && window.screen.availHeight) || 720) - 24));

  // A Yes or No a person gives with the mouse. Only a real click from the
  // mouse answers: a synthetic event is ignored, a key on a focused button
  // does nothing (the buttons take no focus), the shell checks the click was
  // not posted by a program, and nothing answers before `ready()` says so.
  // `opts.base` is the button's class (default "btn"), `opts.attrs` more
  // attributes, and `opts.plain` the message a key press on a button that
  // can take focus sends (the shell takes it as synthetic: it quits, it
  // never installs).
  function answerButtons(gen, ready) {
    return (label, cls, action, opts) => {
      const o = opts || {};
      const b = h('button', Object.assign({ class: (o.base || 'btn') + (cls ? ' ' + cls : ''), type: 'button' }, o.plain ? {} : { tabindex: '-1' }, o.attrs || {}), label);
      let down, up;
      const mouse = e => e.isTrusted && e.isPrimary && e.pointerType === 'mouse' && e.button === 0;
      const point = e => [e.clientX / window.innerWidth, e.clientY / window.innerHeight];
      b.addEventListener('mousedown', (e) => e.preventDefault());
      b.addEventListener('pointerdown', e => {
        down = up = null;
        if (!mouse(e) || document.hidden || !ready(e, b)) return;
        down = { generation: gen(), id: e.pointerId, point: point(e) };
      });
      b.addEventListener('pointercancel', () => { down = up = null; });
      b.addEventListener('pointerup', e => {
        up = mouse(e) && down && e.pointerId === down.id ? point(e) : null;
      });
      b.addEventListener('click', (e) => {
        const press = down, release = up;
        down = up = null;
        if (!press || !release || press.generation !== gen() || document.hidden ||
            !e.isTrusted || e.detail !== 1 || e.button !== 0 || e.pointerType !== 'mouse') {
          if (o.plain && e.isTrusted && e.detail === 0) send(o.plain());
          return;
        }
        const reply = action();
        if (reply) send({ ...reply, injected: false, points: [...press.point, ...release] });
      });
      return b;
    };
  }
  // Two buttons side by side, or stacked full width when a label would not fit.
  function fitButtons(row) {
    row.classList.remove('stack');
    const clipped = [...row.children].some((b) => !b.classList.contains('hidden') && b.scrollWidth > b.clientWidth + 1);
    row.classList.toggle('stack', clipped);
  }

  // ---------------------------------------------------------------- Updates
  // Restart installs the downloaded update: like Yes on a question, only a
  // real click from the mouse presses it, and the shell checks the click.
  // The notice's answer opts in or out of network checks: a real click too (G8).
  const noticeBtn = (label, cls, keep) => answerButtons(() => 0, () => true)(label, cls, () => ({ type: 'update_notice', keep }));
  const restartBtn = (label, cls, opts) => answerButtons(() => 0, () => true)(label, cls, () => ({ type: 'restart_to_update' }), opts);
  // Built-in updates (src/update.rs). The panel shows one card: the notice
  // before the first automatic check, or a downloaded update with Restart.
  // Settings > About > Updates has the rest.
  const UP = () => (V && V.update) || {};
  const mb = (bytes) => LX.f('{0} MB', Math.max(1, Math.round((bytes || 0) / 1048576)));
  /* 026-update-glow start */
  // A new Heffy is available: being downloaded or ready, or found by a check
  // on a copy that only reports it. Never for an error alone, never while
  // Heffy runs as administrator (the tray tooltip follows the same rule).
  const updateGlow = (u) => {
    if (!u || u.admin) return null;
    if ((u.phase === 'downloading' || u.phase === 'verifying' || u.phase === 'ready') && u.version) return { version: u.version, ready: u.phase === 'ready' };
    if (u.phase === 'idle' && u.available) return { version: u.available, ready: false };
    return null;
  };
  /* 026-update-glow end */
  function lastChecked(t) {
    if (!t) return LX.tr('Heffy has not checked for updates yet.');
    const d = dayOf(t);
    /* 027-ru-panel start */
    if (d === 'Today' || d === 'Yesterday') return LX.f('Last checked {0} at {1}.', LX.tr(d).toLowerCase(), clock(t));
    return LX.f('Last checked on {0}.', d.replace(/\.$/, ''));
    /* 027-ru-panel end */
  }
  function UpdateCard() {
    // "Later" folds the ready card into one line for this version.
    let later = '';
    const nTitle = h('div', { class: 'u-title' }, 'Keep Heffy up to date?');
    const nText = h('div', { class: 'u-text' }, 'Heffy can check GitHub once a day for a new version and download it. Nothing is checked until you say yes. An update installs when you quit Heffy, after Windows asks you. GitHub only sees your internet address, never what you say or do in Heffy.');
    const nActions = h('div', { class: 'u-actions' },
      noticeBtn('No thanks', '', false),
      noticeBtn('Turn on', 'primary', true));
    const notice = h('div', { class: 'p-upd', role: 'region', 'aria-label': 'Updates' }, h('div', { class: 'u-head' }, icon('download'), nTitle), nText, nActions);
    const rTitle = h('div', { class: 'u-title' });
    const rText = h('div', { class: 'u-text' }, 'It installs when you quit Heffy. If you want it now, press Restart. Windows asks for permission first, and your settings stay as they are.');
    const rActions = h('div', { class: 'u-actions' },
      button('Later', '', () => { later = UP().version; render(); }),
      restartBtn('Restart', 'primary'));
    const ready = h('div', { class: 'p-upd', role: 'region', 'aria-label': 'Update ready' }, h('div', { class: 'u-head' }, icon('download'), rTitle), rText, rActions);
    const lineText = h('span');
    const line = h('div', { class: 'p-line p-upd-line' }, icon('download'), lineText, restartBtn('Restart now', '', { base: 'link' }));
    /* 026-L5-update-retry start */
    const eTitle = h('div', { class: 'u-title' }, 'Update did not finish');
    const eText = h('div', { class: 'u-text' });
    const eAgain = answerButtons(() => 0, () => true)('Retry', 'primary', () => ({ type: 'check_updates' }));
    const eReleases = button('Open releases', 'primary', () => openUrl(UP().releases_url || 'https://github.com/arcticloud/heffy/releases'));
    const eActions = h('div', { class: 'u-actions' }, eAgain, eReleases);
    const failed = h('div', { class: 'p-upd', role: 'region', 'aria-label': 'Update failed' }, h('div', { class: 'u-head' }, icon('download'), eTitle), eText, eActions);
    /* 026-L5-update-retry end */
    /* 026-L4-preflight start */
    // The update waiter refused the staged update (a downgrade, or the person
    // declined Windows' permission prompt). One status line says the plain
    // sentence and the action button carries the one thing to do.
    const pfLine = h('div', { class: 'u-text preflight-sentence', role: 'status' });
    const pfAct = button('', 'primary preflight-act', () => send({ type: 'dismiss_update_refusal' }));
    const refusedCard = h('div', { class: 'p-upd preflight-card', role: 'region', 'aria-label': 'Update not installed' },
      h('div', { class: 'u-head' }, icon('warn'), h('div', { class: 'u-title' }, 'The update was not installed')),
      pfLine, h('div', { class: 'u-actions' }, pfAct));
    /* 026-L4-preflight end */
    const el = h('div', null, notice, ready, line, failed
      /* 026-L4-preflight start */, refusedCard /* 026-L4-preflight end */);
    on((v) => {
      const u = v.update || {};
      const asking = !!(v.confirm || v.settings_ask);
      const isReady = u.phase === 'ready' && !!u.version;
      /* 026-L4-preflight start */
      const refused = !!u.refusal_code;
      setText(pfLine, u.refusal_sentence || '');
      setText(pfAct, u.refusal_action || '');
      show(refusedCard, !asking && refused);
      /* 026-L4-preflight end */
      setText(rTitle, LX.f('Heffy {0} is ready to install', u.version || ''));
      setText(lineText, LX.f(u.declined ? 'Heffy {0} installs when you press Restart.' : 'Heffy {0} installs when you quit.', u.version || ''));
      setText(rText, u.declined
        ? 'Windows asked for permission last time and did not get it, so Heffy waits until you press Restart.'
        : 'It installs when you quit Heffy. If you want it now, press Restart. Windows asks for permission first, and your settings stay as they are.');
      show(ready, !asking && isReady && later !== u.version
        /* 026-L4-preflight start */ && !refused /* 026-L4-preflight end */);
      show(line, !asking && isReady && later === u.version
        /* 026-L4-preflight start */ && !refused /* 026-L4-preflight end */);
      show(notice, !asking && !isReady && !!u.notice
        /* 026-L4-preflight start */ && !refused /* 026-L4-preflight end */);
      /* 026-L5-update-retry start */
      const act = u.action || (u.error ? 'retry' : 'check_again');
      setText(eTitle, u.error ? 'Update did not finish' : 'A new Heffy is out');
      setText(eText, u.message || 'Heffy could not finish the update.');
      setText(eAgain, act === 'retry' ? 'Retry' : 'Check again');
      show(eAgain, act !== 'open_releases');
      show(eReleases, act === 'open_releases');
      show(failed, !asking && !isReady && !u.notice && !refused && (!!u.error || act === 'open_releases'));
      /* 026-L5-update-retry end */
    });
    return el;
  }

  function Panel() {
    // The state in the header. S20: while the microphone is open (the wake
    // word, or the talk key) the header says so with the red dot, whatever
    // else the panel shows, like the red dot in the tray.
    const statusWord = h('span', { class: 'ell' });
    const statusText = h('span', { class: 'p-status', role: 'status' }, h('span', { class: 'rec-dot', 'aria-hidden': 'true' }), statusWord);
    const headArt = h('span', { class: 'head-art' }, mark(28));
    /* 026-update-glow start */
    // The pill after the name: a downloaded update restarts Heffy with a real
    // click (like the Restart button); anything else opens Settings > System.
    const pillPart = () => {
      const t = h('span', { class: 'ell' });
      return { t, label: h('span', { class: 'upd-pill-in' }, h('span', { class: 'upd-dot', 'aria-hidden': 'true' }), t) };
    };
    const pillA = pillPart();
    const pillB = pillPart();
    const pillRestart = answerButtons(() => 0, () => true)(pillA.label, '', () => ({ type: 'restart_to_update' }),
      { base: 'upd-pill', attrs: { title: 'Restart Heffy to install the update' } });
    const pillOpen = h('button', { class: 'upd-pill', type: 'button', title: 'See the update in Settings',
      onclick: () => send({ type: 'open_settings_at', tab: 'system:updates' }) }, pillB.label);
    on((v) => {
      const g = updateGlow(v.update);
      const text = g ? LX.f('Update {0}', g.version) : '';
      setText(pillA.t, text);
      setText(pillB.t, text);
      const restart = !!g && g.ready && !!v.update.can_install;
      show(pillRestart, restart);
      show(pillOpen, !!g && !restart);
    });
    /* 026-update-glow end */
    const head = h('div', { class: 'p-head' }, headArt, h('span', { class: 'name' }, LX.raw('Heffy')),
      /* 026-update-glow start */ pillRestart, pillOpen, /* 026-update-glow end */ statusText,
      h('button', { class: 'iconbtn', type: 'button', title: 'Settings', 'aria-label': 'Settings', onclick: () => send({ type: 'open_settings' }) }, icon('gear')));

    // No model, one that is starting or failed, or one Heffy did not start.
    const probTitle = h('h2');
    const probText = h('p', { class: 'sel' });
    const retry = button('Retry', 'retry primary', () => send({ type: 'retry_brain' }));
    const repair = answerButtons(() => V && V.brain.detail, () => V && V.brain.state === 'home_access_denied')(
      'Repair access', 'primary', () => ({ type: 'repair_home_access' }));
    // No model can run: one way back to the model step.
    const connectBtn = button('Connect a model', 'primary', () => send({ type: 'open_connect' }));
    // A model on this PC whose app is closed: start it and retry, or pick another.
    const retryBtn = button('Retry', 'primary', () => send({ type: 'retry_brain' }));
    const otherLink = link('Pick another model', () => send({ type: 'open_connect' }));
    const brainBtn = button('Open Settings', 'primary', () => send({ type: 'open_settings_at', tab: 'models:brain' }));
    const probMark = { el: mark(88) };
    const probPose = poseFigure(150, probMark);
    const probArt = h('div', { class: 'p-art' }, probPose.el);
    const probSaved = h('p', { class: 'p-saved' }, 'Your request is saved.');
    const probWorks = h('p', { class: 'p-works' }, 'Settings and History still work.');
    const problem = h('div', { class: 'p-problem', role: 'alert' }, probArt, probTitle, probText,
      h('div', { class: 'p-connect' }, connectBtn, retryBtn, brainBtn, otherLink, repair), retry, probSaved, probWorks);

    const input = h('input', { type: 'text', placeholder: 'Ask Heffy to do something', 'aria-label': 'Ask Heffy', spellcheck: 'false', autocomplete: 'off' });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && input.value.trim()) {
        send({ type: 'ask', text: input.value.trim() });
        input.value = '';
      }
    });
    const ring = h('span', { class: 'ring' });
    const mic = h('button', { class: 'mic', type: 'button', 'aria-label': 'Talk' }, icon('mic'), ring);
    // Click and hold talks, like the talk keys.
    let holding = false;
    mic.addEventListener('pointerdown', (e) => { holding = true; mic.setPointerCapture(e.pointerId); send({ type: 'talk_down' }); });
    const release = () => { if (holding) { holding = false; send({ type: 'talk_up' }); } };
    mic.addEventListener('pointerup', release);
    mic.addEventListener('pointercancel', release);
    const askKeys = h('span', { class: 'kbd', title: LX.f('Hold to talk from any app. Instant commands need no model: {0}.', INSTANT.join(', ')) });
    // What Heffy heard, in the bar itself while you talk, with the level.
    const heardText = h('span', { class: 'said', 'aria-label': 'Heard' });
    const wave = h('span', { class: 'wave', 'aria-hidden': 'true' }, [0, 1, 2, 3, 4].map(() => h('i')));
    const ask = h('div', { class: 'ask' }, mic, input, heardText, askKeys, wave);

    const notices = h('div');

    /* 026-B1-messages start */
    // Live is a Gemini only extra: hidden from the main panel unless its key
    // is saved (or Live is already running). Nothing here says another
    // provider is needed for the agent itself to act.
    const live = h('button', { class: 'p-livechip', type: 'button', role: 'switch', 'aria-label': 'Live mode', onclick: () => {
      const ls = liveState(V.settings);
      if (!V.live_on && !ls.ready) return;
      send({ type: 'live', on: !V.live_on });
    } }, h('span', { class: 'ldot', 'aria-hidden': 'true' }), LX.raw('Live'));
    /* 026-B1-messages end */
    // UX-3a: the panel keeps the two everyday choices in front (Show me,
    // Do it) and folds Drive and Guide into More modes. The values sent to
    // the controller stay dry-run and background.
    const PANEL_MAIN_MODES = [
      { v: 'dry-run', t: 'Show me', note: 'Shows what it would do. Nothing is clicked until you press Do it for real.' },
      { v: 'drive', t: 'Do it', note: 'Does the task on your screen with your mouse and keyboard. Move to take over. It asks first only before something dangerous.' },
    ];
    const PANEL_MORE_MODES = [
      { v: 'background', t: 'Background', note: 'Acts in the one app you let it work in, while you keep working. Your pointer stays put.' },
      { v: 'guide', t: 'Guide', note: 'Explains, points and draws. You do the clicking; it never acts.' },
    ];
    let moreOpen = false;
    // Do it is Drive; pressing it is the one-time OK Drive needs (the controller keeps it).
    const modeSeg = segments('Mode', PANEL_MAIN_MODES, () => V.mode, (m) => { moreOpen = false; send(m === 'drive' ? { type: 'choose_start_mode', mode: m } : { type: 'set_mode', mode: m }); });
    const moreSeg = segments('More modes', PANEL_MORE_MODES, () => V.mode, (m) => send({ type: 'set_mode', mode: m }));
    const moreModes = h('div', { class: 'p-more-modes hidden', id: 'p-more-modes' }, moreSeg);
    const moreBtn = h('button', { class: 'link quiet p-more-toggle', type: 'button', 'aria-expanded': 'false', 'aria-controls': 'p-more-modes',
      onclick: () => { moreOpen = !moreOpen; drawMoreModes(); } }, 'More modes', icon('chevdown', 'chev'));
    function drawMoreModes() {
      if (!V) return;
      const extra = V.mode === 'background' || V.mode === 'guide';
      const open = moreOpen || extra;
      show(moreModes, open);
      moreBtn.setAttribute('aria-expanded', String(open));
    }
    const modeNote = h('div', { class: 'p-mode-note' });
    const modeBox = h('div', { class: 'p-mode' }, modeSeg, moreBtn, moreModes, h('div', { class: 'p-mode-line' }, modeNote, live));

    // A confirmation the brain waits for, as on the overlay's pill.
    const RING = 2 * Math.PI * 12;
    const cRing = h('span', { class: 'c-ring', 'aria-hidden': 'true' });
    cRing.innerHTML = '<svg viewBox="0 0 28 28"><circle class="bg" cx="14" cy="14" r="12"/><circle class="arc" cx="14" cy="14" r="12"/></svg>';
    const cArc = cRing.querySelector('.arc');
    cArc.style.strokeDasharray = RING.toFixed(2);
    const cSecs = h('span', { class: 'n' });
    cRing.append(cSecs);
    const cSummary = h('div', { class: 'c-sum sel' });
    // N4: the whole text the question is about (a long typed text, the line
    // a terminal runs), as text, scrolling in its own box, its lines kept.
    const cDetail = h('div', { class: 'c-detail sel', 'aria-label': 'The whole text' });
    const cMore = h('div', { class: 'c-more' }, icon('download'), 'Read to the end to answer');
    // Start the reading interval after the browser has had a paint. A
    // different question or a reopened panel needs its own full interval.
    let generation = 0, readyAt = Infinity, cardKey;
    function settleCards() {
      const current = ++generation;
      readyAt = Infinity;
      requestAnimationFrame(() => requestAnimationFrame(() => {
        if (current === generation && !document.hidden) readyAt = performance.now() + 1240;
      }));
    }
    window.addEventListener('ff-shown', settleCards);
    document.addEventListener('visibilitychange', settleCards);
    // Yes waits until the whole quoted text has been on screen.
    const readToEnd = () => cDetail.classList.contains('hidden') || cDetail.scrollTop + cDetail.clientHeight >= cDetail.scrollHeight - 2;
    const settled = (e) => e.timeStamp >= readyAt;
    const cBtn = answerButtons(() => generation, (e, b) => settled(e) && (!b.classList.contains('yes') || readToEnd()));
    const confirmBtn = (label, ok, cls) => cBtn(label, cls, () => V && V.confirm && ({ type: 'confirm_reply', id: V.confirm.id, ok }));
    const cNo = confirmBtn('Don’t send', false, 'no');
    const cYes = confirmBtn('Allow', true, 'primary yes');
    const cActions = h('div', { class: 'c-actions' }, cNo, cYes);
    function backgroundHint(kind, makeButton) {
      const text = h('span');
      const choice = (label, enable, style) => makeButton(label, style, () => {
        const id = V && V.background_hint;
        return id && id.startsWith(kind + '/') ? { type: 'background_hint', id, enable } : null;
      });
      const enable = choice('Switch to Do it', true, 'small');
      const dismiss = choice('No thanks', false, 'small');
      const row = h('div', { class: 'mode-hint hidden' }, text, enable, dismiss);
      return {
        row,
        draw(v, message) {
          show(row, !!(v.background_hint && v.background_hint.startsWith(kind + '/')));
          const ru = LX.lang !== 'ru' && (/^ru(?:[-_]|$)/i.test(v.settings.voice_language) || /[А-Яа-яЁё]/.test(message || ''));
          setText(enable, kind === 'confirm'
            ? (ru ? 'Включить' : 'Turn it on')
            : (ru ? 'Делать по-настоящему' : 'Do it for real'));
          setText(dismiss, ru ? 'Не надо' : 'No thanks');
          setText(text, kind === 'confirm'
            ? (ru
              ? 'Хотите, чтобы я делал задачи на вашем экране, а не только показывал шаги? Перед опасным я всё равно спрошу.'
              : 'Want me to do tasks on your screen instead of only showing the steps? I still ask before anything dangerous.')
            : (ru
              ? 'Сейчас режим показа: я ничего не делаю сам.'
              : 'Right now I only show what I would do; I do nothing myself.'));
        },
      };
    }
    const confirmModeHint = backgroundHint('confirm', cBtn);
    const cNote = h('div', { class: 'c-note' }, 'No answer counts as No.');
    const confirmCard = h('div', { class: 'p-confirm', role: 'alertdialog', 'aria-label': 'Heffy asks first' },
      h('div', { class: 'who' }, cRing, h('span', { class: 'c-head' }, 'Heffy asks first')),
      cSummary, cDetail, cMore, cActions, cNote, confirmModeHint.row);
    function drawRead() {
      const scrolls = cDetail.scrollHeight > cDetail.clientHeight + 2;
      cDetail.classList.toggle('scrolls', scrolls);
      cDetail.classList.toggle('read', readToEnd());
      show(cMore, scrolls && !readToEnd());
      cYes.classList.toggle('waits', !readToEnd());
      cYes.title = readToEnd() ? '' : LX.tr('Read the whole text first');
    }
    cDetail.addEventListener('scroll', drawRead);
    let cState = { id: null, total: 1, deadline: 0 };
    function drawConfirm() {
      const left = Math.max(0, cState.deadline - nowS());
      setText(cSecs, String(Math.ceil(left)));
      cArc.style.strokeDashoffset = (RING * (1 - Math.min(1, left / cState.total))).toFixed(2);
    }

    // U3-2: Heffy could not read its protected copy of the safety settings.
    // It runs with the safer values and asks; only a click from the mouse
    // answers, as on the confirmation card.
    const aReason = h('div', { class: 'a-why' });
    const aList = h('div', { class: 'a-list' });
    const aBtn = (label, keep, cls) => cBtn(label, cls, () => V && V.settings_ask && ({ type: 'settings_answer', keep }));
    const aActions = h('div', { class: 'c-actions' }, aBtn('Keep the file’s values', true, 'no'), aBtn('Use the safer values', false, 'primary yes'));
    const askCard = h('div', { class: 'p-confirm', role: 'alertdialog', 'aria-label': 'Keep the settings from the file?' },
      h('div', { class: 'c-sum' }, 'Keep the settings from your settings file?'), aReason,
      h('div', { class: 'a-why' }, 'Until you choose, Heffy uses the safer values on the right. Keep them only if you set these values yourself.'), aList, aActions);

    const updateCard = UpdateCard();
    const top = h('div', { class: 'p-top' }, head, problem, askCard, confirmCard, ask, notices, updateCard, modeBox);

    // Activity: the task, the answer, Recent.
    const answerText = h('div', { class: 'answer-text sel' });
    const copied = h('span', { class: 'note' });
    // Heffy's own words (a command list, a saved routine) or the model's.
    const answerHead = h('span', { title: 'Written by the AI model, not by Heffy' }, 'Answer from the AI model');
    const insertBtn = button('Insert', 'small', () => send({ type: 'insert_answer' }), { title: 'Types the answer into the field you were in, through the safety checks, in the current mode.' });
    const answer = h('section', { class: 'p-sec' },
      h('div', { class: 'sec-head' }, answerHead, link('Dismiss', () => send({ type: 'dismiss_answer' }), 'quiet')),
      h('div', { class: 'card' }, answerText, h('div', { class: 'answer-actions' },
        button('Copy', 'small', () => { send({ type: 'copy_answer' }); setText(copied, 'Copied'); setTimeout(() => setText(copied, ''), 1600); }),
        insertBtn,
        copied)));

    const nowTitle = h('div', { class: 'title' });
    const nowTime = h('span', { class: 'time' });
    const steps = h('div', { class: 'steps' });
    const now = h('section', { class: 'p-now' },
      h('div', { class: 'task-h' }, nowTitle, nowTime),
      steps,
      h('div', { class: 'task-actions' }, h('button', { class: 'btn stop', type: 'button', 'aria-label': 'Stop task', onclick: () => send({ type: 'stop' }) }, h('i'), 'Stop')));

    // The last result, as one line, for a minute after a task ends. The
    // rest of the list is in History.
    const LAST_FOR = 60;
    const lastGlyph = h('span');
    const lastTitle = h('span', { class: 't' });
    const lastWhen = h('span', { class: 'dur' });
    // How it was done, on a quiet line of its own under the row, lined up
    // with the title: a built-in command (no model) or the model that planned it.
    const lastHow = h('div', { class: 'p-last-how sel' });
    const last = h('button', { class: 'recent-row p-last', type: 'button', title: 'Open History', onclick: () => send({ type: 'open_history' }) }, lastGlyph, lastTitle, lastWhen);
    const lastFresh = (v) => {
      const r = !v.task && (v.recent || [])[0];
      return r && r.status !== 'working' && r.status !== 'active' && nowS() - (r.started_at + (r.seconds || 0)) < LAST_FOR ? r : null;
    };
    // What the last request did, from the controller: it ran in Dry-run
    // (nothing was clicked) with "Do it for real", or the launch step opened
    // an app, a folder or a link, with "Work in <app>" for an app. One line
    // and one button. Like Yes on a question, only a real click from the
    // mouse presses it (answerButtons), not before the line has been on
    // screen for a moment, and the shell checks it again. The app is the one
    // Heffy reported, never one the page names.
    let outGen = 0, outAt = Infinity;
    function settleOut() {
      const g = ++outGen;
      outAt = Infinity;
      requestAnimationFrame(() => requestAnimationFrame(() => {
        if (g === outGen && !document.hidden) outAt = performance.now() + 600;
      }));
    }
    window.addEventListener('ff-shown', settleOut);
    document.addEventListener('visibilitychange', settleOut);
    const oBtn = answerButtons(() => outGen, (e) => e.timeStamp >= outAt);
    const realBtn = oBtn('Do it for real', 'primary small', () => V && V.dry_run && !V.task ? { type: 'run_for_real', task_id: V.dry_run.task_id } : null);
    const previewModeHint = backgroundHint('task', oBtn);
    const workBtn = oBtn('', 'primary small', () => V && V.opened && V.opened.button && !V.task ? { type: 'work_in', task_id: V.opened.task_id } : null);
    const outIcon = h('span', { class: 'p-out-ic' });
    const outText = h('span', { class: 'sel' });
    const outWhy = h('span');
    const outFix = link('', () => {});
    const outNext = h('div', { class: 'p-out-next' }, outWhy, outFix);
    const outActs = h('div', { class: 'p-out-act' }, outNext, realBtn, workBtn);
    const outcome = h('div', { class: 'p-out hidden', role: 'status' },
      h('div', { class: 'p-out-line' }, outIcon, outText), outActs, previewModeHint.row);
    function drawOutcome(v) {
      const o = !v.task && v.opened;
      const d = !v.task && !o && v.dry_run;
      show(outcome, !!(o || d));
      previewModeHint.draw(v, d && d.line);
      if (!o && !d) { outcome.dataset.sig = ''; return; }
      // What stops "Do it for real", when something does: no app for
      // Background to act in (the controller says so), or the Demo model,
      // which runs only in Dry-run. An `open` needs neither: the launch
      // step opens it with no app, and with no model.
      const s = v.settings;
      const fake = providerOf(s.provider || '').vendor === 'fake';
      const why = !d || d.opens ? null
        : d.needs_app ? ['To do it for real, I need one app to work in.', 'Pick the app', () => send({ type: 'open_settings_at', tab: 'general' })]
        : fake ? ['The Demo model only shows. Pick a real model to do it for real.', 'Change model', () => send({ type: 'open_connect' })]
        : null;
      const sig = JSON.stringify([o, d, why && why[1], v.background_hint, s.background_hint_dismissed]);
      if (outcome.dataset.sig === sig) return;
      outcome.dataset.sig = sig;
      outcome.classList.toggle('opened', !!o);
      outIcon.replaceChildren(icon(o ? 'check' : 'eye'));
      // With "Work in <app>" the button says the rest of the controller's
      // line, so only its first sentence stays above it.
      const PRESS = ' To let me work inside it, press ';
      setText(outText, o ? (o.button && o.line.includes(PRESS) ? o.line.slice(0, o.line.indexOf(PRESS)) : o.line) : d.line);
      show(realBtn, !!d && !why && !v.background_hint && !s.background_hint_dismissed);
      show(workBtn, !!(o && o.button));
      setText(workBtn, (o && o.button) || '');
      workBtn.title = o && o.button ? LX.f('Lets me act inside {0} while you keep working. Settings → General changes it.', o.name) : '';
      show(outNext, !!why);
      if (why) {
        /* 027-ru-panel start */
        setText(outWhy, LX.tr(why[0]) + ' ');
        /* 027-ru-panel end */
        setText(outFix, why[1]);
        outFix.onclick = why[2];
      }
      realBtn.title = LX.tr('Switches to Do it and does it on your screen');
      show(outActs, !!(o ? o.button : d));
      settleOut();
    }
    function drawLast(v) {
      drawOutcome(v);
      const r = lastFresh(v);
      show(last, !!r);
      show(lastHow, !!(r && r.how));
      if (!r) return;
      const sig = JSON.stringify([r.id, r.title, r.status, r.seconds, r.how]);
      if (last.dataset.sig === sig) return;
      last.dataset.sig = sig;
      lastGlyph.replaceChildren(glyph(statusGlyph(r.status)));
      setText(lastTitle, r.title);
      setText(lastWhen, r.status === 'done' ? duration(r.seconds) : 'Did not finish');
      setText(lastHow, r.how || '');
    }
    const actInner = h('div', null, now, answer, last, lastHow, outcome);

    const activity = h('div', { class: 'p-activity' }, actInner);
    // The foot: one grey line that says where things go, opening the whole
    // sentence, and History and Quit as icons. Settings is the gear above.
    const goesLine = h('span', { class: 'ell' });
    const goesFull = h('div', { class: 'p-goes-full sel hidden', id: 'p-goes-full' });
    const goes = h('button', { class: 'p-goes', type: 'button', 'aria-expanded': 'false', 'aria-controls': 'p-goes-full', onclick: () => {
      const open = goesFull.classList.contains('hidden');
      show(goesFull, open);
      goes.setAttribute('aria-expanded', String(open));
    } }, goesLine, icon('chevdown'));
    const iconBtn = (ic, label, type) => h('button', { class: 'iconbtn', type: 'button', title: label, 'aria-label': label, onclick: () => send({ type }) }, icon(ic));
    // Quit installs a downloaded update, so a real mouse click on it carries
    // the proof the shell checks; a key press still quits and installs nothing.
    const quitBtn = answerButtons(() => 0, () => true)(icon('power'), '', () => ({ type: 'quit' }),
      { base: 'iconbtn', attrs: { title: 'Quit Heffy', 'aria-label': 'Quit Heffy' }, plain: () => ({ type: 'quit' }) });
    const foot = h('div', { class: 'p-foot' }, goesFull,
      h('div', { class: 'p-foot-row' }, goes, iconBtn('clock', 'History', 'open_history'), quitBtn));
    const panel = h('div', { class: 'panel' }, top, activity, foot);
    root.append(panel);

    // Steps seen for the current task (the view carries the latest only).
    let log = { id: null, steps: [], waitFrom: 0 };
    function trackSteps(t, waiting) {
      if (!t) { log = { id: null, steps: [], waitFrom: 0 }; return; }
      if (t.id !== log.id) log = { id: t.id, steps: [], waitFrom: 0 };
      const last = log.steps[log.steps.length - 1];
      if (t.step && (!last || last.text !== t.step)) {
        if (last) last.t1 = nowS();
        log.steps.push({ text: t.step, t0: nowS(), t1: 0 });
        log.waitFrom = 0;
      }
      if (waiting && !log.waitFrom) log.waitFrom = nowS();
      if (!waiting) log.waitFrom = 0;
    }
    function drawSteps() {
      const v = V;
      const t = v.task;
      if (!t) return;
      setText(nowTime, elapsed(Math.max(0, nowS() - t.started_at)));
      const waiting = t.status === 'waiting' || v.buddy === 'waiting';
      const shown = log.steps.slice(-5);
      const rows = shown.map((s, i) => {
        const last = i === shown.length - 1;
        const kind = !last ? 'done' : waiting ? 'waiting' : 'active';
        let when = '';
        if (kind === 'done') when = LX.f('{0} s', ((s.t1 - s.t0) || 0).toFixed(1));
        if (kind === 'waiting') when = LX.f('in {0} s', Math.max(0, Math.ceil(v.settings.countdown - (nowS() - log.waitFrom))));
        return h('div', { class: 'step ' + kind }, glyph(kind), h('span', { class: 't' }, s.text), h('span', { class: 'when' }, when));
      });
      steps.replaceChildren(...rows);
    }

    on((v) => {
      typeClass(panel, v.settings);
      const b = v.brain || {};
      // A brain can start while its model cannot run (LM Studio closed):
      // that is not Ready.
      const needs = !!(v.connect || {}).needed;
      const ready = b.state === 'ready' && !needs;
      let word;
      if (needs) word = 'Not connected';
      else if (!ready) word = { starting: 'Starting', foreign: 'Port busy', failed: 'Not running', stopped: 'Stopped' }[b.state] || 'Not connected';
      else if (v.confirm || v.settings_ask) word = 'Waiting for you';
      else if (!v.label || v.buddy === 'idle') word = 'Ready';
      else word = v.label;
      // The open microphone takes the header's words: the task and the
      // question say what Heffy does in their own lines.
      const wk = v.wake || {};
      const name = (v.settings && v.settings.wake_word) || 'Heffy';
      const wt = v.wake_test || {};
      const micOpen = !!wk.listening || !!v.listening;
      let full = word;
      if (wt.on) {
        word = 'Testing the name';
        /* 027-ru-panel start */
        full = LX.f('{0}. Microphone on: listening for “{1}”, nothing is kept.', LX.tr(word), wt.word || name);
        /* 027-ru-panel end */
      } else if (wk.talk_open) {
        word = TALK_OPEN;
        full = LX.f('{0} ({1} s)', LX.tr(word), wk.talk_left_s);
      } else if (wk.listening) {
        /* 027-ru-panel start */
        full = LX.f('{0}. Microphone on: {1}', LX.tr(word), wk.heard
          ? LX.tr('heard the name, listening to the request.')
          : LX.f('listening for “{0}”', name));
        word = wk.heard ? 'Listening to you' : LX.f('Listening for “{0}”', name);
        /* 027-ru-panel end */
      } else if (v.listening) {
        word = 'Listening';
        full = 'Microphone on: listening while you hold the talk key.';
      } else if (wk.off && (!ready || word === 'Ready')) {
        // On in Settings, not listening: the short reason, never the name.
        /* 027-ru-panel start */
        full = LX.tr(wk.off) + '. ' + LX.tr(word);
        /* 027-ru-panel end */
        word = wk.off;
      }
      statusText.classList.toggle('hot', micOpen);
      // The test of the name holds the microphone too: the same red dot.
      if (wt.on) statusText.classList.add('hot');
      setText(statusWord, word);
      statusText.title = LX.tr(full);
      statusText.setAttribute('aria-label', LX.tr(full));

      // S7b: a model Heffy did not start cannot prove whose it is.
      const unverified = ready && !!v.brain_unverified;
      const starting = b.state === 'starting' && !needs;
      const problemShown = !ready || unverified;
      const ct = v.cant_think;
      show(problem, problemShown);
      // A pending update waits while an error is on screen: it is not urgent.
      show(updateCard, !problemShown);
      [connectBtn, retryBtn, brainBtn, otherLink, retry, repair].forEach((x) => show(x, false));
      problem.classList.toggle('slim', unverified || starting);
      if (unverified) {
        setText(probText, b.detail || 'Not verified: Heffy did not start this program.');
      } else if (b.state === 'home_access_denied') {
        probPose.set(null);
        setText(probTitle, 'Heffy can’t open its data folder.');
        const why = (b.detail || '').trim();
        setText(probText, (why ? why + ' ' : 'Heffy could not write to its data folder. ') +
          'Press Repair access to give yourself access again. Windows will ask for permission once.');
        show(repair, true);
      } else if (!ready) {
        const needed = (v.connect || {}).needed;
        // The app's own reason and its one fix, when it knows one.
        // The controller's line starts "Heffy can't think right now: ": the
        // heading says that once, and the cause follows as its own sentence.
        const CT = 'Heffy can’t think right now: ';
        const ctOwn = !!ct && ct.line.startsWith(CT);
        setText(probTitle, 'Heffy can’t think right now.');
        setText(probText, starting ? b.detail || 'Heffy is starting on this PC.' : ct ? (ctOwn ? ct.line.charAt(CT.length).toUpperCase() + ct.line.slice(CT.length + 1) : ct.line) : needed || b.detail || 'Heffy is not running.');
        const onPc = !!needed && LOCAL_GROUP.includes(providerOf(v.settings.provider).vendor);
        show(connectBtn, ct ? ct.fix === 'connect' && !onPc : !!needed && !onPc);
        probPose.set(needed && !onPc ? 'sleeping' : null);
        show(retryBtn, ct ? ct.fix === 'retry' || onPc : onPc);
        show(brainBtn, !!ct && ct.fix === 'brain');
        show(otherLink, ct ? !(ct.fix === 'connect' && !onPc) : onPc);
        show(retry, !ct && !starting && !needed);
      }
      show(probSaved, !!ct && !!ct.saved);
      show(probWorks, !problem.classList.contains('slim'));
      const sa = v.settings_ask;
      show(askCard, !!sa);
      if (sa) {
        setText(aReason, sa.reason);
        const sig = JSON.stringify(sa.changes);
        if (aList.dataset.k !== sig) {
          aList.dataset.k = sig;
          aList.replaceChildren(...sa.changes.map(([n, f, w]) => h('div', { class: 'a-row' },
            h('span', { class: 'a-name' }, n), h('span', { class: 'a-file' }, f), h('span', { class: 'a-now' }, '→ ' + w))));
        }
      }
      const c = v.confirm;
      const key = JSON.stringify([c && c.id, c && c.summary, c && c.detail, c && c.voice, sa]);
      if (key !== cardKey) {
        cardKey = key;
        cSummary.scrollTop = cDetail.scrollTop = aList.scrollTop = 0;
        settleCards();
      }
      show(confirmCard, !!c && !sa);
      confirmModeHint.draw(v, c && c.summary);
      if (c) {
        const until = nowS() + c.seconds_left;
        if (c.id !== cState.id) cState = { id: c.id, total: Math.max(1, c.seconds_left), deadline: until };
        else if (until < cState.deadline - 1 || until > cState.deadline + 1) cState.deadline = until;
        setText(cSummary, c.summary);
        setText(cDetail, c.detail || '');
        show(cDetail, !!c.detail);
        setText(cNote, (c.voice && !c.detail
          ? LX.tr('Say yes or no, or click.')
          : LX.tr('Click Allow. Voice can’t approve this.')) + '\n' + LX.tr('No answer counts as No.'));
        drawConfirm();
      } else cState.id = null;
      // A question takes the whole panel: nothing else to read or press.
      const asking = !!(c || sa);
      panel.classList.toggle('asking', asking);
      const busy = !!v.task;
      show(ask, ready && !asking && !busy);
      show(modeBox, ready && !asking && !busy);
      /* 026-B1-messages start */
      const ls = liveState(v.settings);
      const canLive = !!(ls.ready || v.live_on);
      show(live, ready && !asking && !busy && canLive);
      live.setAttribute('aria-checked', String(!!v.live_on));
      live.title = v.live_on ? LX.tr('Live is on: talk while it watches and acts. Click to stop.') : LX.tr('Live: talk while it watches and acts');
      live.classList.toggle('unset', !v.live_on && !ls.ready);
      /* 026-B1-messages end */
      show(goes, ready);
      if (ready) {
        setText(goesLine, goesText(v));
        setText(goesFull, sendingText(v) + '.');
      } else show(goesFull, false);
      if (!ready) goes.setAttribute('aria-expanded', 'false');
      const talk = (v.ui && v.ui.talk) || fmtShortcut(v.settings.talk_shortcut);
      setText(askKeys, LX.raw(talk));
      mic.classList.toggle('on', !!v.listening);
      ask.classList.toggle('rec', !!v.listening);
      mic.setAttribute('aria-label', v.listening ? LX.tr('Listening') : LX.f('Talk: hold {0}', talk));
      ring.style.transform = 'scale(' + (1 + Math.min(1, v.mic_level || 0) * 0.6).toFixed(3) + ')';
      const heard = !asking && !!v.transcript && (v.listening || v.buddy === 'thinking');
      show(heardText, heard);
      show(input, !heard);
      setText(heardText, v.transcript || '');
      show(askKeys, !v.listening);
      show(wave, !!v.listening);
      const lv = Math.min(1, v.mic_level || 0);
      [0.55, 1, 0.7, 0.9, 0.45].forEach((k, i) => { wave.children[i].style.height = Math.round(6 + 16 * k * (0.35 + 0.65 * lv)) + 'px'; });

      /* 026-B1-messages start */
      const ns = [];
      if (v.live_notice) ns.push({ hide: false, text: v.live_notice.text, action: v.live_notice.action || null, label: v.live_notice.label || '' });
      const ui = v.ui || {};
      const addNotice = (raw) => {
        const nv = noticeView(raw);
        if (nv.hide) return;
        ns.push(nv);
      };
      for (const n of v.notices || []) addNotice(n);
      if (ui.shortcut_error) addNotice(ui.shortcut_error);
      notices.replaceChildren(...ns.map((nv) => h('div', { class: 'p-line p-notice' }, icon('warn'), h('span', { class: 'sel' }, nv.text),
        nv.action ? link(nv.label, () => runNoticeAction(nv.action)) : null)));
      show(notices, !asking && ns.length > 0);
      /* 026-B1-messages end */

      setText(modeNote, modeLine(Object.assign({}, v.settings, { mode: v.mode })));
      drawMoreModes();

      show(activity, !asking);
      show(foot, !asking);
      show(answer, !!v.answer);
      // Heffy's command list as groups of phrases; anything else as text.
      if (answerText.dataset.text !== (v.answer || '') || answerText.dataset.local !== String(!!v.answer_local)) {
        answerText.dataset.text = v.answer || '';
        answerText.dataset.local = String(!!v.answer_local);
        const list = v.answer_local ? commandList(v.answer) : null;
        if (list) answerText.replaceChildren(list); else answerText.textContent = v.answer || '';
        answerText.classList.toggle('list', !!list);
      }
      setText(answerHead, v.answer_local ? 'From Heffy' : 'Answer from the AI model');
      answerHead.title = v.answer_local ? LX.tr('Heffy wrote this on this PC. No AI model was asked.') : LX.tr('Written by the AI model, not by Heffy');
      answerText.classList.toggle('full', !!v.answer_local);
      show(insertBtn, !v.answer_local);

      const waiting = !!v.task && (v.task.status === 'waiting' || v.buddy === 'waiting');
      trackSteps(v.task, waiting);
      show(now, !!v.task);
      if (v.task) { setText(nowTitle, v.task.title); drawSteps(); }

      drawLast(v);
      requestAnimationFrame(() => { drawRead(); fitButtons(cActions); fitButtons(aActions); report(); });
    });
    setInterval(() => {
      if (V && V.task) drawSteps();
      if (V && V.confirm) drawConfirm();
      if (V && !last.classList.contains('hidden') && !lastFresh(V)) { show(last, false); show(lastHow, false); report(); }
    }, 250);

    // The window follows the content's natural height, up to what fits a
    // 1366 x 768 screen above the taskbar. Past that only the quoted text
    // (or the activity) scrolls; the question, the timer and the buttons stay.
    let lastH = 0;
    // The height everything needs, laid out once without the window's limit
    // (the .measure rules) and put back before the browser paints. Where a
    // box was scrolled stays where it was.
    function natural() {
      const keep = [cDetail.scrollTop, activity.scrollTop];
      panel.classList.add('measure');
      const hgt = panel.offsetHeight;
      panel.classList.remove('measure');
      [cDetail.scrollTop, activity.scrollTop] = keep;
      return hgt + 1;
    }
    function report() {
      const hgt = Math.ceil(Math.min(PANEL_MAX(), natural()));
      if (Math.abs(hgt - lastH) >= 1) { lastH = hgt; send({ type: 'ui_size', height: hgt }); }
      drawRead();
      drawMore();
    }
    // When the activity is taller than the window (a long command list), its
    // bottom edge fades until it is scrolled to the end.
    function drawMore() {
      activity.classList.toggle('more', activity.scrollHeight - activity.scrollTop - activity.clientHeight > 4);
    }
    activity.addEventListener('scroll', drawMore, { passive: true });
    const ro = new ResizeObserver(() => { report(); fitButtons(cActions); fitButtons(aActions); });
    [top, actInner, foot, cDetail, panel].forEach((e) => ro.observe(e));
    // A hidden panel gets no resize callbacks; measure once now.
    setTimeout(report, 0);
    window.addEventListener('ff-shown', () => setTimeout(report, 0));

    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { e.preventDefault(); send({ type: 'hide_panel' }); }
    });
    window.addEventListener('ff-shown', () => {
      panel.classList.remove('enter');
      void panel.offsetWidth;
      panel.classList.add('enter');
      activity.scrollTop = 0;
      input.focus();
      input.select();
    });
  }

  // ---------------------------------------------------------------- Settings

  function shortcutRecorder(which) {
    const key = which === 'talk' ? 'talk_shortcut' : 'open_shortcut';
    const other = which === 'talk' ? 'open_shortcut' : 'talk_shortcut';
    const caps = h('span');
    const msg = h('div', { class: 'msg' });
    let recording = false;
    let problem = null;
    const change = button('Change', 'small', () => (recording ? stop() : start()));
    const el = h('div', { class: 'recorder' }, h('div', { class: 'row' }, caps, change), msg);
    function paint() {
      el.classList.toggle('rec', recording);
      setText(change, recording ? 'Cancel' : 'Change');
      const cur = S()[key];
      caps.replaceChildren(recording ? keycaps(['Press keys']) : keycaps(shortcutParts(cur)));
      const ui = (V && V.ui) || {};
      const m = problem || (which === 'talk' && ui.talk_note && !recording ? { t: ui.talk_note, c: 'warn' } : null);
      msg.className = 'msg' + (m ? ' ' + m.c : '');
      setText(msg, m ? m.t : '');
    }
    function onKey(e) {
      e.preventDefault();
      e.stopPropagation();
      const vk = e.keyCode;
      if (MODIFIER_VKS.includes(vk)) return;
      if (vk === 27 && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) { stop(); return; }
      const s = { ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey, win: e.metaKey, vk };
      const bare = !s.ctrl && !s.alt && !s.win;
      const fkey = vk >= 0x70 && vk <= 0x87;
      if (vk === 27) problem = { t: 'Esc stops Heffy. Pick another key.', c: 'bad' };
      else if (bare && !(fkey && (s.shift || vk >= 0x7C))) problem = { t: LX.f('{0} is a key you type with. Add Ctrl, Alt or Win.', fmtShortcut(s)), c: 'bad' };
      else if (sameShortcut(s, S()[other])) problem = { t: LX.f('{0} is already a Heffy shortcut. Each one needs its own keys.', fmtShortcut(s)), c: 'bad' };
      else { problem = null; save({ [key]: s }); }
      stop();
    }
    function start() {
      problem = null;
      recording = true;
      send({ type: 'ui_record', on: true });
      window.addEventListener('keydown', onKey, true);
      paint();
    }
    function stop() {
      if (recording) send({ type: 'ui_record', on: false });
      recording = false;
      window.removeEventListener('keydown', onKey, true);
      paint();
    }
    on(paint);
    return el;
  }

  /* 026-L8-crash-client start */
  // Settings > Privacy: the opt-in crash-report switch and the privacy page.
  const PRIVACY_URL = 'https://heffy.dev/src/privacy.html';
  function PrivacyPane() {
    const crash = toggleRow('Send anonymous crash reports',
      'When Heffy crashes, it sends the app version, the Windows build, the processor architecture, the error code, the stack frames with user names and file paths removed, and a random report number. Nothing is sent unless you turn this on.',
      'crash_reports', null, 'shield');
    const policy = row('Privacy policy',
      'What a crash report holds, how long it is kept and how to turn it off.',
      button('Read the privacy policy', 'small', () => openUrl(PRIVACY_URL)), { icon: 'globe' });
    return h('div', null, h('div', { class: 'group' }, h('div', { class: 'rows' }, crash, policy)));
  }
  /* 026-L8-crash-client end */

  function SettingsPage() {
    const TABS = [
      { id: 'general', t: 'General', icon: 'sliders' },
      { id: 'models', t: 'Models & keys', icon: 'cpu' },
      { id: 'voice', t: 'Voice', icon: 'mic' },
      { id: 'companion', t: 'Companion', icon: 'plane' },
      /* 026-L8-crash-client start */
      { id: 'privacy', t: 'Privacy', icon: 'shield' },
      /* 026-L8-crash-client end */
      { id: 'system', t: 'System', icon: 'info' },
    ];
    let tab = 'general';
    // Who is here: the chosen companion and what it thinks with.
    const whoArt = h('span', { class: 'who-art' });
    const fig = companionFigure({ state: 'idle', small: true, width: 60 });
    whoArt.append(fig.el);
    const whoLine = h('span');
    on((v) => {
      const s = S();
      fig.set(s.companion);
      show(fig.el, s.show_buddy !== false);
      const p = providerOf(s.provider || '');
      setText(whoLine, !s.provider ? 'No brain connected' : p.vendor === PC ? (isConnected(v) ? 'Runs on this PC' : 'On this PC, not running') : isConnected(v) ? LX.f('Connected to {0}', LX.tr(vendorName(p.vendor))) : LX.f('{0}, not connected', LX.tr(vendorName(p.vendor))));
    });
    const side = h('nav', { class: 'side', 'aria-label': 'Settings' }, h('div', { class: 's-who' }, whoArt, h('div', { style: { 'min-width': '0' } }, h('b', null, 'Heffy'), whoLine)));
    const navs = {};
    for (const t of TABS) {
      navs[t.id] = h('button', { class: 'nav', type: 'button', role: 'tab', onclick: () => go(t.id) }, icon(t.icon), t.t);
      side.append(navs[t.id]);
    }
    /* 026-update-glow start */
    const navDot = h('span', { class: 'upd-dot nav-dot', 'aria-hidden': 'true', title: 'A new version of Heffy is available' });
    navs.system.append(navDot);
    on((v) => show(navDot, !!updateGlow(v.update)));
    /* 026-update-glow end */
    const title = h('div', { class: 'main-head', role: 'heading', 'aria-level': '1' });
    const body = h('div', { class: 'main-body' });
    const panes = {
      general: General(), models: ModelsAndKeys(), voice: Voice(), companion: CompanionPane(), system: SystemPane(),
    };
    /* 026-L8-crash-client start */
    panes.privacy = PrivacyPane();
    /* 026-L8-crash-client end */
    body.append(...Object.values(panes));
    root.append(h('div', { class: 'win' }, side, h('main', { class: 'main' }, title, body)));
    // `voice` opens a tab; `voice:models` also scrolls to that part of it.
    // Old tab names (keys, about, appearance, shortcuts) still land in the
    // five-tab layout, so links saved by earlier versions keep working.
    const ALIAS = { keys: 'models', about: 'system', appearance: 'system', shortcuts: 'system' };
    function go(to) {
      const [rawId, anchor] = String(to).split(':');
      const id = ALIAS[rawId] || rawId;
      if (!panes[id]) return;
      tab = id;
      for (const t of TABS) {
        navs[t.id].setAttribute('aria-selected', String(t.id === id));
        show(panes[t.id], t.id === id);
      }
      setText(title, TABS.find((t) => t.id === id).t);
      body.scrollTop = 0;
      const at = anchor && panes[id].querySelector('[data-anchor="' + anchor + '"]');
      if (at) body.scrollTop = at.getBoundingClientRect().top - body.getBoundingClientRect().top - 6;
    }
    go(tab);
    window.addEventListener('ff-nav', (e) => go(e.detail));
  }

  function General() {
    const modeNote = h('div', { class: 'd' });
    on((v) => setText(modeNote, modeLine(Object.assign({}, S(), { mode: v.mode }))));
    const behaviour = group('Behaviour',
      h('div', { class: 'r stack' },
        h('div', { class: 'lbl' }, h('div', { class: 't' }, 'Mode'), modeNote),
        segments('Mode', MODES, () => V.mode, (m) => { send({ type: 'set_mode', mode: m }); })));

    const appSel = selectEl('App to share', () => {
      const apps = ((V && V.ui && V.ui.apps) || []).slice();
      const cur = S().private_app;
      if (cur && !apps.includes(cur)) apps.unshift(cur);
      return [['', 'Pick an app']].concat(apps.map((a) => [a, a]));
    }, () => S().private_app || '', (a) => save({ private_app: a || null }));
    const appRow = row('App to share', 'Only this app’s windows are sent. Everything else is blacked out.',
      [appSel, link('Refresh', () => send({ type: 'ui_apps' }), 'quiet')]);
    /* 026-B1-messages start */
    appRow.dataset.anchor = 'app';
    on(() => show(appRow, S().capture_mode === 'private' || S().mode === 'background'));
    /* 026-B1-messages end */
    const sendLine = h('div', { class: 'r note' });
    on((v) => setText(sendLine, sendingText(Object.assign({}, v, { settings: S() })) + '.'));
    const share = group('What leaves your PC',
      row('Share', 'Whole screen sends every window on the display you use. Private mode sends one app.',
        segments('Share', [{ v: 'full', t: 'Whole screen' }, { v: 'private', t: 'Private: one app' }], () => S().capture_mode, (m) => save({ capture_mode: m })), { icon: 'monitor' }),
      appRow,
      toggleRow('Let the model see Heffy', 'When this is on, the companion, pills and panel show in the screenshots the model sees. When it is off, Heffy hides them only while it takes a screenshot for the model; your own screenshots still show Heffy.', 'see_heffy', null, 'eye'),
      sendLine);

    const cd = h('span');
    on(() => setText(cd, LX.f('{0} s', Math.round(S().countdown))));
    const step = (d) => save({ countdown: Math.min(15, Math.max(1, Math.round(S().countdown) + d)) });
    const safety = group('Safety',
      toggleRow('Ask before sending, deleting, paying or entering a password', 'Everything else runs without asking. Off: Heffy never asks.', 'confirm_risky', null, 'shield'),
      row('Countdown', 'How long a confirmation waits before Heffy takes it as Don’t send. 12 seconds by default; a long text waits up to 15 seconds.',
        h('div', { class: 'stepper' }, h('button', { type: 'button', 'aria-label': 'Shorter', onclick: () => step(-1) }, '−'), cd,
          h('button', { type: 'button', 'aria-label': 'Longer', onclick: () => step(1) }, '+')), { icon: 'clock' }),
      toggleRow('Allow Drive mode', 'Drive uses your real mouse and keyboard. Press Esc twice to stop.', 'drive_consent', null, 'hand'),
      row('Stop everything', 'Always on, in every app.', keycaps(['Esc', 'Esc']), { icon: 'stop' }));
    /* 026-B1-messages start */
    safety.dataset.anchor = 'safety';
    /* 026-B1-messages end */

    const startup = group('Startup and memory',
      toggleRow('Open Heffy when I sign in', null, 'launch_at_login', null, 'power'),
      toggleRow('Remember my recent tasks and preferences', 'Kept on this PC. A short summary goes to your model with each request.', 'memory_enabled', null, 'clock'));
    return h('div', null, behaviour, share, safety, startup);
  }

  function CompanionPane() {
    const pointer = group('On your screen',
      toggleRow('Follow my cursor instead of resting in the corner', null, 'follow_cursor', () => !S().show_buddy, 'cursor'),
      toggleRow('Let Heffy draw on my screen', 'Boxes, arrows, numbered steps and written answers. Esc clears them.', 'drawing_on', null, 'pen'));
    return h('div', null, h('div', { class: 'group' }, CompanionPicker(false)), pointer);
  }

  function Models() {
    // The brain: what it thinks with now, and the model step to change it.
    const brainVal = h('span', { class: 'val' });
    const provVal = h('span', { class: 'state-ok' });
    // "I think with Claude Haiku 5.5 (Anthropic)": the brain in words, so it
    // is not mixed up with the Live model below.
    const brainSays = h('span');
    on((v) => {
      const s = S();
      const p = providerOf(s.provider || '');
      // The model's own name when the provider's list has it, else its id
      // without the maker's prefix ("google/").
      const m = modelInUse(s);
      const nm = m && m.name ? m.name.replace(/^[^:]+:\s*/, '') : String(p.model || '').split('/').pop();
      setText(brainVal, !s.provider ? 'None' : p.vendor === 'fake' ? 'Demo model' : p.vendor === PC ? (PCV().vision_name || p.model) : (modelName(s, m, nm) || 'Codex’s default model'));
      brainVal.title = p.model || '';
      const st = v.brain.state;
      const ok = isConnected(v) && !v.brain_unverified;
      provVal.replaceChildren(h('span', { class: 'dot', style: { background: ok ? 'var(--ok-dot)' : st === 'starting' ? '#e8a800' : 'var(--bad)' } }),
        LX.tr(!s.provider ? 'Not connected' : vendorName(p.vendor)));
      setText(brainSays, thinksWith(s, m, nm));
    });
    const brainRow = row('Brain', h('span', null, brainSays, ' It plans every step, and it must read images, because it sees your screen.'),
      [brainVal, button('Change', 'small', () => send({ type: 'open_connect' }))], { icon: 'cpu' });
    const pickBrainModel = (id) => {
      const s = S();
      const p = providerOf(s.provider || '');
      const m = (id || '').trim();
      if (p.vendor === 'fake') { save({ provider: 'fake:' + (m || 'demo') }); return; }
      if (p.vendor === PC) { save({ provider: p.vendor + ':' + (m || p.model) }); return; }
      if (p.vendor === 'chatgpt' || p.vendor === 'codex') { send({ type: 'use_subscription', model: m }); return; }
      if (p.vendor === CUSTOM) {
        const c = customOf(s.provider_base_url);
        send({ type: 'connect_check', vendor: CUSTOM, base_url: s.provider_base_url, name: (c || {}).name || '', model: m, key: null, ping: true });
        return;
      }
      send({ type: 'connect_check', vendor: p.vendor, model: m, key: null, ping: true });
    };
    const brainModelSel = ModelDropdown({
      label: 'Brain model',
      vendor: () => providerOf(S().provider || '').vendor,
      value: () => {
        const p = providerOf(S().provider || '');
        return p.model || recommendedModel(p.vendor, '', '');
      },
      fallback: () => {
        const p = providerOf(S().provider || '');
        const m = p.model || recommendedModel(p.vendor, '', '');
        return { id: m, name: m || 'Default model', recommended: true };
      },
      defaultLabel: 'Default model',
      placeholder: 'Type the model name',
      hint: () => '',
      onPick: pickBrainModel,
    });
    const modelRow = row('Model', 'The model I think with. I check it with the saved key when you pick another one, or choose Other… and type a name.', brainModelSel, { icon: 'cpu' });
    const provDesc = h('span');
    on((v) => {
      const p = providerOf(S().provider || '');
      const preset = p.preset;
      setText(provDesc, LOCAL_GROUP.includes(p.vendor) || p.vendor === PC ? 'On this PC, no key' : p.vendor === 'chatgpt' || p.vendor === 'codex' ? 'Your ChatGPT plan, through Codex'
        : preset && preset.key ? (keySet(preset.key) ? 'Key saved in Credential Manager' : 'No key saved') : p.vendor === CUSTOM ? 'Your own server' : '');
    });
    const provRow = row('Provider', provDesc, [provVal, button('Switch', 'small', () => send({ type: 'open_connect' }))], { icon: 'globe' });
    // How to get the key of the provider in use, while it needs one.
    const provHelp = h('div', { class: 'kh-in-row' });
    const provHelps = {};
    on(() => {
      const p = providerOf(S().provider || '');
      const preset = p.preset;
      const v = preset && preset.key && KEY_HINTS[p.vendor] ? p.vendor : null;
      show(provHelp, !!v);
      if (!v) return;
      if (!provHelps[v]) provHelps[v] = keyHelp(v, { fold: true, short: true, open: () => !keySet(preset.key) });
      if (provHelp.firstChild !== provHelps[v]) provHelp.replaceChildren(provHelps[v]);
    });
    provRow.querySelector('.lbl').append(provHelp);
    provRow.classList.add('key-r');

    const bText = h('span');
    const bRetry = button('Retry', 'small', () => send({ type: 'retry_brain' }));
    const bDetail = h('div', { class: 'r note sel' });
    on((v) => {
      const st = v.brain.state;
      const unverified = st === 'ready' && !!v.brain_unverified;
      setText(bText, unverified ? 'Connected, not verified' : { ready: 'Connected', starting: 'Starting', foreign: 'Another program holds the port', failed: 'Not running', stopped: 'Stopped' }[st] || st);
      show(bRetry, st === 'failed' || st === 'foreign' || st === 'stopped');
      show(bDetail, !!v.brain.detail);
      setText(bDetail, v.brain.detail || '');
    });
    const main = h('div', { class: 'group', 'data-anchor': 'brain' }, h('div', { class: 'rows' }, brainRow, modelRow, provRow, row('Status', null, [h('span', { class: 'val' }, bText), bRetry], { icon: 'bolt' }), bDetail));

    const deciderSel = selectEl('Decider', () => {
      const opts = [['local', 'On this PC (no key)'], ['openai:gpt-6-luna', 'OpenAI gpt-6-luna'], ['structured:' + S().provider, 'The planner model']];
      if (!opts.some((o) => o[0] === S().decider)) opts.push([S().decider, S().decider]);
      return opts;
    }, () => S().decider, (d) => save({ decider: d }));
    // Live mode: its own block, apart from the brain. Its state in words
    // first; the model's id only as small text under the picker.
    const liveSel = selectEl('Live model', () => {
      const opts = LIVE.slice();
      if (!opts.some((o) => o[0] === S().live_provider)) opts.push([S().live_provider, S().live_provider]);
      return opts;
    }, () => S().live_provider, (d) => save({ live_provider: d }));
    const liveSays = h('span');
    const liveDesc = h('div', { class: 'd' });
    /* 026-B1-messages start */
    const liveKey = button('', 'small', () => window.dispatchEvent(new CustomEvent('ff-nav', { detail: 'models:' + (LIVE_KEY[providerOf(S().live_provider || '').vendor] || ['', ''])[0] })));
    /* 026-B1-messages end */
    const liveId = h('span', { class: 'mono live-id sel' });
    /* 027-live-picker start */
    const liveNote = h('div', { class: 'd' });
    /* 027-live-picker end */
    const liveModelRow = row('Live model', h('span', null, 'The model I talk with while Live is on.', liveId, liveNote), liveSel);
    on(() => {
      /* 026-B1-messages start */
      const ls = liveState(S());
      setText(liveSays, ls.vendor || ls.ready ? ls.text : 'Live talk is not available.');
      setText(liveDesc, ls.vendor || ls.ready ? '' : 'Pick a Live model below, or add a key to use Live talk.');
      show(liveDesc, !ls.vendor && !ls.ready);
      liveSays.className = ls.ready ? 'state-ok' : 'live-unset';
      setText(liveKey, ls.button || '');
      show(liveKey, !ls.ready && !!ls.button);
      // The model selector stays reachable even while the key of the chosen
      // Live model is missing: another Live model may already have its key.
      setText(liveId, S().live_provider || '');
      /* 027-live-picker start */
      setText(liveNote, LIVE_NOTE[S().live_provider] || '');
      show(liveNote, !!LIVE_NOTE[S().live_provider]);
      /* 027-live-picker end */
      /* 026-B1-messages end */
    });
    const live = h('div', { class: 'group live-group' }, h('h3', null, 'Live mode'), h('div', { class: 'rows' },
      row(liveSays, liveDesc, liveKey, { icon: 'mic', cls: 'live-state' }),
      liveModelRow));
    // On this PC Live is off (the Offline group says why): no Live model to pick.
    on(() => show(live, !onPc()));
    // For developers: where the brain runs. Folded inside "More".
    const dev = expander('For developers', 'Where the app finds its brain', 'command',
      row('Brain URL', 'The address the app talks to its brain at. Local by default.', textField('Brain URL', () => S().brain_url, (u) => save({ brain_url: u }), { class: 'field mono', style: { width: '300px' } })),
      toggleRow('Start the brain automatically', 'When nothing answers at a local address, Heffy starts one with your model and keys.', 'auto_start_brain'));
    dev.classList.add('dev-fold');
    const more = expander('Safety check and the brain', 'The model that judges risky steps, and where the brain runs', 'sliders',
      row('Safety decider', 'Decides whether a step is risky and must ask you first.', deciderSel),
      dev);
    return h('div', null, main, live, PcGroup(), h('div', { class: 'group' }, h('h3', null, 'More'), more));
  }

  // Settings > Models: "Keep it on this PC", with what it promises in plain words.
  function PcGroup() {
    const pcT = h('div', { class: 't' });
    const pcD = h('div', { class: 'd' });
    const ctl = h('div', { class: 'ctl' });
    const remove = link('Remove the downloaded model', () => send({ type: 'remove_on_this_pc' }), 'quiet');
    const foot = h('div', { class: 'r pc-foot' }, remove);
    on(() => {
      const o = PCV();
      const act = pcAction(o);
      // In use and whole: only when the plan says ready. When the files are
      // gone or damaged the button is Repair; when this PC cannot run it, the reason.
      const inUse = o.active && o.state === 'ready';
      const stuck = o.active && o.state === 'unavailable';
      const repair = o.active && !inUse && !stuck;
      setText(pcT, repair ? 'The model on this PC needs repair' : stuck ? 'The model on this PC cannot run' : o.active ? 'Everything stays on this PC' : 'Keep it on this PC');
      setText(pcD, stuck ? (o.error || 'Heffy cannot run the model on this PC.') : repair
        ? 'Some of the model\u2019s files are missing or were changed, so Heffy cannot use it. Repair downloads what is missing, checks it and starts it again.'
        : o.active
        ? 'Heffy reads your screen, hears you and checks risky steps right here. Nothing leaves this computer, so Live mode and cloud speech are off.'
        : o.total_mb ? LX.f('Heffy downloads two models, {0} in all: one reads the screen, the other hears you. After that nothing leaves this computer, and Heffy works with the internet off.', sizeText(o.total_mb))
        : 'Heffy downloads two models: one reads the screen, the other hears you. After that nothing leaves this computer, and Heffy works with the internet off.');
      const sig = JSON.stringify([inUse, act && act.t, act && !!act.off]);
      if (ctl.dataset.sig !== sig) {
        ctl.dataset.sig = sig;
        // replaceChildren(null) would write the word "null": no control means no child.
        const control = inUse ? h('span', { class: 'tag ok' }, icon('check'), 'In use')
          : act ? button(act.t === 'Pause' ? act.t : [icon('download'), act.t], 'small' + (act.t === 'Pause' ? '' : ' primary'), act.run || null, { disabled: !!act.off }) : null;
        ctl.replaceChildren(...(control ? [control] : []));
      }
      show(foot, !o.active && (o.state === 'downloaded' || o.state === 'ready'));
    });
    const head = h('div', { class: 'r' }, icon('shield', 'ri'), h('div', { class: 'lbl' }, pcT, pcD), ctl);
    return h('div', { class: 'group pc-group' }, h('h3', null, 'Offline'),
      h('div', { class: 'rows' }, head, h('div', { class: 'r pc-r' }, pcBox()), foot));
  }

  // A card whose first row opens the rest.
  function expander(title, desc, ic, ...rows) {
    let open = false;
    const chev = icon('chevdown', 'chev');
    const head = h('button', { class: 'r more-toggle', type: 'button', 'aria-expanded': 'false', onclick: () => { open = !open; draw(); } },
      icon(ic, 'ri'), h('div', { class: 'lbl' }, h('div', { class: 't' }, title), h('div', { class: 'd' }, desc)), chev);
    const rest = h('div', null, rows);
    function draw() { head.setAttribute('aria-expanded', String(open)); show(rest, open); }
    draw();
    return h('div', { class: 'rows' }, head, rest);
  }

  function Keys() {
    const replacing = {};
    const rowsBox = h('div', { class: 'rows' });
    const made = {};
    function keyRow(env) {
      const p = PROVIDERS.find((x) => x.key === env);
      const input = h('input', { class: 'field mono', type: 'password', placeholder: 'Paste the key', autocomplete: 'off', spellcheck: 'false', 'aria-label': LX.f('{0} key', LX.tr(KEY_NAMES[env] || env)), style: { width: '220px' } });
      const saveKey = () => {
        const value = input.value.trim();
        if (!value) return;
        send({ type: 'save_key', env, value });
        input.value = '';
        replacing[env] = false;
        saveBtn.disabled = true;
        render();
      };
      const saveBtn = button('Save', 'small primary', saveKey);
      saveBtn.disabled = true;
      input.addEventListener('input', () => { saveBtn.disabled = !input.value.trim(); });
      input.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !saveBtn.disabled) saveKey(); if (e.key === 'Escape' && replacing[env]) { replacing[env] = false; input.value = ''; render(); } });
      const savedTag = h('span', { class: 'tag ok' }, icon('check'), 'Saved');
      const replaceBtn = button('Replace', 'small', () => { replacing[env] = true; render(); input.focus(); });
      const removeBtn = button('Remove', 'small danger', () => send({ type: 'delete_key', env }));
      const cancel = link('Cancel', () => { replacing[env] = false; input.value = ''; render(); }, 'quiet');
      const ctl = h('div', { class: 'ctl' });
      const desc = h('div', { class: 'd' }, h('div', { class: 'mono' }, env));
      const sv = !p && STT_SERVICES.find((x) => x.key === env);
      const vendor = p ? p.v : sv ? sv.v : null;
      // Open by itself only for a key Heffy needs now and does not have, or
      // the one a button sent the person here for ("models:GEMINI_API_KEY").
      const needed = () => !keySet(env) && (wantKey === env || providerOf(S().provider || '').vendor === vendor || (!S().voice_local && sttVendor(S().stt) === vendor));
      const help = vendor ? keyHelp(vendor, { fold: true, short: true, open: needed }) : null;
      if (env === 'CUSTOM_STT_API_KEY') desc.append(h('div', { style: { 'margin-top': '4px' } }, 'Only if your own speech server asks for one. It goes only to that server.'));
      const el = h('div', { class: 'r key-r', 'data-anchor': env }, icon('key', 'ri'), h('div', { class: 'lbl' }, h('div', { class: 't' }, KEY_NAMES[env] || env), desc, help), ctl);
      return {
        el,
        update(k) {
          const editing = !k.set || replacing[env];
          const want = editing ? [input, saveBtn].concat(k.set ? [cancel] : []) : [savedTag, replaceBtn, removeBtn];
          if (want.some((w, i) => ctl.children[i] !== w) || ctl.children.length !== want.length) ctl.replaceChildren(...want);
        },
      };
    }
    let wantKey = null;
    window.addEventListener('ff-nav', (e) => {
      const [tab, env] = String(e.detail).split(':');
      if ((tab === 'models' || tab === 'keys') && env) { wantKey = env; render(); }
    });
    on((v) => {
      for (const k of v.keys || []) {
        if (!made[k.env]) { made[k.env] = keyRow(k.env); rowsBox.append(made[k.env].el); }
        made[k.env].update(k);
      }
    });
    const note = h('div', { class: 'rows' }, h('div', { class: 'r note' },
      'Keys are kept in Windows Credential Manager. Heffy never shows a saved key again, and hands the keys of the model and the speech to text you picked (and the OpenAI key, if saved) only to the brain it starts on this PC, as that process’s environment: never over the network, never to files or logs. Saving a key restarts that brain.'));
    return h('div', null, h('div', { class: 'group' }, rowsBox), h('div', { class: 'group' }, note));
  }

  // Settings > Models & keys: the brain and Live controls together with the
  // API keys they need, in the one tab.
  function ModelsAndKeys() {
    const keys = Keys();
    keys.dataset.anchor = 'keys';
    return h('div', null, Models(), keys);
  }

  // Settings > System: the look, the shortcuts, updates, About and Setup.
  function SystemPane() {
    const updates = UpdatesGroup();
    updates.dataset.anchor = 'updates';
    const setup = group('Setup',
      row('Setup', 'Runs the first-run setup again. Your settings and consent stay.', button('Run setup again', 'small', () => send({ type: 'open_onboarding' })), { icon: 'play' }));
    return h('div', null, LanguageGroup(), Appearance(), Shortcuts(), updates, About(), setup);
  }

  /* 027-i18n-lang start */
  // Settings > System > App language. The names are the languages' own, so they are never translated.
  function LanguageGroup() {
    const choices = () => [['auto', 'Automatic (as in Windows)'], ['en', LX.raw('English')], ['ru', LX.raw('Русский')]];
    return group('App language',
      row('Language of Heffy’s windows', 'Automatic follows the display language of Windows. A change applies to every open window at once.',
        selectEl('App language', choices, () => S().ui_language || 'auto', (x) => save({ ui_language: x }))));
  }
  /* 027-i18n-lang end */

  // Settings > Appearance: the text size and the font of the panel and the
  // question pill, with the panel itself as the preview. A pick saves at once.
  const SAMPLE = {
    q: 'Send this email to Anna Petrova?',
    detail: 'Hi Anna,\n\nHere is the March invoice from Northwind for your records. The PDF is attached.\n\nThanks,\nSam',
  };
  function Appearance() {
    const sizeName = h('span');
    const fill = h('i');
    const track = h('div', { class: 'track' }, fill);
    const stops = TEXT_SIZES.map((x, i) => {
      const b = h('button', { class: 'stop', type: 'button', role: 'radio', 'aria-label': x.t, title: x.t, style: { left: (i * 100 / 3) + '%' }, onclick: () => save({ text_size: x.v }) });
      track.append(b);
      return b;
    });
    const ticks = h('div', { class: 'ticks', 'aria-hidden': 'true' }, TEXT_SIZES.map((x, i) => h('span', { style: { left: (i * 100 / 3) + '%' } }, x.t)));
    const sizeCard = h('div', { class: 'rows ctl-card', role: 'radiogroup', 'aria-label': 'Text size' },
      h('div', { class: 'lbl2' }, 'Text size', sizeName),
      h('div', { class: 'slider' }, h('span', { class: 'a1', 'aria-hidden': 'true' }, 'A'), track, h('span', { class: 'a2', 'aria-hidden': 'true' }, 'A')), ticks);
    const fontEls = FONTS.map((f) => {
      const radio = h('span', { class: 'radio', 'aria-hidden': 'true' });
      const b = h('button', { class: 'fopt', type: 'button', role: 'radio', onclick: () => save({ font: f.v }) },
        radio, h('span', null, h('span', { class: 'nm pf-' + f.v, style: { 'font-family': 'var(--pf)' } }, f.t), h('span', { class: 'ds' }, f.d)));
      return { f, b, radio };
    });
    const fontCard = h('div', { class: 'rows ctl-card' }, h('div', { class: 'lbl2' }, 'Font'),
      h('div', { class: 'fonts', role: 'radiogroup', 'aria-label': 'Font' }, fontEls.map((x) => x.b)));

    // The preview: the panel with a question, light or dark.
    let dark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
    const tabs = h('div', { class: 'pv-tabs', role: 'radiogroup', 'aria-label': 'Preview theme' });
    const lightT = h('button', { type: 'button', role: 'radio', onclick: () => { dark = false; draw(); } }, 'Light');
    const darkT = h('button', { type: 'button', role: 'radio', onclick: () => { dark = true; draw(); } }, 'Dark');
    tabs.append(lightT, darkT);
    const RING = 2 * Math.PI * 12;
    const ringEl = h('span', { class: 'c-ring', 'aria-hidden': 'true' });
    ringEl.innerHTML = '<svg viewBox="0 0 28 28"><circle class="bg" cx="14" cy="14" r="12"/><circle class="arc" cx="14" cy="14" r="12"/></svg>';
    // Set through the style object: the CSP refuses style attributes.
    ringEl.querySelector('.arc').style.strokeDasharray = RING.toFixed(2);
    ringEl.querySelector('.arc').style.strokeDashoffset = (RING * 0.2).toFixed(2);
    ringEl.append(h('span', { class: 'n' }, '24'));
    const pvActions = h('div', { class: 'c-actions' }, h('button', { class: 'btn no', type: 'button', tabindex: '-1' }, 'Don’t send'), h('button', { class: 'btn primary yes', type: 'button', tabindex: '-1' }, 'Allow'));
    const pvPanel = h('div', { class: 'pv-panel', 'aria-label': 'Preview of the panel' },
      h('div', { class: 'p-head' }, mark(28), h('span', { class: 'name' }, 'Heffy'), h('span', { class: 'p-status' }, 'Waiting for you'), h('span', { class: 'iconbtn' }, icon('gear'))),
      h('div', { class: 'p-confirm' }, h('div', { class: 'who' }, ringEl, h('span', { class: 'c-head' }, 'Heffy asks first')),
        h('div', { class: 'c-sum' }, SAMPLE.q), h('div', { class: 'c-detail' }, SAMPLE.detail), pvActions, h('div', { class: 'c-note' }, LX.tr('Click Allow. Voice can’t approve this.') + '\n' + LX.tr('No answer counts as No.'))));
    const preview = h('div', { class: 'preview' }, h('span', { class: 'pv-lab' }, 'Preview'), tabs, pvPanel);
    function draw() {
      preview.classList.toggle('dark', dark);
      preview.classList.toggle('light', !dark);
      lightT.setAttribute('aria-checked', String(!dark));
      darkT.setAttribute('aria-checked', String(dark));
    }
    on(() => {
      const s = S();
      const sz = sizeOf(s);
      const i = TEXT_SIZES.findIndex((x) => x.v === sz);
      setText(sizeName, TEXT_SIZES[i].t);
      fill.style.width = (i * 100 / 3) + '%';
      stops.forEach((b, k) => b.setAttribute('aria-checked', String(k === i)));
      [...ticks.children].forEach((t, k) => t.classList.toggle('on', k === i));
      for (const x of fontEls) {
        const on_ = x.f.v === fontOf(s);
        x.b.setAttribute('aria-checked', String(on_));
        x.radio.setAttribute('aria-checked', String(on_));
      }
      typeClass(pvPanel, s);
      requestAnimationFrame(() => fitButtons(pvActions));
    });
    draw();
    return h('div', { class: 'appear' },
      h('div', null, sizeCard, fontCard, h('p', { class: 'foot-note' }, 'Every size and font fits. A long text scrolls inside its own box, and the buttons stay in view.')),
      preview);
  }

  // ---------------------------------------------------------------- speech to text

  // Speech to text, in three groups (TASK-VOICE 2): a model on this PC, a
  // service with an API key, or your own server. The cloud lines say what
  // trying costs only where the service's own page states it; every one
  // links to that page.
  const STT_SERVICES = [
    { v: 'groq', t: 'Groq', model: 'whisper-large-v3-turbo', key: 'GROQ_API_KEY', trial: 'Free plan with usage limits', price: 'https://groq.com/pricing', keyUrl: 'https://console.groq.com/keys', keyHost: 'console.groq.com' },
    { v: 'assemblyai', t: 'AssemblyAI', model: 'assemblyai-stt-3-7', key: 'ASSEMBLYAI_API_KEY', trial: '$50 free credit when you sign up, no card needed', price: 'https://www.assemblyai.com/pricing', keyUrl: 'https://www.assemblyai.com/dashboard/api-keys', keyHost: 'assemblyai.com' },
    { v: 'deepgram', t: 'Deepgram', model: 'nova-3', key: 'DEEPGRAM_API_KEY', trial: '$200 free credit when you sign up, no card needed', price: 'https://deepgram.com/pricing', keyUrl: 'https://console.deepgram.com/', keyHost: 'console.deepgram.com' },
    { v: 'gemini', t: 'Gemini', model: 'gemini-3.5-flash-lite', key: 'GEMINI_API_KEY', trial: 'Free tier with usage limits', price: 'https://aistudio.google.com/docs/pricing', keyUrl: 'https://aistudio.google.com/apikey', keyHost: 'aistudio.google.com' },
    { v: 'openai', t: 'OpenAI', model: 'gpt-4o-mini-transcribe', key: 'OPENAI_API_KEY', trial: 'Needs paid credits', price: 'https://developers.openai.com/api/docs/pricing', keyUrl: 'https://platform.openai.com/api-keys', keyHost: 'platform.openai.com' },
  ];
  const CUSTOM_STT = 'custom-stt';
  const sttVendor = (spec) => String(spec || '').split(':')[0];
  const sttModel = (spec) => { const s = String(spec || ''); const i = s.indexOf(':'); return i < 0 ? '' : s.slice(i + 1); };
  const keySaved = (env) => !!((V && V.keys) || []).find((k) => k.env === env && k.set);
  const bestFor = (lang) => ((V && V.speech_models) || []).find((m) => (m.best_for || []).includes(lang)) || null;
  // Can Heffy turn speech into text with what is chosen now? Why not, if not.
  function sttProblem(s) {
    if (s.voice_local) {
      const m = ((V && V.speech_models) || []).find((x) => x.spec === s.speech_model);
      if (!m || !m.installed) return 'Download a speech model or pick a service first';
      return null;
    }
    const v = sttVendor(s.stt);
    if (v === CUSTOM_STT) return String(s.stt_base_url || '').trim() ? null : 'Type your server’s address first';
    // A DeepSeek brain turns speech into text with its own key (speech_by_model).
    if (V && V.speech_by_model) return null;
    const svc = STT_SERVICES.find((x) => x.v === v);
    if (svc && !keySaved(svc.key)) return LX.f('Save the {0} key first', svc.t);
    if (!svc && !String(s.stt || '').trim()) return 'Pick how Heffy turns speech into text';
    return null;
  }
  // The last key check, when it is about `spec` (and `url` for your server).
  function checkOf(spec, url) {
    const c = V && V.stt_check;
    return c && c.spec === spec && (sttVendor(spec) !== CUSTOM_STT || c.base_url === (url || '')) ? c : null;
  }
  function sttCheckLine(el, c) {
    if (!c) { el.replaceChildren(); show(el, false); return; }
    show(el, true);
    el.className = 'stt-check' + (c.running ? '' : c.ok ? ' ok' : ' bad');
    el.replaceChildren(c.running ? h('span', { class: 'spinner' }) : icon(c.ok ? 'check' : 'warn'), h('span', { class: 'sel' }, c.running ? LX.tr('Checking…') : c.message));
  }
  // A key field for `env`: paste and save, or saved with Replace and Remove.
  function keyEditor(env, name) {
    let replacing = false;
    const input = h('input', { class: 'field mono', type: 'password', placeholder: LX.f('Paste the {0} key', name), autocomplete: 'off', spellcheck: 'false', 'aria-label': LX.f('{0} key', name) });
    const saveBtn = button('Save key', 'small primary', () => {
      const value = input.value.trim();
      if (!value) return;
      send({ type: 'save_key', env, value });
      input.value = '';
      replacing = false;
      saveBtn.disabled = true;
      render();
    });
    saveBtn.disabled = true;
    input.addEventListener('input', () => { saveBtn.disabled = !input.value.trim(); });
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !saveBtn.disabled) saveBtn.click(); });
    const saved = h('span', { class: 'tag ok' }, icon('check'), 'Key saved');
    const replace = button('Replace', 'small', () => { replacing = true; render(); input.focus(); });
    const remove = button('Remove', 'small danger', () => send({ type: 'delete_key', env }));
    const el = h('div', { class: 'stt-key row' });
    on(() => {
      const want = keySaved(env) && !replacing ? [saved, replace, remove] : [input, saveBtn];
      if (want.some((w, i) => el.children[i] !== w) || el.children.length !== want.length) el.replaceChildren(...want);
    });
    return el;
  }

  // What is chosen now, and whether it works: the first thing to read.
  function sttNow() {
    const now = h('div', { class: 'stt-now' });
    on((v) => {
      const s = S();
      const problem = sttProblem(s);
      let what;
      if (s.voice_local) {
        const m = (v.speech_models || []).find((x) => x.spec === s.speech_model);
        what = LX.f('{0} on this PC', m ? m.name : (s.speech_model || LX.tr('a speech model')));
      } else if (sttVendor(s.stt) === CUSTOM_STT) what = LX.tr('your own server');
      else if (v.speech_by_model) what = LX.tr('DeepSeek, with the key of the brain you connected');
      else {
        const svc = STT_SERVICES.find((x) => x.v === sttVendor(s.stt));
        what = svc ? svc.t : (s.stt || LX.tr('nothing yet'));
      }
      const sig = JSON.stringify([what, problem]);
      if (now.dataset.sig === sig) return;
      now.dataset.sig = sig;
      now.className = 'stt-now' + (problem ? ' warn' : ' ok');
      let text = LX.f('Now: {0}.', what);
      if (problem && s.voice_local) text = LX.tr('Nothing is set up yet. Download a model below, or pick a service.');
      else if (problem && sttVendor(s.stt) === CUSTOM_STT) text = LX.tr('Now: your own server, but it has no address yet. Type it below.');
      else if (problem) text = LX.f('Now: {0}, but no key is saved. Save the key below, or pick another choice.', what);
      now.replaceChildren(icon(problem ? 'warn' : 'check'), h('span', null, text));
    });
    return now;
  }

  // The three groups. `ob`: the onboarding's look (bigger cards). `only`:
  // one group ('local', 'cloud' or 'custom'), as the conversation asks.
  function SttPicker(ob, only) {
    const wrap = h('div', { class: 'stt' + (ob ? ' in-ob' : '') });
    const head = (title, desc) => h('div', { class: 'stt-head' }, h('span', { class: 't' }, title), desc ? h('span', { class: 'd' }, desc) : null);

    // Russian (or another language a model is best at): suggest that model.
    const suggest = h('div', { class: 'stt-suggest' });
    on((v) => {
      const s = S();
      const m = bestFor(s.voice_language);
      const using = m && s.voice_local && s.speech_model === m.spec;
      const sig = JSON.stringify([m && [m.spec, m.installed, m.progress != null], using, s.voice_language]);
      if (suggest.dataset.sig === sig) return;
      suggest.dataset.sig = sig;
      show(suggest, !!m && !using);
      if (!m || using) return;
      const lang = (LANGUAGES.find((l) => l[0] === s.voice_language) || [0, s.voice_language])[1];
      const act = m.installed ? button(LX.f('Use {0}', m.name), 'small primary', () => save({ voice_local: true, speech_model: m.spec }))
        : m.progress != null ? h('span', { class: 'caption' }, 'Downloading…')
          : button([icon('download'), LX.f('Download {0} ({1})', m.name, sizeText(m.size_mb))], 'small primary', () => send({ type: 'install_speech_model', spec: m.spec }), { disabled: modelsBusy(v) || !!v.speech_problem });
      suggest.replaceChildren(icon('info'), h('span', { class: 'grow' }, LX.f('For {0}, {1} is the most accurate model on this PC, and your voice stays here.', LX.tr(lang), m.name)), act);
    });

    // On this PC.
    const local = h('div', { class: 'rows' });
    on((v) => {
      const s = S();
      const sig = JSON.stringify([v.speech_models, v.speech_problem, s.speech_model, s.voice_local, s.voice_language]);
      if (local.dataset.sig === sig) return;
      local.dataset.sig = sig;
      const busy = modelsBusy(v);
      const rows = (v.speech_models || []).map((m) => {
        const chosen = s.voice_local && s.speech_model === m.spec;
        const pick = () => { if (m.installed && !m.removing) save({ voice_local: true, speech_model: m.spec }); };
        const radio = h('button', { class: 'radio', type: 'button', role: 'radio', 'aria-checked': String(chosen), 'aria-label': LX.f('Use {0}', m.name), disabled: !m.installed || m.removing, onclick: pick });
        let right;
        if (m.checking) right = [h('span', { class: 'spinner', title: 'Checking' })];
        else if (m.progress != null) {
          const pct = Math.round(m.progress * 100);
          right = [h('div', { class: 'progress', role: 'progressbar', 'aria-valuenow': String(pct), 'aria-valuemin': '0', 'aria-valuemax': '100' }, h('i', { style: { width: pct + '%' } })),
            h('span', { class: 'pct' }, pct + '%'), button('Cancel', 'small', () => send({ type: 'cancel_speech_model' }))];
        } else if (m.removing) right = [h('span', { class: 'spinner' }), h('span', { class: 'caption' }, 'Removing')];
        else if (m.installed) {
          right = [chosen ? h('span', { class: 'tag ok' }, icon('check'), 'In use') : h('span', { class: 'tag' }, 'On this PC')];
          if (!ob) right.push(button('Remove', 'small', () => send({ type: 'remove_speech_model', spec: m.spec }), { disabled: busy }));
        } else right = [button([icon('download'), 'Download'], 'small', () => send({ type: 'install_speech_model', spec: m.spec }), { disabled: busy || !!v.speech_problem })];
        const best = (m.best_for || []).length ? h('span', { class: 'tag best' }, LX.f('Best for {0}', (m.best_for || []).map((c) => LX.tr((LANGUAGES.find((l) => l[0] === c) || [0, c])[1])).join(', '))) : null;
        const facts = [m.languages, m.speed].filter(Boolean).map(LX.tr).join(' · ');
        return h('div', { class: 'model-row' + (m.error ? ' has-err' : '') + (chosen ? ' on' : ''), onclick: (e) => { if (!e.target.closest('button')) pick(); } }, radio,
          h('div', { class: 'grow' }, h('div', { class: 'nm' }, m.name, h('span', { class: 'mb' }, sizeText(m.size_mb)), best),
            h('div', { class: 'sz' }, facts), h('div', { class: 'sz' }, m.note),
            m.error ? h('div', { class: 'err sel' }, m.error) : null),
          h('div', { class: 'ctl row' }, right));
      });
      if (v.speech_problem) rows.unshift(h('div', { class: 'r note' }, v.speech_problem));
      local.replaceChildren(...rows);
    });

    // With an API key.
    const cloud = h('div', { class: 'rows' });
    for (const svc of STT_SERVICES) {
      const spec = () => (sttVendor(S().stt) === svc.v && sttModel(S().stt) ? S().stt : svc.v + ':' + svc.model);
      const chosen = () => !S().voice_local && sttVendor(S().stt) === svc.v;
      const pick = () => { if (!chosen()) save({ voice_local: false, stt: svc.v + ':' + svc.model }); };
      const radio = h('button', { class: 'radio', type: 'button', role: 'radio', 'aria-label': LX.f('Use {0}', svc.t), onclick: pick });
      const tag = h('span');
      const checkBtn = button('Check the key', 'small', () => send({ type: 'check_stt', spec: spec(), base_url: '' }));
      const result = h('div', { class: 'stt-check' });
      // Partial transcripts (audio/partials.py): only with the wake word on
      // and only while OpenAI is what hears the voice after the name, up to
      // four extra paid calls while the person is still speaking, before the
      // final transcript of the whole request. No measured end-to-end claim.
      const partialNote = h('div', { class: 'faint', style: { 'font-size': '12px' } },
        'While you are still speaking after the name, what you said so far may go to OpenAI up to four times, so Heffy can start acting sooner, before the final transcript of the whole request. Each of those extra calls is a paid one. A model on this PC keeps your voice here.');
      const partialOn = () => !!(S().wake_on && !S().voice_local && !(V && V.speech_by_model) && sttVendor(S().stt) === svc.v);
      if (svc.v === 'openai') on(() => show(partialNote, partialOn()));
      const more = h('div', { class: 'stt-more' }, keyEditor(svc.key, svc.t),
        h('div', { class: 'row', style: { gap: '10px', 'flex-wrap': 'wrap' } }, checkBtn, result),
        keyHelp(svc.v, { fold: true, short: !ob, open: () => !keySaved(svc.key) || !!(checkOf(spec()) && checkOf(spec()).ok === false && !checkOf(spec()).running) }),
        h('div', { class: 'faint', style: { 'font-size': '12px' } }, 'The key is kept in Windows Credential Manager and goes only to the brain on this PC.'),
        svc.v === 'openai' ? partialNote : null);
      const row = h('div', { class: 'model-row stt-svc', onclick: (e) => { if (!e.target.closest('button, input, a')) pick(); } }, radio,
        h('div', { class: 'grow' }, h('div', { class: 'nm' }, svc.t, h('span', { class: 'mb' }, svc.model)),
          h('div', { class: 'sz' }, svc.trial, ' · ', link('Prices', () => openUrl(svc.price))), more),
        h('div', { class: 'ctl row' }, tag));
      on(() => {
        const on_ = chosen();
        radio.setAttribute('aria-checked', String(on_));
        row.classList.toggle('on', on_);
        show(more, on_);
        const has = keySaved(svc.key);
        const want = has ? 'ok' : 'none';
        if (tag.dataset.k !== want) { tag.dataset.k = want; tag.replaceChildren(has ? h('span', { class: 'tag ok' }, icon('check'), 'Key saved') : h('span', { class: 'tag' }, 'No key')); }
        show(checkBtn, has);
        checkBtn.disabled = !!(checkOf(spec()) && checkOf(spec()).running);
        sttCheckLine(result, has ? checkOf(spec()) : null);
      });
      cloud.append(row);
    }

    // Your own server.
    const custom = h('div', { class: 'rows' });
    {
      const chosen = () => !S().voice_local && sttVendor(S().stt) === CUSTOM_STT;
      const pick = () => { if (!chosen()) save({ voice_local: false, stt: CUSTOM_STT + ':' + (sttModel(S().stt) && sttVendor(S().stt) === CUSTOM_STT ? sttModel(S().stt) : 'whisper-1') }); };
      const radio = h('button', { class: 'radio', type: 'button', role: 'radio', 'aria-label': 'Use your own server', onclick: pick });
      const url = textField('Server address', () => S().stt_base_url, (x) => save({ stt_base_url: x }), { class: 'field mono', placeholder: 'For example https://speech.example.com/v1' });
      const model = textField('Model', () => sttModel(S().stt), (x) => save({ stt: CUSTOM_STT + ':' + (x || 'whisper-1') }), { class: 'field mono', placeholder: 'whisper-1' });
      const urlErr = h('div', { class: 'err' });
      on(() => {
        const u = String(S().stt_base_url || '').trim();
        const bad = u && !/^https:\/\/[^/@\s]+/i.test(u) && !/^http:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?(\/|$)/i.test(u);
        setText(urlErr, bad ? 'Use https://, or plain http:// only for a server on this PC.' : '');
        show(urlErr, !!bad);
      });
      const checkBtn = button('Check the server', 'small', () => send({ type: 'check_stt', spec: S().stt, base_url: S().stt_base_url || '' }));
      const result = h('div', { class: 'stt-check' });
      const more = h('div', { class: 'stt-more' },
        h('div', { class: 'stt-fields' }, h('label', null, h('span', null, 'Address'), url), h('label', null, h('span', null, 'Model'), model)), urlErr,
        h('div', { class: 'faint', style: { 'font-size': '12px' } }, 'Key, if your server needs one:'), keyEditor('CUSTOM_STT_API_KEY', LX.tr('server')),
        h('div', { class: 'row', style: { gap: '10px', 'flex-wrap': 'wrap' } }, checkBtn, result));
      const row = h('div', { class: 'model-row stt-svc', onclick: (e) => { if (!e.target.closest('button, input, a, label')) pick(); } }, radio,
        h('div', { class: 'grow' }, h('div', { class: 'nm' }, 'Your own server'),
          h('div', { class: 'sz' }, 'Any OpenAI-compatible speech server, like a Whisper server on your network. Your voice goes only there.'), more));
      on(() => {
        const on_ = chosen();
        radio.setAttribute('aria-checked', String(on_));
        row.classList.toggle('on', on_);
        show(more, on_);
        const c = checkOf(S().stt, String(S().stt_base_url || '').trim());
        checkBtn.disabled = !String(S().stt_base_url || '').trim() || !!(c && c.running);
        sttCheckLine(result, c);
      });
      custom.append(row);
    }

    if (only === 'local') wrap.append(sttNow(), suggest, local);
    else if (only === 'cloud') wrap.append(sttNow(), cloud);
    else if (only === 'custom') wrap.append(sttNow(), custom);
    else {
      // Keep it on this PC: the voice never goes out, so no cloud choice here.
      const offCloud = h('div', null,
        head('With an API key', 'For a slow or older PC: the service does the work. Your voice goes to the company you pick, only while you talk.'), cloud,
        head('Your own server', null), custom);
      const pcNote = h('div', { class: 'stt-suggest' }, icon('shield'), h('span', { class: 'grow' },
        'Keep it on this PC is on, so your voice stays here and speech services on the internet are off. To use one, pick another brain in Settings > Models.'));
      on(() => { show(offCloud, !onPc()); show(pcNote, onPc()); });
      wrap.append(sttNow(), suggest,
        head('On this PC', 'Your voice never leaves the computer. Needs a download and a reasonably fast PC.'), local, pcNote, offCloud);
    }
    return wrap;
  }

  // The language you speak: helps speech to text and suggests the best model for it.
  function languageSelect() {
    return selectEl('Language', () => LANGUAGES, () => S().voice_language || 'auto', (x) => save({ voice_language: x }));
  }

  function Voice() {
    const micSel = selectEl('Microphone', () => [['', 'System default']].concat((V.microphones || []).map(([id, name]) => [id, name])),
      () => S().microphone_id || '', (id) => save({ microphone_id: id || null }), '');
    micSel.style.width = '260px';
    const access = h('div', { class: 'ctl' });
    const accessRow = h('div', { class: 'r' }, h('div', { class: 'lbl' }, h('div', { class: 't' }, 'Microphone access'),
      h('div', { class: 'd' }, 'Windows asks once for desktop apps: Settings > Privacy & security > Microphone.')), access);
    on((v) => {
      const a = (v.ui && v.ui.mic_access) || 'unknown';
      show(accessRow, a !== 'unknown');
      access.replaceChildren(a === 'denied' ? h('span', { class: 'tag bad' }, 'Blocked') : h('span', { class: 'tag ok' }, icon('check'), 'Allowed'),
        a === 'denied' ? button('Open Settings', 'small', () => openUrl('ms-settings:privacy-microphone')) : '');
    });
    const mic = group('Microphone',
      row('Microphone', 'Opens while you hold the talk keys, and stays open while Live or listening for the name is on.', micSel),
      accessRow,
      row('Format', null, h('span', { class: 'mono faint' }, '24 kHz mono, 40 ms chunks')));

    // Wake word: on/off, the name, how eagerly it answers, the sound, the model.
    const nameInput = h('input', { class: 'field', type: 'text', spellcheck: 'false', maxlength: '41', 'aria-label': 'Name', style: { width: '160px' } });
    const nameErr = h('div', { class: 'err', role: 'alert' });
    const nameDesc = h('div', { class: 'd' });
    const commitName = () => {
      const c = checkWakeWord(nameInput.value);
      setText(nameErr, c.err || '');
      show(nameErr, !!c.err);
      if (!c.err && c.w !== S().wake_word) save({ wake_word: c.w });
    };
    nameInput.addEventListener('change', commitName);
    nameInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') nameInput.blur(); });
    show(nameErr, false);
    on((v) => {
      if (document.activeElement !== nameInput && !nameErr.textContent) nameInput.value = S().wake_word || 'Heffy';
      const w = v.wake || {};
      setText(nameDesc, w.listening && (w.heard_as || []).length
        ? LX.f('Heard as {0}. Say it at the start of a request.', w.heard_as.join(' \u00B7 '))
        : '3 to 20 letters, Latin or Cyrillic. A rare name with clear sounds works best; everyday words are refused.');
    });
    const nameRow = h('div', { class: 'r' }, h('div', { class: 'lbl' }, h('div', { class: 't' }, 'Name'), nameDesc, nameErr), h('div', { class: 'ctl' }, nameInput));
    const SENS = [
      { v: 'low', t: 'Low', note: 'Answers only a clear name. Fewer false starts.' },
      { v: 'normal', t: 'Normal' },
      { v: 'high', t: 'High', note: 'Answers a quiet or quick name. More false starts.' },
    ];
    const wakeOff = () => !S().wake_on;
    const sensRow = row('Sensitivity', 'Normal is right for most rooms.',
      segments('Sensitivity', SENS, () => S().wake_sensitivity || 'normal', (x) => save({ wake_sensitivity: x })));
    const TALK_LABEL = 'Keep listening after the last phrase';
    const talkSelect = selectEl(TALK_LABEL, () => [
      ['0', 'Off (one request per name)'],
      ...[10, 20, 30, 60, 120].map((n) => [String(n), LX.f('{0} s', n)]),
    ], () => String(S().talk_idle_s ?? 30), (x) => save({ talk_idle_s: Number(x) }));
    const talkRow = row(TALK_LABEL, null, talkSelect);
    on(() => { talkSelect.disabled = wakeOff(); });
    const chimeRow = toggleRow('Sound when it hears the name', 'A short soft sound, then say your request.', 'wake_chime', wakeOff);
    const wakeModelRow = h('div', { class: 'rows' });
    const wakeState = h('div', { class: 'r note sel' });
    on((v) => {
      const w = v.wake || {};
      const m = wakeModel(v);
      const sig = JSON.stringify([m, S().wake_on, modelsBusy(v)]);
      if (wakeModelRow.dataset.sig !== sig) {
        wakeModelRow.dataset.sig = sig;
        let right;
        if (m.checking) right = [h('span', { class: 'spinner', title: 'Checking' })];
        else if (m.progress != null) {
          const pct = Math.round(m.progress * 100);
          right = [h('div', { class: 'progress', role: 'progressbar', 'aria-valuenow': String(pct), 'aria-valuemin': '0', 'aria-valuemax': '100' }, h('i', { style: { width: pct + '%' } })),
            h('span', { class: 'pct' }, pct + '%'), button('Cancel', 'small', () => send({ type: 'cancel_speech_model' }))];
        } else if (m.removing) right = [h('span', { class: 'spinner' }), h('span', { class: 'caption' }, 'Removing')];
        else if (m.installed) right = [h('span', { class: 'tag' }, 'On this PC'),
          button('Remove', 'small', () => send({ type: 'remove_speech_model', spec: 'wake' }), { disabled: modelsBusy(v) })];
        else right = [button([icon('download'), 'Download'], 'small', () => send({ type: 'install_speech_model', spec: 'wake' }), { disabled: modelsBusy(v) })];
        const size = sizeText(m.size_mb);
        wakeModelRow.replaceChildren(h('div', { class: 'model-row' + (m.error ? ' has-err' : '') },
          h('div', { class: 'grow' }, h('div', { class: 'nm' }, 'Name detector', size ? h('span', { class: 'mb' }, size) : null),
            h('div', { class: 'sz' }, 'Two small models, English and Russian. Downloaded once, then it works offline.'),
            m.error ? h('div', { class: 'err sel' }, m.error) : null),
          h('div', { class: 'ctl row' }, right)));
      }
      let state = '';
      if (w.error) state = w.error;
      else if (w.talk_open) state = TALK_OPEN;
      else if (w.heard) state = 'Heard the name. Listening to your request.';
      else if (w.paused) state = 'Paused while Windows is locked or shows a secure screen. The microphone is closed until you are back.';
      else if (w.listening) state = LX.f('Listening for “{0}”. It pauses while you hold the talk keys, while Live is on, while Heffy speaks and while Windows is locked.', S().wake_word || 'Heffy');
      else if (S().wake_on && !w.armed) state = 'Starts when you finish setting up Heffy.';
      else if (S().wake_on && m.progress != null) state = 'Downloading the name detector. Listening starts when it is done.';
      else if (S().wake_on && v.brain.state !== 'ready') state = 'Listening starts when the brain is connected.';
      setText(wakeState, state);
      show(wakeState, !!state);
      wakeState.classList.toggle('bad', !!w.error);
      [nameRow, sensRow, talkRow].forEach((r) => r.classList.toggle('disabled', wakeOff()));
    });
    const wakeAudioBox = h('div');
    on((v) => {
      const sig = JSON.stringify([v.wake && v.wake.audio_to, v.wake && v.wake.local_offer]);
      if (wakeAudioBox.dataset.k === sig) return;
      wakeAudioBox.dataset.k = sig;
      const el = wakeAudio(v);
      wakeAudioBox.replaceChildren(...(el ? [el] : []));
    });
    // "Test the name": the brain's detector listens for a few seconds and
    // says whether it heard the name. It opens the microphone, so only a real
    // mouse click starts it (answerButtons; the shell checks it again);
    // Cancel is any click. The result and its hint are the brain's words,
    // shown as they came. No block when this brain cannot test the name.
    const testable = () => !!(V && V.wake_test && V.wake_test.available && !V.wake_test.on && !V.wake_test.starting);
    let wtGen = 0, wtWas = null;
    const testBtn = answerButtons(() => wtGen, () => testable())('Test the name', 'small', () => (testable() ? { type: 'wake_test_start' } : null));
    const testCancel = button('Cancel', 'small', () => send({ type: 'wake_test_stop' }));
    const wtIdle = h('div', { class: 'wt-idle' }, 'Not sure I hear you? Say the name and I will tell you what I hear.');
    const wtIcon = h('span', { class: 'wt-ic' });
    const wtMsg = h('span', { class: 'sel' });
    const wtHint = h('div', { class: 'wt-hint sel' });
    const wtOut = h('div', { class: 'wt-out' }, h('div', { class: 'wt-msg' }, wtIcon, wtMsg), wtHint);
    // While it listens: the name to say, the seconds left, the red dot and
    // the microphone's level from -60 to 0 dB, lit while the detector's gate
    // is open (it hears speech, not just noise).
    const wtSay = h('span', { class: 'wt-say' });
    const wtSecs = h('span', { class: 'wt-secs' });
    const wtFill = h('i');
    const wtMeter = h('div', { class: 'wt-meter', role: 'meter', 'aria-label': 'Microphone level', 'aria-valuemin': '-60', 'aria-valuemax': '0' }, wtFill);
    const wtMeterNote = h('span', { class: 'wt-meter-note' });
    const wtLive = h('div', { class: 'wt-live', 'aria-live': 'polite' },
      h('div', { class: 'wt-head' }, h('span', { class: 'rec-dot', 'aria-hidden': 'true' }), wtSay, wtSecs),
      wtMeter, h('div', { class: 'wt-meter-row' }, h('span', null, 'Microphone level'), wtMeterNote));
    const testRow = h('div', { class: 'r wt', 'data-anchor': 'test-name' }, icon('mic', 'ri'),
      h('div', { class: 'lbl' }, wtIdle, wtLive, wtOut),
      h('div', { class: 'ctl' }, testBtn, testCancel));
    // The level moves as fast as it rises and falls back gently, so the bar
    // does not jump with each reading.
    let wtShown = -60;
    on((v) => {
      const t = v.wake_test || {};
      const now = testable();
      if (now !== wtWas) { wtWas = now; wtGen++; }
      show(testRow, !!(t.available || t.on || t.starting || t.error));
      const live = !!(t.on || t.starting);
      show(wtLive, live);
      show(testCancel, live);
      show(testBtn, !live);
      testBtn.disabled = !t.available;
      const r = !live && !t.error ? t.result : null;
      show(wtIdle, !live && !t.error && !r);
      show(wtOut, !live && !!(t.error || r));
      if (live) {
        // The brain spells the name in lower case; the person's own spelling
        // when it is the same name.
        const own = S().wake_word || 'Heffy';
        const said = t.word && t.word.toLowerCase() !== own.toLowerCase() ? t.word : own;
        setText(wtSay, t.on ? LX.f('Say “{0}”', said) : 'Starting the test\u2026');
        setText(wtSecs, t.on && t.seconds_left != null ? LX.f('{0} s', t.seconds_left) : '');
        wtLive.classList.toggle('on', !!t.on);
        const db = t.on && t.level_db != null ? Math.max(-60, Math.min(0, t.level_db)) : -60;
        wtShown = db >= wtShown ? db : wtShown + (db - wtShown) * 0.5;
        wtFill.style.width = ((wtShown + 60) / 60 * 100).toFixed(1) + '%';
        wtMeter.setAttribute('aria-valuenow', String(Math.round(db)));
        wtMeter.classList.toggle('open', !!t.gate_open);
        setText(wtMeterNote, t.on ? (t.gate_open ? 'Hears speech' : LX.f('{0} dB', Math.round(db))) : '');
      } else {
        wtShown = -60;
      }
      if (!live && (t.error || r)) {
        const heard = !!(r && r.heard);
        wtOut.className = 'wt-out ' + (t.error ? 'refused' : heard ? 'heard' : 'missed');
        wtIcon.replaceChildren(icon(t.error ? 'info' : heard ? 'check' : 'x'));
        setText(wtMsg, t.error || r.message || '');
        setText(wtHint, (!t.error && r.hint_text) || '');
        show(wtHint, !t.error && !!r.hint_text);
      }
      setText(testBtn, r && !r.heard ? 'Try again' : r ? 'Test again' : 'Test the name');
      testRow.classList.toggle('tall', !!t.on || !!(r && r.hint_text && !t.error));
    });
    const wakeGroup = group('Wake word',
      toggleRow('Listen for the name', WAKE_LINE, 'wake_on'),
      wakeAudioBox,
      wakeState,
      nameRow,
      sensRow,
      talkRow,
      testRow,
      chimeRow);
    wakeGroup.append(h('div', { style: { height: '10px' } }), wakeModelRow);
    wakeGroup.dataset.anchor = 'wake';

    const stt = h('div', { 'data-anchor': 'models' },
      group('Speech to text', row('Language', 'The language you speak. Helps speech to text and the model.', languageSelect())),
      SttPicker(false));

    const off = () => !S().voice_on;
    // OpenAI voices need the cloud voice of the macOS app, which this build
    // does not have yet: Windows speaks, whatever an older setting says.
    const voiceSel = selectEl('Voice', () => [['', 'Default']].concat(((V.ui && V.ui.voices) || []).map((x) => [x, x])),
      () => S().voice_name || '', (x) => save({ voice_name: x || null }));
    const rate = h('input', { type: 'range', min: '0.5', max: '2', step: '0.1', 'aria-label': 'Speech rate', onchange: () => save({ voice_rate: parseFloat(rate.value) }) });
    on(() => { if (document.activeElement !== rate) rate.value = String(S().voice_rate || 1); rate.disabled = off(); voiceSel.disabled = off(); });
    const engineNote = h('div', { class: 'r note' }, 'Spoken by Windows on this PC: no key, nothing leaves your computer. The talk keys or Esc stop it at once.');
    const NO_CLOUD_VOICE = 'OpenAI voices are not in the Windows app yet, so Windows speaks the replies.';
    const spoken = group('Spoken replies',
      toggleRow('Speak replies', 'Off by default. Answers are always written on screen; this reads them out loud too.', 'voice_on'),
      row('Voice engine', NO_CLOUD_VOICE, segments('Voice engine', [{ v: 'system', t: 'On this PC' }, { v: 'openai', t: 'OpenAI (cloud)', off: NO_CLOUD_VOICE }],
        () => 'system', (x) => save({ voice_engine: x, voice_name: null }), (x) => x === 'openai')),
      row('Voice', null, voiceSel),
      row('Rate', null, [h('span', { class: 'caption' }, 'Slow'), rate, h('span', { class: 'caption' }, 'Fast')]),
      engineNote);
    spoken.dataset.anchor = 'spoken';
    return h('div', null, mic, wakeGroup, stt, spoken);
  }

  function Shortcuts() {
    const err = h('div', { class: 'r note' });
    on((v) => {
      const e = v.ui && v.ui.shortcut_error;
      show(err, !!e);
      err.classList.add('bad');
      setText(err, e || '');
    });
    const restore = link('Restore Ctrl+Space', () => save({ talk_shortcut: { ctrl: true, shift: false, alt: false, win: false, vk: 0x20 } }));
    on(() => show(restore, !sameShortcut(S().talk_shortcut, { ctrl: true, vk: 0x20 })));
    return h('div', { 'data-anchor': 'shortcuts' },
      group('Keys',
        row('Talk (hold)', 'Hold to talk from any app. Let go and Heffy acts.', shortcutRecorder('talk')),
        row('Open Heffy', 'Opens this panel from any app, even when the tray icon is hidden.', shortcutRecorder('open')),
        row('Stop everything', 'Always on and cannot be changed.', keycaps(['Esc', 'Esc'])),
        err),
      h('div', { class: 'group' }, h('div', { class: 'rows' }, h('div', { class: 'r note' },
        'Shortcuts Windows already uses (Alt+Tab, Win+L, Ctrl+C and others) are refused. A shortcut another program holds is named here. ', restore))));
  }

  function About() {
    const ver = h('div', { class: 'callout' });
    on((v) => setText(ver, LX.f('Version {0}. A voice and screen assistant for Windows.', v.version || '')));
    /* 026-L6-diag-ui start */
    // Export diagnostics: one zip of Heffy's facts, settings and logs from
    // this PC, saved where you choose. Nothing leaves this computer here.
    const diagNote = h('div', { class: 'd u-diag', role: 'status' });
    const diagOpen = link('Open folder', () => send({ type: 'ui_open_folder' }), 'u-diag-open');
    const diagBtn = button('Export diagnostics', '', () => send({ type: 'export_diagnostics' }));
    on((v) => {
      const d = v.diag || {};
      diagBtn.disabled = d.phase === 'exporting';
      if (d.phase === 'exporting') setText(diagNote, 'Collecting the zip. The Save-as window asks where to keep it.');
      else if (d.phase === 'saved') setText(diagNote, LX.f('Saved to {0}. The zip holds no key or password.', d.path || '?'));
      else if (d.phase === 'error') setText(diagNote, d.error || 'Heffy could not export the diagnostics.');
      else setText(diagNote, '');
      show(diagNote, !!diagNote.textContent);
      show(diagOpen, d.phase === 'saved');
    });
    /* 026-L6-diag-ui end */
    return h('div', null,
      h('div', { class: 'group' }, h('div', { class: 'rows' }, h('div', { class: 'about-hero' }, mark(48), h('div', null, h('div', { class: 'nm' }, 'Heffy'), ver)))),
      group('Open source',
        row('Source code', 'Heffy is free and open source under the MIT licence.', button('Open on GitHub', '', () => openUrl('https://github.com/arcticloud/heffy'))),
        row('Open-source licences', 'The licences of Heffy and of the software it includes.', button('Show licences', '', () => send({ type: 'ui_open_licences' })))),
      /* 026-L6-diag-ui start */
      group('Diagnostics', h('div', { class: 'r' },
        h('div', { class: 'lbl' }, h('div', { class: 't' }, 'Export diagnostics'),
          h('div', { class: 'd' }, 'A zip of Heffy\u2019s facts, settings and logs from this PC, with keys and passwords removed. You choose where it is saved; nothing is sent anywhere.'),
          diagNote, diagOpen),
        h('div', { class: 'ctl' }, diagBtn))));
    /* 026-L6-diag-ui end */
  }

  // Settings > About > Updates: where things stand, Check now, Restart, and
  // the daily check.
  function UpdatesGroup() {
    const state = h('div', { class: 'd' });
    const bar = h('div', { class: 'progress', role: 'progressbar', 'aria-valuemin': '0', 'aria-valuemax': '100' }, h('i'));
    const said = h('div', { class: 'd u-said', role: 'status' });
    const check = answerButtons(() => 0, () => true)('Check now', '', () => ({ type: 'check_updates' }));
    const restart = restartBtn('Restart', 'primary');
    // The links come from the controller, which keeps only github.com/arcticloud/heffy pages (merge 7).
    let notesUrl = '', releasesUrl = 'https://github.com/arcticloud/heffy/releases';
    const notes = button('What’s new', '', () => notesUrl && openUrl(notesUrl));
    const title = h('div', { class: 't' });
    /* 026-L5-update-retry start */
    const again = answerButtons(() => 0, () => true)('Retry', 'primary', () => ({ type: 'check_updates' }));
    const releasesBtn = button('Open releases', 'primary', () => openUrl(releasesUrl));
    const status = h('div', { class: 'r' }, h('div', { class: 'lbl' }, title, state, bar, said), h('div', { class: 'ctl' }, restart, notes, check, again, releasesBtn));
    /* 026-L5-update-retry end */
    /* 026-L7-update-record start */
    // The last update result in one plain sentence, and Repair installation
    // after a failed attempt: it verifies the kept download again and only
    // installs it when the same checks pass, otherwise it checks again.
    const lastText = h('div', { class: 'd last-result-sentence', role: 'status' });
    const repairBtn = answerButtons(() => 0, () => true)('Repair installation', 'small primary', () => ({ type: 'repair_installation' }));
    const lastRow = h('div', { class: 'r last-result' },
      h('div', { class: 'lbl' }, h('div', { class: 't' }, 'Last update result'), lastText),
      h('div', { class: 'ctl' }, repairBtn));
    /* 026-L7-update-record end */
    /* 026-L4-preflight start */
    // A refused update from the waiter: its sentence on a status line and
    // the one action on the button.
    const pfSent = h('div', { class: 'd preflight-sentence', role: 'status' });
    const pfBtn = button('', 'small primary preflight-act', () => send({ type: 'dismiss_update_refusal' }));
    const pfRow = h('div', { class: 'r preflight-refusal' }, icon('warn', 'ri'),
      h('div', { class: 'lbl' }, pfSent, h('div', { class: 'ctl preflight-ctl' }, pfBtn)));
    /* 026-L4-preflight end */
    const auto = row('Update automatically', 'Once a day Heffy downloads a new version from GitHub. It installs only when you quit Heffy or press Restart.',
      switchEl('Update automatically', () => S().update_auto === true, (on) => save({ update_auto: on })));
    // Off until the person answers the panel's notice or turns it on here.
    const undecided = h('div', { class: 'r note' }, 'Automatic updates stay off until you answer Heffy’s notice in the panel or turn them on here.');
    // One Open releases action, not two: when the failure itself says
    // "Open releases", the standing Releases row steps aside.
    const releasesRow = row('Releases', 'Every version with its notes and SHA256SUMS.', button('Open releases', '', () => openUrl(releasesUrl)));
    const admin = h('div', { class: 'r note' }, 'Heffy is running as administrator, so it does not check for or install updates. Start Heffy normally to update it.');
    const manual = h('div', { class: 'r note' }, 'This copy was not installed with the Heffy installer, so it cannot update itself. Check now still tells you when a new version is out.');
    on((v) => {
      const u = v.update || {};
      /* 026-L4-preflight start */
      const refused = !!u.refusal_code;
      setText(pfSent, u.refusal_sentence || '');
      setText(pfBtn, u.refusal_action || '');
      /* 026-L4-preflight end */
      setText(title, LX.raw('Heffy ' + (v.version || '')));
      const busy = u.phase === 'checking' || u.phase === 'downloading' || u.phase === 'verifying' || u.phase === 'installing';
      let line;
      if (u.phase === 'checking') line = 'Checking GitHub for a new version…';
      else if (u.phase === 'downloading') line = LX.f('Downloading Heffy {0} ({1}). You can keep working.', u.version, mb(u.size));
      else if (u.phase === 'verifying') line = 'Checking the downloaded update again…';
      else if (u.phase === 'ready' && u.declined) line = LX.f('Heffy {0} is downloaded and checked. It installs when you press Restart.', u.version);
      else if (u.phase === 'ready') line = LX.f('Heffy {0} is downloaded and checked. It installs when you quit Heffy.', u.version);
      else if (u.phase === 'installing') line = LX.f('Installing Heffy {0}.', u.version);
      else line = lastChecked(u.last_check);
      setText(state, line);
      const pct = Math.round((u.progress || 0) * 100);
      show(bar, u.phase === 'downloading');
      bar.setAttribute('aria-valuenow', String(pct));
      bar.firstChild.style.width = pct + '%';
      const msg = u.phase === 'idle' || u.phase === 'ready' || !u.phase ? (u.message || '') : '';
      setText(said, msg);
      show(said, !!msg);
      said.classList.toggle('bad', !!u.error);
      check.disabled = busy;
      setText(check, u.phase === 'checking' ? 'Checking…' : 'Check now');
      // Also while an update waits: a newer one replaces it.
      show(check, !u.admin);
      /* 026-L5-update-retry start */
      const act = u.action || (u.error ? 'retry' : 'check_again');
      show(check, !u.admin && !u.error);
      show(again, !u.admin && !!u.error && act !== 'open_releases');
      show(releasesBtn, !u.admin && act === 'open_releases');
      setText(again, act === 'retry' ? 'Retry' : 'Check again');
      if (!u.error && act === 'check_again' && u.last_check) setText(check, 'Check again');
      // One Open releases action, not two.
      show(releasesRow, act !== 'open_releases');
      /* 026-L5-update-retry end */
      /* 026-L7-update-record start */
      const hasLast = !!u.last_result;
      const onlyRepair = hasLast && !!u.repair && !busy && !u.admin;
      setText(lastText, u.last_result || '');
      lastText.classList.toggle('bad', hasLast && !u.last_result_ok);
      show(lastRow, hasLast);
      show(repairBtn, onlyRepair);
      // After a failed result the one action is Repair installation; it
      // checks for the update again itself when the kept file no longer
      // passes its checks.
      if (onlyRepair && act !== 'open_releases') {
        show(check, false);
        show(again, false);
      }
      /* 026-L7-update-record end */
      /* 026-L4-preflight start */
      // Repair installation is the one recovery button after a failed
      // update, so the refusal row steps aside while Repair is offered.
      show(pfRow, refused && !onlyRepair);
      /* 026-L4-preflight end */
      show(restart, u.phase === 'ready' && !u.admin);
      /* 026-L7-update-record start */
      // A failed result with the kept update ready offers Repair as the one
      // recovery button, never Restart beside it.
      if (onlyRepair && act !== 'open_releases') show(restart, false);
      /* 026-L7-update-record end */
      notesUrl = u.phase === 'ready' || u.phase === 'downloading' ? u.notes_url || '' : '';
      releasesUrl = u.releases_url || releasesUrl;
      show(notes, !!notesUrl && !u.admin);
      show(auto, !!u.can_install && !u.admin);
      show(undecided, !!u.can_install && !u.admin && S().update_auto == null);
      show(manual, !u.can_install && !u.admin);
      show(admin, !!u.admin);
    });
    return group('Updates', status,
      /* 026-L7-update-record start */ lastRow, /* 026-L7-update-record end */
      /* 026-L4-preflight start */ pfRow, /* 026-L4-preflight end */
      auto, undecided, admin, manual,
      h('div', { class: 'r note' }, 'Heffy installs an update only when it is signed with Heffy’s own key and every byte matches what that key signed.'),
      releasesRow);
  }

  // ---------------------------------------------------------------- History

  function HistoryPage() {
    let selected = null;
    let query = '';
    const search = h('input', { class: 'field', type: 'search', placeholder: 'Search tasks', 'aria-label': 'Search tasks', spellcheck: 'false' });
    search.addEventListener('input', () => { query = search.value.trim().toLowerCase(); render(); });
    const list = h('div', { class: 'hist-list', role: 'listbox', 'aria-label': 'Tasks' });
    const side = h('div', { class: 'hist-side' }, h('div', { class: 'brand row', style: { padding: '14px 18px 2px', 'font-weight': '600', 'font-size': '14px', gap: '9px' } }, mark(20), 'History'),
      h('div', { class: 'hist-search' }, h('div', { class: 'search' }, icon('search'), search)), list);
    const detail = h('div', { class: 'main' });
    root.append(h('div', { class: 'win' }, side, detail));
    const filtered = () => (V.recent || []).filter((t) => !query || t.title.toLowerCase().includes(query));
    on(() => {
      const items = filtered();
      if (!items.some((t) => t.id === selected)) selected = items.length ? items[0].id : null;
      const groups = [];
      for (const t of items) {
        const d = dayOf(t.started_at);
        const g = d === 'Today' || d === 'Yesterday' ? d : 'Earlier';
        let gg = groups.find((x) => x.name === g);
        if (!gg) groups.push(gg = { name: g, items: [] });
        gg.items.push(t);
      }
      list.replaceChildren(...(items.length ? groups.flatMap((g) => [h('h4', null, g.name)].concat(g.items.map((t) =>
        h('button', { class: 'hrow', type: 'button', role: 'option', 'aria-selected': String(t.id === selected), onclick: () => { selected = t.id; render(); } },
          glyph(statusGlyph(t.status)),
          h('div', { class: 'tt' }, h('div', { class: 't' }, LX.raw(t.title)), h('div', { class: 's' }, clock(t.started_at) + ' \u00B7 ' + LX.tr(modeTitle(t.mode)) + (t.origin === 'wake' ? ' \u00B7 ' + LX.tr('Heard by voice') : '') + (LOCAL_KIND[t.local] ? ' \u00B7 ' + LX.tr(LOCAL_KIND[t.local][0]) : ''))),
          h('span', { class: 'mono' }, duration(t.seconds)))))) : [h('div', { class: 'empty', style: { padding: '12px 10px' } }, query ? 'No tasks match your search' : 'No tasks yet')]));
      const t = items.find((x) => x.id === selected);
      if (!t) {
        detail.replaceChildren(h('div', { class: 'blank' }, icon('clock'), query ? 'No tasks match your search' : 'No tasks yet. Ask Heffy for something and it shows up here.'));
        return;
      }
      const statusTag = t.status === 'done' ? h('span', { class: 'tag ok' }, icon('check'), 'Done')
        : h('span', { class: 'tag bad' }, t.status === 'stopped' ? 'Stopped' : 'Did not finish');
      const log = t.steps.map((s, i) => (i + 1) + '. ' + s).join('\n');
      const planned = /^Planned by (.+?)( through OpenRouter| through Vercel AI Gateway| through your ChatGPT plan| on this PC| on your own server)?$/.exec(t.how || '');
      const how = planned ? LX.f('Planned by {0}' + (planned[2] || ''), planned[1]) : t.how;
      detail.replaceChildren(h('div', { class: 'detail' },
        h('h1', { class: 'sel' }, LX.raw(t.title)),
        h('div', { class: 'meta' }, statusTag, LX.tr(dayOf(t.started_at)) + ' ' + clock(t.started_at), h('span', { class: 'sep' }, '\u00B7'), modeTitle(t.mode),
          t.origin === 'wake' ? h('span', { class: 'sep' }, '\u00B7') : null,
          t.origin === 'wake' ? h('span', { title: 'Heard after the wake word, not typed or said with the talk key. Any voice near the microphone can say the name.' }, 'Heard by voice') : null,
          LOCAL_KIND[t.local] ? h('span', { class: 'sep' }, '\u00B7') : null,
          LOCAL_KIND[t.local] ? h('span', { title: LOCAL_KIND[t.local][1] }, LOCAL_KIND[t.local][0]) : null,
          h('span', { class: 'sep' }, '\u00B7'), LX.lang === 'ru' ? t.steps.length + ' ' + ruPlural(t.steps.length, 'шаг', 'шага', 'шагов') : t.steps.length + (t.steps.length === 1 ? ' step' : ' steps'), h('span', { class: 'sep' }, '\u00B7'), duration(t.seconds)),
        // How it was done: a built-in command (no model) or the model that
        // planned it, on a quiet line of its own.
        how ? h('div', { class: 'how sel' }, icon(/no model/.test(t.how) ? 'command' : 'cpu'), how) : null,
        t.answer ? h('div', { class: 'card sel', style: { 'margin-top': '16px', 'font-size': '13.5px', 'line-height': '1.5', 'white-space': 'pre-line' } }, LX.raw(t.answer)) : null,
        h('div', { class: 'dsteps' }, t.steps.map((s, i) => h('div', { class: 'dstep' }, h('span', { class: 'n' }, String(i + 1)),
          glyph(i === t.steps.length - 1 && t.status !== 'done' ? 'failed' : 'done'), h('span', { class: 't sel' }, LX.raw(s))))),
        h('div', { class: 'actions' },
          button([icon('play'), 'Replay in Dry-run'], '', () => send({ type: 'replay', task_id: t.id }), { title: 'Runs the same request again as a dry run: it plans and clicks nothing.' }),
          button('Copy log', '', () => send({ type: 'ui_copy', text: t.title + '\n' + log })))));
    });
    window.addEventListener('ff-nav', () => search.focus());
  }

  // ---------------------------------------------------------------- Connect a model
  // The model step: onboarding, the "Connect a model" window and Settings >
  // Models share these parts. A key typed here goes only to `connect_check`;
  // the shell keeps it in memory, and saves it in Credential Manager only
  // once the provider accepted it.

  const KEY_GROUP = ['openrouter', 'openai', 'anthropic', 'gemini', 'deepseek', 'groq'];
  const LOCAL_GROUP = ['ollama', 'lmstudio'];
  const CUSTOM = 'openai-compatible';
  const CODEX_INSTALL = 'https://learn.chatgpt.com/docs/codex/cli';
  const CLAUDE_CREDITS = 'https://support.claude.com/en/articles/17154008-monthly-api-credits-for-max-ultra-and-team-plans';
  const CX = () => (V && V.connect) || {};
  const busyWith = (t) => (CX().busy || []).includes(t);
  const keySet = (env) => !!((V && V.keys) || []).find((k) => k.env === env && k.set);
  const trimUrl = (u) => String(u || '').trim().replace(/\/+$/, '');
  const targetOf = (vendor, url) => (vendor === CUSTOM ? 'custom:' + trimUrl(url) : vendor);
  const customOf = (url) => (S().custom_providers || []).find((c) => trimUrl(c.base_url) === trimUrl(url)) || null;
  function vendorName(vendor) {
    if (vendor === 'chatgpt' || vendor === 'codex') return LX.tr('ChatGPT plan');
    if (vendor === 'fake') return LX.tr('Demo');
    if (vendor === CUSTOM) return LX.tr('Your own server');
    if (vendor === PC) return LX.tr('On this PC');
    const p = PROVIDERS.find((x) => x.v === vendor);
    return p ? p.t : vendor;
  }
  // "OpenAI, gpt-6-luna": what the panel and the step show as connected.
  function modelLabel(s) {
    const p = providerOf(s.provider || '');
    if (!s.provider) return LX.tr('No brain');
    if (p.vendor === 'fake') return LX.tr('Demo model');
    if (p.vendor === 'chatgpt' || p.vendor === 'codex') return LX.f('ChatGPT plan, {0}', p.model || LX.tr('Codex’s default model'));
    if (p.vendor === CUSTOM) return ((customOf(s.provider_base_url) || {}).name || LX.tr('Your own server')) + ', ' + (p.model || LX.tr('no model'));
    if (p.vendor === PC) return LX.f('On this PC, {0}', PCV().vision_name || p.model);
    return vendorName(p.vendor) + ', ' + (p.model || LX.tr('no model'));
  }
  // A model runs now: it passed a check in this run, or the brain started
  // with it and nothing says it cannot plan.
  function isConnected(v) {
    const s = S();
    if (!s.provider) return false;
    const c = (v && v.connect) || {};
    if (providerOf(s.provider).vendor === 'fake') return true;
    if (c.verified === s.provider) return true;
    return !!(v && v.brain && v.brain.state === 'ready' && !c.needed && !v.brain_unverified);
  }
  // The model in use as its provider's list describes it, if the list has it.
  // The brain in one plain line: "I think with Claude Haiku 5.5 (Anthropic)".
  // `m` the model as its provider lists it, `nm` the name shown beside it.
  function modelName(s, m, nm) {
    if (m && m.name) return nm;
    // Claude's ids read as names ("claude-haiku-5-5" is Claude Haiku 5.5)
    // before the provider's list has come.
    const cm = /^claude-([a-z]+)-(\d+)-(\d+)$/.exec(providerOf(s.provider || '').model);
    return cm ? 'Claude ' + cm[1].charAt(0).toUpperCase() + cm[1].slice(1) + ' ' + cm[2] + '.' + cm[3] : nm;
  }
  function thinksWith(s, m, nm) {
    const p = providerOf(s.provider || '');
    if (!s.provider) return 'No model is connected yet.';
    if (p.vendor === 'fake') return 'I think with the Demo model, a scripted example.';
    if (p.vendor === PC) return LX.f('I think with {0}, which runs right here on this PC.', PCV().vision_name || p.model);
    const name = modelName(s, m, nm) || LX.tr('Codex’s default model');
    const maker = m && m.name && /^([^:]+):/.test(m.name) ? m.name.split(':')[0].trim() : '';
    if (p.vendor === 'chatgpt' || p.vendor === 'codex') return LX.f('I think with {0} (your ChatGPT plan, through Codex).', name);
    if (LOCAL_GROUP.includes(p.vendor)) return LX.f('I think with {0} ({1}, on this PC).', name, vendorName(p.vendor));
    if (p.vendor === 'openrouter') return maker && maker !== 'OpenRouter'
      ? LX.f('I think with {0} ({1}, through OpenRouter).', name, maker)
      : LX.f('I think with {0} (through OpenRouter).', name);
    const who = p.vendor === CUSTOM ? (customOf(s.provider_base_url) || {}).name || LX.tr('your own server') : (p.preset && p.preset.co) || vendorName(p.vendor);
    return LX.f('I think with {0} ({1}).', name, who);
  }
  function modelInUse(s) {
    const p = providerOf(s.provider || '');
    const c = CX();
    const list = LOCAL_GROUP.includes(p.vendor) ? ((c.local || {})[p.vendor] || {}).models
      : (c.models || {})[p.vendor === CUSTOM ? targetOf(CUSTOM, s.provider_base_url) : p.vendor];
    return (list || []).find((m) => m.id === p.model) || null;
  }

  // ---- "Keep it on this PC": the models Heffy runs itself
  // (controller/on_this_pc.rs). One choice, used by setup and Settings.
  const PC = 'local';
  const PCV = () => (V && V.on_this_pc) || {};
  const onPc = (s) => providerOf((s || S()).provider || '').vendor === PC;
  const pcKeep = () => send({ type: 'keep_on_this_pc' });
  const secs = (ms) => LX.f('{0} s', ms < 10000 ? (ms / 1000).toFixed(1) : String(Math.round(ms / 1000)));
  // The main button now: Download, Pause, Continue or Test.
  function pcAction(o) {
    const left = sizeText(o.need_mb);
    // In use, but its files are gone or damaged: download and test them again.
    if (o.active && o.state === 'missing') return { t: 'Repair', run: pcKeep };
    switch (o.state) {
      case 'downloading': return { t: 'Pause', run: () => send({ type: 'cancel_on_this_pc' }) };
      case 'testing': return { t: 'Testing…', off: true };
      case 'checking': case 'removing': return { t: 'Download', off: true };
      case 'unavailable': return null;
      case 'downloaded': return { t: o.speed === 'slow' ? 'Test it and switch anyway' : 'Test it and switch', run: pcKeep };
      case 'ready': return o.active ? null : { t: 'Switch to it', run: pcKeep };
      default: return { t: o.need_mb > 0 && o.need_mb < o.total_mb ? LX.f('Continue, {0} left', left) : LX.f(o.speed === 'slow' ? 'Download anyway, {0}' : 'Download {0}', left), run: pcKeep };
    }
  }
  // Measured: about 50 s a click on the processor of the PC Heffy was tested on.
  const pcSlowText = (o) => (o.card ? LX.f('The graphics in this PC ({0}) are too weak for me, so each step takes up to a minute.', o.card)
    : LX.tr('This PC has no graphics card I can use, so each step takes about a minute on the processor.')) + LX.tr(' A task of a few clicks takes several minutes.');
  // The two models, the bar while downloading, and what happened.
  function pcBox() {
    const speechSub = h('span');
    const speechNm = h('span');
    const visionNm = h('span');
    const models = h('div', { class: 'pc-models' },
      h('div', { class: 'pc-model' }, icon('monitor'), h('div', null, h('div', { class: 'nm' }, visionNm), h('div', { class: 'sz' }, 'Reads the screen and finds where to click'))),
      h('div', { class: 'pc-model' }, icon('mic'), h('div', null, h('div', { class: 'nm' }, speechNm), h('div', { class: 'sz' }, speechSub))));
    const bar = h('i');
    const barText = h('span', { class: 'pct' });
    const progress = h('div', { class: 'pc-progress' }, h('div', { class: 'progress', role: 'progressbar', 'aria-valuemin': '0', 'aria-valuemax': '100' }, bar), barText);
    const status = h('div', { class: 'cn-check', role: 'status', 'aria-live': 'polite' });
    const slowLine = h('div', { class: 'cn-check pc-slow' }, icon('warn'), h('span'));
    const el = h('div', { class: 'pc-box' }, models, slowLine, progress, status);
    on(() => {
      const o = PCV();
      const sm = ((V && V.speech_models) || []).find((x) => x.spec === o.speech);
      setText(visionNm, LX.raw(o.vision_name || 'Qwen3-VL 2B'));
      setText(speechNm, (o.speech_name || (sm && sm.name)) ? LX.raw(o.speech_name || (sm && sm.name)) : LX.tr('Speech model'));
      setText(speechSub, sm && sm.languages ? LX.f('Hears {0} and writes down what you say', LX.tr(sm.languages)) : LX.tr('Writes down what you say'));
      // Without a graphics card the runner would use, say so before anything downloads.
      const slow = o.speed === 'slow' && !o.active && (o.state === 'missing' || o.state === 'downloaded');
      show(slowLine, slow);
      if (slow) setText(slowLine.lastChild, pcSlowText(o));
      const moving = o.state === 'downloading';
      show(progress, moving);
      if (moving) {
        const pct = o.total_mb ? Math.min(100, Math.round((o.done_mb / o.total_mb) * 100)) : 0;
        bar.style.width = pct + '%';
        progress.firstChild.setAttribute('aria-valuenow', String(pct));
        setText(barText, LX.f('{0} of {1}', sizeText(o.done_mb), sizeText(o.total_mb)) + (o.step === 'speech' ? LX.tr(', speech model') : ''));
      }
      let kind = '', kids = [];
      if (o.state === 'checking') kids = [h('span', { class: 'spinner' }), LX.tr('Checking what is already on this PC.')];
      else if (o.state === 'testing') kids = [h('span', { class: 'spinner' }), LX.tr(o.speed === 'slow' ? (o.card ? 'Testing. On this PC it takes a minute or two.' : 'Testing on the processor. This takes a minute or two.') : 'Testing. With a graphics card this takes a few seconds.')];
      else if (o.state === 'removing') kids = [h('span', { class: 'spinner' }), LX.tr('Removing the model.')];
      else if (o.error) { kind = 'bad'; kids = [icon('warn'), h('span', { class: 'sel' }, o.error)]; }
      else if (o.state === 'ready' && o.test_ms != null) {
        kind = 'ok';
        kids = [icon('check'), h('span', null, LX.f(o.device === 'cpu' ? 'It works: Heffy found the Save button on a test picture in {0} on the processor.' : 'It works: Heffy found the Save button on a test picture in {0} on the graphics card.', secs(o.test_ms)))];
      } else if (o.state === 'ready' || o.state === 'downloaded') { kind = 'ok'; kids = [icon('check'), h('span', null, 'Both models are downloaded.')]; }
      const sig = JSON.stringify([kind, o.state, o.error, o.test_ms, o.device]);
      if (status.dataset.sig !== sig) {
        status.dataset.sig = sig;
        status.className = 'cn-check' + (kind ? ' ' + kind : '');
        status.replaceChildren(...kids);
      }
      show(status, kids.length > 0);
    });
    return el;
  }
  function money(x) {
    if (x == null) return '';
    if (x === 0) return 'free';
    return '$' + (x < 0.1 ? String(+x.toFixed(3)) : x.toFixed(2));
  }

  // What a check of `target` says: being checked, connected, or what is wrong.
  // `explain(r)`: what to do next when a check failed, if the page knows
  // better than the check's own message ({ text, act }).
  function checkLine(target, name, local, models, explain) {
    const el = h('div', { class: 'cn-check', role: 'status', 'aria-live': 'polite' });
    on((v) => {
      const c = v.connect || {};
      const busy = (c.busy || []).includes(target());
      const r = (c.checks || {})[target()];
      const ex = !busy && r && !r.ok && explain ? explain(r) : null;
      const sig = JSON.stringify([busy, r, ((models && models()) || []).length, ex && ex.text]);
      if (el.dataset.sig === sig) return;
      el.dataset.sig = sig;
      let kids = null, cls = '';
      if (busy) {
        kids = [h('span', { class: 'spinner' }), h('span', null, local
          ? LX.f('Asking {0}. The first answer can take a minute while the model loads.', name())
          : LX.f('Checking with {0}. This takes a few seconds.', name()))];
      } else if (r && r.ok && r.pinged) {
        cls = 'ok';
        const m = ((models && models()) || []).find((x) => x.id === r.model);
        kids = [icon('check'), h('span', null, 'Connected. Heffy now plans every step with ', h('b', { class: 'mono' }, LX.raw(r.model)), '.',
          m && m.vision === false ? ' This model cannot read images, so it will not see your screen. Pick one marked Sees images if tasks go wrong.' : '')];
      } else if (r && !r.ok) {
        cls = 'bad';
        kids = [icon('warn'), h('span', { class: 'sel' }, ex ? ex.text : r.message || 'That did not work.', ex && ex.act ? h('span', { class: 'cn-act' }, ex.act) : null)];
      }
      el.className = 'cn-check' + (cls ? ' ' + cls : '');
      el.replaceChildren(...(kids || []));
      show(el, !!kids);
    });
    return el;
  }

  // A provider's own list of models: search, the tested and image-reading
  // ones first, prices where the list has them, and any name typed in.
  function ModelPicker(o) {
    const search = h('input', { class: 'field', type: 'text', placeholder: 'Search the list, or type any model name', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Search models' });
    const list = h('div', { class: 'cn-list', role: 'listbox', 'aria-label': 'Models' });
    const info = h('div', { class: 'cn-pinfo' });
    const el = h('div', { class: 'cn-picker' }, h('label', { class: 'cn-search' }, icon('search'), search), list, info);
    let sig = '';
    // A model that cannot read images cannot see the screen, so picking one
    // asks first instead of connecting it.
    let asking = null;
    function pick(id) {
      const m = (o.models() || []).find((x) => x.id === id);
      if (m && m.vision === false && asking !== id) {
        asking = id;
        draw(true);
        const q = list.querySelector('.cn-ask');
        if (q) q.scrollIntoView({ block: 'nearest' });
        return;
      }
      asking = null;
      o.onPick(id);
    }
    const matches = (m, q) => !q || m.id.toLowerCase().includes(q) || String(m.name || '').toLowerCase().includes(q);
    function draw(force) {
      const all = o.models() || [];
      const q = search.value.trim().toLowerCase();
      const cur = o.current();
      const used = o.inUse();
      const busy = o.busy();
      const s = JSON.stringify([all.length, all[0] && all[0].id, q, cur, used, busy, o.empty(), asking]);
      if (!force && s === sig) return;
      sig = s;
      let shown = all.filter((m) => matches(m, q));
      if (!q) {
        const top = shown.findIndex((m) => m.id === cur);
        if (top > 0) shown = [shown[top]].concat(shown.slice(0, top), shown.slice(top + 1));
      }
      const rows = shown.slice(0, 150).flatMap((m) => {
        const tags = [];
        if (m.id === used) tags.push(h('span', { class: 'tag ok' }, icon('check'), 'In use'));
        else if (m.id === cur) tags.push(h('span', { class: 'tag pick' }, 'Chosen'));
        if (m.id === o.suggested && m.id !== used && m.id !== cur) tags.push(h('span', { class: 'note' }, 'Recommended'));
        if (m.vision === false) tags.push(h('span', { class: 'tag warn', title: 'Takes text only, so it cannot see your screen. Heffy needs a model that reads images.' }, 'Cannot read images'));
        const price = m.price_in != null && m.price_out != null
          ? h('span', { class: 'cn-price', title: LX.f('US dollars per million tokens, in / out, from {0}’s list', o.name()) },
            m.price_in === 0 && m.price_out === 0 ? 'free' : money(m.price_in) + ' / ' + money(m.price_out)) : null;
        // "Google: Gemini 3.1 Flash Lite" reads as the name over its maker.
        const full = m.name && m.name !== m.id ? m.name : m.id;
        const cut = full.indexOf(': ');
        const label = cut > 0 ? full.slice(cut + 2) : full;
        const maker = cut > 0 ? full.slice(0, cut) : (label !== m.id ? m.id : '');
        const row = h('button', { class: 'cn-row' + (m.id === cur ? ' on' : '') + (m.vision === false ? ' no' : ''), type: 'button', role: 'option', 'aria-selected': String(m.id === cur), title: LX.raw(m.id + (m.tested ? LX.tr('. Passed Heffy’s own test of real tasks.') : '')), onclick: () => pick(m.id) },
          h('span', { class: 'cn-nm' }, h('span', { class: 't' }, label), maker ? h('span', { class: 'id' }, maker) : null),
          h('span', { class: 'cn-tags' }, tags), price);
        if (asking !== m.id) return [row];
        const ask = h('div', { class: 'cn-ask', role: 'alert' }, icon('warn'),
          h('div', { class: 'grow' }, h('p', null, h('b', null, label), ' cannot read images, so it will not see your screen, and Heffy plans every step from what is on the screen. Pick a model marked Sees images.'),
            h('div', { class: 'row' }, button('Pick another model', 'small primary', () => { asking = null; draw(true); search.focus(); }),
              link('Use it anyway', () => { asking = null; o.onPick(m.id); }))));
        return [row, ask];
      });
      const typed = search.value.trim();
      if (typed && !all.some((m) => m.id.toLowerCase() === typed.toLowerCase())) {
        rows.push(h('button', { class: 'cn-row free', type: 'button', role: 'option', onclick: () => pick(typed) },
          icon('arrow'), h('span', { class: 'cn-nm' }, h('span', { class: 't' }, LX.f('Use “{0}”', typed)), h('span', { class: 'id' }, 'A model name that is not in the list'))));
      }
      if (!rows.length) {
        rows.push(h('div', { class: 'cn-empty' }, busy ? [h('span', { class: 'spinner' }), LX.f('Loading {0}’s list of models', o.name())] : o.empty()));
      }
      list.replaceChildren(...rows);
      const notes = [];
      if (shown.length > 150) notes.push(LX.f('Showing 150 of {0}. Search to find the others.', shown.length));
      else if (all.length) notes.push(all.length === 1 ? LX.f('{0} model in {1}’s list.', all.length, o.name()) : LX.f('{0} models in {1}’s list.', all.length, o.name()));
      if (all.some((m) => m.price_in != null)) notes.push(LX.tr('Prices are US dollars per million tokens, in / out.'));
      if (all.length && all.every((m) => m.vision == null)) notes.push(LX.f('{0}’s list does not say which models read images. Heffy needs one that does.', o.name()));
      else if (all.some((m) => m.vision === false)) notes.push(LX.tr('Models marked Cannot read images will not see your screen, so Heffy asks before it uses one.'));
      if (cur && all.length && !all.some((m) => m.id === cur)) notes.push(LX.f('{0} is not in the list, so it may not work.', cur));
      setText(info, notes.join(' '));
      show(info, notes.length > 0);
    }
    search.addEventListener('input', () => draw(true));
    search.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter') return;
      e.preventDefault();
      e.stopPropagation();
      const typed = search.value.trim();
      if (!typed) return;
      const all = o.models() || [];
      const exact = all.find((m) => m.id.toLowerCase() === typed.toLowerCase());
      const shown = all.filter((m) => matches(m, typed.toLowerCase()));
      pick(exact ? exact.id : shown.length === 1 ? shown[0].id : typed);
    });
    on(() => draw(false));
    return el;
  }

  // The ready models of one provider for a Model dropdown (the brain's
  // providers/__init__.py list, and the ChatGPT plan's live list from Codex).
  // The recommended model is selected at once; "Other…" is last and opens a
  // field for any model name.
  function modelChoices(vendor) {
    const c = CX();
    const rows = ((c.provider_models || {})[vendor] || []).slice();
    const live = ((c.models || {})[vendor] || []).slice();
    if (live.length) {
      for (const m of live) if (!rows.some((x) => x.id === m.id)) rows.push(m);
      if (rows.some((m) => m.id === '' && m.recommended)) rows.splice(rows.findIndex((m) => m.id === '' && m.recommended), 1);
    }
    return rows;
  }
  function recommendedModel(vendor, fallbackId, fallbackName) {
    const rows = modelChoices(vendor);
    const rec = rows.find((m) => m.recommended) || rows[0];
    if (rec) return rec.id;
    return fallbackId || '';
  }
  function ModelDropdown(o) {
    const OTHER = '__other__';
    const label = o.label || 'Model';
    const otherText = o.otherText || 'Other…';
    const recommendedText = o.recommendedText || 'Recommended';
    const sel = h('select', { class: 'field model-select', 'aria-label': label });
    const other = h('input', { class: 'field mono model-other', type: 'text', spellcheck: 'false', autocomplete: 'off',
      placeholder: o.placeholder || 'Type a model name', 'aria-label': LX.f('{0} name', LX.tr(label)) });
    const hint = h('div', { class: 'model-hint' });
    const el = h('div', { class: 'model-dd' }, sel, other, hint);
    let otherMode = false;
    let built = '';
    const vendor = () => (typeof o.vendor === 'function' ? o.vendor() : o.vendor);
    const list = () => {
      const out = modelChoices(vendor()).slice();
      if (o.extraModels) for (const m of o.extraModels() || []) if (m && !out.some((x) => x.id === m.id)) out.push(m);
      const fb = o.fallback ? o.fallback() : null;
      if (!out.length && fb) out.push({ id: fb.id || '', name: fb.name || fb.id || '', recommended: fb.recommended !== false, vision: null });
      if (!out.length) out.push({ id: '', name: o.emptyLabel || 'Default model', recommended: false, vision: null });
      return out;
    };
    const current = () => String((o.value && o.value()) || '').trim();
    const labelOf = (m) => {
      const name = LX.tr(String(m.name || m.id || (o.defaultLabel || 'Default model')));
      return name + (m.recommended ? (recommendedText === 'Recommended' ? LX.tr(' — Recommended') : ' — ' + recommendedText) : '') + (m.vision === false ? LX.tr(' (text only)') : '');
    };
    function draw(focusOther) {
      const rows = list();
      const cur = current();
      const rec = rows.find((m) => m.recommended) || rows[0];
      const shown = cur || (rec ? rec.id : '');
      if (!otherMode && cur && rows.length && !rows.some((m) => m.id === cur)) otherMode = true;
      const sig = JSON.stringify([rows.map((m) => [m.id, m.name, !!m.recommended, m.vision]), otherMode, shown]);
      if (built !== sig) {
        built = sig;
        const opts = rows.map((m) => h('option', { value: m.id }, labelOf(m)));
        opts.push(h('option', { value: OTHER }, otherText));
        sel.replaceChildren(...opts);
      }
      sel.value = otherMode ? OTHER : shown;
      if (!otherMode && sel.value !== shown && rows.length) sel.value = rows[0].id;
      show(other, otherMode);
      if (otherMode && document.activeElement !== other) other.value = cur;
      if (otherMode && focusOther) setTimeout(() => other.focus(), 0);
      const busy = ((CX().busy) || []).includes('models') && !rows.length;
      hint.textContent = LX.tr(busy ? 'Loading the models each provider offers.' : (o.hint ? o.hint() : ''));
      show(hint, !!hint.textContent);
    }
    sel.addEventListener('change', () => {
      if (sel.value === OTHER) {
        otherMode = true;
        draw(true);
        return;
      }
      otherMode = false;
      if (o.onPick) o.onPick(sel.value);
      draw(false);
    });
    const commitOther = () => {
      const v = other.value.trim();
      if (!v && !o.allowEmpty) { other.focus(); return; }
      if (o.onPick) o.onPick(v);
      otherMode = true;
      draw(false);
    };
    other.addEventListener('change', commitOther);
    other.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.stopPropagation(); commitOther(); } });
    on(() => draw(false));
    return el;
  }

  const GROUPS = [
    { id: 'sub', t: 'My subscription', d: 'Use your ChatGPT plan. No extra bill.', ic: 'person' },
    { id: 'key', t: 'An API key', d: 'Pay the provider for what you use. Gemini, Groq and OpenRouter have free choices.', ic: 'key' },
    { id: 'pc', t: 'Keep it on this PC', d: 'Heffy downloads its own model for free, and nothing leaves your computer.', ic: 'shield' },
    { id: 'local', t: 'Ollama or LM Studio', d: 'Use the model app you already run on this PC. Free, and nothing leaves your PC.', ic: 'monitor' },
  ];

  // A key field: paste and check, or saved with Replace.
  function keyBox(label, isSaved, onSubmit, placeholder) {
    const input = h('input', { type: 'password', placeholder, autocomplete: 'off', spellcheck: 'false', 'aria-label': label });
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.stopPropagation(); onSubmit(); } });
    input.addEventListener('input', () => render());
    let replacing = false;
    const typing = h('label', { class: 'keyfield' }, icon('key'), input);
    const cancel = link('Keep the saved key', () => { replacing = false; input.value = ''; render(); }, 'quiet');
    const saved = h('div', { class: 'keysaved' }, icon('check'), h('span', { class: 'grow' }, 'Key saved in Windows Credential Manager'),
      link('Replace', () => { replacing = true; render(); input.focus(); }, 'quiet'));
    const el = h('div', { class: 'cn-key' });
    on(() => {
      const has = isSaved();
      if (has && replacing && !input.value && document.activeElement !== input) replacing = false;
      const editing = !has || replacing;
      if (has && !replacing && input.value) input.value = '';
      const want = editing ? (has ? [typing, h('div', { style: { 'margin-top': '8px' } }, cancel)] : [typing]) : [saved];
      if (el.firstChild !== want[0]) el.replaceChildren(...want);
    });
    const set = (t) => { if (isSaved()) replacing = true; input.value = t; render(); };
    return { el, field: typing, value: () => input.value.trim(), set, focus: () => input.focus(), editing: () => !isSaved() || replacing };
  }

  // Your own server: name, address, key and model, checked together.
  function CustomCard(url) {
    const entry = url === 'new' ? null : customOf(url);
    const nameIn = h('input', { class: 'field', type: 'text', placeholder: 'For example: Work server', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Name', value: entry ? entry.name : '' });
    const urlIn = h('input', { class: 'field mono', type: 'text', placeholder: 'For example, https://api.example.com/v1', spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Address', value: entry ? entry.base_url : '' });
    if (entry) urlIn.readOnly = true;
    let modelVal = entry ? entry.model : '';
    const target = () => targetOf(CUSTOM, urlIn.value);
    const hasKey = () => !!entry && (CX().custom_keys || []).map(trimUrl).includes(trimUrl(urlIn.value));
    const submit = (model) => {
      const m = model != null ? model : modelVal.trim();
      if (!urlIn.value.trim()) { urlIn.focus(); return; }
      send({ type: 'connect_check', vendor: CUSTOM, base_url: urlIn.value.trim(), name: nameIn.value.trim(), model: m, key: kb.value() || null, ping: !!m });
    };
    const kb = keyBox('Key', hasKey, () => submit(), 'Paste the key, or leave it empty if your server needs none');
    [nameIn, urlIn].forEach((x) => x.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.stopPropagation(); submit(); } }));
    const go = button('Check and connect', 'small', () => submit());
    const loaded = () => (CX().models || {})[target()] || [];
    const modelSel = ModelDropdown({
      label: 'Model',
      vendor: CUSTOM,
      value: () => modelVal,
      extraModels: loaded,
      emptyLabel: 'Check and load the models',
      placeholder: 'Type the model name your server uses',
      hint: () => (loaded().length ? 'Pick the model your server should use, or choose Other… to type its name.'
        : 'Fill in the address and press Check and load the models. The models your server lists then show up here.'),
      onPick: (id) => { modelVal = id; submit(id); },
    });
    on(() => setText(go, modelVal.trim() ? 'Check and connect' : 'Check and load the models'));
    const remove = entry ? link('Remove this server', () => send({ type: 'remove_custom', base_url: entry.base_url }), 'quiet') : null;
    const el = h('div', { class: 'cn-body', style: { display: 'flex', 'flex-direction': 'column', gap: '12px' } },
      h('div', { class: 'cn-form' },
        h('span', { class: 'ob-label' }, 'Name'), nameIn,
        h('span', { class: 'ob-label' }, 'Address'), urlIn,
        h('span', { class: 'ob-label' }, 'Key'), kb.el,
        h('span', { class: 'ob-label' }, 'Model'), h('div', { class: 'row' }, modelSel, go)),
      checkLine(target, () => nameIn.value.trim() || LX.tr('your server'), false, () => (CX().models || {})[target()]),
      remove);
    return { el, url: () => trimUrl(urlIn.value) };
  }

  // The three models to offer first: the suggested one, then the tested
  // and image-reading ones, cheapest first.
  function topModels(list, suggested, used) {
    const out = [];
    const add = (m) => { if (m && !out.some((x) => x.id === m.id) && out.length < 3) out.push(m); };
    const find = (id) => list.find((m) => m.id === id);
    if (used) add(find(used) || { id: used });
    if (suggested) add(find(suggested) || { id: suggested });
    const price = (m) => (m.price_in == null ? 99 : m.price_in);
    const seeing = list.filter((m) => m.vision !== false).sort((a, b) => (b.tested - a.tested) || ((b.vision === true) - (a.vision === true)) || (price(a) - price(b)));
    seeing.forEach(add);
    return out;
  }

  // ---------------------------------------------------------------- Onboarding
  // Setup is a short talk with the companion: it says one line, the person
  // answers with one tap or one field. The previous line stays above, small
  // and grey, with the person's answer as a bubble that goes back to it.

  function OnboardingPage() {
    // Four visible steps: the brain, what leaves the PC and the permissions,
    // the mode and the voice (with the voice test and Advanced), and the
    // companion, practice and summary with one Finish.
    const STEPS = ['agent', 'share', 'voice', 'ready'];
    const TAB_OF = { agent: 0, share: 1, voice: 2, ready: 3 };
    const TABS = ['Brain', 'Share and access', 'Voice and mode', 'Ready'];
    // Every turn (and the sections folded into share, voice and ready) and
    // the step it belongs to, in order.
    const TURN_STEP = { welcome: 'agent', pay: 'agent', sub: 'agent', provider: 'agent', key: 'agent', custom: 'agent', local: 'agent', pc: 'agent', model: 'agent', more: 'agent', share: 'share', perm: 'share', act: 'voice', wake: 'voice', stt: 'voice', sttdo: 'voice', listen: 'voice', voice: 'voice', companion: 'ready', practice: 'ready', ready: 'ready' };
    const FIRST = { agent: 'welcome', share: 'share', voice: 'voice', ready: 'ready' };
    let turn = 'welcome';
    let trail = [];
    // `solo`: the brain step alone, opened from the panel or Settings after
    // the first run ("Connect a brain").
    let solo = false;
    // Skipping the model step asks once more: nothing works without a model.
    let skipArmed = false;
    const st = { vendor: 'openrouter', custom: 'new', local: 'ollama', stt: 'local', chosen: {}, asked: {} };

    const prev = h('p', { class: 'prev' });
    const bubbleText = h('span');
    const bubble = h('button', { class: 'reply', type: 'button', title: 'Change this answer', onclick: () => backTo(trail.length - 1) }, bubbleText, icon('pencil'));
    const hist = h('div', { class: 'hist' }, prev, bubble);
    const speaker = h('div', { class: 'speaker', 'aria-hidden': 'true' });
    const fig = companionFigure({ state: 'idle', width: 132, crop: COMPANIONS[0] ? [0, 0, COMPANIONS[0].box[0], COMPANIONS[0].box[1]] : null });
    const spPose = poseFigure(150, fig);
    speaker.append(spPose.el);
    const say = h('h1', { class: 'say' });
    const lede = h('p', { class: 'lede' });
    const answer = h('div', { class: 'answer' });
    const col = h('div', { class: 'col' }, say, lede, answer);
    const talk = h('div', { class: 'talk' }, hist, speaker, col);
    // The welcome and the last word: the companion large, the line below.
    const bigFig = companionFigure({ state: 'idle_wake', width: 340, crop: COMPANIONS[0] ? [0, 0, COMPANIONS[0].box[0], COMPANIONS[0].box[1]] : null });
    const bigPose = poseFigure(420, bigFig);
    // A pose is the plane's: only while the plane is the companion.
    const poseOf = (T) => (T.pose && S().show_buddy !== false && (companionOf(S().companion) || {}).id === 'paper-plane' ? T.pose() : null);
    const helloH = h('h1');
    const helloLede = h('p', { class: 'lede' });
    const helloHist = h('div', { class: 'hist' });
    const hello = h('div', { class: 'hello' }, helloHist, h('div', { class: 'art-big', 'aria-hidden': 'true' }, bigPose.el), h('div', { class: 'copy' }, helloH, helloLede));
    const scroller = h('div', { class: 'ob-talk' }, talk, hello);

    const back = h('button', { class: 'ghost back', type: 'button', onclick: () => goBack() }, icon('left'), 'Back');
    const dots = h('div', { class: 'ob-dots', role: 'img' });
    const note = h('span', { class: 'note' });
    const skip = h('button', { class: 'ghost quiet', type: 'button', onclick: () => skipStep() }, 'Set up later');
    const primary = h('button', { class: 'btn primary big', type: 'button', onclick: () => next() });
    const foot = h('div', { class: 'ob-foot' }, back, dots, h('span', { class: 'grow' }), note, skip, primary);
    const page = h('div', { class: 'ob' }, scroller, foot);
    root.append(page);

    const stepOf = (t) => TURN_STEP[t];
    const prov = () => PROVIDERS.find((p) => p.v === st.vendor) || PROVIDERS[0];
    const localProv = () => PROVIDERS.find((p) => p.v === st.local);
    const modelVendor = () => (turnFrom === 'local' ? localProv() : prov());
    let turnFrom = 'provider';
    const listOf = (p) => (LOCAL_GROUP.includes(p.v) ? ((CX().local || {})[p.v] || {}).models : (CX().models || {})[p.v]) || [];
    const usedOf = (p) => { const pv = providerOf(S().provider); return pv.vendor === p.v && isConnected(V) ? pv.model : null; };
    const checkFor = (p) => (CX().checks || {})[p.v] || null;
    const connected = () => isConnected(V);

    // One choice tile, one list row.
    const tile = (ic, t, d, onclick, extra) => h('button', { class: 'choice', type: 'button', onclick },
      ic ? icon(ic) : null, h('span', { class: 'body' }, h('span', { class: 't' }, t), d != null ? h('span', { class: 'd' }, d) : null), extra || null, icon('chev', 'chev'));
    const orow = (name, sub, aside, onclick) => h('button', { class: 'orow', type: 'button', onclick },
      h('span', { class: 'name' }, name, sub ? h('span', { class: 'sub' }, sub) : null), aside || null, icon('chev', 'chev'));

    // ---- the turns. Each has its body (built once), and says, per view,
    // its line, its lede, the companion's mood and the footer.
    const turns = {
      welcome: {
        hello: true,
        say: () => 'Hi, I’m Heffy.',
        lede: () => 'Tell me what you need, and I’ll click and type in your apps for you.',
        mood: () => 'idle_wake',
        pose: () => 'wave-hello',
        foot: () => ({ primary: { t: 'Nice to meet you', run: () => go('pay', LX.tr('Nice to meet you')) } }),
      },
      pay: (() => {
        const now = h('div', { class: 'cn-check ok' });
        const tiles = GROUPS.map((g) => tile(g.ic, g.t, g.d, () => pickGroup(g)));
        const demo = h('div', { class: 'ob-hint' }, LX.nodes('Just looking around? {demo}, which shows a plan and never acts.', { demo: link('Try the demo model', () => save({ provider: 'fake:demo' })) }));
        const err = h('div', { class: 'cn-check bad' });
        on((v) => {
          show(now, connected());
          now.replaceChildren(icon('check'), h('span', null, LX.f('Connected: {0}', modelLabel(S()))));
          const e = (v.connect || {}).error;
          show(err, !!e);
          err.replaceChildren(icon('warn'), h('span', { class: 'sel' }, LX.f('Heffy could not run its model check: {0}', e || '')));
        });
        return {
          body: h('div', null, now, h('div', { class: 'choices', role: 'list' }, tiles), err, demo),
          say: () => (connected() ? 'I already have a brain.' : 'First, I need a brain to think with.'),
          lede: () => (connected() ? 'You can keep it, or pick another way below.' : 'The brain is an AI model. How do you want to pay for it?'),
          mood: () => (connected() ? 'done' : 'idle'),
          foot: () => ({ primary: connected() ? { t: solo ? 'Done' : 'Continue', run: () => leaveAgent('Keep it') } : null, skip: !connected() }),
        };
      })(),
      sub: (() => {
        let modelVal = '';
        let touched = false;
        const acc = () => (CX().accounts || {}).codex;
        const onPlan = () => { const p = providerOf(S().provider); return p.vendor === 'chatgpt' || p.vendor === 'codex'; };
        const currentModel = () => {
          if (!touched) {
            const p = providerOf(S().provider);
            const want = onPlan() && p.model ? p.model : recommendedModel('chatgpt', '', '');
            if (want) return want;
          }
          return modelVal;
        };
        const state = h('div');
        const useIt = () => send({ type: 'use_subscription', model: currentModel().trim() });
        const modelSel = ModelDropdown({
          label: 'Model',
          vendor: 'chatgpt',
          value: currentModel,
          fallback: () => ({ id: '', name: 'Codex’s default model', recommended: true }),
          defaultLabel: 'Codex’s default model',
          placeholder: 'Type a Codex model name',
          hint: () => 'Each step counts toward your plan’s Codex usage. Choose Other… to type a model name Codex did not list.',
          onPick: (id) => { touched = true; modelVal = id; if (connected()) useIt(); },
        });
        const modelRow = h('div', null, h('div', { class: 'ob-label', style: { 'margin-bottom': '6px' } }, 'Model'), modelSel);
        const saveModel = button('Save the model', 'small', useIt);
        const again = link('Check again', () => send({ type: 'connect_accounts' }), 'quiet');
        const others = h('div', { class: 'cn-other' },
          h('p', null, h('b', null, 'Claude Pro, Max or Ultra? '), 'Anthropic does not let other apps use a Claude plan, so Heffy cannot sign in with one. Max, Ultra and Team plans come with monthly API credits, though: make an API key in the Claude Console, and Heffy spends those credits. ',
            link('How the API credits work', () => openUrl(CLAUDE_CREDITS)), ' · ', link('Use an Anthropic key', () => { st.vendor = 'anthropic'; go('key', 'Anthropic key'); })),
          h('p', null, h('b', null, 'Google AI Pro or Ultra? '), 'Google does not let other apps use these plans either. A Gemini API key from Google AI Studio works, and it has a free tier. ',
            link('Use a Gemini key', () => { st.vendor = 'gemini'; go('key', 'Gemini key'); })));
        on((v) => {
          const p = providerOf(S().provider);
          const a = acc();
          const login = busyWith('login');
          const looking = busyWith('accounts') && !a;
          const sig = JSON.stringify([a, login, looking]);
          if (state.dataset.sig !== sig) {
            state.dataset.sig = sig;
            let kids = [];
            if (login) kids = [h('div', { class: 'cn-wait' }, h('span', { class: 'spinner' }), 'A Codex window opened. Sign in with your ChatGPT account there, and this page updates by itself when you finish.')];
            else if (looking) kids = [h('div', { class: 'cn-wait' }, h('span', { class: 'spinner' }), 'Looking for the Codex app on this PC.')];
            else if (!a) kids = [h('p', { class: 'ob-hint' }, 'Heffy has not looked for the Codex app yet. '), again];
            else if (a === 'missing') kids = [link([icon('ext'), 'How to install Codex'], () => openUrl(CODEX_INSTALL))];
            else if (a !== 'signed-in') kids = [again];
            state.replaceChildren(...kids);
          }
          show(modelRow, a === 'signed-in' && !login);
          show(saveModel, onPlan() && connected() && currentModel().trim() !== p.model);
        });
        return {
          body: h('div', null, state, modelRow, saveModel, others),
          say: () => {
            const a = acc();
            if (onPlan() && connected()) return 'That works. I’m connected.';
            if (busyWith('login')) return 'Waiting for you to sign in.';
            if (a === 'missing') return 'First, Codex needs to be on this PC.';
            if (a === 'signed-in') return 'You’re signed in.';
            return 'Let’s use your ChatGPT plan.';
          },
          lede: () => {
            const a = acc();
            if (onPlan() && connected()) return 'Heffy plans with your ChatGPT plan, through Codex.';
            if (a === 'missing') return 'Heffy uses your plan through OpenAI’s Codex app. Install it, then come back here and press Check again.';
            if (a === 'api-key-only') return 'Codex is signed in with an API key, so it would bill that key instead of your plan. Sign in with your ChatGPT account to use the plan.';
            if (a === 'timed-out' || a === 'unknown') return 'Codex did not say whether it is signed in. Sign in again, or press Check again in a moment.';
            if (a === 'signed-in') return 'Pick a model, or choose Other… and type one. Then press Use my ChatGPT plan.';
            return 'It works through OpenAI’s Codex app on this PC. You sign in with OpenAI, so Heffy never sees your password or a key.';
          },
          mood: () => (onPlan() && connected() ? 'done' : busyWith('login') ? 'thinking' : 'idle'),
          foot: () => {
            const a = acc();
            if (onPlan() && connected()) return { primary: { t: solo ? 'Done' : 'Continue', run: () => leaveAgent() }, skip: false };
            if (busyWith('login')) return { primary: { t: 'Signing in…', off: true }, skip: true };
            if (!a || busyWith('accounts')) return { primary: { t: 'Check again', off: busyWith('accounts'), run: () => send({ type: 'connect_accounts' }) }, skip: true };
            if (a === 'missing') return { primary: { t: 'Check again', run: () => send({ type: 'connect_accounts' }) }, skip: true };
            if (a === 'signed-in') return { primary: { t: 'Use my ChatGPT plan', run: useIt }, skip: true };
            return { primary: { t: 'Sign in with ChatGPT', run: () => send({ type: 'connect_login' }) }, skip: true };
          },
        };
      })(),
      provider: (() => {
        const list = h('div', { class: 'olist', role: 'list' });
        on((v) => {
          const s = S();
          const p = providerOf(s.provider);
          const inUse = (vendor, url) => connected() && p.vendor === vendor && (vendor !== CUSTOM || trimUrl(s.provider_base_url) === url);
          const sig = JSON.stringify([s.custom_providers, (v.keys || []).map((k) => k.set), s.provider, connected()]);
          if (list.dataset.sig === sig) return;
          list.dataset.sig = sig;
          const rows = PROVIDERS.filter((x) => KEY_GROUP.includes(x.v)).map((x) => orow(x.t, (KEY_HINTS[x.v] || {}).list,
            inUse(x.v) ? h('span', { class: 'tag ok' }, icon('check'), 'In use') : keySet(x.key) ? h('span', { class: 'tag' }, 'Key saved') : x.v === 'openrouter' ? h('span', { class: 'note' }, 'Recommended') : null,
            () => { st.vendor = x.v; go('key', x.t); }));
          for (const e of s.custom_providers || []) {
            const u = trimUrl(e.base_url);
            rows.push(orow(e.name || u, null, inUse(CUSTOM, u) ? h('span', { class: 'tag ok' }, icon('check'), 'In use') : null,
              () => { st.custom = u; go('custom', e.name || u); }));
          }
          rows.push(orow('Your own server', CUSTOM_LIST, null, () => { st.custom = 'new'; go('custom', 'Your own server'); }));
          list.replaceChildren(...rows);
        });
        return {
          body: list,
          say: () => 'Which key do you have?',
          lede: () => 'No key yet? OpenRouter is the quickest to get.',
          mood: () => 'idle',
          foot: () => ({ primary: null, skip: true }),
        };
      })(),
      key: (() => {
        const boxes = {};
        const box = (p) => boxes[p.v] || (boxes[p.v] = keyBox(LX.f('{0} key', p.t), () => keySet(p.key), () => submit(), LX.f('Paste your {0} key', p.t)));
        const slot = h('div');
        const helpSlot = h('div');
        const helps = {};
        const warn = h('div', { class: 'ob-hint warn' });
        const lines = {};
        const lineSlot = h('div');
        // A failed check: what to do next, and a key that belongs to
        // another provider moves to that provider's field.
        const explain = (p) => (r) => {
          const a = keyAdvice(p.v, r, box(p).value());
          if (a && a.other) {
            const o = PROVIDERS.find((x) => x.v === a.other);
            a.act = [link(LX.f('Use it as {0} key', LX.tr(KEY_HINTS[a.other].a)), () => { const t = box(p).value(); st.vendor = o.v; box(o).set(t); box(p).set('');
              // The answer above becomes this provider; the talk stays on the key.
              const last = trail[trail.length - 1];
              if (last && last.turn === 'provider') last.answer = o.t;
              draw(true); render(); }), a.then];
          }
          return a;
        };
        const current = (p) => { const pv = providerOf(S().provider); return st.chosen[p.v] || (pv.vendor === p.v && pv.model ? pv.model : p.model); };
        const modelSel = ModelDropdown({
          label: 'Model',
          vendor: () => prov().v,
          value: () => current(prov()),
          fallback: () => {
            const p = prov();
            const id = p.model || recommendedModel(p.v, '', '');
            return { id, name: id, recommended: true };
          },
          placeholder: 'Type the model name',
          hint: () => 'Pick a model, or choose Other… and type one. I check the key and the model together.',
          onPick: (id) => { st.chosen[prov().v] = id; },
        });
        function submit() {
          const p = prov();
          const kb = box(p);
          const key = kb.value();
          if (!key && !keySet(p.key)) { kb.focus(); return; }
          send({ type: 'connect_check', vendor: p.v, model: current(p), key: key || null, ping: true });
        }
        const state = (p) => {
          const r = checkFor(p);
          if (busyWith(p.v)) return 'busy';
          if (r && r.ok && r.pinged) return 'ok';
          if (r && !r.ok) return 'bad';
          if (usedOf(p)) return 'ok';
          return 'ask';
        };
        on(() => {
          const p = prov();
          const kb = box(p);
          if (slot.firstChild !== kb.el) slot.replaceChildren(kb.el);
          const s = state(p);
          kb.field.classList.toggle('ok', s === 'ok');
          kb.field.classList.toggle('bad', s === 'bad');
          if (!helps[p.v]) helps[p.v] = keyHelp(p.v) || h('div');
          if (helpSlot.firstChild !== helps[p.v]) helpSlot.replaceChildren(helps[p.v]);
          show(helpSlot, s !== 'ok');
          setText(warn, p.note || '');
          show(warn, !!p.note);
          if (!lines[p.v]) lines[p.v] = checkLine(() => p.v, () => p.t, false, () => (CX().models || {})[p.v], explain(p));
          if (lineSlot.firstChild !== lines[p.v]) lineSlot.replaceChildren(lines[p.v]);
        });
        return {
          body: h('div', null, slot, h('div', { class: 'key-model' }, h('span', { class: 'ob-label' }, 'Model'), modelSel), lineSlot, warn, helpSlot),
          say: () => {
            const p = prov(); const s = state(p); const r = checkFor(p);
            if (s === 'busy') return LX.f('Checking with {0}…', p.t);
            if (s === 'ok') return 'That works. I’m connected.';
            if (s === 'bad') return r.problem === 'key' ? LX.f('{0} didn’t accept this key.', p.t) : r.problem === 'credit' ? LX.tr('The key works, but there is no credit.') : LX.tr('That didn’t work.');
            return LX.f('Paste your {0} key.', p.t);
          },
          lede: () => {
            const p = prov(); const s = state(p);
            if (s === 'busy') return 'This takes a few seconds.';
            if (s === 'ok') return LX.f('{0} accepted the key. Next, the model.', p.t);
            if (s === 'bad') return '';
            return LX.f('I check it with {0} first, then keep it in Windows Credential Manager on this PC.', p.t);
          },
          mood: () => ({ busy: 'thinking', ok: 'done', bad: 'error' })[state(prov())] || 'idle',
          foot: () => {
            const p = prov(); const s = state(p);
            if (s === 'busy') return { primary: { t: 'Checking…', off: true }, skip: true };
            if (s === 'ok') return { primary: { t: 'Continue', run: () => { turnFrom = 'provider'; go('model', 'Key connected'); } }, skip: false };
            const kb = box(p);
            const can = !!kb.value() || (keySet(p.key) && !kb.editing());
            return { primary: { t: s === 'bad' ? 'Try again' : 'Check and connect', off: !can, run: submit }, skip: true };
          },
          enter: () => { const kb = box(prov()); if (kb.editing()) setTimeout(() => kb.focus(), 30); },
        };
      })(),
      model: (() => {
        const list = h('div', { class: 'olist', role: 'radiogroup', 'aria-label': 'Models' });
        const lineSlot = h('div', { style: { 'margin-top': '12px' } });
        const lines = {};
        const more = link('More models', () => go('more', 'More models'));
        const off = h('div');
        const pick = (p, id) => {
          st.chosen[p.v] = id;
          send({ type: 'connect_check', vendor: p.v, model: id, key: null, ping: true });
        };
        on((v) => {
          const p = modelVendor();
          if (!p) return;
          const local = LOCAL_GROUP.includes(p.v);
          const srv = local ? ((v.connect || {}).local || {})[p.v] : null;
          const down = local && (!srv || !srv.running);
          show(list, !down);
          show(more, !down);
          show(off, down);
          const all = listOf(p);
          const used = usedOf(p);
          const r = checkFor(p);
          const sig = JSON.stringify([p.v, all.length, all[0] && all[0].id, used, st.chosen[p.v], busyWith(p.v), r && r.model, srv && srv.running, srv && !!srv]);
          if (list.dataset.sig !== sig) {
            list.dataset.sig = sig;
            const top = topModels(all, local ? (all.some((m) => m.id === p.model) ? p.model : null) : p.model, used);
            list.replaceChildren(...top.map((m) => {
              const label = m.name && m.name !== m.id ? m.name.replace(/^[^:]+:\s*/, '') : m.id;
              const price = m.price_in != null && m.price_out != null ? (m.price_in === 0 && m.price_out === 0 ? 'free' : money(m.price_in) + ' / ' + money(m.price_out)) : '';
              const checking = busyWith(p.v) && st.chosen[p.v] === m.id;
              const tagEl = m.id === used ? h('span', { class: 'tag ok' }, icon('check'), 'In use')
                : checking ? h('span', { class: 'spinner' })
                  : m.id === p.model ? h('span', { class: 'note' }, 'Recommended') : null;
              const b = orow(label, m.vision === false ? 'Cannot read images' : null, [tagEl, price ? h('span', { class: 'aside' }, price) : null], () => pick(p, m.id));
              b.setAttribute('role', 'radio');
              b.title = m.id;
              b.setAttribute('aria-checked', String(m.id === used));
              return b;
            }));
            if (!top.length) list.replaceChildren(h('div', { class: 'cn-empty' }, h('span', { class: 'spinner' }), LX.f('Loading {0}’s list of models', p.t)));
          }
          if (!lines[p.v]) lines[p.v] = checkLine(() => p.v, () => p.t, local, () => listOf(p));
          if (lineSlot.firstChild !== lines[p.v]) lineSlot.replaceChildren(lines[p.v]);
          if (down) {
            const k = String(!!srv);
            if (off.dataset.k !== k + p.v) {
              off.dataset.k = k + p.v;
              off.replaceChildren(srv ? link([icon('ext'), LX.f('Get {0} for free', p.t)], () => openUrl(p.url)) : h('div', { class: 'cn-wait' }, h('span', { class: 'spinner' }), LX.f('Looking for {0} on this PC.', p.t)));
            }
          }
          // A saved key and no list yet: load the provider's list once.
          if (!local && keySet(p.key) && !st.asked[p.v] && !all.length && !busyWith(p.v)) {
            st.asked[p.v] = true;
            send({ type: 'connect_check', vendor: p.v, model: '', ping: false });
          }
        });
        const down = () => { const p = modelVendor(); if (!LOCAL_GROUP.includes(p.v)) return false; const srv = (CX().local || {})[p.v]; return !srv || !srv.running; };
        return {
          body: h('div', null, list, h('div', { style: { 'margin-top': '12px' } }, more), off, lineSlot),
          say: () => (down() ? LX.f('{0} is not running.', modelVendor().t) : 'Which model should I think with?'),
          lede: () => (down() ? 'Start it, then press Check again. If you do not have it yet, you can get it for free.'
            : LOCAL_GROUP.includes(modelVendor().v) ? 'Pick one that reads images, because I look at your screen.'
              : 'Pick one that reads images, because I look at your screen. Prices are US dollars per million tokens, in and out.'),
          mood: () => (busyWith(modelVendor().v) ? 'thinking' : 'idle'),
          foot: () => (down() ? { primary: { t: 'Check again', off: busyWith('local'), run: () => send({ type: 'connect_local' }) }, skip: true }
            : { primary: { t: solo ? 'Done' : 'Continue', off: !connected(), run: () => leaveAgent() }, skip: !connected() }),
        };
      })(),
      more: (() => {
        const pickers = {};
        const slot = h('div');
        const lines = {};
        const lineSlot = h('div', { style: { 'margin-top': '12px' } });
        on(() => {
          const p = modelVendor();
          if (!pickers[p.v]) {
            pickers[p.v] = ModelPicker({
              name: () => p.t,
              models: () => listOf(p),
              busy: () => busyWith(LOCAL_GROUP.includes(p.v) ? 'local' : p.v),
              current: () => st.chosen[p.v] || usedOf(p) || p.model,
              inUse: () => usedOf(p),
              suggested: p.model,
              empty: () => (keySet(p.key) ? 'No list yet. Type a model name above.' : LX.f('Heffy loads {0}’s own list of models here.', p.t)),
              onPick: (id) => { st.chosen[p.v] = id; send({ type: 'connect_check', vendor: p.v, model: id, key: null, ping: true }); },
            });
            lines[p.v] = checkLine(() => p.v, () => p.t, LOCAL_GROUP.includes(p.v), () => listOf(p));
          }
          if (slot.firstChild !== pickers[p.v]) slot.replaceChildren(pickers[p.v]);
          if (lineSlot.firstChild !== lines[p.v]) lineSlot.replaceChildren(lines[p.v]);
        });
        return {
          body: h('div', null, slot, lineSlot),
          say: () => LX.f('Search everything {0} has.', modelVendor().t),
          lede: () => 'Models that cannot read images will not see your screen, so I ask before I use one.',
          mood: () => (busyWith(modelVendor().v) ? 'thinking' : 'idle'),
          foot: () => ({ primary: { t: solo ? 'Done' : 'Continue', off: !connected(), run: () => leaveAgent() }, skip: !connected() }),
          enter: () => setTimeout(() => { const i = slot.querySelector('input'); if (i) i.focus(); }, 30),
        };
      })(),
      custom: (() => {
        const cards = {};
        const slot = h('div');
        on((v) => {
          const s = S();
          // A new server that passed its check is now in the list: show it as
          // that entry (its name, a saved key, Remove).
          if (st.custom === 'new' && cards.new) {
            const u = cards.new.url();
            if (u && customOf(u) && (v.connect || {}).verified && trimUrl(s.provider_base_url) === u) { delete cards.new; delete cards[u]; st.custom = u; }
          }
          if (st.custom !== 'new' && !customOf(st.custom)) { delete cards[st.custom]; st.custom = 'new'; }
          const c = cards[st.custom] || (cards[st.custom] = CustomCard(st.custom));
          if (slot.firstChild !== c.el) slot.replaceChildren(c.el);
        });
        return {
          body: slot,
          say: () => (st.custom === 'new' ? 'Where is your server?' : (customOf(st.custom) || {}).name || 'Your server.'),
          lede: () => 'Any service that speaks the OpenAI API: a company gateway, vLLM, LiteLLM and the like. The address starts with https://, or with http:// for a server on this PC.',
          mood: () => (connected() ? 'done' : 'idle'),
          foot: () => ({ primary: { t: solo ? 'Done' : 'Continue', off: !connected(), run: () => leaveAgent() }, skip: !connected() }),
        };
      })(),
      local: (() => {
        const box = h('div', { class: 'choices' });
        on((v) => {
          const loc = (v.connect || {}).local || {};
          const sig = JSON.stringify(LOCAL_GROUP.map((k) => loc[k] && [loc[k].running, (loc[k].models || []).length]).concat([busyWith('local')]));
          if (box.dataset.sig === sig) return;
          box.dataset.sig = sig;
          box.replaceChildren(...PROVIDERS.filter((p) => LOCAL_GROUP.includes(p.v)).map((p) => {
            const srv = loc[p.v];
            const n = srv && (srv.models || []).length;
            const tag = !srv ? h('span', { class: 'spinner' }) : srv.running ? h('span', { class: 'tag ok' }, icon('check'), (n === 1 ? LX.f('Running, {0} model', n) : LX.f('Running, {0} models', n))) : h('span', { class: 'tag' }, 'Not running');
            return tile(null, p.t, p.about, () => { st.local = p.v; turnFrom = 'local'; go('model', p.t); }, tag);
          }));
        });
        return {
          body: box,
          say: () => 'Which app runs the model?',
          lede: () => 'The model runs on your own computer, so nothing leaves it and it costs nothing. It is usually slower and makes more mistakes than the big cloud models.',
          mood: () => 'idle',
          foot: () => ({ primary: null, skip: true }),
          enter: () => { if (!busyWith('local')) send({ type: 'connect_local' }); },
        };
      })(),
      // Keep it on this PC: "done" only after the test on a sample screenshot.
      pc: (() => {
        const done = () => PCV().active && connected();
        return {
          body: pcBox(),
          say: () => {
            const o = PCV();
            if (done()) return 'Done. Everything stays on this PC.';
            if (o.state === 'unavailable') return 'This PC cannot run my model.';
            if (o.state === 'downloading') return 'I’m downloading now. You can keep using your PC.';
            if (o.state === 'testing') return 'Now I’m checking that I can see your screen.';
            if (o.speed === 'slow') return 'I can run here, but slowly.';
            return 'I can run right here, on your PC.';
          },
          lede: () => {
            const o = PCV();
            if (done()) return 'From now on I read the screen and hear you right on this computer, even with the internet off. Live mode and cloud speech are turned off, because they would send your voice out.';
            if (o.state === 'unavailable') return 'Pick another way to connect a brain.';
            if (o.state === 'downloading') return 'If you press Pause or close Heffy, the download continues later from where it stopped.';
            if (o.state === 'testing') return 'I look for the Save button on a sample picture. When I find it, you’re all set.';
            if (o.speed === 'slow') return o.need_mb ? LX.f('You can still go on: I download two models, {0} in all, and after that nothing leaves your computer. If a minute per step is too slow, go back and pick another way.', sizeText(o.need_mb)) : LX.tr('You can still go on: I download two models, and after that nothing leaves your computer. If a minute per step is too slow, go back and pick another way.');
            return o.need_mb ? LX.f('I download two models, {0} in all: one reads the screen, the other hears you. After that nothing leaves your computer, not even your voice.', sizeText(o.need_mb)) : LX.tr('I download two models: one reads the screen, the other hears you. After that nothing leaves your computer, not even your voice.');
          },
          mood: () => (done() ? 'done' : PCV().state === 'testing' || PCV().state === 'downloading' ? 'thinking' : 'idle'),
          foot: () => (done() ? { primary: { t: solo ? 'Done' : 'Continue', run: () => leaveAgent() } }
            : { primary: pcAction(PCV()), skip: true }),
          enter: () => send({ type: 'on_this_pc_plan' }),
        };
      })(),

      share: (() => {
        const gets = h('div', { class: 'who-gets' });
        const appSel = selectEl('App to share', () => {
          const apps = ((V && V.ui && V.ui.apps) || []).slice();
          if (S().private_app && !apps.includes(S().private_app)) apps.unshift(S().private_app);
          return [['', 'Pick an app']].concat(apps.map((a) => [a, a]));
        }, () => S().private_app || '', (a) => save({ private_app: a || null }));
        const appRow = h('div', { class: 'inline' }, appSel, link('Refresh', () => send({ type: 'ui_apps' }), 'quiet'));
        const hint = h('div', { class: 'ob-hint' });
        on(() => {
          const r = recipients(S(), false);
          const sig = r.join('|');
          if (gets.dataset.sig !== sig) {
            gets.dataset.sig = sig;
            gets.replaceChildren(...(r.length ? r : ['Stays on this PC']).map((x) => h('span', { class: 'tag' }, x)));
          }
          const priv = S().capture_mode === 'private';
          show(appRow, priv);
          setText(hint, priv ? 'Only that app’s windows are sent; everything else is blacked out, and Heffy reads and acts in that app only.'
            : 'Private mode sends one app only and blacks out the rest. Turn it on here or later in Settings.');
        });
        // The disclosure itself: what leaves the PC and to whom.
        const text = () => {
          const s = S();
          const r = recipients(s, false);
          let t;
          if (!r.length) t = LX.tr('Heffy reads your screen, your voice and the text of the app you are using on this PC only, while it is running.');
          else if (s.voice_local) t = LX.f('Heffy sends your screen and the text of the app you are using to {0}, while it is running. Your voice stays on this PC.', listWords(r));
          else t = LX.f('Heffy sends your screen, your voice and the text of the app you are using to {0}, while it is running.', listWords(r));
          if (s.memory_enabled) t += LX.tr(r.length ? ' A short summary of your recent tasks goes along with each request.' : ' Your recent tasks are remembered on this PC.');
          return t;
        };
        // The permissions sit on the same step: Windows has no switch for
        // the screen and the mouse, only for the microphone.
        const box = h('div', { class: 'facts' });
        on((v) => {
          const a = (v.ui && v.ui.mic_access) || 'unknown';
          if (box.dataset.sig === a) return;
          box.dataset.sig = a;
          const micOk = a !== 'denied';
          const fact = (ic, name, why, ok, extra) => h('div', { class: 'fact' + (ok ? '' : ' off') }, icon(ic),
            h('div', { class: 'grow' }, h('div', { class: 't' }, name), h('div', { class: 'd' }, why), extra ? h('div', { style: { 'margin-top': '10px' } }, extra) : null),
            ok ? h('span', { class: 'tag ok' }, icon('check'), 'Allowed') : h('span', { class: 'tag warn' }, 'Next'));
          box.replaceChildren(
            fact('mic', 'Microphone', micOk ? 'Hears you while you hold the talk keys, and listens on this PC for its name while the wake word is on.' : 'Turn on “Let desktop apps access your microphone” in Windows Settings.', micOk,
              micOk ? null : button('Open Settings', 'small', () => openUrl('ms-settings:privacy-microphone'))),
            fact('monitor', 'See the screen', 'Sees your screen so it knows where to click. Windows needs no switch for this; you agreed to what is sent on this step.', true),
            fact('hand', 'Press buttons and type', 'Works in your apps and stops the moment you touch the mouse. Apps running as administrator stay out of reach unless Heffy runs as administrator too.', true));
        });
        /* 026-L8-crash-client start */
        // Crash reports are opt-in on the same step: unchecked by default,
        // no extra step and no extra click to continue. It sits inside the
        // existing "What I need" facts box without rewriting shared lines.
        const crashCheck = h('input', { type: 'checkbox', class: 'ob-crash-check' });
        crashCheck.addEventListener('change', () => save({ crash_reports: crashCheck.checked }));
        on(() => { crashCheck.checked = !!S().crash_reports; });
        const crashOpt = h('label', { class: 'ob-crash' }, crashCheck,
          h('span', { class: 'lbl' }, h('span', { class: 't' }, 'Send anonymous crash reports'),
            h('span', { class: 'd' }, 'If Heffy crashes, it sends the app version, the Windows build, the processor architecture, the error code, the stack frames with user names and file paths removed, and a random report number. Leave this unchecked and nothing is sent.')));
        on(() => { if (!box.contains(crashOpt)) box.append(crashOpt); });
        /* 026-L8-crash-client end */
        return {
          body: h('div', null,
            h('div', { class: 'ob-section' },
              h('div', { class: 'ob-label' }, 'Who gets it'), gets,
              h('div', { class: 'ob-label', style: { 'margin-top': '22px', 'margin-bottom': '8px' } }, 'What I share'),
              h('div', { class: 'inline' }, segments('Share', [{ v: 'full', t: 'Whole screen' }, { v: 'private', t: 'Private mode: one app' }], () => S().capture_mode, (m) => save({ capture_mode: m }))),
              appRow, hint),
            h('div', { class: 'ob-section' },
              h('div', { class: 'ob-label', style: { 'margin-bottom': '8px' } }, 'What I need'),
              h('div', { class: 'ob-hint', style: { 'margin-bottom': '10px' } }, 'I need to hear, see and act. Windows lets desktop apps see the screen and act. Only the microphone has a switch.'),
              box)),
          say: () => 'Nothing leaves your PC until you agree.',
          lede: text,
          ledeSel: true,
          mood: () => 'idle',
          foot: () => ({ primary: { t: 'I understand', off: S().capture_mode === 'private' && !S().private_app, run: () => { send({ type: 'accept_disclosure' }); go('voice', 'I understand'); } } }),
        };
      })(),
      voice: (() => {
        // How Heffy works (the old `act` turn), the practice of the name (the
        // existing wake_test, no new protocol) and the wake word and speech
        // settings in Advanced (the old wake/stt/sttdo/listen turns).
        const choose = (mode) => { send({ type: 'choose_start_mode', mode }); };
        const doIt = tile('hand', 'Do it for me', '', () => choose('drive'), h('span', { class: 'note' }, 'Recommended'));
        const showMe = tile('eye', 'Only show me', 'I open apps, folders and links when you ask. For other tasks, I show what I would do.', () => choose('dry-run'));
        doIt.setAttribute('role', 'radio');
        showMe.setAttribute('role', 'radio');
        const demo = h('div', { class: 'ob-hint' }, 'You are on the Demo model, a scripted example. It can open apps, but pick a real model before you ask me to do anything else.');
        on(() => {
          const s = S();
          setText(doIt.querySelector('.d'), 'I do the task on your whole screen with your mouse and keyboard. I ask first only before something dangerous: deleting, sending, paying, passwords, system settings, installing or running a command.');
          const chosen = s.mode;
          doIt.setAttribute('aria-checked', String(chosen === 'drive'));
          showMe.setAttribute('aria-checked', String(chosen === 'dry-run'));
          show(demo, providerOf(s.provider || '').vendor === 'fake');
        });

        // Try your voice: the brain's own wake test, with the microphone's
        // level and what it heard. It opens the microphone, so only a real
        // mouse click starts it (answerButtons); Cancel is any click.
        const testable = () => !!(V && V.wake_test && V.wake_test.available && !V.wake_test.on && !V.wake_test.starting);
        let wtGen = 0, wtWas = null;
        const testBtn = answerButtons(() => wtGen, () => testable())('Try your voice', 'small primary', () => (testable() ? { type: 'wake_test_start' } : null));
        const testCancel = button('Cancel', 'small', () => send({ type: 'wake_test_stop' }));
        const wtIdle = h('div', { class: 'wt-idle' }, 'Say the name and I will tell you what I hear. Nothing is kept.');
        const wtIcon = h('span', { class: 'wt-ic' });
        const wtMsg = h('span', { class: 'sel' });
        const wtHint = h('div', { class: 'wt-hint sel' });
        const wtOut = h('div', { class: 'wt-out' }, h('div', { class: 'wt-msg' }, wtIcon, wtMsg), wtHint);
        const wtSay = h('span', { class: 'wt-say' });
        const wtSecs = h('span', { class: 'wt-secs' });
        const wtFill = h('i');
        const wtMeter = h('div', { class: 'wt-meter', role: 'meter', 'aria-label': 'Microphone level', 'aria-valuemin': '-60', 'aria-valuemax': '0' }, wtFill);
        const wtMeterNote = h('span', { class: 'wt-meter-note' });
        const wtLive = h('div', { class: 'wt-live', 'aria-live': 'polite' },
          h('div', { class: 'wt-head' }, h('span', { class: 'rec-dot', 'aria-hidden': 'true' }), wtSay, wtSecs),
          wtMeter, h('div', { class: 'wt-meter-row' }, h('span', null, 'Microphone level'), wtMeterNote));
        let wtShown = -60;
        on((v) => {
          const t = v.wake_test || {};
          const now = testable();
          if (now !== wtWas) { wtWas = now; wtGen++; }
          const live = !!(t.on || t.starting);
          show(wtLive, live);
          show(testCancel, live);
          show(testBtn, !live);
          testBtn.disabled = !t.available;
          const r = !live && !t.error ? t.result : null;
          show(wtIdle, !live && !t.error && !r);
          if (!live && !t.error && !r) setText(wtIdle, t.available ? 'Say the name and I will tell you what I hear. Nothing is kept.' : 'Connect a brain and I can check your voice right here.');
          show(wtOut, !live && !!(t.error || r));
          if (live) {
            const own = S().wake_word || 'Heffy';
            const said = t.word && t.word.toLowerCase() !== own.toLowerCase() ? t.word : own;
            setText(wtSay, t.on ? LX.f('Say \u201C{0}\u201D', said) : LX.tr('Starting the test\u2026'));
            setText(wtSecs, t.on && t.seconds_left != null ? LX.f('{0} s', t.seconds_left) : '');
            wtLive.classList.toggle('on', !!t.on);
            const db = t.on && t.level_db != null ? Math.max(-60, Math.min(0, t.level_db)) : -60;
            wtShown = db >= wtShown ? db : wtShown + (db - wtShown) * 0.5;
            wtFill.style.width = ((wtShown + 60) / 60 * 100).toFixed(1) + '%';
            wtMeter.setAttribute('aria-valuenow', String(Math.round(db)));
            wtMeter.classList.toggle('open', !!t.gate_open);
            setText(wtMeterNote, t.on ? (t.gate_open ? 'Hears speech' : LX.f('{0} dB', Math.round(db))) : '');
          } else {
            wtShown = -60;
          }
          if (!live && (t.error || r)) {
            const heard = !!(r && r.heard);
            wtOut.className = 'wt-out ' + (t.error ? 'refused' : heard ? 'heard' : 'missed');
            wtIcon.replaceChildren(icon(t.error ? 'info' : heard ? 'check' : 'x'));
            setText(wtMsg, t.error || r.message || '');
            setText(wtHint, (!t.error && r.hint_text) || '');
            show(wtHint, !t.error && !!r.hint_text);
          }
          setText(testBtn, r ? 'Try again' : 'Try your voice');
        });
        const wtCard = h('div', { class: 'ob-voice-test' },
          h('div', { class: 'ob-label' }, 'Try your voice'),
          wtIdle, wtLive, wtOut,
          h('div', { class: 'row' }, testBtn, testCancel));

        // The wake word's state and its Start listening button.
        const status = h('div', { class: 'wake-status', role: 'status' });
        const audio = h('div', { style: { 'margin-top': '10px' } });
        on((v) => {
          const s = wakeStepState(v);
          const m = wakeModel(v);
          const sig = JSON.stringify([s, m.installed, sizeText(m.size_mb)]);
          if (status.dataset.sig !== sig) {
            status.dataset.sig = sig;
            status.className = 'wake-status ' + s.kind;
            let kids = [];
            if (s.kind === 'before') kids = [icon('download'), h('span', { class: 'grow' }, m.installed ? LX.tr('The name detector is on this PC. Press Start listening to turn it on.') : LX.f('Start listening downloads the name detector ({0}) and turns it on.', sizeText(m.size_mb)))];
            else if (s.kind === 'busy') {
              const pct = s.progress != null ? Math.round(s.progress * 100) : null;
              kids = [h('span', { class: 'spinner' }), h('span', { class: 'grow' }, s.text + (pct != null ? LX.f(', {0}% of {1}', pct, sizeText(m.size_mb)) : '') + '\u2026')];
              if (pct != null) kids.push(h('div', { class: 'progress', role: 'progressbar', 'aria-valuenow': String(pct), 'aria-valuemin': '0', 'aria-valuemax': '100' }, h('i', { style: { width: pct + '%' } })));
            } else if (s.kind === 'ok') kids = [icon('check'), h('span', { class: 'grow' }, s.text)];
            else if (s.kind === 'wait') kids = [icon('clock'), h('span', { class: 'grow' }, s.text)];
            else if (s.kind === 'bad') {
              const fix = s.fix === 'mic' ? button('Open Windows Settings', 'small', () => openUrl('ms-settings:privacy-microphone'))
                : s.fix === 'brain' ? button('Try again', 'small', () => send({ type: 'retry_brain' }))
                  : button('Try again', 'small', () => send({ type: 'wake_setup' }));
              kids = [icon('warn'), h('span', { class: 'grow sel' }, s.text), fix];
            }
            status.replaceChildren(...kids);
            show(status, kids.length > 0);
          }
          const sig2 = JSON.stringify([v.wake && v.wake.audio_to, v.wake && v.wake.local_offer]);
          if (audio.dataset.k !== sig2) {
            audio.dataset.k = sig2;
            const el = wakeAudio(v);
            audio.replaceChildren(...(el ? [el] : []));
          }
        });
        const kind = () => wakeStepState(V).kind;

        // Advanced: the wake word on or off, the name Heffy answers to and
        // all the speech-to-text choices. It opens itself while speech is
        // not set up yet, so nobody is stuck on a locked Continue.
        const yes = tile('mic', '', '', () => save({ wake_on: true }), h('span', { class: 'note' }, 'Recommended'));
        const no = tile('keyboard', '', 'I listen only while you hold the keys.', () => save({ wake_on: false }));
        yes.setAttribute('role', 'radio');
        no.setAttribute('role', 'radio');
        on((v) => {
          const name = S().wake_word || 'Heffy';
          const talk = (v.ui && v.ui.talk) || fmtShortcut(S().talk_shortcut);
          setText(yes.querySelector('.t'), LX.f('Yes, listen for \u201C{0}\u201D', name));
          setText(yes.querySelector('.d'), LX.f('Say \u201C{0}, \u2026\u201D from any app. The keys work too.', name));
          setText(no.querySelector('.t'), LX.f('No, I\u2019ll hold {0}', talk));
          yes.setAttribute('aria-checked', String(!!S().wake_on));
          no.setAttribute('aria-checked', String(!S().wake_on));
        });
        const wakeChoices = h('div', { class: 'choices', role: 'radiogroup', 'aria-label': 'Wake word' }, yes, no);
        const lang = languageSelect();
        const stt = SttPicker(true);
        let advOpen = !!sttProblem(S());
        const advChev = icon('chevdown', 'chev');
        const advHead = h('button', { class: 'r more-toggle', type: 'button', 'aria-expanded': 'false', onclick: () => { advOpen = !advOpen; advDraw(); } },
          icon('sliders', 'ri'), h('div', { class: 'lbl' }, h('div', { class: 't' }, 'Advanced'), h('div', { class: 'd' }, 'Wake word and speech to text')), advChev);
        const advRest = h('div', null, h('div', { class: 'ob-adv-body' },
          h('div', { class: 'ob-label', style: { 'margin-bottom': '8px' } }, 'Wake word'), wakeChoices,
          h('div', { class: 'inline', style: { 'margin-top': '16px' } }, h('span', { class: 'ob-label' }, 'I speak'), lang),
          h('div', { class: 'ob-label', style: { 'margin-top': '16px', 'margin-bottom': '6px' } }, 'Speech to text'), stt));
        function advDraw() { advHead.setAttribute('aria-expanded', String(advOpen)); show(advRest, advOpen); }
        advDraw();
        const advanced = h('div', { class: 'rows ob-adv' }, advHead, advRest);

        return {
          body: h('div', null,
            h('div', { class: 'ob-section' },
              h('div', { class: 'choices', role: 'radiogroup', 'aria-label': 'Mode' }, doIt, showMe), demo),
            h('div', { class: 'ob-section' }, wtCard),
            h('div', { class: 'ob-section' },
              h('div', { class: 'ob-label', style: { 'margin-bottom': '8px' } }, 'Listening for your voice'),
              status, audio),
            h('div', { class: 'ob-section' }, advanced)),
          say: () => 'Should I do things for you, or only show what I would do?',
          lede: () => 'You can switch any time in the panel. Check that I hear you, and set up my ears below.',
          mood: () => ({ ok: 'done', bad: 'error', busy: 'thinking' })[kind()] || 'listening',
          pose: () => (modelsBusy(V) ? 'fly-arc' : null),
          foot: () => {
            const problem = sttProblem(S());
            const k = kind();
            // Doing the task is the default; continuing here is the one OK it needs. Remember the pick on the way
            // out if the tiles were not clicked.
            const remember = () => {
              if (!S().start_mode_chosen) send({ type: 'choose_start_mode', mode: S().mode === 'dry-run' ? 'dry-run' : 'drive' });
            };
            if (k === 'before') return { primary: { t: 'Start listening', off: !!problem, run: () => { remember(); send({ type: 'wake_setup' }); } }, note: problem ? 'Set up speech to text first' : '', skipVoice: true };
            return { primary: { t: 'Continue', off: !!problem || k === 'busy' || k === 'bad', run: () => { remember(); go('ready', ({ ok: 'Listening', wait: 'Ready' })[k] || 'Continue'); } },
              note: problem ? 'Set up speech to text first' : k === 'busy' ? 'Setting up the wake word' : '', skipVoice: true };
          },
        };
      })(),
      ready: (() => {
        const grid = h('div', { class: 'crew', role: 'radiogroup', 'aria-label': 'Companion' });
        const mates = COMPANIONS.map((c) => {
          const f = companionFigure({ id: c.id, state: 'idle', width: 96, crop: [0, 0, c.box[0], c.box[1]] });
          const b = h('button', { class: 'mate', type: 'button', role: 'radio', onclick: () => save({ companion: c.id, show_buddy: true }) }, h('span', { class: 'pic' }, f.el), h('span', null, c.name));
          b.addEventListener('mouseenter', () => f.set(null, 'listening'));
          b.addEventListener('mouseleave', () => f.set(null, 'idle'));
          grid.append(b);
          return { c, b };
        });
        const none = h('button', { class: 'mate', type: 'button', role: 'radio', title: 'Nothing next to your pointer. The panel and the tray icon still show what Heffy is doing.', onclick: () => save({ show_buddy: false }) },
          h('span', { class: 'pic' }, h('span', { class: 'empty' })), h('span', null, 'No companion'));
        grid.append(none);
        on(() => {
          const s = S();
          const off = s.show_buddy === false;
          const cur = off ? null : (companionOf(s.companion) || {}).id;
          for (const { c, b } of mates) b.setAttribute('aria-checked', String(c.id === cur));
          none.setAttribute('aria-checked', String(off));
        });
        const runBtn = button([icon('play'), 'Show me'], 'small', () => { practice.run(); runBtn.lastChild.textContent = LX.tr('Run again'); });
        const ask = h('span');
        on(() => setText(ask, S().confirm_risky ? 'Finish lets me do tasks on your whole screen. I ask first before deleting, sending, paying, passwords, settings, installing or running a command.' : 'Asking first is off. Turn it on in Settings > General.'));
        const openKeys = h('span', { class: 'lead' });
        on((v) => {
          const open = (v.ui && v.ui.open) || fmtShortcut(S().open_shortcut);
          if (openKeys.dataset.k === open) return;
          openKeys.dataset.k = open;
          openKeys.replaceChildren(keycaps(partsOf(open)));
        });
        const sw = (t, d, key) => h('div', { class: 'safety-row' }, h('div', { class: 'grow' }, h('div', null, t), d ? h('div', { class: 'd' }, d) : null), switchEl(t, () => S()[key], (x) => save({ [key]: x })));
        return {
          body: h('div', null,
            h('div', { class: 'ob-section' },
              h('div', { class: 'ob-label', style: { 'margin-bottom': '8px' } }, 'Who flies next to your pointer? You can change it later in Settings.'),
              grid),
            h('div', { class: 'ob-section' },
              h('div', { class: 'ob-label', style: { 'margin-bottom': '8px' } }, 'A practice run, if you want to see me work first'),
              h('div', { class: 'practice-box' }, practice.hero),
              h('div', { class: 'inline', style: { 'margin-top': '12px' } }, runBtn, practice.caption)),
            h('div', { class: 'ob-section' },
              h('div', { class: 'ob-label', style: { 'margin-bottom': '8px' } }, 'When you are all set'),
              h('div', { class: 'safety' },
                h('div', { class: 'safety-row' }, h('span', { class: 'lead' }, keycaps(['Esc', 'Esc'])), h('span', { class: 'grow' }, 'Press Esc twice to stop everything, any time.')),
                h('div', { class: 'safety-row' }, h('span', { class: 'lead' }, icon('shield')), h('span', { class: 'grow' }, ask)),
                h('div', { class: 'safety-row' }, openKeys, h('span', { class: 'grow' }, 'opens Heffy from any app, even when the tray icon is hidden.')),
                sw('Open Heffy when I sign in', null, 'launch_at_login'),
                sw('Also speak replies', 'Answers are always written on screen. This reads them out loud too.', 'voice_on'),
                sw('Remember my recent tasks', 'Kept on this PC. A short summary goes with each request.', 'memory_enabled')))),
          say: () => 'All set. Try me now.',
          lede: () => readyLine(S().mode === 'drive' ? { ...S(), drive_consent: true } : S(), (V.ui && V.ui.talk) || fmtShortcut(S().talk_shortcut)),
          mood: () => 'done',
          pose: () => 'celebrate',
          foot: () => ({ primary: { t: 'Finish', run: finish, note: !S().disclosure_accepted ? 'Agree to what is sent first' : '' } }),
        };
      })(),
    };

    // ---- moving through the talk
    function pickGroup(g) {
      if (g.id === 'sub') {
        if (!busyWith('accounts') && !Object.keys(CX().accounts || {}).length) send({ type: 'connect_accounts' });
        go('sub', g.t);
      } else if (g.id === 'key') go('provider', g.t);
      else if (g.id === 'pc') go('pc', g.t);
      else { turnFrom = 'local'; go('local', g.t); }
    }
    function go(to, said) {
      const T = turns[turn];
      trail.push({ turn, say: T.hello ? T.say() : say.textContent, answer: said });
      turn = to;
      draw(true);
      render();
    }
    function backTo(i) {
      if (i < 0 || i >= trail.length) return;
      turn = trail[i].turn;
      trail = trail.slice(0, i);
      draw(true);
      render();
    }
    function goBack() { backTo(trail.length - 1); }
    // The brain step is done: on to the disclosure, or close when alone.
    function leaveAgent(said) {
      if (solo) { send({ type: 'ui_close' }); return; }
      const m = modelInUse(S());
      const name = m && m.name ? m.name.replace(/^[^:]+:\s*/, '') : providerOf(S().provider).model;
      go('share', said || name || modelLabel(S()));
    }
    function finish() {
      // The settings are saved whole, so the choice of mode goes after them:
      // Finishing setup is the OK to do tasks on the whole screen, also when
      // the voice step was skipped.
      save({ onboarded: true });
      if (!S().start_mode_chosen) send({ type: 'choose_start_mode', mode: S().mode === 'dry-run' ? 'dry-run' : 'drive' });
      send({ type: 'finish_onboarding' });
    }
    // Skipping the brain step asks once more (connect). Skipping the voice
    // step leaves the wake word off: it would hear the name with no way to
    // turn the request into text (voice).
    function skipStep() {
      if (solo) { send({ type: 'ui_close' }); return; }
      if (stepOf(turn) === 'agent') {
        if (!connected() && !skipArmed) { skipArmed = true; render(); return; }
        // Skip never passes the disclosure.
        go('share', 'Set up later');
        return;
      }
      if (stepOf(turn) === 'voice') {
        const k = wakeStepState(V).kind;
        if (S().wake_on) save({ wake_on: false });
        if (k === 'busy' || k === 'bad') {
          if (wakeModel(V).progress != null) send({ type: 'cancel_speech_model' });
          if (sttProblem(S())) return;
        }
        go('ready', 'Skip voice for now');
      }
    }

    let lastTurn = null;
    function draw(moved) {
      const T = turns[turn];
      const step = stepOf(turn);
      if (moved) skipArmed = false;
      const hl = !!T.hello;
      show(talk, !hl);
      show(hello, hl);
      const last = trail[trail.length - 1];
      const histBox = hl ? helloHist : hist;
      if (hl) helloHist.replaceChildren(...(last ? [h('p', { class: 'prev' }, last.say), h('button', { class: 'reply', type: 'button', onclick: () => backTo(trail.length - 1) }, h('span', null, last.answer), icon('pencil'))] : []));
      show(histBox, !!last);
      if (last && !hl) { setText(prev, last.say); setText(bubbleText, last.answer); }
      if (hl) {
        setText(helloH, T.say());
        setText(helloLede, T.lede());
        bigFig.set(S().companion, T.mood());
        bigPose.set(poseOf(T));
      } else {
        setText(say, T.say());
        const l = T.lede();
        setText(lede, l);
        show(lede, !!l);
        lede.classList.toggle('sel', !!T.ledeSel);
        fig.set(S().companion, T.mood());
        spPose.set(poseOf(T));
        if (answer.firstChild !== T.body) answer.replaceChildren(T.body);
      }
      if (turn !== lastTurn) {
        lastTurn = turn;
        talk.classList.remove('step-in'); void talk.offsetWidth; talk.classList.add('step-in');
        scroller.scrollTop = 0;
        if (T.enter) T.enter();
      }
      // The pills of the old setup, as four quiet dots.
      const tab = TAB_OF[step];
      dots.setAttribute('aria-label', tab < 0 ? LX.f('All {0} steps done. The last word.', TABS.length) : LX.f('Step {0} of {1}: {2}', tab + 1, TABS.length, LX.tr(TABS[tab])));
      if (dots.dataset.t !== String(tab)) {
        dots.dataset.t = String(tab);
        dots.replaceChildren(...TABS.map((t, k) => h('i', { class: k === tab ? 'cur' : tab < 0 || k < tab ? 'done' : '' })));
      }
      show(dots, !solo && turn !== 'welcome');
      // The footer: Back bottom left, a quiet secondary and the primary bottom right.
      const f = T.foot();
      show(back, trail.length > 0 && !(solo && turn === 'pay'));
      const p = f.primary;
      show(primary, !!p);
      if (p) {
        setText(primary, p.t);
        primary.disabled = !!p.off;
      }
      let why = f.note || '';
      let sk = null;
      if (!solo && f.skip && step === 'agent') sk = skipArmed ? 'Skip anyway' : 'Set up later';
      if (solo && step === 'agent' && !connected()) sk = 'Close';
      if (f.skipVoice) {
        const k = wakeStepState(V).kind;
        sk = (step === 'voice' && (k === 'busy' || k === 'bad')) ? 'Continue without the wake word' : 'Skip voice for now';
      }
      show(skip, !!sk);
      if (sk) setText(skip, sk);
      if (step === 'agent' && skipArmed) why = 'Heffy will not work until a brain is connected. You can connect one later from the Heffy panel.';
      else if (step === 'agent' && !solo && !connected() && p && p.off && p.t === 'Continue' && !why) why = 'Connect a brain to continue';
      // Three buttons and a note do not fit one row: the long skip label
      // goes with the status box above, which already says what is happening.
      if (sk === 'Continue without the wake word') why = '';
      note.classList.toggle('warn', step === 'agent' && skipArmed);
      setText(note, why);
      show(note, !!why);
    }
    on(() => draw(false));
    // The primary button runs what the turn says it does.
    function next() {
      const f = turns[turn].foot();
      if (f.primary && !f.primary.off && f.primary.run) f.primary.run();
    }
    document.addEventListener('keydown', (e) => {
      if (e.target && (e.target.tagName === 'INPUT' || e.target.tagName === 'SELECT' || e.target.tagName === 'BUTTON')) return;
      if (e.key === 'Escape' && trail.length && !(solo && turn === 'pay')) goBack();
      if (e.key === 'Enter' && !primary.disabled && !primary.classList.contains('hidden')) next();
    });
    window.addEventListener('ff-nav', (e) => {
      // The model step alone; during the first run it is just that step.
      if (e.detail === 'connect') {
        solo = !!S().onboarded;
        trail = solo ? [] : [{ turn: 'welcome', say: turns.welcome.say(), answer: 'Nice to meet you' }];
        turn = 'pay';
        draw(true);
        return;
      }
      if (STEPS.includes(e.detail)) { solo = false; trail = []; turn = FIRST[e.detail]; draw(true); }
    });
    // What the brain step shows needs the sign-ins and the servers on this PC.
    if (!Object.keys(CX().accounts || {}).length && !busyWith('accounts')) send({ type: 'connect_accounts' });
    if (!Object.keys(CX().local || {}).length && !busyWith('local')) send({ type: 'connect_local' });
    draw(true);
  }

  // The voice step's wake word state after Start listening (TASK-VOICE 1):
  // downloading, listening, or exactly why not, with a retry.
  function wakeStepState(v) {
    const s = S();
    const w = v.wake || {};
    const m = wakeModel(v);
    if (!s.wake_on) return { kind: 'off' };
    if (!w.armed) return { kind: 'before' };
    if ((v.ui && v.ui.mic_access) === 'denied') return { kind: 'bad', text: LX.tr('Windows blocks the microphone for desktop apps, so Heffy cannot listen for its name.'), fix: 'mic' };
    if (m.progress != null) return { kind: 'busy', text: LX.tr('Downloading the name detector'), progress: m.progress };
    if (m.error) return { kind: 'bad', text: LX.f('The name detector did not download. {0}', m.error), fix: 'retry' };
    if (w.error) return { kind: 'bad', text: w.error, fix: 'retry' };
    if (w.listening || w.heard) return { kind: 'ok', text: LX.f('Listening for “{0}”. The Heffy icon in the tray now has a red dot.', s.wake_word || 'Heffy') };
    if (w.paused) return { kind: 'busy', text: LX.tr('Paused while Windows is locked. It listens again when you are back.') };
    if (m.checking) return { kind: 'busy', text: LX.tr('Checking the name detector') };
    if (!m.installed) return { kind: 'bad', text: LX.tr('The name detector is not on this PC yet.'), fix: 'retry' };
    // The brain step was skipped (connect): the wake word stays on and the
    // brain starts listening once one is connected, so this is not a failure.
    if (v.connect && v.connect.needed && v.brain.state !== 'ready') return { kind: 'wait', text: LX.f('Ready. Heffy starts listening for “{0}” once a brain is connected.', s.wake_word || 'Heffy') };
    if (v.brain.state === 'failed' || v.brain.state === 'foreign' || v.brain.state === 'stopped') return { kind: 'bad', text: LX.f('Heffy’s brain is not running, so nothing listens yet. {0}', v.brain.detail || ''), fix: 'brain' };
    if (v.brain.state !== 'ready') return { kind: 'busy', text: LX.tr('Starting Heffy’s brain') };
    return { kind: 'busy', text: LX.tr('Starting to listen') };
  }

  // The practice run: Background mode on a directory drawn in the window.
  const practice = (() => {
    const field = h('div', { class: 'sfield' }, h('span', { class: 'ph' }, 'Search people'));
    const btn = h('div', { class: 'sbtn' }, 'Search');
    const res = h('div', { class: 'res' }, h('span', { class: 'av' }), h('div', null, h('div', { style: { 'font-weight': '600' } }, 'Jev Lindqvist'), h('div', { class: 's' }, 'Product Design · Stockholm')));
    const lbl = h('span', { class: 'lbl', style: { left: 'auto', right: '36px' } }, 'Idle');
    const fig = heroCompanion('idle');
    const buddy = h('div', { class: 'buddy', style: { left: '400px', top: '110px' } }, fig.el, lbl);
    const stage = h('div', { class: 'stage' }, h('div', { class: 'bar' }, h('i'), h('i'), h('i'), h('span', { style: { 'margin-left': '8px' } }, 'Team Directory')),
      h('div', { class: 'body' }, field, btn), res);
    const el = h('div', { style: { position: 'absolute', inset: '0' } }, stage, buddy);
    const caption = h('span', { class: 'ob-hint' }, 'Watch me search a practice app.');
    let timer = null;
    const STATE_OF = { Idle: 'idle', Listening: 'listening', Working: 'acting', Done: 'done' };
    const say = (t, w) => { setText(caption, t); setText(lbl, w); fig.set(null, STATE_OF[w] || 'idle'); };
    function reset() {
      field.className = 'sfield';
      field.replaceChildren(h('span', { class: 'ph' }, 'Search people'));
      btn.className = 'sbtn';
      res.classList.remove('show');
    }
    function run() {
      clearTimeout(timer);
      reset();
      const steps = [
        () => { say('You said: search the directory for Jev.', 'Listening'); buddy.style.left = '400px'; buddy.style.top = '100px'; },
        () => { say('Clicking the search field', 'Working'); buddy.style.left = '150px'; buddy.style.top = '66px'; },
        () => { field.className = 'sfield focus'; field.replaceChildren(h('span', null, 'Jev'), h('span', { class: 'caret' })); say('Typing Jev', 'Working'); },
        () => { say('Pressing Search', 'Working'); buddy.style.left = '395px'; buddy.style.top = '66px'; },
        () => { btn.className = 'sbtn press'; },
        () => { btn.className = 'sbtn'; res.classList.add('show'); field.className = 'sfield'; say('Done. Your pointer never moved.', 'Done'); },
      ];
      let i = 0;
      const tick = () => { steps[i++](); if (i < steps.length) timer = setTimeout(tick, i === 4 ? 900 : 1000); };
      tick();
    }
    return { hero: el, caption, run };
  })();

  // ---------------------------------------------------------------- start

  function onMessage(m) {
    if (!m || typeof m !== 'object') return;
    if (m.type === 'view') {
      V = m;
      DRAFT = Object.assign({}, m.settings);
      render();
      if (!painted) {
        painted = true;
        // A hidden window gets no animation frames: say so once the DOM is built.
        setTimeout(() => send({ type: 'ui_painted' }), 0);
      }
    } else if (m.type === 'ui_shown') {
      window.dispatchEvent(new Event('ff-shown'));
    } else if (m.type === 'ui_nav') {
      window.dispatchEvent(new CustomEvent('ff-nav', { detail: m.to }));
    } else if (m.type === 'companion') {
      gotArt(m);
    } else if (m.type === 'pose') {
      gotPose(m);
    }
  }

  // Nothing draws before the first view: every builder reads V lazily.
  const build = { panel: Panel, settings: SettingsPage, history: HistoryPage, onboarding: OnboardingPage }[PAGE];
  let built = false;
  function first(m) {
    if (!built && m && m.type === 'view') { V = m; DRAFT = Object.assign({}, m.settings); built = true; build(); }
    onMessage(m);
  }
  if (WV) WV.addEventListener('message', (e) => first(e.data));
  document.addEventListener('contextmenu', (e) => { if (!(e.target && e.target.closest && e.target.closest('input, textarea, .sel'))) e.preventDefault(); });
  document.addEventListener('dragover', (e) => e.preventDefault());
  document.addEventListener('drop', (e) => e.preventDefault());
  window.addEventListener('wheel', (e) => { if (e.ctrlKey) e.preventDefault(); }, { passive: false });
  send({ type: 'ui_ready' });
})();
