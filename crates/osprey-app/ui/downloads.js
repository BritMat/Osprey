// The downloads: rows in the side panel, and the full page with filters, a
// speed graph and the details of one download.
//
// The strip in each row is a map of the file, not a plain progress bar: it
// shows which parts are here and where bytes are landing right now. A
// download fetches several parts at once, so they fill in side by side.
'use strict';

const ACTIVE = ['running', 'merging', 'queued', 'paused'];
const STATE_TEXT = { queued: 'Waiting for its turn', running: '', merging: 'Joining the pieces', paused: 'Paused', done: 'Finished', failed: 'Failed', cancelled: 'Cancelled' };
const view = { filter: 'all', sort: 'new', find: '', open: null };

const typeOf = (d) => {
  const ext = (d.name.match(/\.(\w{2,4})$/) || [])[1]?.toLowerCase();
  if (['mp3', 'm4a', 'aac', 'ogg', 'opus', 'flac', 'wav'].includes(ext)) return 'note';
  return d.kind !== 'Direct' || ['mp4', 'mkv', 'webm', 'mov', 'ts', 'm4v', 'avi', 'flv'].includes(ext) ? 'media' : 'file';
};

function eta(s) {
  if (s == null) return '';
  if (s < 60) return `${s} s left`;
  if (s < 3600) return `${Math.round(s / 60)} min left`;
  return `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min left`;
}
const share = (d) => d.total ? Math.min(100, (d.done / d.total) * 100) : 0;

// ---------- the map ----------
// The app sends one digit per cell, 0 for empty to 9 for full. Cells next to
// each other that look the same become one stretch of the gradient, so the
// whole strip is one element and an update is one repaint, no layout.
function mapPaint(d) {
  const cells = d.map || '';
  if (!cells) {
    // From before a restart of an older version, or of unknown size.
    const p = share(d).toFixed(1);
    return `linear-gradient(90deg, var(--c) ${p}%, transparent ${p}%)`;
  }
  const busy = new Set(d.busy || []);
  const look = (i) => busy.has(i) ? 'var(--landing)' : cells[i] === '0' ? 'transparent'
    : cells[i] === '9' ? 'var(--c)' : `color-mix(in srgb, var(--c) ${20 + cells[i] * 7}%, transparent)`;
  const stops = [];
  for (let i = 0; i < cells.length;) {
    const c = look(i);
    let j = i + 1;
    while (j < cells.length && look(j) === c) j++;
    stops.push(`${c} ${(100 * i / cells.length).toFixed(2)}% ${(100 * j / cells.length).toFixed(2)}%`);
    i = j;
  }
  return `linear-gradient(90deg, ${stops.join(', ')})`;
}
const mapHTML = (d, big) => `<div class="map${big ? ' big' : ''} ${d.state}" role="progressbar" aria-label="${esc(d.name)}" aria-valuemin="0" aria-valuemax="100"><i></i></div>`;
function paintMap(row, d) {
  for (const el of row.querySelectorAll('.map')) {
    const paint = mapPaint(d);
    if (el._paint !== paint) { el._paint = paint; el.firstElementChild.style.backgroundImage = paint; }
    el.setAttribute('aria-valuenow', Math.round(share(d)));
  }
}

