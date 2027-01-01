// A stand-in for the Tauri side of BM Osprey, so the real interface in
// crates/osprey-app/ui can run in any browser with fake tabs, media and
// downloads. Used by check.js, and handy for trying a look by hand: load
// this script before ui/app.js (check.js does that for you).
//
// window.__osprey.emit(event, payload) sends an event as the app would.
// window.__osprey.calls lists every command the interface sent.
'use strict';
(() => {
  const handlers = {};
  const callbacks = {};
  let nextId = 1;
  const calls = [];

  const now = Math.floor(Date.now() / 1000);
  const thumb = (a, b) => 'data:image/svg+xml,' + encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 90"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs><rect width="160" height="90" fill="url(#g)"/><circle cx="118" cy="30" r="14" fill="#ffd27a" opacity=".8"/><path d="M0 70 L40 48 L70 62 L110 40 L160 66 V90 H0Z" fill="#0b1730" opacity=".7"/></svg>`);

  const tabs = [
    { id: 1, url: 'https://anime4i.com/big-brother-episode-166-english-subtitles', title: 'Big Brother Episode 166 English Subtitles', private: false, loading: false, sleeping: false, media: 2, text_mode: false },
    { id: 2, url: 'https://ok.ru/videoembed/7741420530283', title: 'Raised by Demons Episode 17', private: false, loading: true, sleeping: false, media: 0, text_mode: false },
    { id: 3, url: 'https://duckduckgo.com/?q=osprey', title: 'osprey at DuckDuckGo', private: true, loading: false, sleeping: false, media: 0, text_mode: false },
    { id: 4, url: 'https://example.org/', title: 'Example Domain', private: false, loading: false, sleeping: true, media: 0, text_mode: false },
  ];

  const fmt = (id, h, size, extra = {}) => ({ id, url: 'https://cdn.example/' + id, kind: 'Hls', ext: 'mp4', width: h ? Math.round(h * 16 / 9) : null, height: h, fps: 25, audio_only: false, video_only: true, pairs_with: 'audio-aac', codec_name: 'H.264', note: null, bitrate: h * 4, size, size_is_estimate: true, ...extra });
  const media = {
    1: [
      {
        url: 'https://www.dailymotion.com/video/k4MmWFA0CAZBI1MmMfs', kind: 'Hls', page: tabs[0].url, name: 'Big Brother EP166', host: 'www.dailymotion.com', state: 'ready', source: 'extractor',
        info: null, player_w: null, player_h: null, player_dur: 934, captured: null,
        extracted: {
          extractor: 'dailymotion', title: 'Big Brother EP166 English Subtitles', duration: 934, live: false, drm_formats: 0, thumbnail: 'thumb-1', subtitles: [{ lang: 'en' }, { lang: 'id' }],
          formats: [
            fmt('hls-1080', 1080, 692 * 1048576), fmt('hls-1080-hi', 1080, 355 * 1048576, { bitrate: 3200 }), fmt('hls-720', 720, 239 * 1048576), fmt('hls-480', 480, 93 * 1048576), fmt('hls-288', 288, 51 * 1048576),
            { id: 'audio-aac', url: 'https://cdn.example/a', kind: 'Hls', ext: 'm4a', width: null, height: null, audio_only: true, video_only: false, codec_name: 'AAC', note: '(original)', bitrate: 128, size: 14 * 1048576, size_is_estimate: true },
            { id: 'audio-low', url: 'https://cdn.example/b', kind: 'Hls', ext: 'm4a', width: null, height: null, audio_only: true, video_only: false, codec_name: 'AAC', note: '(low)', bitrate: 64, size: 7 * 1048576, size_is_estimate: true },
          ],
        },
      },
      {
        url: 'https://vod3.cf.dmcdn.net/sec2/master.m3u8', kind: 'Hls', page: tabs[0].url, name: 'master', host: 'vod3.cf.dmcdn.net', state: 'ready', source: 'native',
        info: { width: 1920, height: 1080, duration: 934, live: false, audio_only: false, size: null, separate_audio: true, blocked: null,
          qualities: [{ width: 1920, height: 1080, bandwidth: 6200000, est_size: 692 * 1048576 }, { width: 1280, height: 720, bandwidth: 2100000, est_size: 239 * 1048576 }, { width: 854, height: 480, bandwidth: 836000, est_size: 93 * 1048576 }] },
        player_w: 1920, player_h: 1080, player_dur: 934, captured: null, extracted: null,
      },
      { url: 'https://pre.example/ad-roll.mp4', kind: 'Direct', page: tabs[0].url, name: 'clip.mp4', host: 'pre.example', state: 'checking', source: 'sniffer', info: null, player_w: null, player_h: null, player_dur: 15, captured: null, extracted: null },
      {
        url: 'https://vd.okcdn.ru/manifest.mpd', kind: 'Dash', page: tabs[0].url, name: 'manifest.mpd', host: 'vd.okcdn.ru', state: 'ready', source: 'native',
        info: { width: 1280, height: 720, duration: 1098, live: false, audio_only: false, size: null, separate_audio: true, blocked: null,
          qualities: [{ id: 'v5', width: 1280, height: 720, bandwidth: 2400000, est_size: 331 * 1048576 }, { id: 'v4', width: 852, height: 480, bandwidth: 1100000, est_size: 160 * 1048576 }, { id: 'v2', width: 426, height: 240, bandwidth: 400000, est_size: 62 * 1048576 }] },
        player_w: 1280, player_h: 720, player_dur: 1098, captured: null, extracted: null,
      },
      { url: 'https://drm.example/stream.mpd', kind: 'Dash', page: tabs[0].url, name: 'stream.mpd', host: 'drm.example', state: 'blocked', source: 'native', info: { blocked: 'DRM protected (Widevine), cannot be saved', qualities: [] }, player_w: null, player_h: null, player_dur: 1440, captured: null, extracted: null },
    ],
  };

  // Maps like the app sends them: one digit per cell, several parts at once.
  const partsMap = (parts, p) => Array.from({ length: 96 }, (_, i) => { const at = (i % (96 / parts)) / (96 / parts); return at + parts / 96 <= p ? '9' : at <= p ? '4' : '0'; }).join('');
  const busyOf = (map) => [...map].flatMap((c, i) => (c === '4' ? [i] : []));
  const job = (id, name, state, done, total, extra = {}) => ({ id, name, url: 'https://cdn.example/' + id, site: 'animekhor.one', kind: 'Hls', private: false, state, done, total, unit: 'bytes', bytes: done, size: state === 'done' ? total : null, speed: 0, eta: null, note: null, path: state === 'done' ? 'C:\\Users\\you\\Downloads\\BM Osprey\\' + name : null, error: null, retries: 0, added: now - 3600 + id * 60, finished: state === 'done' ? now - 600 : null, map: '', busy: [], from_before: false, ...extra });
  const MB = 1048576;
  const downloads = [
    job(1, 'Raised by Demons E17 720p.mp4', 'done', 231 * MB, 231 * MB, { site: '', url: '' }),
    job(2, 'Against the Gods S2 E31 480p.mp4', 'failed', 40 * MB, 120 * MB, { error: 'The server refused the link (403). It may have run out. Open the page and pick the video again.', map: partsMap(4, 0.33) }),
    job(3, 'Jade Dynasty S4 E9 1080p.mp4', 'paused', 310 * MB, 701 * MB, { map: partsMap(4, 0.44), from_before: true }),
    job(4, 'Big Brother EP166 1080p.mp4', 'running', 120 * MB, 692 * MB, { speed: 4.8 * MB, eta: 120, map: partsMap(8, 0.17), busy: busyOf(partsMap(8, 0.17)) }),
    job(5, 'Perfect World E201 720p.mp4', 'queued', 0, null),
    job(6, 'Ocean waves at night.m4a', 'done', 34 * MB, 34 * MB, { kind: 'Direct', site: '', url: '' }),
  ];

  const net = {
    key: 'secure_dns', label: 'Secure DNS', route: 'Cloudflare 1.1.1.1 over HTTPS', ok: true, problem: null,
    stats: { blocked: 418, active: 6, bytes_down: 812 * 1048576, last_error: null },
    mode: { mode: 'secure_dns', provider: 'cloudflare' }, tor_found: null, warp_found: '127.0.0.1:40000',
    block_ads: true, always_private: false, download_style: 'natural', tor_circuits: 3, restore_tabs: true, speed_limit_kbps: 0,
    gpc: true, search: 'duckduckgo', search_custom: null,
    engines: [
      { id: 'duckduckgo', name: 'DuckDuckGo', template: 'https://duckduckgo.com/?q=%s' },
      { id: 'startpage', name: 'Startpage', template: 'https://www.startpage.com/sp/search?query=%s' },
      { id: 'brave', name: 'Brave Search', template: 'https://search.brave.com/search?q=%s' },
      { id: 'mojeek', name: 'Mojeek', template: 'https://www.mojeek.com/search?q=%s' },
    ],
  };
  const settings = {
    version: '0.2.0', downloads_dir: 'C:\\Users\\you\\Downloads\\BM Osprey', parallel_downloads: 3, remember_downloads: true, sleep_after_minutes: 20,
    engine_settings: true, hardware_acceleration: true, cache_mb: 250, cache_used: 84 * 1048576, restart_needed: false, block_ads: true,
    lists: [{ id: 'easylist', name: 'EasyList', have: true, saved: now - 86400, on: true }, { id: 'easyprivacy', name: 'EasyPrivacy', have: true, saved: now - 86400, on: true }, { id: 'ubo', name: 'uBlock filters', have: false, saved: null, on: false }],
    custom_rules: '! My rules\n||ads.example^', theme: 'sea', reduce_effects: false,
    outside: [
      { host: 'github.com', when: 'Only after you say yes to yt-dlp and Deno (the Media panel asks once), then at most once a day', why: 'Gets yt-dlp and Deno, and later their new versions' },
      { host: 'easylist.to', when: 'When you press Update now under Ad and content filters', why: 'EasyList and EasyPrivacy, the ad and tracker lists' },
      { host: 'duckduckgo.com', when: 'Only when you type a search into the address bar', why: 'The search engine for words that are not an address' },
    ],
  };
  // Answered and installed, so the Media panel shows no notice by default.
  // ?tools=ask or ?tools=fetching shows the other states.
  const toolsMode = new URLSearchParams(location.search).get('tools');
  const tools = { choice: toolsMode ? (toolsMode === 'fetching' ? 'yes' : toolsMode) : 'yes', installed: !toolsMode, fetching: toolsMode === 'fetching' ? { tool: 'yt-dlp.exe', got: 12 * 1048576, total: 34 * 1048576 } : null, error: null };
  const scripts = {
    tab: 1, private: false, stale: false, asks: [], menus: [{ id: 'm1', instance: 'i1', name: 'X downloader', caption: 'Download all media' }],
    ran: [{ id: 's1', name: 'Bypass Link Redirects', error: null }],
    scripts: [{ id: 's1', name: 'Bypass Link Redirects', description: 'Skips warning pages', version: '1.2.4', enabled: true, can_update: true }, { id: 's2', name: 'Wall remover', description: '', version: '0.3', enabled: false, can_update: false }],
    bypass_vip: false, bypass_vip_key_set: false, extensions_supported: true, extensions: [],
  };

  const emit = (event, payload) => {
    for (const id of handlers[event] || []) callbacks[id]({ event, payload: JSON.parse(JSON.stringify(payload)) });
  };
  const tabsView = () => ({ tabs, active: 1 });
  let nextJob = 7;

  function handle(cmd, a) {
    switch (cmd) {
      case 'plugin:event|listen': (handlers[a.event] ||= []).push(a.handler); return nextId++;
      case 'ui_ready': return { tabs: tabsView(), downloads, platform: 'windows', custom_frame: true, net, settings };
      case 'net_status': return net;
      case 'net_set': {
        // Like net_set in main.rs: a DNS server of your own must be https.
        const m = { ...a.mode };
        if (m.mode === 'secure_dns' && /:\/\//.test(m.provider) && !/^https:\/\/[^/?#]+(\/[^?#]*)?$/i.test(m.provider)) {
          throw `'${m.provider}' must start with https://`;
        }
        net.mode = m;
        net.key = m.mode;
        return net;
      }
      case 'prefs_set': {
        // The same checks as prefs_set in main.rs, for the search address.
        const p = { ...a.prefs };
        if (p.search_custom != null) {
          const s = p.search_custom.trim();
          if (s.split('%s').length !== 2) throw 'put %s once where the search words go';
          if (!/^https?:\/\/[^/]/i.test(s)) throw 'use an http or https address';
          if (s.includes('#')) throw 'leave out the part after #';
          p.search_custom = s;
          p.search = 'custom';
        }
        Object.assign(net, p);
        return net;
      }
      case 'settings_view': return settings;
      case 'scripts_view': return scripts;
      case 'tools_view': return { ytdlp: '2026.10.26', deno: 'deno 2.9.8', report: [] };
      case 'tools_status': return tools;
      case 'tools_choose': tools.choice = a.yes ? 'yes' : 'no'; return tools;
      case 'tools_update': tools.choice = 'yes'; return { ytdlp: '2026.10.26', deno: 'deno 2.9.8', report: [] };
      case 'media_thumb': return a.url === 'thumb-1' ? thumb('#24508f', '#3a1c4d') : thumb('#0f6b5d', '#0b1730');
      case 'media_preview': return Promise.reject(new Error('Preview is not available in the mock'));
      case 'media_download': {
        const id = nextJob++;
        downloads.push(job(id, 'New download ' + id + '.mp4', 'queued', 0, null));
        setTimeout(() => emit('downloads', downloads), 60);
        return null;
      }
      case 'download_pause': { const d = downloads.find((x) => x.id === a.id); if (d) d.state = 'paused'; emit('downloads', downloads); return null; }
      case 'download_resume': { const d = downloads.find((x) => x.id === a.id); if (d) { d.state = 'running'; d.error = null; } emit('downloads', downloads); return null; }
      case 'download_remove': { const i = downloads.findIndex((x) => x.id === a.id); if (i >= 0) downloads.splice(i, 1); emit('downloads', downloads); return null; }
      case 'download_all': {
        for (const d of downloads) {
          if (a.action === 'pause' && ['running', 'queued'].includes(d.state)) d.state = 'paused';
          if (a.action === 'resume' && ['paused', 'failed'].includes(d.state)) { d.state = 'queued'; d.error = null; d.from_before = false; }
        }
        if (a.action === 'clear') downloads.splice(0, downloads.length, ...downloads.filter((d) => !['done', 'cancelled'].includes(d.state)));
        emit('downloads', downloads);
        return null;
      }
      case 'download_cancel': { const d = downloads.find((x) => x.id === a.id); if (d) d.state = 'cancelled'; emit('downloads', downloads); return null; }
      case 'settings_set': Object.assign(settings, a.change); return settings;
      case 'plugin:window|is_maximized': return false;
      default: return null;
    }
  }

  window.__TAURI_INTERNALS__ = {
    transformCallback(fn) { const id = nextId++; callbacks[id] = fn; return id; },
    invoke(cmd, args = {}) {
      calls.push({ cmd, args, at: performance.now() });
      try { return Promise.resolve(handle(cmd, args)); } catch (e) { return Promise.reject(e); }
    },
  };

  // Progress for running downloads, at the app's own pace (every 500 ms).
  let ticking = null;
  const tick = (on = true) => {
    clearInterval(ticking);
    if (!on) return;
    ticking = setInterval(() => {
      for (const d of downloads) {
        if (d.state !== 'running') continue;
        d.done = Math.min(d.total, d.done + 2.4 * 1048576);
        d.bytes = d.done;
        d.speed = (4.4 + Math.random() * 0.8) * 1048576;
        d.eta = Math.round((d.total - d.done) / d.speed);
        d.map = partsMap(8, d.done / d.total);
        d.busy = busyOf(d.map);
      }
      emit('download-numbers', downloads.filter((d) => d.state === 'running').map(({ id, done, total, bytes, speed, eta, map, busy }) => ({ id, done, total, bytes, speed, eta, map, busy })));
    }, 500);
  };

  window.__osprey = { emit, calls, tabs, media, downloads, net, settings, scripts, tick,
    showMedia: () => emit('media', { tab: 1, items: media[1], thumb: 'thumb-2' }) };
})();
