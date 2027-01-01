// The quick bar: one box for addresses, searches, open tabs, downloads and
// everything the app can do. It is the address bar itself. Typing there or
// Ctrl+K opens the list under it.
//
// Nothing typed here leaves the computer until Enter is pressed. There are
// no search suggestions.
'use strict';

// The page is a native view that covers the interface, so the list cannot
// float over it. The page moves down by this much instead, once, however
// long the list is. The number is the same as #quick in app.css.
const QUICK_HEIGHT = 262;
const QUICK_ROWS = 6;
const quick = { open: false, find: false, items: [], at: 0 };

const go = (cmd, args) => () => invoke(cmd, args).catch(report);
const section = (name) => () => { togglePage('settings', true); showSection(name); };
const route = (mode) => () => invoke('net_set', { mode }).then(renderNet).catch(report);

// What the app can do. `also` holds other words people may type for it.
function actions() {
  const t = activeTab();
  const d = state.downloads;
  const net = state.net || {};
  const list = [
    ['New tab', 'plus', go('tab_new', { url: null, private: false }), 'open', 'Ctrl+T'],
    ['New private tab', 'mask', go('tab_new', { url: null, private: true }), 'incognito', 'Ctrl+Shift+N'],
    ['Media on this page', 'media', () => openPanel('media'), 'video audio find'],
    ['Downloads', 'down', () => togglePage('downloads', true), 'list files'],
    ['Open the download folder', 'folder', go('download_open_folder'), 'files explorer'],
  ];
  if (t) list.push(['Text only view of this page', 'text', go('tab_text_mode', { id: t.id, on: !t.text_mode }), 'reader read']);
  if (d.some((x) => ['running', 'queued'].includes(x.state))) list.push(['Pause all downloads', 'pause', go('download_all', { action: 'pause' }), 'stop hold']);
  if (d.some((x) => x.url && ['paused', 'failed'].includes(x.state))) list.push(['Resume all downloads', 'play', go('download_all', { action: 'resume' }), 'start continue']);
  const routes = [['direct', 'Direct', { mode: 'direct' }, 'normal'], ['secure_dns', 'Secure DNS', { mode: 'secure_dns', provider: 'cloudflare' }, 'cloudflare doh'], ['warp', 'Cloudflare WARP', { mode: 'warp' }, 'vpn'], ['tor', 'Tor', { mode: 'tor' }, 'onion anonymous']];
  for (const [key, label, mode, also] of routes) {
    if (net.key !== key) list.push([`Use the ${label} route`, 'shield', route(mode), 'network ' + also]);
  }
  list.push([net.block_ads ? 'Stop blocking ads and trackers' : 'Block ads and trackers', 'filter', () => setAds(!net.block_ads), 'adblock']);
  for (const [name, label] of [['sea', 'Sea'], ['ember', 'Ember'], ['aurora', 'Aurora'], ['slate', 'Slate']]) {
    if (state.settings && state.settings.theme !== name) list.push([`${label} theme`, 'palette', () => change({ theme: name }), 'colour color look']);
  }
  for (const [name, label, also] of [['downloads', 'Download settings', 'folder speed limit'], ['performance', 'Performance settings', 'memory sleep cache'], ['privacy', 'Privacy and network settings', 'dns vpn proxy search engine'], ['filters', 'Ad and content filters', 'lists rules'], ['scripts', 'Scripts and extensions', 'userscript bypass'], ['about', 'About BM Osprey', 'version licence yt-dlp']]) {
    list.push([label, 'gear', section(name), 'options ' + also]);
  }
  list.push(['User scripts on this page', 'script', () => openPanel('scripts'), 'tampermonkey']);
  return list.map(([label, ic, run, also, keys]) => ({ label, icon: ic, run, also, keys, kind: 'action' }));
}

// How well `words` fit: every word has to start a word of the text, and the
// start of the name counts most. 0 means no fit.
function fit(words, name, also = '') {
  const n = name.toLowerCase(), all = `${n} ${also.toLowerCase()}`;
  let score = 0;
  for (const w of words) {
    const at = all.search(new RegExp(`(^|[^a-z0-9])${w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`));
    if (at < 0) return 0;
    score += at === 0 ? 4 : at < n.length ? 2 : 1;
  }
  return score / words.length;
}

