# Changes

## Unreleased (v0.4, in progress)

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
