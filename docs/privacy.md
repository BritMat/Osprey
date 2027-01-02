# Privacy in BM Osprey

What BM Osprey sends, where it goes, what it keeps on your computer, and
what it cannot hide. This page is kept true by a test, described at the
end.

## Nothing is sent about you

BM Osprey has no analytics, no usage counts, no accounts and no crash
reports sent anywhere. A crash is written to a log file on your own
computer and stays there.

## What it contacts by itself

Pages you open, and the files you choose to save from them, are your own
doing and are not listed here. These are the only other addresses BM
Osprey contacts, and each one goes through the route you chose (see the
next section). Settings, About shows the same list.

| Address | When | Why |
|---|---|---|
| `github.com` | Only after you say yes to yt-dlp and Deno (the Media panel asks once), then at most once a day | Gets yt-dlp and Deno, and later their new versions. The download itself comes from GitHub's file server |
| `easylist.to` | When you press Update now under Ad and content filters | EasyList and EasyPrivacy, the ad and tracker lists |
| `raw.githubusercontent.com` | The same | Spare copies of the filter lists, if the main address fails |
| `ublockorigin.github.io` | The same | uBlock Origin's own filter lists |
| `pgl.yoyo.org` | The same | Peter Lowe's list of ad and tracking servers |
| `cloudflare-dns.com` | For every address lookup with Secure DNS set to Cloudflare, and once to find a DNS server of your own given by name | Encrypted DNS, so your internet provider does not see the names you look up |
| `dns.quad9.net` | The same, with Secure DNS set to Quad9 | Encrypted DNS |
| `dns.google` | The same, with Secure DNS set to Google | Encrypted DNS |
| `api.bypass.vip` | Only when you saved a bypass.vip key, turned it on, and a link could not be followed otherwise. Never in private tabs | Their paid service that follows link shorteners |
| `bypass.vip` | Only when you press Open in bypass.vip | Opens their page in a tab |
| `duckduckgo.com` | Only when you search from the address bar or a new tab, unless you pick another engine | The search engine for words that are not an address |
| `www.startpage.com` | Only when you search and picked Startpage in the network panel | A search engine you can choose instead |
| `search.brave.com` | Only when you search and picked Brave Search in the network panel | A search engine you can choose instead |
| `www.mojeek.com` | Only when you search and picked Mojeek in the network panel | A search engine you can choose instead |
| `check.torproject.org` | Only when you run `osprey privacy check` on the command line | Tells whether your requests come out of Tor |
| `www.cloudflare.com` | Only when you run `osprey privacy check` on the command line | Shows the address the outside world sees |

yt-dlp, when it looks at a page you opened, talks to that page's site and
whatever else its extractor for that site needs. BM Osprey runs it with
its proxy set to the same route, so those requests leave the same way.

## Everything goes through your route

Every tab, server check, preview, download, tool update and filter update
goes through BM Osprey's own gateway, a small proxy on your computer. The
gateway sends traffic out the way you chose: directly, with secure DNS,
through Cloudflare WARP, through a VPN proxy, or through Tor.

- If the chosen route is down, nothing is sent. The gateway fails closed
  rather than falling back to a direct connection. The browser's
  self-test checks this.
- With Tor or a proxy, names are looked up at the far end, so your own
  DNS server never sees them. With secure DNS, they are looked up through
  the encrypted server you picked: Cloudflare, Quad9, Google, or a
  DNS-over-HTTPS server of your own. A server of your own given by name
  is first looked up once through Cloudflare's encrypted DNS, so
  Cloudflare learns which server you use. Given by IP address, it is not.
- WebRTC, which can reveal your real address in a browser, is switched
  off in every tab while a route that hides your address is on (WARP, a
  VPN proxy, Tor), and always in private tabs. Video calls do not work
  then. On Windows the engine is also told never to send WebRTC traffic
  outside the proxy.

## Searching

Words that are not an address go to the search engine you picked in the
network panel: DuckDuckGo unless you change it, or Startpage, Brave
Search, Mojeek, or an address of your own with `%s` where the words go.
Only the words you send are sent, through your route. The address bar
sends nothing while you type, since it has no search suggestions.

## Asking sites not to sell or share your data

Every tab sends Global Privacy Control, the signal that asks a site not to
sell or share what it learns about you. Some laws make sites respect it,
for example in California and Colorado. Elsewhere a site is free to
ignore it. You can turn it off in the network panel, and private tabs
always send it. The older Do Not Track signal is not sent.

- Page scripts see it as `navigator.globalPrivacyControl`. This is set on
  every system.
- The `Sec-GPC: 1` request header is added on Windows only, to page and
  frame loads but not to every picture or script on them. It has not been
  tried on a real Windows machine yet. On Linux and macOS BM Osprey has no
  way into the engine's requests yet, so only the script value is set.
- A change reaches open tabs when they are reloaded.

## What it keeps on your computer

In the BM Osprey folder (`%APPDATA%\bm-osprey` on Windows):

- `browser.json`, your settings. A saved bypass.vip key is in it as plain
  text. Moving it to the system's own password store is planned (roadmap
  v0.6). When it cannot be read, a copy is kept as `browser.json.bad`.
- `browser-profile`, the web engine's data for normal tabs: cookies, cache
  and site storage. Private tabs use the engine's own private mode and
  keep nothing there.
- The tabs to reopen on start. Private tabs are never saved.
- `running.lock` and `running.json`, which let a second start hand its web
  addresses to the browser that already runs. The second one holds a port
  on this computer and a random word that is new at every start.
- `tools` (yt-dlp and Deno), `filters` (the lists and your own rules),
  user scripts and their saved values.
- Logs: a crash log, and a diagnostic log only when you turn it on.
  Page test reports (`--probe-page`) list which headers a page sent, never
  cookie values.

- `downloads.json`, the download list, so it is still there after a
  restart. A finished download keeps its name, place and size, not its
  address or page. An unfinished one keeps what it needs to carry on: the
  address, the page it came from and the headers the player sent, but
  never cookies or a sign in header. Those are read from the browser again
  when it carries on. The newest 200 finished ones are kept. Downloads
  from private tabs are never written. Settings, Downloads has a switch
  (Remember the list), and turning it off deletes the file.

On Windows a finished file is marked as coming from the web, as every
browser does, so Windows warns before it runs a program. The mark says
nothing about the address.

Next to a file that is still downloading there is a small `.osprey.json`
with its address, size and version, so the rest can be added later. It is
removed when the download ends, and so are the pieces of a stream. After
Cancel you can still resume, so they stay until you take the download off
the list.

## What it cannot hide

- **The web engine is not BM Osprey's own.** Tabs use the system's engine:
  WebView2 on Windows, WebKitGTK on Linux, WKWebView on macOS. BM Osprey
  sets it to use the gateway as its proxy and, on Windows, turns off
  Microsoft's SmartScreen checks. Whether every background request the
  engine makes on its own follows that proxy has not been tested.
- **Fingerprinting.** BM Osprey sends a generic browser identity and
  guards WebRTC, but a browser built on a system web engine can still be
  told apart from others by the way it draws and behaves. Tor Browser is
  built against that. When it matters, use Tor Browser.
- **The route sees what a route sees.** Your VPN provider, Cloudflare
  with WARP, or a Tor exit sees where your traffic goes, and for plain
  HTTP sites also what it carries. The sites you visit see the route's
  address.

## How this page is kept true

`crates/osprey-core/src/outside.rs` holds the list of addresses above, and
Settings, About shows it from there. The test
`crates/osprey-core/tests/outside.rs` reads the code that ships and fails
when the code names an outside address that is not on the list, or when
this page does not name one that is.