// ---------- words and buttons ----------
function amount(d) {
  if (d.state === 'done') return bytes(d.size || d.bytes || d.done);
  if (!d.done && !d.total) return '';
  const pct = d.total ? `<b>${Math.floor(share(d))}%</b> ` : '';
  if (d.unit === 'segments') return `${pct}${d.done} of ${count(d.total, 'piece')}${d.bytes ? ', ' + bytes(d.bytes) : ''}`;
  return d.total ? `${pct}${bytes(d.done)} of ${bytes(d.total)}` : `<b>${bytes(d.done)}</b>`;
}
function status(d) {
  if (d.state !== 'running') return STATE_TEXT[d.state];
  if (!d.speed) return d.retries ? '' : 'Connecting';
  return `<b>${bytes(d.speed)}/s</b>${d.eta != null ? ' ' + eta(d.eta) : ''}`;
}
// What to do with a download, the main thing first. A failed one whose link
// ran out is best started from its page again.
const refused = (d) => d.state === 'failed' && /open the page/i.test(d.error || '');
function actionsOf(d) {
  const page = d.site ? [['page', 'open', 'Open the page']] : [];
  switch (d.state) {
    case 'queued': case 'running': return [...(d.url ? [['pause', 'pause', 'Pause']] : []), ['cancel', 'close', 'Cancel']];
    case 'paused': return [['resume', 'play', 'Resume'], ['cancel', 'close', 'Cancel']];
    case 'failed': return refused(d)
      ? [...page, ['resume', 'retry', 'Retry'], ['remove', 'bin', 'Remove']]
      : [...(d.url ? [['resume', 'retry', 'Retry']] : []), ...page, ['remove', 'bin', 'Remove']];
    case 'cancelled': return [...(d.url ? [['resume', 'retry', 'Resume']] : []), ['remove', 'bin', 'Remove']];
    case 'done': return [['open', 'play', 'Play'], ['show', 'folder', 'Show in folder'], ['remove', 'bin', 'Remove from the list']];
    default: return [];
  }
}
const actButton = (d, [act, ic, label], words) => words
  ? `<button class="chip" data-act="${act}" data-id="${d.id}">${icon(ic)}${label}</button>`
  : `<button class="mini" data-act="${act}" data-id="${d.id}" title="${label}" aria-label="${label}: ${esc(d.name)}">${icon(ic)}</button>`;

const STAGES = ['video', 'audio', 'download'];
const noteOf = (d) => d.note && !STAGES.includes(d.note) && !d.note.startsWith('download (') ? d.note : '';

// Each row is built once per state. Progress only repaints the map and
// changes the numbers, so a click on Pause is never lost to an update.
function dlRow(d, page) {
  const note = noteOf(d);
  const acts = actionsOf(d);
  const ended = d.state === 'done' || d.state === 'cancelled';
  const when = d.state === 'done' && d.finished ? new Date(d.finished * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'short' }) : '';
  return `
    <div class="dl ${d.state}${page && view.open === d.id ? ' open' : ''}" ${page ? `tabindex="0" role="group" aria-label="${esc(d.name)}"` : ''}>
      <span class="kind" aria-hidden="true">${icon(typeOf(d))}</span>
      <div class="what">
        <div class="name" title="${esc(d.name)}">${esc(d.name)}</div>
        ${page ? `<div class="from">${esc(d.site || when || 'Saved by the page')}${d.private ? ' · private' : ''}</div>` : ''}
      </div>
      <div class="acts">${acts.map((a) => actButton(d, a, false)).join('')}</div>
      ${ended ? '' : mapHTML(d)}
      <div class="stat"><span class="amount"></span><span class="status"></span></div>
      ${note ? `<div class="dl-note">${esc(note)}</div>` : ''}
      ${d.error ? `<div class="dl-err">${esc(d.error)}</div>` : ''}
      ${page && view.open === d.id ? details(d) : ''}
    </div>`;
}
function details(d) {
  const date = (s) => s ? new Date(s * 1000).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }) : '';
  const facts = [
    ['Saved as', d.path], ['Found on', d.site], ['Added', date(d.added)], ['Finished', date(d.finished)],
    ['Type', { Hls: 'HLS stream', Dash: 'DASH stream' }[d.kind] || 'File'],
  ].filter(([, v]) => v);
  return `<div class="details">
    ${d.state === 'done' || d.state === 'cancelled' ? '' : `${mapHTML(d, true)}
      <p class="legend"><i class="here"></i>Here<i class="landing"></i>Arriving now<i></i>Still to come</p>`}
    <dl>${facts.map(([k, v]) => `<div${k === 'Saved as' ? ' class="long"' : ''}><dt>${k}</dt><dd>${esc(v)}</dd></div>`).join('')}</dl>
    <div class="acts-words">${actionsOf(d).map((a) => actButton(d, a, true)).join('')}</div>
  </div>`;
}
function dlNumbers(el, d) {
  paintMap(el, d);
  setHTML(el.querySelector('.amount'), amount(d));
  setHTML(el.querySelector('.status'), status(d));
}
function fillRows(box) {
  for (const el of box.children) {
    const d = el.classList.contains('dl') && state.downloads.find((x) => String(x.id) === el.dataset.key);
    if (d) dlNumbers(el, d);
  }
}

