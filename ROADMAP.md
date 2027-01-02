# Roadmap

Written 7 Dec 2026, after v0.3.0. Three aims guide everything from here:

1. **Feel like 1DM+ on Android.** Find the media, show the qualities, save
   it fast, and never lose a download.
2. **Private by default.** Nothing leaves the computer unless the person
   asked for it, every request goes through the chosen route, and the app
   says plainly what it cannot hide.
3. **Light and fast.** Measured, not guessed. Each release must be no
   slower and no heavier than the one before, or say why.

Rules for every release:

- fmt, clippy with `-D warnings`, all tests and the interface checks pass.
- A page test (`dev page`) on the test sites, compared with the last
  release's report.
- The speed and memory numbers (from v0.4 on) compared with the last
  release.
- Nothing is called done that was not tried. What was not tested is
  written down in PROGRESS.md and the release notes.

## 1DM+ next to BM Osprey

What 1DM+ lists in its Play Store description, its FAQ and its store
listings, and where BM Osprey stands on 30 Dec 2026.

| 1DM+ | BM Osprey now | Plan |
|---|---|---|
| Up to 32 parts per download | 4 (Natural) or 8 (Fast) connections | v0.5 |
| Parts split again to keep the speed up | Yes, a free connection takes half of what the slowest has left | |
| Up to 30 downloads at once | Up to 6 from Settings, 10 in the settings file | v0.5 |
| Unlimited retries with a set delay | 6 automatic retries, up to a minute apart, given back with every new byte | v0.5 |
| Pause all, start all, remove all | Pause all, Resume all, Clear finished | |
| Downloads carry on when the app is closed | No | v0.5 |
| Unfinished downloads survive a restart | Yes, they come back paused | |
| Wi-Fi only, scheduler | No | v0.5 |
| Copy a link, get offered a download | No | v0.5, off by default |
| Batch links with a `*` placeholder, import and export lists | No | v0.5 |
| Refresh an expired link | No | v0.5 |
| Shows whether the server can resume | The engine knows, the panel does not show it | v0.5 |
| Speed limit for all downloads | Yes | |
| Speed limit for one download | No | v0.5 |
| MD5 checksum | No | v0.5 (MD5 and SHA-256) |
| Sort and group by type and date | Filter by state, order by newest, name or size | v0.5 for type |
| Notification and sound when done | A message inside the app | v0.5 |
| Proxy with or without a password | Yes, SOCKS5 and HTTP | |
| HLS streams with an AES key | Yes | |
| DASH (MPD) | Yes since 0.3.0, not yet tried on real sites | v0.4 test |
| Grab audio and video from streaming sites | Yes: engine capture, page sniffer, yt-dlp | |
| Ad blocker and pop-up blocker | Yes | |
| Incognito and one-tap cleanup | Private tabs yes, one-tap cleanup no | v0.6 |
| Hide downloaded files | No | v0.6 |
| Site settings, user agent switch | No | v0.8 |
| Save a page for offline reading | Text-only view only | v0.8 |
| Saved logins, login cookie from another browser | No | v0.8, opt-in |
| Send links from other browsers and apps | No | v0.8 |
| Back up settings, bookmarks, history, downloads | Settings only | v0.8 and v1.0 |
| Move an unfinished download to another device | No | Later |
| Dark and light themes, custom themes | 4 themes | v1.0 |
| 22 languages | English only | v1.0 |
| Torrents and magnet links | No | Later, decide first |
| Mega links | No | Later |

## Ideas from Ladybird

Bristo asked to use what makes Ladybird good where it fits. Ladybird is a
browser with a new engine written from scratch, run by a non-profit and
paid for by donations, with no search deals and no user monetization. It
is in alpha on macOS and Linux, with Windows planned later. Read on 7 Dec
2026 from ladybird.org and Ladybird's source.

