# Progress

Last updated: 2 Jan 2027, by Claude in a cloud session (no Windows machine).

## Checked from end to end, branch `v0.4-checked` (2 Jan 2027)

Bristo asked to go over everything with the operational excellence skill,
look for bugs and improvements, and do what is needed. The branch starts
from `main` at `e172e64`, where 0.4.0 is merged but not released yet, so all
of this can still go into 0.4.0.

Done. The cookie, wrong bytes, stuck connection and pause faults were shown
with a test that failed before the fix. The rest got a test together with
the fix, or was seen in the real app, unless it says otherwise:

- Cookies and logins went to every server a playlist names. This is in the
  published 0.2.0 and 0.3.0 (`docs/security.md`).
- Damaged settings and dead proxies start closed, not direct.
- A route change also ends connections still being made.
- The file downloader compares every answer with its notes, and a free
  connection takes half of what the slowest has left.
- The piece downloader: byte ranges on servers without them, login pages in
  place of pieces, a second chance at the end, real gaps told from a link
  that ran out, and half the extra disk space.
- Power cut safety: bytes before notes. Not tested, it cannot be staged.
- Names, the speed limit, file names in headers, pages in old encodings,
  a size limit for every text.
- Resume right after Pause waits for its turn.
- One copy per data folder, tabs in use stay awake, Explorer's arguments,
  the mark of the web, ffmpeg without a window.
- `release.yml` publishes all four builds together or none, and CI has a
  fixed Rust version with a weekly run on the newest.

`docs/what-can-fail.md` has the scores and what is still open.

Checked: fmt, clippy with Rust 1.97, 1.101 and for Windows, 265 tests, 48
of 48 interface checks, the user script tests, and the real app under Xvfb:
damaged settings, a second start, pause and resume in a hurry (the file is
the same as the original), which tabs go to sleep, Clear data with only a
private tab open, and a 720p HLS download. Measured before and after in
`docs/performance.md`.

Not checked: anything by hand on Windows or macOS, and any real site.

Next:

1. Merge the pull request of this branch, then publish 0.4.0 (the tag
   `v0.4.0` on `main`). A cloud session may not push tags.
2. On Windows: use it for an evening, `dev page "URL" 30 0` on a VK or
   ok.ru episode, `scripts\measure.py`, and
   `osprey privacy check --dns https://dns.quad9.net/dns-query`.
3. Then ROADMAP.md, v0.5.

## Release 0.4.0 (1 Jan 2027)

Update on 2 Jan 2027: everything is merged, the tag is not there yet,
because the cloud session may not push tags.

Bristo asked to push the release. It holds PR #3 (roadmap), #4 (solid
ground) and #5 (the rebuild), merged into `main` in that order with merge
commits. Then the tag `v0.4.0` on `main` starts `release.yml`, which builds
for four systems and takes the text from `CHANGELOG.md`. If the tag or the
release is missing on GitHub, that is the step where it stopped.

Not tried before the release: this version by hand on Windows or macOS,
and the page test on real sites.

## Rebuild, branch `v0.4-rebuild` (from 30 Dec 2026)