// ---------- side panel ----------
const fromBefore = () => state.downloads.filter((d) => d.from_before && d.state === 'paused').length;
const beforeNote = () => {
  const n = fromBefore();
  return n ? `<div class="notice"><span>${count(n, 'download was', 'downloads were')} not finished last time.</span><button class="btn" data-all="resume">Resume ${n === 1 ? 'it' : 'them'}</button></div>` : '';
};
function renderPanel() {
  const box = $('dl-list');
  setHTML($('dl-before'), beforeNote());
  if (!state.downloads.length) {
    setHTML(box, '<p class="panel-intro">No downloads yet. Play a video on a page, open Media and pick a quality.</p>');
    return;
  }
  if (box._html) { box.textContent = ''; box._html = ''; }
  // Newest first, with what is still going above what has ended.
  const list = [...state.downloads].reverse();
  const going = list.filter((d) => ACTIVE.includes(d.state));
  const ended = list.filter((d) => !ACTIVE.includes(d.state));
  const items = [];
  const moving = going.some((d) => d.state !== 'paused');
  if (going.length) items.push({ head: 'going', label: 'In progress', all: moving ? ['pause', 'Pause all'] : ['resume', 'Resume all'] }, ...going);
  if (ended.length) items.push({ head: 'ended', label: 'Ended', all: ended.some((d) => d.state !== 'failed') ? ['clear', 'Clear'] : null }, ...ended);
  patch(box, items, (x) => x.head ? 'h-' + x.head : x.id, (x) => x.head
    ? `<div class="dl-head"><h3 class="sub">${x.label}</h3>${x.all ? `<button class="link" data-all="${x.all[0]}">${x.all[1]}</button>` : ''}</div>`
    : dlRow(x, false), (el, x) => { if (!x.head) dlNumbers(el, x); });
  fillRows(box);
}

// ---------- the page ----------
const FILTERS = [
  ['all', 'All', 'down', () => true, 'No downloads yet. Play a video on a page, open Media and pick a quality.'],
  ['going', 'In progress', 'bolt', (d) => ['running', 'queued', 'merging'].includes(d.state), 'Nothing is downloading right now.'],
  ['paused', 'Paused', 'pause', (d) => d.state === 'paused', 'Nothing is paused.'],
  ['done', 'Finished', 'check', (d) => d.state === 'done', 'Nothing has finished yet.'],
  ['failed', 'Failed', 'info', (d) => ['failed', 'cancelled'].includes(d.state), 'Nothing failed.'],
];
const SORTS = {
  // What still goes comes first, as in the side panel.
  new: (a, b) => ACTIVE.includes(b.state) - ACTIVE.includes(a.state) || b.id - a.id,
  name: (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }),
  size: (a, b) => (b.size || (b.unit === 'bytes' && b.total) || 0) - (a.size || (a.unit === 'bytes' && a.total) || 0),
};