| Ladybird | BM Osprey now | Plan |
|---|---|---|
| No search deals, no user monetization | No accounts, no ads, no deals, no telemetry. Written down as principles in the README | Done in v0.4 |
| Global Privacy Control instead of Do Not Track | The same, on by default. The header is sent on Windows only | Done in v0.4 |
| Pick a search engine, or add your own | DuckDuckGo, Startpage, Brave Search, Mojeek or your own | Done in v0.4 |
| DNS settings, with DNS over HTTPS | Cloudflare, Quad9, Google or your own DoH server | Done in v0.4 |
| Its parsers tested with damaged and random input | Playlists, manifests and indexes, thousands of damaged copies per run | Done in v0.4 |
| Pages, pictures and network work kept in separate sandboxed processes | The system engine keeps pages apart. BM Osprey reads playlists and manifests inside the app | v0.6 |
| `about:processes`, a page of what each process uses | No | v0.8 |
| Autoplay off, with a list of sites allowed | Pages autoplay as the site decides | v0.9 |
| A history page with search and delete | No history yet | v0.9 |
| Its own engine | The system engine (WebView2, WebKitGTK, WKWebView) | Later, decide first |

## v0.4 Solid ground

Before adding more, prove what exists and measure it. Many parts of
0.2 and 0.3 were built and tested with fake data or local streams, but
never run in the real app window.

Prove:

- [ ] DASH on real VK and ok.ru pages (`dev page`), and fix what the
      report shows
- [ ] The app window items PROGRESS.md lists as never tried: settings
      cover, Clear cache, export and import by real clicks, Update now for
      lists and tools, the old data folder move on a real profile
- [x] The Linux capture hook, which has never run, in particular whether
      WebKitGTK gives Referer and Cookie (ran under Xvfb on a local page,
      a real site and desktop are still to try)
- [x] A preview of a DASH stream through the app's own preview server
      (Linux, local stream)

Measure (new `docs/performance.md`, filled in by a script so it can be
run again for every release):

- [x] Start time to a usable window, cold and warm
- [x] Memory with 1, 5 and 10 tabs, and with tabs asleep
- [ ] CPU when idle (done), and with a download running and the panel open
      (the check the launch plan asked for, still to do)
- [x] Download speed on a local test server next to curl and aria2, for
      a file, an HLS stream and a DASH stream
- [x] Size of each release download and of the installed app
- [ ] The same numbers on Bristo's Windows PC (the first baseline is from
      a Linux cloud machine)

Privacy inventory (new `docs/privacy.md`):

- [x] Every request BM Osprey makes that is not a page the person opened,
      with when and why: tool updates (yt-dlp, Deno), filter lists, the
      privacy checks (check.torproject.org, the cloudflare.com trace),
      bypass.vip when a key is set
- [x] A test that fails when code adds a new outside address that is not
      in that list
- [x] The same list in Settings, About, so anyone can see it

Fix:

- [x] Ask before the first tools download (about 65 MB) and show its
      progress
- [x] Keep half-fetched stream pieces on pause, so they are not fetched
      again
- [x] `cargo deny` or `cargo audit` in CI, so a crate with a known security
      problem fails the build (`cargo audit`, see `docs/security.md`)
- [x] Pausing a multi connection file download really stops it (its
      connections kept going in the background, found through CI)

From Ladybird (see the table above):

- [x] Tests that feed damaged playlists and manifests to the readers. They
      found four overflows, now fixed
- [x] Global Privacy Control, on by default and always in private tabs
- [x] A choice of search engine, and a search address of your own
- [x] Secure DNS with a DoH server of your own (not tried against a real
      server yet, the cloud machine cannot reach one)
- [x] Principles in the README: no telemetry, no accounts, no ads, no deals

Done when the measurements are written down for 0.4 and every item above
was tried for real or listed as not tried.

## v0.5 Downloads like 1DM+

The download manager is what people use most. This release brings it
level with 1DM+.

Engine:

