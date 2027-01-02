# Changes

## v0.4.0

Downloads that survive a restart, a page to manage them, and a calmer
interface. It also closes a hole in 0.2.0 and 0.3.0 that could give your
cookies for one site to another one, so please update.

### Checked from end to end

Everything was read through once more for what can go wrong.
`docs/what-can-fail.md` has the list, and `docs/security.md` the holes.

- **Cookies and logins only go to the site they belong to.** A playlist or a
  redirect could make BM Osprey send them to any other server.
- When the settings cannot be read or the saved route no longer works,
  nothing is sent until you pick one. Before, it went out directly.
- Changing the route also ends connections that were still being made, and
  importing settings puts open tabs on the new route.
- A file that changes on the server while it downloads starts again, and
  parts from the wrong place in a file are never used.
- A link that runs out near the end no longer gives a video without its
  ending that says finished. Pieces that failed get a second chance first.
- One slow or stuck connection no longer holds up the end. A free one takes
  half of what it has left. With one connection in eight much slower, a 64
  MB file took 3.0 s instead of 15.5 s on a test server.
- Downloads are safer in a power cut, streams need less room on the disk,
  and Resume right after Pause no longer starts a second file.
- Only one copy of BM Osprey runs at a time. Starting it again opens the
  address in the window you have.
- A tab that plays sound or has text you typed stays awake.
- Long titles keep their extension, and the speed limit holds when it is
  set very low.
- Text mode reads pages in older encodings.
- On Windows: Show in folder works with spaces and commas in the path, no
  black window while a video is joined, and files are marked as coming from
  the web, so Windows warns before it runs a program.

### Downloads you can trust, and a new interface

- The list of downloads is kept when you close the app. What was still
  running comes back paused, and Resume carries on with the parts already
  there. Private downloads are never written down, and the list holds no
  cookies. Settings, Downloads has a switch for it.
- Two downloads with the same name can no longer write into one file, and
  a half file is only finished with bytes of the same file.
- A file that arrives cut short is no longer passed off as whole, and the
  finished name only appears when the file is complete.
- Six tries instead of two when a connection drops, up to a minute apart.
  Every new byte gives the tries back.
- A page for downloads: a map of which parts have arrived, the speed over
  time, details, filters, order and search, and Pause all, Resume all and
  Clear finished. It works with the keyboard alone.
- Ctrl+K opens a quick bar in the address bar. It finds your tabs,
  downloads and the app's actions as you type.
- The address bar shows the site's name first and marks plain http as not
  secure.
- A new tab page with an evening sea, one for each theme and a night one
  for private tabs. Nothing on it moves.
- Every control has a name for screen readers, and every theme has
  readable contrast on the screens that were checked.
- The Media panel no longer lists media from the page before. It did when
  you typed an address, and when you left a page that was still loading.
- `osprey text` can no longer be used by a page to send codes to your
  terminal, and long addresses in its list stay on one line.
- VPN proxy passwords with `+` or `&` in them work.

### Solid ground

- yt-dlp and Deno are only downloaded after you say yes. The Media panel
  asks once and then shows the download's progress, and Settings, About
  has a switch. If you already have them, nothing changes.
- Settings, About lists every outside address BM Osprey contacts by
  itself, with when and why. `docs/privacy.md` explains what is sent,
  what is kept and what cannot be hidden, and a test keeps the list true.
- A paused or cut off HLS or DASH download keeps its half-fetched pieces
  and only fetches the rest.
- Pausing a plain file download really stops it. Before, its connections
  kept going in the background until the file was done.
- Every tab asks sites not to sell or share your data (Global Privacy
  Control). On by default, always on in private tabs, with a switch in
  the network panel.
- Searches can go to DuckDuckGo, Startpage, Brave Search, Mojeek or a
  search address of your own, in the network panel.
- Secure DNS also takes a DNS-over-HTTPS server of your own.
- The stream readers were tested with thousands of damaged files, and the
  overflows that turned up are fixed.
- Four known vulnerabilities in crates BM Osprey uses are fixed (`url`,
  `serde_json`, `cookie`), and CI now fails on any new one.
- Every web address on the command line opens in its own tab.
- For developers: `scripts/measure.py` and `docs/performance.md`, and
  `dev page "URL" 30 0` also previews and saves the stream it finds.

### What was tried

The real app was used on Linux, in a virtual screen and with local test
files. A file and an encrypted stream were both cut off in the middle,
carried on after a restart, and came out the same as the original. So did a
file that was paused and resumed three times in two seconds. The
Windows and macOS versions are built and pass the same automatic tests,
but nobody has used this version by hand there yet. It has not been tried
on real video sites or with a screen reader.

## v0.3.0

DASH streams (.mpd) can now be saved and previewed.

- All three ways a DASH manifest lists its pieces work: numbered or timed
  addresses (SegmentTemplate, with or without a timeline), plain lists of
  addresses or byte ranges (SegmentList), and tracks that are one whole
  file (SegmentBase). The video and its separate sound are joined into
  one MP4.
- The Media panel lists every quality of a DASH stream with its size, and
  each row saves exactly that quality.
- DASH previews play with sound in the panel, also when each track is one
  whole file, by reading the file's own index of pieces.
- DASH formats found by yt-dlp are listed and can be saved, with the sound
  from the same manifest.
- A sound track saved on its own is an M4A, or a WebM when it is Opus or
  Vorbis, which an M4A cannot hold.
- Two qualities of one stream no longer share a folder of pieces, so
  resuming one can never mix in pieces of the other. An unfinished
  `osprey get --quality` stream from 0.2.0 starts again from the beginning.
- The count at the top of the Media panel includes the items under
  Unidentified, so it no longer reads 0 while a card is showing.
- DRM protected DASH is refused with the name of the system, as HLS is.
  A stream with one protected part is refused as a whole, so you never
  end up with only the clear part, which is often the ads.

Tested with streams made by ffmpeg in every layout and with 60 sample
manifests published by shaka-player, dash.js and yt-dlp. Not yet tried on
VK or ok.ru pages in the app.

## v0.2.0

A steadier, lighter interface that is easier to use with a keyboard.

- Clicks on Pause, Cancel and the other download buttons are no longer
  lost when a progress update arrives at the same moment.
- A quality you sent to the downloads keeps a tick, so it cannot be sent
  twice by accident.
- The Media panel stays open after you start a download, so you can pick
  more. A message confirms it, and the downloads button shows a ring with
  the progress of everything running.
- Downloads are split into In progress and Finished, and show a percentage.
- Two qualities of the same height show their rates, so they can be told
  apart.
- Previews try a broken piece again, skip it if it still fails, and say
  why they stopped instead of sitting at 0:00.
- Ctrl+J opens the downloads, also while a page has focus. Escape closes
  the side panel.
- Nothing animates while nothing is happening, and download progress costs
  about 40% less work than before.
- A visible focus ring on every control, tabs you can reach with the
  keyboard, names for icon buttons, and small text that is easier to read.
- The macOS builds now have an app icon.

## v0.1.0

First public source. A private browser that finds the media a page plays,
shows its qualities, previews it and downloads it, with native request
capture on Windows, yt-dlp for sites it knows, user scripts, ad filters,
and Tor, WARP, VPN or encrypted DNS routes.