Bristo asked to build the whole thing up again with the skills at hand: a
clean up, a check of what can fail, and a more advanced interface. The
branch starts from `v0.4-solid` (PR #4, still open).

Done:

- Clean up (slopflix). Three copies of `percent_decode` are one now, and
  two of them were wrong: one could crash on a `%` next to a letter that
  is not plain ASCII (nothing sends it one today), the other broke VPN
  proxy passwords with `+` or `&`. The unused `anyhow` crate, two mockup
  pictures, unused CSS and two test-only functions are gone or moved.
  Every text file has LF endings now except `.bat`
  (`.git-blame-ignore-revs`).
- What can go wrong with a download (operational excellence). Found by
  reading the code, the first two shown with failing tests first:
  - Two running downloads with the same file name wrote into one file.
    `names.rs` holds a name while a download runs.
  - A half file was finished with bytes of another file of that name. The
    notes next to it (`.osprey.json`) now hold the ETag and date, and the
    rest is only added when it is the same file. That also lets a fresh
    link to the same file carry on.
  - A connection that closed early could pass half a file off as whole.
  - A stream's list of pieces that changed between runs mixed old and new
    pieces (`keep_pieces_of_this_list`).
  - ffmpeg went on after a cancel, and half a video could carry the
    finished name. It now works in the pieces folder and the file is moved
    out when whole.
  - The list was lost on exit. `dlstore.rs` keeps it in `downloads.json`,
    without cookies, without private tabs, and without the address or page
    of finished ones. What was running comes back paused.
  - Two quick tries, then failed. Now six, up to a minute apart, and every
    new byte gives them back.
  - A stalled download kept showing its last speed, and carrying on showed
    a burst of speed for bytes that were already there.
  - Pieces of a cancelled download stayed on disk for good.
- `downloads.rs` is split: `player.rs` (what a request looks like),
  `dlstore.rs` (the saved list), `partmap.rs` (which parts have arrived).

- The new interface (`crates/osprey-app/ui/`), with the four themes kept:
  - A downloads page (`downloads.js`): the part map, speed over time,
    details, filters, order, search, Pause all, Resume all, Clear
    finished. The side panel keeps the short list.
  - The quick bar on Ctrl+K (`quick.js`). A page is its own web view, so
    nothing can float over it. The page moves down while the bar is open.
  - The address bar shows the site first and marks plain http.
  - A new tab page drawn in code, one scene for each theme and one for
    private tabs. Nothing on it moves.
  - `app.js` is split into `base.js`, `downloads.js`, `quick.js`, `app.js`.
  - Accessibility: axe finds nothing on 9 screens in 4 themes. It is part
    of `check.js` now and runs in CI. No screen reader was tried.
- Tried in the real app on Linux under Xvfb, with local test files:
  - A 108.6 MB file, killed with `kill -9` at about 25%, resumed, closed
    at 38%, opened again and finished. Byte for byte the same file, and
    the last run asked for exactly the missing bytes.
  - An encrypted 3 minute HLS stream in 45 pieces with separate sound,
    killed at 12 pieces. After the restart nothing was asked for until
    Resume, for more than a minute. Then only the 33 missing pieces, four
    of them from the middle on. Every frame is the same as in the stream.
  - Cancel keeps the pieces, taking it off the list deletes them. A second
    copy of the same name became `(1)`.
- Faults only the real app showed, all fixed:
  - No shortcut worked on the private start page. Tauri takes no calls
    from a data: page (`start_page_shortcut` in `main.rs`).
  - The Media panel kept media from the page before, after a typed address
    and after leaving a page that was still loading. Both are as old as
    the app (`on_page_load`, `MediaState::new_page`).
  - The words on the new tab page met the horizon with the quick bar open.
  - The part map showed full cells as half empty, and after a kill the
    list remembered 0%.
  - The new tab page used 9 % CPU when idle, twice the old one. The cause
    was `position: fixed` (`newtab.html`). It is back at 4 %, and
    `check.js` guards it.
- `osprey text` let a page send codes to the terminal (RUSTSEC-2026-0736),
  fixed with the update of html2text and `textmode::without_controls`.
- Measured old and new on the same machine: start time, download speed and
  idle CPU are level, memory is 2 to 7 MB higher (`docs/performance.md`).
- A last scan for leftovers (slopscan, cargo shear, unused styles, ids,
  functions and commands in the interface) found nothing to remove.

Not tried: anything on Windows or macOS (CI compiles and tests both), a
real site, DASH over a restart in the app (only in tests), a screen reader.

Next: Bristo tries 0.4.0 on Windows, with a download from one of his usual
sites that is closed halfway and resumed. After that ROADMAP v0.5: parts
that split again, and connections as a number.

## v0.4 Solid ground, branch `v0.4-solid` (from 7 Dec 2026)

Bristo said to carry on with the build and to drop the BM Aegis
integration for now (the roadmap already has it out). This branch starts
from `roadmap-2027` (PR #3), so it holds the roadmap too.

Done:

- The Linux capture hook ran for the first time, in this cloud session
  under Xvfb (WebKitGTK 2.52) against a local page with an MP4, an HLS
  stream and a DASH stream. HLS and DASH were captured with their real
  status and type and listed. WebKitGTK shows Referer and User-Agent but
  not Cookie, and the app's checks still sent the page's cookie from the
  tab's cookie store. CLAUDE.md has the details and the command.
- `--probe-format` falls back to a stream the app found itself when no
  yt-dlp card has that height (`test_stream` in `src/probe.rs`), and
  `dev page "URL" 30 0` passes it. Under Xvfb the real app previewed the
  local DASH stream to the end through its own preview server and saved
  it. The dev.bat change was not run (no Windows here).
- Privacy list: `osprey-core/src/outside.rs` lists every outside address
  the app contacts by itself, with when and why. `tests/outside.rs` reads
  the shipped code and fails on any address not on the list (checked by
  planting one, before and after a test module), and checks that
  `docs/privacy.md` names them all. `docs/privacy.md` is new. Settings,
  About shows the list (interface checks 18 of 18, with a screenshot).

- yt-dlp and Deno are only downloaded after a yes. `ToolsChoice` (ask,
  yes, no) in `settings.rs`, anyone who already has the tools counts as
  yes. `media::keep_tools` waits on a `Notify` instead of downloading,
  `media::fetch_tools` reports progress (`tools::refresh_with`), and the
  Media panel shows a notice that asks and then shows the progress.
  Settings, About has a switch. Interface checks 21 of 21. Under Xvfb a
  fresh start ran 15 s and made no tools folder. The yes path against
  GitHub was not run here.
- The `DownloadStyle` comments said two and six connections, the code and
  its tests use four and eight. Comments fixed.

- Half-fetched stream pieces are kept. `fetch_to_file` in `hls/mod.rs`
  writes each piece to `NNNNNN.part` as it arrives, and on a resume or a
  retry asks for the rest. It appends only when the server answers 206
  with the asked start, and starts the piece over once otherwise. Pieces
  are no longer held whole in memory. Four new tests, one stops a piece
  halfway the way a pause does and checks only the rest is asked for.
  All engine tests pass on the new path.

- Crate audit: `cargo audit` found 4 known vulnerabilities, all fixed by
  updating `url` (2.5.9), `serde_json` (1.0.157) and `cookie` (0.18.3).
  `pin-project-lite` was yanked and is updated, and `indicatif` 0.18 in
  the CLI drops the unmaintained `number_prefix` (progress bars checked
  with a real CLI download). Three warnings stay, from Tauri's own crates,
  explained in the new `docs/security.md`. CI has a new "crate security
  audit" job that fails on a vulnerability.

- Measuring: `scripts/measure.py` and `docs/performance.md` with a first
  baseline from this Linux cloud machine (release builds). `osprey get`
  matches aria2 on a held server and beats ffmpeg 3 to 6 times on streams,
  but takes about twice ffmpeg's CPU joining streams at full speed. Each
  live tab adds about 60 MB, tabs from last time cost nothing while asleep.
  The new tab page used 3.5 % CPU idle (likely the cursor, not checked).
  Both findings are in ROADMAP v0.8. For it the app got `OSPREY_TIMING`
  (prints when the window is ready, `ui_ready` in `main.rs`) and now opens
  every address on its command line in its own tab.

- Ladybird ideas (Bristo asked to use features from ladybird.org where
  possible). First one done: `tests/mangled.rs` feeds thousands of damaged
  copies of good input to the HLS parser, the DASH reader (with choose and
  preview_plan) and the sidx reader, and fails on a panic or on more than
  2 s for one input. It found four overflows (HLS byte ranges, DASH
  timeline times and piece numbers, preview bandwidth) and a pad width
  that built gigabyte strings. All fixed, with a test that fails on the old
  code. A long local run (20,000 rounds on 67 inputs, 60 of them real
  manifests) passed.
- Global Privacy Control, as Ladybird does it in place of Do Not Track.
  On by default (`gpc` in `settings.rs`), always on in private tabs, with
  a switch in the network panel's Privacy list. `scripts/gpc.js` sets
  `navigator.globalPrivacyControl` in every frame. On Windows
  `capture_win::send_gpc` adds `Sec-GPC: 1` to page and frame loads. A
  change reaches open tabs on reload (`scripts.changed()`). Under Xvfb the
  real app reported the signal from the page and from a frame, and not
  with it off. The Linux engine sent no header, as expected. The Windows
  header code was not compiled or run here, CI compiles it.
- Search engine choice, as Ladybird has. `src/search.rs` holds
  DuckDuckGo (default), Startpage, Brave Search, Mojeek and the person's
  own address with `%s`, checked before it is kept. The address bar, the
  new tab page (engine after the #) and the private new tab page (a plain
  form built for the engine) all follow it. The three new hosts are in
  `outside.rs` and `docs/privacy.md`. Unit tests, interface checks 23 of
  23, and the new tab page checked in a browser with each engine. Not run
  in the real app's new tab yet.

- A DNS-over-HTTPS server of your own, as Ladybird lets you set DNS.
  `DnsMode::Own(address)` in `osprey-core/src/privacy.rs` (no longer
  `Copy`), read from any `https://` address, with the RFC 8484 `{?dns}`
  form taken too. Given by name, the server is looked up once through
  Cloudflare's encrypted DNS, never the system resolver. The network
  panel has "My own server" under Secure DNS, and the CLI takes the
  address after `--dns`. Unit tests for reading addresses, interface
  checks 24 of 24. This cloud machine cannot reach any DNS server
  directly, so no lookup through a real server was made here (the built
  in ones fail the same way here). To try it on Windows:
  `osprey privacy check --dns https://dns.quad9.net/dns-query`.

- Found through a CI failure: a paused multi connection download carried
  on in the background. The app pauses by dropping the download, but its
  connections and its once-a-second state saver were spawned tasks, which
  do not end with it. The saver also raced the last save at the end and
  could take its file away ("No such file or directory" in CI).
  `direct::segmented` now stops the saver with a message and waits for
  it, and a `TaskGuard` ends every task of a dropped download. New test
  `a_paused_download_stops_in_the_background` fails on the old code.

- Ladybird write-up: ROADMAP.md has an "Ideas from Ladybird" table (what
  Ladybird does, where BM Osprey stands, which release), and plans in
  v0.6 (parsing in a separate helper process), v0.8 (a task manager page
  like `about:processes`), v0.9 (autoplay per site, a history page) and
  Later (Ladybird's engine). The README has a Principles section. The
  1DM+ table now says up to 6 downloads at once from Settings (10 in the
  settings file), which is what the app offers.

Next: Bristo runs `python scripts\measure.py --append docs\performance.md`
on Windows (with `pip install psutil`), and `dev page "URL" 30 0` on a VK
or ok.ru episode. Still open in v0.4: CPU with a download running and the
panel open, and the app window items PROGRESS lists as never tried.

## New roadmap, branch `roadmap-2027` (7 Dec 2026)

v0.3.0 is released (four builds, release run green). Bristo asked for a
roadmap focused on improvement, privacy, optimisation and being like 1DM+
on Android.

Done: `ROADMAP.md` rewritten. It has a table of 1DM+'s features (from its
Play Store description and FAQ) next to what BM Osprey has, then releases
v0.4 (prove and measure), v0.5 (downloads like 1DM+), v0.6 (private by
default), v0.7 (grabber like 1DM+), v0.8 (light and fast), v0.9 (browser
comforts), v1.0 (installers, signed builds, updates, languages). The old
"v0.4 BM Aegis integration" release is gone, since Osprey stays its own
app. CLAUDE.md says where the build plan stands and that ROADMAP.md sets
the order from v0.4 on. No code changed.

Checked while writing: the WebView2 settings it names
(`MemoryUsageTargetLevel`, `PreferredTrackingPreventionLevel`) are in
Microsoft's reference and not used by the app yet. yt-dlp signs its
checksum files with GPG (its `build.yml`, `public.key` in its repo).
Whether Deno signs its releases was not checked.

Next: v0.4, starting with Bristo's `dev page` run on a VK or ok.ru episode,
then the measuring script for `docs/performance.md`.

## v0.3.0, branch `v0.3-dash`: DASH (build plan item 3)

v0.2.0 is released (tag `v0.2.0`, four builds on the release page, release
run green). Bristo asked for the next update.

Done:

- `osprey-core/src/dash/mpd.rs` reads a manifest: SegmentTemplate with
  `$Number$` or `$Time$`, with or without a SegmentTimeline, SegmentList
  with addresses or byte ranges, SegmentBase or a bare BaseURL. Settings
  and BaseURLs inherit from Period down to Representation. DRM is named
  (Widevine, PlayReady, FairPlay, ClearKey). Prefixes a manifest forgets
  to declare (`mspr:`) and piece lengths like `2000000.0` are accepted.
- `dash/mod.rs` picks the video like HLS does (best at or below the
  height, MP4 before WebM at one height), the main sound track, or exactly
  the track a row names (`HlsOptions::track`, yt-dlp's `dash-<id>` too).
  Pieces go through the HLS piece downloader, whole files through the
  multi connection downloader, and `finish_stream` joins them.
- `dash/sidx.rs` reads a whole-file track's index box, and
  `dash::read_indexes` turns such tracks into byte range pieces for the
  preview, so VK and YouTube style manifests preview with sound.
- Preview: `dash::preview_plan` makes HLS playlists from the manifest and
  `Preview::open_set` serves them (`/j/<token>/<name>`), `media_preview`
  in `main.rs` uses them.
- Media panel: DASH rows send their track id, the count includes items
  under Unidentified, yt-dlp DASH formats are shown. `Target` carries
  `track` and `ext` (sound only saves as M4A, or WebM for Opus).
- yt-dlp DASH formats use `manifest_url`. Without one (manifest written
  into the page) the format is left out.
- Each quality of a stream gets its own work folder (`work_key` in
  `lib.rs`). An unfinished `osprey get --quality` stream from 0.2.0 starts
  again. The app keeps no downloads across restarts, so it is not affected.
- A stream with a part that is all DRM is refused as a whole.
- `osprey probe` lists DASH tracks.
- Version 0.3.0, CHANGELOG, ROADMAP, README, CLAUDE.md known gaps.

Checked:

- fmt, clippy with `-D warnings`, all tests (new: parser, picker, sidx,
  preview, app target and download tests, and end-to-end engine tests that
  make DASH streams with ffmpeg and check the result with ffprobe).
- The engine test for `read_indexes` checks that the byte ranges read from
  each `sidx` box are exactly the ones ffmpeg listed in its own manifest.
- Preview playlists for all four layouts played in Chrome with
  `ui/vendor/hls.min.js`: picture and sound decoded, full length, seeking
  near the end works, no hls.js errors.
- 60 sample manifests (shaka-player, dash.js, yt-dlp test data) all read
  with `osprey probe`. The three mixed clear and DRM samples are refused.
- Interface checks: 17 of 17 (two new ones for DASH rows and the count).

Not tested: a real VK or ok.ru page, the app window, and the app's preview
server playing a DASH stream (its unit test serves the playlists, but the
Chrome playback test loaded them from a plain local server).

Where it stands: PR #2 (`v0.3-dash` into main) is open and CI is green on
Windows, macOS and Linux, with ffmpeg installed on Linux so the DASH tests
really run there. The merge could not be done from the cloud session.
Bristo merges PR #2, then publishes release v0.3.0 (tag `v0.3.0` on main)
on GitHub, which starts the release build.

Next: Bristo runs `dev page` on a VK or ok.ru episode with this build and
sends the report. Then item 4 (previews that play like 1DM's).

## v0.2.0, branch `v0.2-polish` (released 3 Dec 2026)

Bristo asked for the next release: better interaction, speed and polish,
keeping the look he approved.

Done and checked with `node scripts/ui-preview/check.js OUT` (new: runs the
real `ui/` files in Chromium with the fake app in `scripts/ui-preview/mock.js`).
The old interface passes 7 of its 15 checks, the new one all 15.

- Lists update in place by key (`patch` in `app.js`), so a click across a
  progress update is no longer lost, and hover and focus stay put.
- A quality sent to the downloads keeps a tick (`sent` set), so it cannot be
  sent twice when the panel updates.
- The Media panel stays open after a download starts. A toast says it was
  added, with Show. The downloads button rings with overall progress.
- Downloads are split into In progress and Finished, with a percentage.
- Nothing animates while nothing happens. The route dot pulses twice when
  the route changes, not forever.
- The progress bar moves with a transform and no transition. Measured over
  5 s of updates: 46 ms of main thread work against 75 ms before, half the
  layout. A transform transition measured five times worse, so it is gone.
- No blur on the side panel. It sat over a still background.
- Focus ring on everything, tabs reachable by keyboard (Enter, Delete,
  arrows), names on icon buttons, theme swatches say which is chosen.
- Small text reaches 4.5 to 1. `--faint` is lighter and kept off cards.
- Two formats with the same height show their rates. "separate audio" is
  said once on the card instead of cut short on every row.
- Preview: hls.js retries, skips a piece that fails every retry, recovers
  media errors, and says why it stopped in the preview bar.
- Ctrl+J opens downloads, also from a page (`tab_shortcut` "downloads" in
  `main.rs`, `sniffer.js`). Escape closes the panel.

Release pipeline, also on this branch:

- Version 0.2.0 in `Cargo.toml`, `Cargo.lock` and `tauri.conf.json`.
  `cargo metadata --locked` agrees with the lock file.
- `release.yml`: the Intel Mac build ran on `macos-13`, which GitHub retired
  on 4 Dec 2025, so that job could never start. Now `macos-15-intel`.
  The release page takes its text from `CHANGELOG.md`.
- `icons/icon.icns` made from `osprey/brand/osprey-1024.png` with Pillow.
- CI has a new job that runs the interface checks and keeps the screenshots.
- The release workflow has never run. It runs when a `v*` tag is made.

Not tested: anything in the real app window. The preview changes and Ctrl+J
from a page need a real stream and WebView2. The Rust change is one line and
was not compiled here, CI compiles it.

## BM Osprey launch (plan: `osprey/LAUNCH.md`)

Bristo asked for steps 1 to 5 done in order, and to stop and show him
before step 6 (the new public repo).

- Step 1 done: `yt-dlp-tools` and `userscripts` squashed into main as two
  commits. Main never got commit ad428ea, which held the GPL sample scripts.
  fmt, clippy with `-D warnings` and all 145 tests pass.
- Step 2 done: BM Fetch is BM Osprey. Crates `osprey-core`, `osprey-cli`
  (binary `osprey`), `osprey-app` (binary `bm-osprey`), identifier
  `com.britmat.osprey`, data folder `bm-osprey`, downloads in
  `Downloads/BM Osprey`. `OSPREY_*` environment variables, with the old
  `BMF_*` names still read (`osprey_core::env_var`). The old data folder is
  moved on first start (`filter::home_dir`, unit test
  `old_home_folder_is_moved_once`). If the move fails, for example while the
  old browser is still open, the old folder is used as it is. Unfinished
  downloads keep working: old `.bmf.json` and `.bmf-*` work folders are
  renamed when found. The move was only tested in the unit test, not on
  Bristo's real profile.
  fmt, clippy and all 146 tests pass. Once, while the machine was busy, the
  two multi connection tests in `tests/engine.rs` failed (21.8 s run instead
  of 3 s). They passed in the three runs after. Cause not known.
- Step 3 done: the new icons from `osprey/brand/icons` are in
  `crates/osprey-app/icons`. `osprey/brand` stays in the repo. The small
  mark is in the title bar (`ui/index.html`) and on both new tab pages,
  which now use the new colours. Open: macOS `icon.icns`. The Tauri CLI is
  not installed here, so `cargo tauri icon osprey/brand/osprey-1024.png`
  still has to be run once.
- Steps 4 and 5 committed together (they change the same files), but not
  finished: they have not been run in the real app yet. See below.

### Steps 4 and 5, what is built

- `ui/index.html`, `ui/app.css`, `ui/app.js` follow `osprey/design/mockup.html`:
  the whole `:root` token block, four themes, `.calm` for Reduce effects,
  `prefers-reduced-motion`. Glass side panel 392 px wide with a 10 px gap
  (`PANEL_WIDTH` 402 in main.rs), tab strip 40 + toolbar 46 (`TOP_HEIGHT` 86).
  The route line is gone, the route pill dot pulses in the route colour.
- Media panel: groups Video, Audio, Images, Subtitles, Unidentified with
  counts, collapsible. One card per item with a picture, qualities as rows,
  best first and highlighted. Blocked items now show under Unidentified with
  the reason. Empty groups are hidden. Images and Subtitles stay empty until
  the engine collects them (plan items 7 and 2).
- Pictures: the sniffer sends the page's `og:image`, yt-dlp gives its
  thumbnail. `media_thumb` (main.rs) only accepts one of those two for that
  tab, and `Preview::open_image` (`/i/` in preview.rs) serves it only if it
  is a raster image up to 4 MB, never SVG. The content policy allows
  `img-src http://127.0.0.1:*` for this. Test: `pictures_pass_and_other_answers_do_not`.
- Downloads: glowing bar with a sheen while running, grey when paused or
  waiting, green when done, red when failed.
- Settings page (`src/prefs.rs`, gear button or Ctrl+comma, Esc closes). It
  hides the active tab while open (`layout` with `covered`). Sections:
  Downloads (folder typed as a full path, style, speed limit, downloads at
  the same time, which now really changes the queue: `Manager::set_parallel`),
  Performance (tab sleep, and on Windows only hardware acceleration and cache
  size, both passed to WebView2 at the next start, plus Clear cache through
  `ClearBrowsingData` with the disk cache kind), Privacy and network (the
  Network panel's controls, moved into the page while it is open), Ad and
  content filters (block ads, each list on or off, Update now, your own
  rules), Scripts and extensions (the script manager, moved the same way),
  Appearance (theme, Reduce effects), About (version, yt-dlp and Deno
  versions, Update now, licences, export and import). Export writes
  `BM Osprey settings.json` in the download folder, without the bypass.vip
  key unless its switch is on.
- Left out on purpose, no code behind them yet: connections per download as
  a number, carry on after a crash, tray mode, file name template, memory
  saver. Download style (Natural or Fast) stands in for connections.
- fmt, clippy and all 151 tests pass.

### Steps 4 and 5, how far it was tested

- The interface was looked at in Chrome through a local page that loads the
  real `ui/` files with fake data: Media groups and cards, Downloads bars,
  settings Downloads, Privacy and Filters sections, Ember theme. They render
  like the mock-up. That is not the real app.
- A fast profile build finished (`target/fast/bm-osprey.exe`) but was never
  started. Two helper servers were stopped by Claude Code because the
  machine ran low on memory, so the real run did not happen.
- Not tested at all: the real app window, pictures from a real page, the
  cover hiding the tab, hardware acceleration and cache arguments, Clear
  cache, export and import by real clicks, Update now for lists and tools,
  the data folder move on Bristo's real profile, macOS `icon.icns`.
- The CPU check with a download running and the panel open is not done.

## Next

1. Start `target/fast/bm-osprey.exe` with `OSPREY_HOME` set to an empty
   folder, open a page with a video, check the panel, pictures, settings
   cover, and run a probe on animekhor or anime4i to compare with older
   reports. Measure CPU with a download running and the panel open. If the
   sheen or blur costs more than a few percent, tone it down.
2. Then stop and show Bristo before step 6 (new public repo).


## Done (committed)

- On main (a18fcc6): item 1, native request capture, and the yt-dlp module.
- On branch `yt-dlp-tools`, not merged yet: first run download of yt-dlp
  and Deno, yt-dlp formats in the Media panel, and joined audio. fmt, clippy and
  all 125 tests pass.

## Item 1, tested on real pages (5 Nov, debug build)

- animekhor.one, Against the Gods S2 E31: 2 quality playlists listed.
- anime4i.com, I am Yingtai E12: 1 playlist listed, length 1098.8 s.
- ok.ru embed: DASH item stays listed as blocked until item 3, plus a
  Yandex ad shown twice.
- The animekhor run was before the last fix. It was not run again.
- VK was not tested, no current page used it.

## Item 2, what works now

- `tools.rs` downloads both tools on first run with SHA-256 checks and
  looks for updates once a day, through the gateway in the browser.
  Real run into an empty folder: yt-dlp 2026.10.26 and Deno 2.9.8 installed
  in 8 s. A second run downloaded nothing. An update was only tested on a
  local test server, not on a real new release.
- `media.rs` asks yt-dlp about a page once it has media, and shows one card
  with a row per format. Real probe of the ok.ru embed in the browser,
  through the gateway: 10 formats listed.
- A format downloaded with `osprey get` (ok.ru 144p): real file, 1098.97 s,
  h264 and aac, 29 MB against an estimate of 41 MB.

## Item 2, not done or not tested

- The new download and preview buttons on the card were never clicked. The
  probe does not press them. Bristo needs to try one.
- The first run download was tested with `osprey tools`, not by starting the
  browser, because probes skip it on purpose.
- YouTube refused with a bot check while WARP was on, so Deno is unproven.
- macOS and Linux downloads have the right names but never ran.
- See Known gaps in CLAUDE.md for no sound rows, subtitles and first run.

## Joined audio on yt-dlp cards, tested on a real page (5 Nov, debug build)

Bristo's request of 5 Nov: on yt-dlp cards a video only row downloads with
the best audio joined by ffmpeg, those rows show as having sound, audio only
rows stay separate, and the yt-dlp and HLS cards of one Dailymotion video
merge into one.

Test page: anime4i Big Brother episode 166, with `--probe-format`.

- `listed` shows one Dailymotion card with 7 formats, 2 of them audio only.
- 1080p (hls-1080-0 joined with hls-0_aac_q2): state Done, 546 MB, 1920x1080
  h264 and aac stereo, both tracks 934 s, mean volume -20.8 dB, so it has
  real sound.
- 480p: the same result, mean volume -20.8 dB.
- Preview of the 480p row: hls.js, 1 audio track, played 14.5 s in 15 s, with
  audio and video bytes decoded. The video was muted, so nobody heard it.
- The preview of the first run failed at 0 s. WebView2 156 answers "maybe"
  when asked if it can play HLS, so the panel skipped hls.js and the engine
  failed on the stream. hls.js now goes first in `startPreview`. Any other
  HLS preview on Windows had the same problem, so check this on other sites.
- fmt, clippy and all 125 tests pass. The stall seen once in
  `speed_limit_holds_for_streams` did not come back, cause still not known.

Not tested: the 1080p preview (only 480p ran after the fix), a release
build, and the real buttons. The probe calls the same functions as the card
buttons but does not click them.

## Item 6 and link bypass, on branch `userscripts` (5 Nov, debug build)

Bristo's spec is `docs/userscripts-and-bypass.md`. Done from it: section 1
(the script manager), the first bullet of section 2 (interstitial and
redirect bypass) and section 3 (bypass.vip). The other bullets of section 2
were not part of this request and are not done. Windows extensions from item
6 are done too. The branch starts from `yt-dlp-tools`, which is still not
merged.

There are 17 scripts, not 15. 7 are left out on purpose (section 4). The 10
real ones stay in `samples/userscripts` on Bristo's machine, outside git. They
are still in the history of commit ad428ea. Nothing has been pushed, the repo
has no remote.

Tested on the 10 real scripts, before the last changes below: all installed
and ran with no error, each in its own empty profile, on a real page, with
their `@require` files from the real CDNs. What "ran" proves differs.
bypass-link-redirects really redirected. x-media-downloader-zip showed its 2
menu commands. The MediaFire script removed the wall, on a local stand-in
page. The other 7 started logged out, so their download features did not run.

The automated test is now `python scripts/test_userscripts.py OUT`, with 4
small MIT scripts in `samples/test/scripts`. A cargo test checks that together
they use every feature. Latest run: 4 of 4 pass, 32 checks, on the debug exe
and on the fast profile exe.

Also tested, in the browser:

- Run twice with a restart: values kept, @connect deny, always, then no
  question, also after the restart.
- The Scripts panel by real clicks: paste and install, off and on, the reload
  note, reload brings the new script, menu buttons, link box.
- Test extension loaded, on Windows.
- `samples/test/hostile.js`: a fake token and 5 app commands were refused. It
  stole a real token, and functions outside that script's grants were still
  refused. A save name with `../../` stayed in the folder. Leaving mid save
  removed the `.part` file.

bypass.vip now: an optional key, and a switch that stays off without one. Its
address and header come from the code of their own web page.

- No key: the panel shows Open in bypass.vip when the local rules are stuck.
  Clicked in the browser: a tab opened on bypass.vip with the link in its box.
  Their page takes no link in its address, so the box is filled by BM Osprey,
  and nothing is sent until the user presses their button. That button was
  not pressed.
- Switch on with no key: no API call, same button.
- Private mode: no button, and `link_open_vip` refuses.
- With a key: a local test checks the address, the header and the link. A real
  key was never used, so a real answer has not been seen.

Fast profile: `cargo build --profile fast`, or `dev fast`. Full build with one
job at a time took 61 minutes while Chrome used most of the memory. target\fast
is 1.4 GB against 1.8 GB for target\release. A release build was not timed, so
that is not a comparison of time. target\fast is still there.

fmt, clippy and all 145 tests pass, also without `samples/userscripts`.

Not tested: the file picker and install by URL buttons, the key field in the
panel, the Update button in the browser (the update itself is tested in
`engine.rs`), GM functions in frames, macOS and Linux.

## In progress

Nothing half done. All work is committed on branch `userscripts`.

## Older next steps (before the launch plan)

1. Bristo tries the buttons on a yt-dlp card and in the Scripts panel, then
   merge `yt-dlp-tools`, then `userscripts`, into main.
2. Bristo tries the scripts logged in on X, Instagram, Telegram and DeviantArt.
3. With a real key, try one link on bypass.vip's API.
4. Pass tab cookies to yt-dlp and save subtitles. Then item 3 (DASH).
