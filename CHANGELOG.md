# Changes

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
