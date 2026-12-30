// What every part of the interface shares: talking to the Rust side, the
// state it sends, and small helpers. Plain JavaScript, no framework, so it
// loads instantly and costs almost nothing while idle.
//
// The parts load in this order: base.js, downloads.js, quick.js, app.js.
'use strict';

const T = window.__TAURI_INTERNALS__;
const invoke = (cmd, args = {}) => T.invoke(cmd, args);
const listen = (event, cb) =>
  invoke('plugin:event|listen', { event, target: { kind: 'Any' }, handler: T.transformCallback((e) => cb(e.payload)) });

const $ = (id) => document.getElementById(id);
const state = { tabs: [], active: null, media: {}, thumbs: {}, pageThumb: {}, closed: {}, downloads: [], net: null, panel: null, scripts: null, settings: null, page: null };

function esc(s) {
  return String(s ?? '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
}
function activeTab() { return state.tabs.find((t) => t.id === state.active); }
function bytes(n) {
  if (!n) return '0 B';
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return (i ? n.toFixed(1) : n) + ' ' + u[i];
}
function clock(s) {
  if (!s || !isFinite(s)) return '';
  s = Math.round(s);
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  const two = (n) => String(n).padStart(2, '0');
  return h ? `${h}:${two(m)}:${two(sec)}` : `${m}:${two(sec)}`;
}
const icon = (name) => `<svg aria-hidden="true"><use href="#i-${name}"/></svg>`;
const count = (n, one, many) => `${n} ${n === 1 ? one : many || one + 's'}`;
function hostOf(url) { try { return new URL(url).host; } catch { return ''; } }
function letterOf(t) {
  const h = hostOf(t.url).replace(/^www\./, '');
  return (h || t.title || '·').charAt(0);
}
// Errors show for a few seconds in the tab strip, so nothing fails silently.
let toastTimer = 0;
function toast(text, action, kind) {
  const t = $('toast');
  $('toast-text').textContent = String(text).slice(0, 200);
  const b = $('toast-action');
  b.hidden = !action;
  if (action) { b.textContent = action.label; b.onclick = () => { t.hidden = true; action.run(); }; }
  t.classList.toggle('info', kind === 'info');
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, action ? 9000 : 6000);
}
function report(err) {
  console.warn(err);
  toast(err && err.message ? err.message : err);
}

// Puts one element per item into `box`, in order, keyed by `key`. An item
// whose HTML has not changed keeps its element, so hover, focus and a click
// that is half done all survive an update. `init` runs on new elements only.
function patch(box, items, key, html, init) {
  const old = new Map();
  for (const el of box.children) if (el.dataset.key != null) old.set(el.dataset.key, el);
  const tpl = document.createElement('template');
  const keep = new Set();
  let at = box.firstElementChild;
  for (const it of items) {
    const k = String(key(it));
    const h = html(it);
    let el = old.get(k);
    if (!el || el._html !== h) {
      tpl.innerHTML = h.trim();
      const fresh = tpl.content.firstElementChild;
      fresh.dataset.key = k;
      fresh._html = h;
      if (init) init(fresh, it);
      if (el) {
        if (el === at) at = fresh;
        el.replaceWith(fresh);
      }
      el = fresh;
    }
    keep.add(el);
    if (el === at) at = at.nextElementSibling;
    else box.insertBefore(el, at);
  }
  for (const el of [...box.children]) if (!keep.has(el)) el.remove();
}
// Sets text or markup only when it changed, so nothing redraws for nothing.
function setHTML(el, h) { if (el._html !== h) { el._html = h; el.innerHTML = h; } }
