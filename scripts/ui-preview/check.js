// Checks the real BM Osprey interface in a browser, with the fake app from
// mock.js. No build needed. Needs Node and Playwright with Chromium:
//
//   npm i -g playwright axe-core && npx playwright install chromium
//   node scripts/ui-preview/check.js OUT_FOLDER
//
// Writes screenshots and report.json to OUT_FOLDER and prints PASS or FAIL
// for each check.
'use strict';
const path = require('path');
const fs = require('fs');
const { chromium } = require('playwright');
// The accessibility scanner. Without it that check fails and says so.
let axe = '';
try { axe = fs.readFileSync(require.resolve('axe-core/axe.min.js'), 'utf8'); } catch { /* not installed */ }

const root = path.resolve(__dirname, '..', '..');
// OSPREY_UI points at another ui folder, for comparing with an older copy.
const ui = 'file://' + path.join(process.env.OSPREY_UI || path.join(root, 'crates', 'osprey-app', 'ui'), 'index.html');
const mock = fs.readFileSync(path.join(__dirname, 'mock.js'), 'utf8');
const out = path.resolve(process.argv[2] || 'ui-check');
fs.mkdirSync(out, { recursive: true });

const results = [];
const check = (name, ok, detail) => { results.push({ name, ok: !!ok, detail }); console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? '  ' + JSON.stringify(detail) : ''}`); };

async function open(browser, size, opts = {}) {
  const page = await browser.newPage({ viewport: size, reducedMotion: opts.reducedMotion || 'no-preference' });
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  await page.addInitScript(mock);
  await page.goto(ui + (opts.query || ''));
  await page.waitForTimeout(150);
  return { page, errors };
}
const calls = (page, cmd) => page.evaluate((c) => window.__osprey.calls.filter((x) => x.cmd === c).length, cmd);

// WCAG contrast of two "#rrggbb" or "rgb()" colours.
function lum(c) {
  const v = c.match(/\d+(\.\d+)?/g).slice(0, 3).map(Number).map((x) => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
}
const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const hex = (h) => `rgb(${parseInt(h.slice(1, 3), 16)},${parseInt(h.slice(3, 5), 16)},${parseInt(h.slice(5, 7), 16)})`;
const mix = (top, a, under) => { const t = top.map((x, i) => Math.round(x * a + under[i] * (1 - a))); return `rgb(${t.join(',')})`; };

(async () => {
  const browser = await chromium.launch();

  // ---- screenshots ----
  for (const [w, h] of [[1280, 800], [1920, 1080], [1024, 700]]) {
    const { page } = await open(browser, { width: w, height: h });
    await page.click('#media-btn');
    await page.evaluate(() => window.__osprey.showMedia());
    await page.waitForTimeout(250);
    await page.screenshot({ path: path.join(out, `media-${w}x${h}.png`) });
    // Nothing spills off the side.
    const spill = await page.evaluate(() => [...document.querySelectorAll('#panel *')].filter((e) => { const r = e.getBoundingClientRect(); return r.width && r.right > innerWidth + 1; }).length);
    check(`nothing spills off the side at ${w}x${h}`, spill === 0, { spill });
    await page.close();
  }
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    await page.click('#dl-btn');
    await page.waitForTimeout(200);
    await page.screenshot({ path: path.join(out, 'downloads.png') });
    await page.click('#route-pill');
    await page.waitForTimeout(200);
    await page.screenshot({ path: path.join(out, 'network.png') });
    await page.click('#settings-btn');
    await page.waitForTimeout(200);
    await page.screenshot({ path: path.join(out, 'settings.png') });
    await page.evaluate(() => { document.documentElement.dataset.theme = 'ember'; });
    await page.click('#settings-nav [data-sec="appearance"]');
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(out, 'settings-ember.png') });
    await page.click('#settings-nav [data-sec="about"]');
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(out, 'settings-about.png') });
    const outside = await page.$$eval('#outside-list .opt strong', (n) => n.map((x) => x.textContent));
    check('About lists every address the app contacts by itself', outside.length === 3 && outside[0] === 'github.com', outside);
    await page.close();
  }

  // ---- yt-dlp and Deno: asked first, progress shown ----
  {
    const plain = await open(browser, { width: 1280, height: 800 });
    await plain.page.click('#media-btn');
    await plain.page.waitForTimeout(150);
    check('no tools notice once the tools are in', await plain.page.locator('#tools-note').isHidden());
    await plain.page.close();

    const { page, errors } = await open(browser, { width: 1280, height: 800 }, { query: '?tools=ask' });
    await page.click('#media-btn');
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(out, 'media-tools-ask.png') });
    const asked = await page.locator('#tools-note [data-tools]').count();
    await page.click('#tools-note [data-tools="yes"]');
    await page.waitForTimeout(100);
    const answer = await page.evaluate(() => window.__osprey.calls.filter((c) => c.cmd === 'tools_choose').map((c) => c.args.yes));
    check('the Media panel asks before getting the tools, and Get them says yes', asked === 2 && answer.join() === 'true' && await page.locator('#tools-note').isHidden(), { asked, answer });
    await page.close();

    const f = await open(browser, { width: 1280, height: 800 }, { query: '?tools=fetching' });
    await f.page.click('#media-btn');
    await f.page.waitForTimeout(150);
    await f.page.screenshot({ path: path.join(out, 'media-tools-fetching.png') });
    const text = await f.page.locator('#tools-note strong').textContent();
    check('a tools download shows its progress', text === 'Getting yt-dlp: 12 of 34 MB' && errors.length === 0, { text, errors });
    await f.page.close();
  }

  // ---- privacy signal and search engine ----
  {
    const { page, errors } = await open(browser, { width: 1280, height: 800 });
    await page.click('#route-pill');
    await page.waitForTimeout(150);
    const gpcOn = await page.locator('#gpc').isChecked();
    await page.locator('#gpc').click();
    await page.waitForTimeout(80);
    const sentGpc = await page.evaluate(() => window.__osprey.calls.filter((c) => c.cmd === 'prefs_set').map((c) => c.args.prefs.gpc));
    check('the privacy signal is on by default and its switch is sent', gpcOn && sentGpc.join() === 'false', { gpcOn, sentGpc });

    const engines = await page.$$eval('#search-engine option', (o) => o.map((x) => x.value));
    await page.selectOption('#search-engine', 'startpage');
    await page.waitForTimeout(80);
    await page.selectOption('#search-engine', 'custom');
    await page.waitForTimeout(80);
    const boxShown = await page.locator('#search-own').isVisible();
    await page.fill('#search-custom', 'https://search.example/?q=');
    await page.click('#search-custom-go');
    await page.waitForTimeout(80);
    const refusal = await page.locator('#search-custom-note').textContent();
    await page.fill('#search-custom', 'https://search.example/?q=%s');
    await page.press('#search-custom', 'Enter');
    await page.waitForTimeout(80);
    await page.locator('#search-own').scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(out, 'network-search.png') });
    const net = await page.evaluate(() => window.__osprey.net);
    check('the search engine can be picked, and an own address is checked before it is kept',
      engines.join() === 'duckduckgo,startpage,brave,mojeek,custom' && boxShown && /%s/.test(refusal) &&
      net.search === 'custom' && net.search_custom === 'https://search.example/?q=%s' &&
      await page.locator('#search-engine').inputValue() === 'custom' && errors.length === 0,
      { engines, boxShown, refusal, search: net.search, custom: net.search_custom, errors });

    await page.selectOption('#dns-provider', 'own');
    await page.waitForTimeout(80);
    const ownShown = await page.locator('#dns-own').isVisible();
    await page.fill('#dns-own', 'http://dns.example.com/dns-query');
    await page.press('#dns-own', 'Enter');
    await page.waitForTimeout(80);
    const dnsRefusal = await page.locator('#net-status').textContent();
    await page.fill('#dns-own', 'https://dns.example.com/dns-query');
    await page.press('#dns-own', 'Enter');
    await page.waitForTimeout(80);
    const mode = await page.evaluate(() => window.__osprey.net.mode);
    await page.locator('#dns-own').scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(out, 'network-own-dns.png') });
    check('a DNS server of your own can be typed, and http is refused',
      ownShown && /https/.test(dnsRefusal) && mode.provider === 'https://dns.example.com/dns-query' && errors.length === 0,
      { ownShown, dnsRefusal, mode, errors });
    await page.close();
  }

  // ---- the downloads page ----
  {
    const { page, errors } = await open(browser, { width: 1280, height: 800 });
    const names = () => page.$$eval('#dl-rows .dl .name', (n) => n.map((x) => x.textContent.split(' ')[0]));
    const last = (cmd) => page.evaluate((c) => window.__osprey.calls.filter((x) => x.cmd === c).at(-1)?.args, cmd);
    await page.click('#dl-btn');
    await page.click('#open-page');
    await page.waitForTimeout(80);
    const covered = await last('layout');
    const order = await names();
    check('the downloads page opens over the web page, what still goes first', covered.covered === true && order.join() === 'Perfect,Big,Jade,Ocean,Against,Raised', { covered, order });
    await page.screenshot({ path: path.join(out, 'downloads-page.png') });

    const counts = await page.$$eval('#dl-filters button', (b) => b.map((x) => x.textContent));
    await page.click('[data-filter="done"]');
    const done = await names();
    await page.click('[data-filter="all"]');
    await page.fill('#dl-find', 'raised 720');
    const found = await names();
    await page.fill('#dl-find', 'no such thing');
    const none = await page.textContent('#dl-rows');
    await page.fill('#dl-find', '');
    check('filters count and show, and finding narrows the list', counts.join() === 'All6,In progress2,Paused1,Finished2,Failed1' && done.join() === 'Ocean,Raised' && found.join() === 'Raised' && /no such thing/.test(none), { counts, done, found, none });

    // The map says where the bytes are, not only how many: eight parts that
    // fill side by side leave at least eight stretches.
    const map = await page.$eval('#dl-rows .dl[data-key="4"] .map i', (m) => m.style.backgroundImage);
    check('the map shows the parts of a file and where bytes land', (map.match(/landing/g) || []).length === 8 && (map.match(/var\(--c\)/g) || []).length >= 8, { stops: (map.match(/%/g) || []).length });

    // Keyboard: rows can be walked, opened, paused and removed.
    await page.focus('#dl-rows .dl[data-key="5"]');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    const opened = await page.locator('#dl-rows .dl[data-key="4"] .details').isVisible();
    await page.keyboard.press('Space');
    await page.waitForTimeout(80);
    const paused = await last('download_pause');
    check('a row opens with Enter and pauses with Space', opened && paused?.id === 4, { opened, paused });
    await page.screenshot({ path: path.join(out, 'downloads-details.png') });

    const notice = await page.textContent('#page-before');
    await page.click('#page-before [data-all="resume"]');
    await page.waitForTimeout(80);
    const resumed = await last('download_all');
    const gone = await page.textContent('#page-before');
    check('downloads from last time are offered once', /1 download was not finished last time/.test(notice) && resumed.action === 'resume' && gone === '', { notice, resumed });

    await page.click('#all-clear');
    await page.waitForTimeout(80);
    const left = await names();
    check('Clear finished keeps the failed one', left.includes('Against') && !left.includes('Raised'), { left });
    const spill = await page.evaluate(() => [...document.querySelectorAll('#downloads *')].filter((e) => { const r = e.getBoundingClientRect(); return r.width && r.right > innerWidth + 1; }).length);
    check('the downloads page keeps inside the window, without errors', spill === 0 && errors.length === 0, { spill, errors });
    await page.keyboard.press('Escape');
    const back = await last('layout');
    check('Escape goes back to the web page', back.covered === false && await page.locator('#downloads').isHidden());
    await page.close();
  }

  // ---- the quick bar ----
  {
    const { page, errors } = await open(browser, { width: 1280, height: 800 });
    const rows = () => page.$$eval('#quick-list .label', (n) => n.map((x) => x.textContent));
    const last = (cmd) => page.evaluate((c) => window.__osprey.calls.filter((x) => x.cmd === c).at(-1)?.args, cmd);
    await page.keyboard.press('Control+k');
    await page.waitForTimeout(50);
    const drop = await last('layout');
    const all = await rows();
    const list = await page.locator('#quick').boundingBox();
    check('Ctrl+K opens the list and moves the page out of its way', drop.drop === Math.round(list.height) && all.length === 6, { drop, height: list.height, all });
    await page.keyboard.type('demons');
    const tabs = await rows();
    await page.screenshot({ path: path.join(out, 'quick.png') });
    await page.keyboard.press('Enter');
    await page.waitForTimeout(50);
    const to = await last('tab_activate');
    const shut = await last('layout');
    check('it finds an open tab and goes there', /Raised by Demons Episode 17/.test(tabs[0]) && to?.id === 2 && shut.drop === 0 && await page.locator('#quick').isHidden(), { tabs, to, shut });

    await page.keyboard.press('Control+k');
    await page.keyboard.type('pause');
    await page.keyboard.press('Enter');
    await page.waitForTimeout(50);
    check('it runs an action', (await last('download_all'))?.action === 'pause');

    // Typed into the address bar, Enter does what it always did.
    await page.click('#address');
    await page.keyboard.type('demons');
    const typed = await rows();
    await page.keyboard.press('Enter');
    await page.waitForTimeout(50);
    const nav = await last('tab_navigate');
    check('typing in the address bar still searches first', /^Search DuckDuckGo for "demons"/.test(typed[0]) && nav?.input === 'demons', { typed, nav });

    // The list is a real listbox for a screen reader.
    await page.keyboard.press('Control+k');
    await page.keyboard.press('ArrowDown');
    const aria = await page.evaluate(() => { const a = document.getElementById('address'); const li = document.getElementById(a.getAttribute('aria-activedescendant')); return { expanded: a.getAttribute('aria-expanded'), on: li?.getAttribute('aria-selected'), at: li?.id }; });
    await page.keyboard.press('Escape');
    check('the list says which row is picked', aria.expanded === 'true' && aria.on === 'true' && aria.at === 'quick-1', aria);
    check('no script errors in the quick bar', errors.length === 0, errors);
    await page.close();
  }

  // ---- the address when nobody types ----
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    const shown = () => page.evaluate(() => { const v = document.getElementById('address-view'); return { site: v.querySelector('b')?.textContent, warn: v.querySelector('em')?.textContent || '', hidden: getComputedStyle(v).display === 'none' }; });
    const first = await shown();
    await page.evaluate(() => { const t = window.__osprey.tabs[0]; t.url = 'http://bank.example.evil.test/login'; window.__osprey.emit('tabs', { tabs: window.__osprey.tabs, active: 1 }); });
    await page.waitForTimeout(50);
    const plain = await shown();
    await page.click('#address');
    const typing = await shown();
    check('the site stands out, plain http is marked, and typing shows the whole address', first.site === 'anime4i.com' && first.warn === '' && plain.site === 'bank.example.evil.test' && plain.warn === 'Not secure' && typing.hidden && await page.inputValue('#address') === 'http://bank.example.evil.test/login', { first, plain });
    await page.close();
  }

  // ---- the new tab page ----
  for (const theme of ['sea', 'ember', 'aurora', 'slate', 'private']) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 714 } });
    await page.goto(ui.replace('index.html', 'newtab.html') + '#theme=' + theme + '&se=' + encodeURIComponent('https://www.startpage.com/sp/search?query=%s') + '&name=Startpage');
    await page.waitForTimeout(100);
    await page.screenshot({ path: path.join(out, `newtab-${theme}.png`) });
    const v = await page.evaluate(() => ({ hint: document.getElementById('q').placeholder, focus: document.activeElement.id, moving: document.getAnimations().length, scroll: document.documentElement.scrollHeight > innerHeight, fixed: [...document.querySelectorAll('*')].filter((e) => getComputedStyle(e).position === 'fixed').length }));
    check(`the new tab page is ready and still (${theme})`, /^Search with Startpage/.test(v.hint) && v.focus === 'q' && v.moving === 0 && !v.scroll && v.fixed === 0, v);
    await page.close();
  }

  // The quick bar makes the page short, which lifts the horizon.
  {
    const page = await browser.newPage();
    const touching = [];
    for (const [width, height] of [[1280, 734], [1280, 470], [1920, 700], [1920, 600], [1000, 420], [3440, 1300]]) {
      await page.setViewportSize({ width, height });
      await page.goto(ui.replace('index.html', 'newtab.html') + '#theme=private');
      const v = await page.evaluate(() => ({ words: document.querySelector('.if-private').getBoundingClientRect().bottom, sun: document.querySelector('.scene path').getBoundingClientRect().top }));
      if (!(v.words > 0 && v.words < v.sun)) touching.push({ width, height, ...v });
      if (height === 470) await page.screenshot({ path: path.join(out, 'newtab-short.png') });
    }
    check('the words on the new tab page stay above the sun at every size', touching.length === 0, touching);
    await page.close();
  }

  // ---- accessibility, on every screen in every theme ----
  {
    const screens = {
      'side panel': (p) => p.click('#dl-btn'),
      downloads: async (p) => { await p.click('#dl-btn'); await p.click('#open-page'); await p.click('#dl-rows .dl[data-key="4"] .name'); },
      media: async (p) => { await p.click('#media-btn'); await p.evaluate(() => window.__osprey.showMedia()); },
      scripts: (p) => p.click('#scripts-btn'),
      network: (p) => p.click('#route-pill'),
      settings: (p) => p.click('#settings-btn'),
      about: async (p) => { await p.click('#settings-btn'); await p.click('#settings-nav [data-sec="about"]'); },
      'quick bar': (p) => p.keyboard.press('Control+k'),
      'new tab': (p, theme) => p.goto(ui.replace('index.html', 'newtab.html') + '#theme=' + theme),
    };
    const found = [];
    for (const theme of ['sea', 'ember', 'aurora', 'slate']) for (const [name, go] of Object.entries(screens)) {
      const { page } = await open(browser, { width: 1280, height: 800 });
      await page.evaluate((t) => { if (t !== 'sea') document.documentElement.dataset.theme = t; }, theme);
      await go(page, theme);
      await page.waitForTimeout(200);
      await page.evaluate(axe || 'window.axe = null');
      const bad = await page.evaluate(() => window.axe ? axe.run(document).then((r) => r.violations.flatMap((v) => v.nodes.map((n) => `${v.id} ${n.target.join(' ')}`))) : ['axe-core is not installed']);
      found.push(...bad.map((b) => `${name}, ${theme}: ${b}`));
      await page.close();
    }
    check('the accessibility scanner finds nothing on any screen', found.length === 0, found.slice(0, 5));
  }

  // ---- a click across an update still counts ----
  {
    const { page, errors } = await open(browser, { width: 1280, height: 800 });
    await page.click('#dl-btn');
    await page.evaluate(() => window.__osprey.tick());
    await page.waitForTimeout(300);
    const btn = page.locator('[data-act="pause"]').first();
    const box = await btn.boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(700); // the app sends an update in between
    await page.mouse.up();
    await page.waitForTimeout(100);
    check('Pause clicked across a progress update still pauses', (await calls(page, 'download_pause')) === 1);

    // Work done per update with the downloads panel open.
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Performance.enable');
    await page.evaluate(() => { const d = window.__osprey.downloads.find((x) => x.id === 4); d.state = 'running'; window.__osprey.tick(); });
    const m0 = Object.fromEntries((await cdp.send('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
    // Counts download rows built again. Numbers changing inside a row do not count.
    const nodes0 = await page.evaluate(() => { window.__swaps = 0; new MutationObserver((r) => { for (const x of r) for (const n of x.addedNodes) if (n.classList && n.classList.contains('dl')) window.__swaps++; }).observe(document.getElementById('dl-list'), { childList: true, subtree: true }); return 0; });
    await page.waitForTimeout(5000);
    const m1 = Object.fromEntries((await cdp.send('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
    const swaps = await page.evaluate(() => window.__swaps);
    const ms = (k) => Math.round((m1[k] - m0[k]) * 1000);
    const per = { rows_rebuilt: swaps + nodes0, layouts: m1.LayoutCount - m0.LayoutCount, layout_ms: ms('LayoutDuration'), style_ms: ms('RecalcStyleDuration'), script_ms: ms('ScriptDuration'), busy_ms: ms('TaskDuration') };
    check('downloads update without rebuilding the rows (5 s of updates)', per.rows_rebuilt === 0, per);
    await page.evaluate(() => window.__osprey.tick(false));
    check('no script errors', errors.length === 0, errors.slice(0, 3));
    await page.close();
  }

  // ---- a quality cannot be sent twice ----
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    await page.click('#media-btn');
    await page.evaluate(() => window.__osprey.showMedia());
    await page.waitForTimeout(150);
    const same = '#media-groups button[data-url][data-format="hls-1080"]';
    await page.locator(same).click();
    await page.waitForTimeout(150);
    await page.evaluate(() => window.__osprey.showMedia()); // the page reports again
    await page.waitForTimeout(150);
    await page.locator(same).click({ force: true, timeout: 2000 }).catch(() => {});
    await page.waitForTimeout(150);
    check('a download button stays used after the panel updates', (await calls(page, 'media_download')) === 1, { sent: await calls(page, 'media_download') });
    const panel = await page.evaluate(() => [...document.querySelectorAll('.panel-nav button')].find((b) => b.classList.contains('on'))?.dataset.panel);
    check('Media panel stays open after a download starts', panel === 'media', { panel });
    const few = await page.locator('#media-groups .card').first().locator('.row').count();
    await page.click('[data-more]');
    await page.evaluate(() => window.__osprey.showMedia());
    await page.waitForTimeout(100);
    const every = await page.locator('#media-groups .card').first().locator('.row').count();
    check('a video shows its best qualities, and all of them when asked', few === 3 && every === 7, { few, every });
    await page.close();
  }

  // ---- DASH rows and the count ----
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    await page.click('#media-btn');
    await page.evaluate(() => window.__osprey.showMedia());
    await page.waitForTimeout(150);
    const row = '#media-groups button[data-url="https://vd.okcdn.ru/manifest.mpd"][data-format="v4"][data-height="480"]';
    await page.locator(row).click();
    await page.waitForTimeout(100);
    const sent = await page.evaluate(() => window.__osprey.calls.filter((x) => x.cmd === 'media_download').map((x) => x.args));
    check('a DASH quality row sends its track', sent.length === 1 && sent[0].format === 'v4' && sent[0].height === 480, { sent });
    const intro = await page.textContent('#media-intro');
    const listed = await page.evaluate(() => document.querySelectorAll('#media-groups .card:not(.checking)').length);
    const said = Number((intro.match(/^(\d+) found/) || [])[1]);
    check('the count matches the cards, Unidentified included', said === listed && /1 under Unidentified/.test(intro), { intro, listed });
    await page.close();
  }

  // ---- a saved route that could not be read ----
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    await page.evaluate(() => {
      const why = 'The saved connection could not be read, so nothing is sent. Pick one here to carry on.';
      window.__osprey.emit('net', Object.assign(window.__osprey.net, { key: 'closed', label: 'No connection', mode: { mode: 'closed' }, route: 'closed, nothing is sent', ok: false, problem: why }));
    });
    await page.click('#route-pill');
    await page.waitForTimeout(150);
    const said = (await page.textContent('#net-status')).replace(/\s+/g, ' ').trim();
    const picked = await page.locator('.mode.on').count();
    await page.screenshot({ path: path.join(out, 'closed.png') });
    check('a closed connection says so, and no route looks picked', /^No connection closed, nothing is sent The saved connection/.test(said) && picked === 0, { said, picked });
    await page.close();
  }

  // ---- idle means idle ----
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    await page.evaluate(() => { for (const d of window.__osprey.downloads) if (d.state === 'running') d.state = 'paused'; window.__osprey.emit('downloads', window.__osprey.downloads); window.__osprey.emit('tabs', { tabs: window.__osprey.tabs.map((t) => ({ ...t, loading: false })), active: 1 }); });
    await page.waitForTimeout(400);
    const running = await page.evaluate(() => document.getAnimations().filter((a) => a.playState === 'running').map((a) => a.animationName || a.constructor.name));
    check('no animation runs while nothing is happening', running.length === 0, { running });
    await page.close();
  }

  // ---- keyboard and names ----
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    const unnamed = await page.evaluate(() => [...document.querySelectorAll('button, [role=tab], input, select, textarea')].filter((el) => {
      if (el.closest('[hidden]') || el.type === 'file' || el.type === 'radio') return false;
      const name = (el.getAttribute('aria-label') || el.getAttribute('title') || el.textContent || '').trim();
      const label = el.id && document.querySelector(`label[for="${el.id}"]`);
      return !name && !label && !el.closest('label') && !el.placeholder;
    }).map((el) => el.id || el.className));
    check('every control has a name', unnamed.length === 0, unnamed.slice(0, 8));
    const tabsReachable = await page.evaluate(() => document.querySelector('.tab')?.tabIndex >= 0);
    check('tabs can be reached with the keyboard', tabsReachable);
    await page.keyboard.press('Tab');
    await page.keyboard.press('Tab');
    const ring = await page.evaluate(() => { const el = document.activeElement; const s = getComputedStyle(el); return { id: el.id || el.className, outline: s.outlineStyle, width: s.outlineWidth }; });
    check('focused control shows a ring', ring.outline !== 'none' && parseFloat(ring.width) >= 2, ring);
    await page.close();
  }

  // ---- reduced motion still draws everything ----
  {
    const { page, errors } = await open(browser, { width: 1280, height: 800 }, { reducedMotion: 'reduce' });
    await page.click('#dl-btn');
    await page.waitForTimeout(200);
    await page.screenshot({ path: path.join(out, 'downloads-reduced-motion.png') });
    const maps = await page.evaluate(() => [...document.querySelectorAll('.map:not(.queued) i')].map((m) => getComputedStyle(m).backgroundImage.length));
    check('the maps still show with reduced motion', maps.length === 3 && maps.every((n) => n > 60), { maps });
    check('no script errors with reduced motion', errors.length === 0, errors.slice(0, 3));
    await page.close();
  }

  // ---- contrast of the text colours on the surfaces they sit on ----
  {
    const { page } = await open(browser, { width: 1280, height: 800 });
    const v = await page.evaluate(() => { const s = getComputedStyle(document.documentElement); return Object.fromEntries(['--abyss', '--shelf', '--text', '--muted', '--faint'].map((k) => [k, s.getPropertyValue(k).trim()])); });
    const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
    const panel = mix([26, 45, 82], 0.86, rgb(v['--abyss']));
    const card = mix([255, 255, 255], 0.07, panel.match(/\d+/g).map(Number));
    // --faint is kept for small print on the panel and the page, card text
    // uses --muted, so each is checked where it is used.
    const pairs = { 'muted on panel': ratio(hex(v['--muted']), panel), 'muted on card': ratio(hex(v['--muted']), card), 'faint on panel': ratio(hex(v['--faint']), panel), 'faint on page': ratio(hex(v['--faint']), hex(v['--abyss'])) };
    const low = Object.entries(pairs).filter(([, r]) => r < 4.5).map(([k, r]) => `${k} ${r.toFixed(2)}`);
    check('small text has at least 4.5 to 1 contrast', low.length === 0, low.length ? low : Object.fromEntries(Object.entries(pairs).map(([k, r]) => [k, +r.toFixed(2)])));
    await page.close();
  }

  await browser.close();
  fs.writeFileSync(path.join(out, 'report.json'), JSON.stringify(results, null, 2));
  const failed = results.filter((r) => !r.ok).length;
  console.log(`\n${results.length - failed} of ${results.length} checks pass. Screenshots in ${out}`);
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