const looksLikeAddress = (s) => /^[a-z][a-z0-9+.-]*:\/\//i.test(s) || /^(about|data|file):/i.test(s)
  || (!/\s/.test(s) && (/\.[a-z]{2,}([/:?#]|$)/i.test(s) || /^localhost([:/]|$)/i.test(s)));

function quickItems(text) {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const typed = text && {
    label: looksLikeAddress(text) ? `Go to ${text}` : `Search ${engineName()} for "${text}"`,
    icon: looksLikeAddress(text) ? 'open' : 'search', kind: 'typed', run: () => navigate(text),
  };
  if (!words.length) return actions().slice(0, QUICK_ROWS);
  const scored = [];
  const add = (item, score) => { if (score) scored.push([score, item]); };
  for (const t of state.tabs) {
    if (t.id === state.active) continue;
    const name = t.title || t.url;
    add({ label: name, from: hostOf(t.url), icon: t.private ? 'mask' : 'tab', kind: 'tab', hint: 'Open tab', run: go('tab_activate', { id: t.id }) }, fit(words, name, hostOf(t.url).replace(/^www\./, '')) * 1.2);
  }
  for (const a of actions()) add(a, fit(words, a.label, a.also));
  for (const d of [...state.downloads].reverse()) {
    add({ label: d.name, from: d.site, icon: 'down', kind: 'download', hint: 'Download', run: () => showDownload(d.id) }, fit(words, d.name, d.site) * 0.9);
  }
  const best = scored.sort((a, b) => b[0] - a[0]).slice(0, QUICK_ROWS - 1).map(([, i]) => i);
  // Typed in the address bar, Enter does what it always did. After Ctrl+K
  // the best match comes first.
  return quick.find && best.length ? [...best, typed] : [typed, ...best];
}
const engineName = () => {
  const n = state.net;
  return n && n.search !== 'custom' ? (n.engines.find((e) => e.id === n.search) || {}).name || 'the web' : 'the web';
};
function showDownload(id) {
  view.filter = 'all'; view.find = ''; $('dl-find').value = ''; view.open = id;
  togglePage('downloads', true);
  $('dl-rows').querySelector(`[data-key="${id}"]`)?.focus();
}

function renderQuick() {
  quick.items = quickItems($('address').value.trim());
  quick.at = Math.min(quick.at, quick.items.length - 1);
  $('quick-list').innerHTML = quick.items.map((x, i) => `
    <li role="option" id="quick-${i}" aria-selected="${i === quick.at}" data-quick="${i}">
      ${icon(x.icon)}<span class="label">${esc(x.label)}</span>${x.from ? `<span class="from">${esc(x.from)}</span>` : ''}
      ${x.keys ? `<kbd>${x.keys}</kbd>` : x.hint ? `<span class="hint">${x.hint}</span>` : ''}
    </li>`).join('');
  $('address').setAttribute('aria-activedescendant', `quick-${quick.at}`);
}
function moveQuick(by) {
  quick.at = (quick.at + by + quick.items.length) % quick.items.length;
  for (const li of $('quick-list').children) li.setAttribute('aria-selected', Number(li.dataset.quick) === quick.at);
  $('address').setAttribute('aria-activedescendant', `quick-${quick.at}`);
}

// Opens and closes without motion: it is a keyboard thing, used all day.
function openQuick(find) {
  quick.find = find;
  quick.at = 0;
  const input = $('address');
  if (find) { input.value = ''; input.placeholder = 'Find a tab, a download or an action'; input.focus(); }
  if (!quick.open) {
    quick.open = true;
    $('quick').hidden = false;
    input.setAttribute('aria-expanded', 'true');
    placeQuick();
    invoke('layout', { panelOpen: !!state.panel, drop: QUICK_HEIGHT }).catch(report);
  }
  renderQuick();
}
function closeQuick() {
  if (!quick.open) return;
  quick.open = false;
  $('quick').hidden = true;
  const input = $('address');
  input.placeholder = 'Search or type a web address';
  input.setAttribute('aria-expanded', 'false');
  input.removeAttribute('aria-activedescendant');
  invoke('layout', { panelOpen: !!state.panel, drop: 0 }).catch(report);
}
// The rows line up with the address bar they belong to.
function placeQuick() {
  const box = $('address-form').getBoundingClientRect();
  $('quick-list').style.marginLeft = `${box.left}px`;
  $('quick-list').style.width = `${box.width}px`;
}
function runQuick(i) {
  const item = quick.items[i];
  if (!item) return;
  $('address').blur();
  item.run();
}

function navigate(input) {
  const t = activeTab();
  if (state.page) togglePage(null);
  if (t) invoke('tab_navigate', { id: t.id, input }).catch(report);
  else invoke('tab_new', { url: input, private: false }).catch(report);
}

$('address-form').addEventListener('submit', (e) => {
  e.preventDefault();
  if (quick.open) return runQuick(quick.at);
  const input = $('address').value.trim();
  if (!input) return;
  $('address').blur();
  navigate(input);
});
$('address').addEventListener('focus', (e) => e.target.select());
$('address').addEventListener('input', () => { quick.at = 0; if (quick.open) renderQuick(); else openQuick(false); });
$('address').addEventListener('blur', () => { closeQuick(); renderAddress(); });
$('address').addEventListener('keydown', (e) => {
  if (e.key === 'Escape') { e.stopPropagation(); e.target.value = activeTab()?.url || ''; e.target.blur(); }
  else if (quick.open && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) { e.preventDefault(); moveQuick(e.key === 'ArrowDown' ? 1 : -1); }
  else if (!quick.open && e.key === 'ArrowDown') { e.preventDefault(); openQuick(true); }
});
// A press on a row must not take the focus first, that would close the list.
$('quick').addEventListener('mousedown', (e) => {
  e.preventDefault();
  const li = e.target.closest('[data-quick]');
  if (li) runQuick(Number(li.dataset.quick)); else $('address').blur();
});
window.addEventListener('resize', () => { if (quick.open) placeQuick(); });

// ---------- the address when nobody is typing ----------
// The site's real name stands out, so a look-alike such as
// "bank.example.evil.test" is easy to see. Plain http says so.
function renderAddress() {
  const input = $('address');
  const t = activeTab();
  if (document.activeElement !== input) input.value = t ? t.url : '';
  let html = '';
  try {
    const u = new URL(t.url);
    if (/^https?:$/.test(u.protocol)) {
      const open = u.protocol === 'http:' && !/^(localhost|127\.|\[::1\])/.test(u.host);
      const rest = t.url.slice(t.url.indexOf(u.host) + u.host.length);
      html = `${open ? '<em>Not secure</em>' : ''}<b>${esc(u.host)}</b><span>${esc(rest === '/' ? '' : rest)}</span>`;
    }
  } catch { /* a new tab has no address */ }
  setHTML($('address-view'), html);
  $('address-form').classList.toggle('dressed', !!html);
}
listen('quick', () => openQuick(true));
