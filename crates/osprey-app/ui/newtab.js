'use strict';
// The new tab page. Typing here works like the address bar. The app puts
// the search engine chosen in Settings after the # (se and name).
const given = new URLSearchParams(location.hash.slice(1));
const fallback = 'https://duckduckgo.com/?q=%s';
let engine = given.get('se') || fallback;
if (!/^https?:\/\//i.test(engine) || engine.split('%s').length !== 2) engine = fallback;
const engineName = engine === fallback ? 'DuckDuckGo' : (given.get('name') || 'your search engine');
document.getElementById('q').placeholder = 'Search with ' + engineName + ' or type an address';

if (given.has('private')) {
  document.body.classList.add('private');
  document.title = 'Private tab';
  document.getElementById('note').innerHTML =
    '<b>Private tab.</b> Cookies, history and site data from this tab are gone when you close it, and WebRTC is off so it cannot leak your real address. Downloads you save stay on disk.';
}

document.getElementById('search').addEventListener('submit', (e) => {
  e.preventDefault();
  const q = document.getElementById('q').value.trim();
  if (!q) return;
  let target;
  if (/^https?:\/\//i.test(q)) target = q;
  else if (!/\s/.test(q) && /\.[a-z]{2,}(\/|$|:)/i.test(q)) target = 'https://' + q;
  else target = engine.replace('%s', encodeURIComponent(q));
  location.href = target;
});