- [x] Parts that split again: when a part finishes, the slowest one left is
      split and the free connection takes half. Done in 0.4.0, for files.
      Pieces of a stream are small and need no splitting
- [ ] Connections per download as a number, 1 to 32, with Natural and Fast
      kept as quick choices
- [ ] Up to 30 downloads at once
- [ ] Retries with no limit and a chosen delay, as well as the current six
- [ ] Refresh an expired link: when the server answers 403 or 410 on a
      saved address, open the page again, catch the new address, check it
      is the same file (same size, same first bytes), and carry on with the
      pieces already saved
- [ ] Show before starting whether the server can resume
- [ ] Speed limit per download as well as for all of them
- [ ] MD5 and SHA-256 of finished files, and a check against a sum the
      person pastes

Never lose a download:

- [x] Save the download list, so unfinished downloads come back after a
      restart or a crash and resume (tried in the real app on Linux with
      a plain file, killed at 25% and closed at 38%)
- [x] Two downloads never write into one file, and a half file is only
      finished with bytes of the same file
- [ ] Keep downloading in the tray when the window is closed (off by
      default, with a clear tray icon)
- [x] Pause all, resume all, clear finished

Planning:

- [ ] Scheduler: start or stop the queue at a set time
- [ ] Only on unmetered networks (Windows tells apps when a connection is
      metered)
- [ ] Batch: paste or import a list of links, or a pattern like
      `photo[001-120].jpg`, export the list
- [ ] Copy a media link and get offered a download. Off by default,
      because it means reading the clipboard, and never in private mode

Finished files:

- [ ] Sort and group by type and date, folder rules by type
- [ ] System notification and an optional sound when a download finishes
      or fails

Done when a 10 GB file at 32 parts, a long HLS stream and a DASH stream
each survive a pause, an app restart and a dropped connection, measured
against the 0.4 numbers.

## v0.6 Private by default

BM Osprey already routes every tab and download through its own gateway,
with secure DNS, WARP, VPN proxies and Tor, and fails closed. This release
closes the gaps around that.

Routes:

- [ ] Built-in Tor through Arti (the Tor Project's Rust Tor), so Tor
      Browser or the Tor service does not need to be running
- [ ] A separate Tor circuit for each download, so two downloads cannot be
      linked by their exit
- [ ] Your own WireGuard config file (the kind Mullvad, Proton and most
      VPNs hand out) as a route, run inside the app, so no VPN app is needed
- [ ] The route shown on every download, and a download that never starts
      when its route is down (the gateway already fails closed, the
      download list should say why)

The web engine (Windows first, WebView2):

- [ ] Tracking prevention at its strictest level
      (`PreferredTrackingPreventionLevel`, Strict)
- [ ] Camera, microphone, location and notifications refused unless the
      person allows them for a site, and always refused in private tabs
- [ ] No password or form saving in private tabs
- [ ] HTTPS-only for tabs, with a clear page before any plain HTTP site

Data on the computer:

- [ ] One Wipe button: cookies, cache, history, the download list, logs and
      temporary pieces, with a choice of what to keep
- [ ] Clear on exit, as a setting
- [ ] Private downloads: files saved from a private tab go to their own
      folder and are left out of the download list once finished
- [ ] Secrets (the bypass.vip key, proxy passwords) kept in the system's
      own store (Windows Credential Manager, macOS Keychain, Secret Service
      on Linux) instead of plain text in `browser.json`
- [ ] A privacy report per tab: what was blocked and which sites it talked
      to, from the gateway's own count

Trust in what is downloaded and run:

- [ ] Check yt-dlp's checksum file against the GPG signature yt-dlp
      publishes, with its key kept in the app. Today only the published
      sum is checked, which catches a damaged download but not a hacked
      release. Find out whether Deno signs its releases too
- [ ] Read playlists, manifests and other answers from sites in a separate
      helper process with as few rights as the system allows, the way
      Ladybird keeps network and picture work out of its main process. A
      bug there then cannot reach the app's files or settings
- [ ] Build provenance for BM Osprey's own releases (GitHub's build
      attestations), and SHA-256 sums on the release page, so anyone can
      check a download came from this repo's build

