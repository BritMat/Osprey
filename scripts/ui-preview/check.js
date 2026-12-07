// Checks the real BM Osprey interface in a browser, with the fake app from
// mock.js. No build needed. Needs Node and Playwright with Chromium:
//
//   npm i -g playwright && npx playwright install chromium
//   node scripts/ui-preview/check.js OUT_FOLDER
//
// Writes screenshots and report.json to OUT_FOLDER and prints PASS or FAIL
// for each check.
'use strict';
const path = require('path');
const fs = require('fs');
const { chromium } = require('playwright');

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
    // Counts download cards built again. Numbers changing inside a card do not count.
    const nodes0 = await page.evaluate(() => { window.__swaps = 0; new MutationObserver((r) => { for (const x of r) for (const n of x.addedNodes) if (n.classList && n.classList.contains('card')) window.__swaps++; }).observe(document.getElementById('dl-list'), { childList: true, subtree: true }); return 0; });
    await page.waitForTimeout(5000);
    const m1 = Object.fromEntries((await cdp.send('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));
    const swaps = await page.evaluate(() => window.__swaps);
    const ms = (k) => Math.round((m1[k] - m0[k]) * 1000);
    const per = { cards_rebuilt: swaps + nodes0, layouts: m1.LayoutCount - m0.LayoutCount, layout_ms: ms('LayoutDuration'), style_ms: ms('RecalcStyleDuration'), script_ms: ms('ScriptDuration'), busy_ms: ms('TaskDuration') };
    check('downloads update without rebuilding the cards (5 s of updates)', per.cards_rebuilt === 0, per);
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
    // The part of each bar that shows, for every download that has begun.
    const bars = await page.evaluate(() => [...document.querySelectorAll('.barx:not(.queued)')].map((b) => {
      const o = b.getBoundingClientRect(), r = b.querySelector('i').getBoundingClientRect();
      return Math.round(Math.min(o.right, r.right) - Math.max(o.left, r.left));
    }));
    check('bars still show with reduced motion', bars.length > 0 && bars.every((w) => w > 0), { bars });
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