function renderPage() {
  if (state.page !== 'downloads') return;
  setHTML($('page-before'), beforeNote());
  patch($('dl-filters'), FILTERS, (f) => f[0], ([key, label, ic, test]) => {
    const n = state.downloads.filter(test).length;
    return `<button data-filter="${key}" class="${view.filter === key ? 'on' : ''}" aria-pressed="${view.filter === key}">${icon(ic)}${label}<b>${n || ''}</b></button>`;
  });
  const [, , , test, empty] = FILTERS.find((f) => f[0] === view.filter);
  const words = view.find.toLowerCase().split(/\s+/).filter(Boolean);
  const hit = (d) => words.every((w) => (d.name + ' ' + d.site).toLowerCase().includes(w));
  const all = state.downloads.filter(test);
  const list = all.filter(hit).sort(SORTS[view.sort]);
  const box = $('dl-rows');
  if (!list.length) {
    setHTML(box, `<p class="nothing">${esc(all.length ? `No download is called "${view.find}".` : empty)}</p>`);
  } else {
    if (box._html) { box.textContent = ''; box._html = ''; }
    patch(box, list, (d) => d.id, (d) => dlRow(d, true), dlNumbers);
    fillRows(box);
  }
  const busy = state.downloads.some((d) => ['running', 'queued'].includes(d.state));
  $('all-pause').disabled = !busy;
  $('all-resume').disabled = !state.downloads.some((d) => d.url && ['paused', 'failed'].includes(d.state));
  $('all-clear').disabled = !state.downloads.some((d) => ['done', 'cancelled'].includes(d.state));
  renderTotals();
}

// The speed of everything together over the last minute. One reading per
// update, so the graph costs nothing while nothing runs.
const MINUTE = 120;
const speeds = [];
function totals() {
  const run = state.downloads.filter((d) => d.state === 'running');
  return {
    speed: run.reduce((n, d) => n + d.speed, 0),
    running: run.length + state.downloads.filter((d) => d.state === 'merging').length,
    waiting: state.downloads.filter((d) => d.state === 'queued').length,
    // They run side by side, so the longest one says when all are done.
    left: Math.max(-1, ...run.map((d) => d.eta ?? -1)),
  };
}
function renderTotals() {
  const t = totals();
  setHTML($('total-speed'), t.running ? `${bytes(t.speed).replace(' ', ' <small>')}/s</small>` : 'Nothing is downloading');
  $('total-speed').classList.toggle('quiet', !t.running);
  const parts = [];
  if (t.running) parts.push(`${t.running} downloading`);
  if (t.waiting) parts.push(`${t.waiting} waiting`);
  if (t.left >= 0) parts.push(eta(t.left));
  $('total-words').textContent = parts.join(', ');
  $('speed-graph').hidden = !t.running && !speeds.some(Boolean);
  drawSpeeds();
}
function drawSpeeds() {
  const c = $('speed-graph');
  if (c.hidden || state.page !== 'downloads') return;
  const w = c.clientWidth, h = c.clientHeight, dpr = devicePixelRatio || 1;
  if (!w) return;
  if (c.width !== Math.round(w * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(h * dpr); }
  const g = c.getContext('2d');
  const css = getComputedStyle(document.documentElement);
  const line = css.getPropertyValue('--teal').trim();
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);
  const top = Math.max(...speeds, 1) * 1.15;
  const x = (i) => w - (speeds.length - 1 - i) * (w / (MINUTE - 1));
  const y = (v) => h - 1 - (v / top) * (h - 4);
  if (speeds.length < 2) return;
  g.beginPath();
  speeds.forEach((v, i) => (i ? g.lineTo(x(i), y(v)) : g.moveTo(x(i), y(v))));
  g.strokeStyle = line; g.lineWidth = 1.5; g.lineJoin = 'round'; g.stroke();
  g.lineTo(w, h); g.lineTo(x(0), h); g.closePath();
  g.globalAlpha = 0.16; g.fillStyle = line; g.fill(); g.globalAlpha = 1;
}

function renderDownloads() {
  if (state.panel === 'downloads') renderPanel();
  renderPage();
  renderToolbar();
}