Say what it cannot do:

- [ ] Settings and README say plainly that a browser built on the system's
      web engine cannot match Tor Browser's protection against
      fingerprinting, and point to Tor Browser when that matters

Done when `docs/privacy.md` lists every outside request, its test passes,
and a private session leaves nothing behind that the Wipe check can find.

## v0.7 Grabber like 1DM+

Finding and saving media, the part 1DM+ is loved for.

- [ ] Pick the audio language and subtitle tracks, for HLS and DASH
- [ ] Save subtitles (WebVTT, SRT), on their own or inside the video
- [ ] Live streams: record until the stream ends or the person stops it
- [ ] Watch while it downloads: preview a running download from the pieces
      already saved (build plan item 4)
- [ ] Dailymotion cards: resolution from the first piece, size from piece
      sizes, one card per video with qualities as rows (build plan item 8)
- [ ] Link grabber: paste a page, a list or a playlist, get everything
      downloadable grouped by site, with filters (build plan item 9)
- [ ] Developer mode: no size or type filters, drop reasons on every item
      (build plan item 10)
- [ ] Collect a page's images and subtitle files, so the Images and
      Subtitles groups in the Media panel fill up (the rest of build plan
      item 7)
- [ ] Tab cookies passed to yt-dlp, so sites that need a login work. Only
      for the tab's own site, never in private tabs unless asked
- [ ] Missing DASH cases: live without a timeline, several parts made of
      whole files, nested `sidx` indexes, DASH-SEA (AES-128 per piece)

Done when the test sites (animekhor, anime4i with VK, ok.ru and
Dailymotion players) list every video once, with all qualities and sizes,
and each quality previews and saves.

## v0.8 Light and fast

Driven by the 0.4 numbers. A change that does not move a number does not
stay. Quick wins found earlier can move into an earlier release.

Memory and start up:

- [ ] Background tabs set to low memory (`MemoryUsageTargetLevel`, Low)
      before they are put fully to sleep, so they keep their state longer
      for less memory. This is the "memory saver" that was left out of
      the settings page
- [ ] Build the ad filter engine once, save it to disk and load it at start
      (the adblock crate can save a built engine), instead of building it
      from the list text every time
- [ ] Start tool and filter updates only after the window is up and the
      first page has loaded
- [ ] A long Media panel (link grabber, pages with hundreds of items) only
      draws the rows on screen
- [ ] A task manager page like Ladybird's `about:processes`: memory and
      CPU for each tab and for downloads, which tabs sleep, and a button
      to put one to sleep

Downloads:

- [ ] Join stream pieces with fewer copies. At full speed a stream takes
      about twice ffmpeg's CPU (0.4 baseline: 1.07 s against 0.49 s for
      87 MB of HLS)
- [ ] Reuse connections to one server for stream pieces, and tune how many
      pieces run at once from the measured speed
- [ ] Reserve the file's full size at the start and write in larger blocks
- [ ] Join stream pieces straight into the final file where the format
      allows, so a big stream is not copied twice

Size:

- [ ] Try `codegen-units = 1` and full LTO for releases and keep them if the
      size or speed numbers improve
- [ ] ffmpeg fetched on demand like yt-dlp (an LGPL build, checked by its
      sum) instead of needing to be installed

Idle:

- [ ] No timers, polling or animation when nothing is happening, checked
      with the idle CPU number. 1DM+ makes the same promise on Android
- [ ] The new tab page uses 4 % CPU when idle on a machine with no
      graphics card, a plain page 0.1 %. It is the blinking cursor in the
      search box (measured, see `docs/performance.md`). Measure it on
      Windows first, it may cost nothing there

Done when start time, memory and idle CPU are lower than in 0.4, and
download speed is at least that of aria2 on the local test server.

## v0.9 Browser comforts

What makes the built-in browser pleasant enough to use every day.

- [ ] Bookmarks and history for normal tabs, never for private ones
- [ ] Per-site settings: JavaScript, pop-ups, ad blocking, autoplay,
      desktop or mobile user agent. Autoplay could then be off by default
      with a list of sites allowed, as in Ladybird
- [ ] A history page with search and delete, like Ladybird's
      `about:history`
- [ ] Save a page for offline reading
- [ ] Proper pop-up windows, so OAuth logins finish signing in
- [ ] Saved logins, off by default and never in private tabs
- [ ] Send links in from anywhere: a small Chrome and Firefox extension,
      `osprey add URL` to the running app, and an `osprey://` link handler
- [ ] Export and import bookmarks, history and the download list along with
      settings

## v1.0 Ready for everyone

- [ ] Installers: MSI for Windows, DMG for macOS, AppImage and .deb for
      Linux, made by Tauri's bundler
- [ ] Signed builds: Windows code signing and macOS notarisation. Both cost
      money each year, so this needs Bristo's go-ahead
- [ ] Updates that ask first, are signed, and download through the chosen
      route (Tauri's updater checks a signature)
- [ ] Translations: move every interface string to one file, then the first
      languages
- [ ] Custom themes next to the four built in ones
- [ ] macOS: either native capture or a clear note that it uses the page
      sniffer only
- [ ] Help pages: what works, what does not, and how to report a site

## Later, decide first

- **Torrents and magnet links.** 1DM+ has them. Every peer sees the
  address you download from, so this would only run on a VPN route, never
  on Tor, which asks people not to use it for torrents. The Rust library
  `librqbit` exists.
- **BM Osprey on Android.** Tauri v2 builds Android apps, so a version for
  the phone is possible later. It needs its own capture, since Android's
  WebView differs from WebView2.
- **Move an unfinished download to another computer**, like 1DM's .1dm
  files.
- **Mega links**, trimming clips before saving, site bypass rules as data
  files.
- **osprey-core inside BM Aegis** as a library. The two apps stay separate.
- **Ladybird's engine instead of the system one.** It would make BM
  Osprey independent of Microsoft's and Apple's engines, and Ladybird has
  the multi process design above. It is in alpha, has no Windows build
  yet, and Tauri's web view layer (wry) has no way to use it. Worth a new
  look once it runs on Windows.

## Out of scope

Breaking DRM (Widevine, FairPlay, PlayReady), and solving captchas or faking
the human step on link shorteners.

## Done so far

- **v0.1** Engine and CLI: probes, multi connection downloads with resume,
  HLS with AES-128, byte ranges and fMP4, ffmpeg merge, CI on three systems.
- **v0.1.1** Link bypass, tracking tag removal, EasyList, EasyPrivacy and
  uBlock Origin lists, own rules, 1DM style media rules, text-only mode.
- **v0.1.2** Tor, proxies and VPN proxies with remote DNS, DNS over HTTPS,
  generic browser identity, `--anon` that fails closed.
- **v0.2** The browser: tabs, private tabs, WebRTC guard, the local gateway
  for every tab and download, routes (direct, secure DNS, WARP, VPN proxy,
  Tor), Media panel, engine capture, yt-dlp, user scripts, settings page,
  preview, pause, resume, retry, speed limit, the new look and
  interface checks.
- **v0.3** DASH: all three layouts, previews with sound, yt-dlp DASH
  formats, and a refusal of streams with a DRM part.
- **v0.4** The privacy list, measurements, what fits from Ladybird, and the
  first part of v0.5: downloads that survive a restart and never mix, a
  downloads page, the quick bar and the new tab page. The open items under
  v0.4 above need real sites or a Windows PC and are still to do.