// ---------- clicks and keys ----------
const DL_COMMANDS = { pause: 'download_pause', resume: 'download_resume', cancel: 'download_cancel', open: 'download_open', show: 'download_show', remove: 'download_remove', page: 'download_page' };
function act(name, id) { invoke(DL_COMMANDS[name], { id }).then(() => { if (name === 'page') togglePage(null); }).catch(report); }
document.addEventListener('click', (e) => {
  const b = e.target.closest('[data-act]');
  if (b) { act(b.dataset.act, Number(b.dataset.id)); return; }
  const all = e.target.closest('[data-all]');
  if (all) invoke('download_all', { action: all.dataset.all }).catch(report);
});
$('open-folder').onclick = () => invoke('download_open_folder').catch(report);
$('page-folder').onclick = $('open-folder').onclick;
$('open-page').onclick = () => togglePage('downloads');
$('dl-filters').addEventListener('click', (e) => {
  const b = e.target.closest('[data-filter]');
  if (b) { view.filter = b.dataset.filter; renderPage(); }
});
$('dl-find').addEventListener('input', (e) => { view.find = e.target.value.trim(); renderPage(); });
$('dl-sort').addEventListener('change', (e) => { view.sort = e.target.value; renderPage(); });

function toggleDetails(id) { view.open = view.open === id ? null : id; renderPage(); }
$('dl-rows').addEventListener('click', (e) => {
  const row = e.target.closest('.dl');
  if (!row || e.target.closest('button, .details')) return;
  toggleDetails(Number(row.dataset.key));
});
// Arrows move along the rows, Enter shows the details, Space pauses or
// resumes, Delete takes one off the list.
$('dl-rows').addEventListener('keydown', (e) => {
  const row = e.target;
  if (!row.classList.contains('dl')) return;
  const d = state.downloads.find((x) => String(x.id) === row.dataset.key);
  const can = (name) => actionsOf(d).some(([a]) => a === name);
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') (e.key === 'ArrowDown' ? row.nextElementSibling : row.previousElementSibling)?.focus();
  else if (e.key === 'Enter') { toggleDetails(d.id); $('dl-rows').querySelector(`[data-key="${d.id}"]`)?.focus(); }
  else if (e.key === ' ') { for (const a of ['pause', 'resume', 'open']) if (can(a)) { act(a, d.id); break; } }
  else if (e.key === 'Delete') act(can('remove') ? 'remove' : 'cancel', d.id);
  else return;
  e.preventDefault();
});

// Says when one is finished or failed, unless the list is on screen anyway.
function tell(before, list) {
  if (state.panel === 'downloads' || state.page === 'downloads') return;
  for (const d of list) {
    const was = before.find((x) => x.id === d.id);
    if (!was || was.state === d.state) continue;
    if (d.state === 'done') toast(`Finished: ${d.name}`, { label: 'Play', run: () => act('open', d.id) }, 'info');
    if (d.state === 'failed') toast(`Failed: ${d.name}`, { label: 'Show', run: () => showDownload(d.id) });
  }
}

listen('downloads', (list) => {
  const before = state.downloads.length;
  tell(state.downloads, list);
  state.downloads = list;
  if (!list.some((d) => d.state === 'running')) { speeds.push(0); if (speeds.length > MINUTE) speeds.shift(); }
  renderDownloads();
  // A new download opens the list only when nothing else is open. With the
  // Media panel open, the toast and the ring on the button say it instead.
  if (list.length > before && !state.panel && !state.page) togglePanel('downloads');
});
// Between changes of the list only the numbers of running downloads come.
listen('download-numbers', (list) => {
  if (!speeds.length || !speeds.some(Boolean)) speeds.splice(0, speeds.length, 0);
  for (const n of list) Object.assign(state.downloads.find((d) => d.id === n.id) || {}, n);
  speeds.push(totals().speed);
  if (speeds.length > MINUTE) speeds.shift();
  renderDownloads();
});
window.addEventListener('resize', drawSpeeds);
