# What can fail

On 2 Jan 2027 the whole of BM Osprey was read through once with one
question: what goes wrong here, and would anybody notice? This is the list,
worst first. What is not fixed yet is at the end.

S is how bad it is, O how often it is to be expected and D how hard it is to
notice, each from 1 to 10. **All scores are estimates.** There are no counts
of real failures yet, and bug reports would replace them. The full table,
with causes, is `what-can-fail.csv`.

| What goes wrong | S, O, D before | What stops it now | S, O, D now |
|---|---|---|---|
| A playlist names pieces on another server, and that server gets your cookies for this one. In 0.2.0 and 0.3.0 | 9, 4, 9 | Each address only gets what belongs to it | 9, 1, 3 |
| Damaged settings start with a direct connection, past your VPN or Tor | 9, 2, 9 | The connection is closed until you pick one | 9, 1, 2 |
| A file changes on the server halfway, or the server answers with another part | 8, 2, 9 | Every answer is compared, and the download starts again | 8, 1, 2 |
| A power cut leaves notes of bytes that never reached the disk | 8, 2, 9 | The bytes go first. This cannot be staged here, so it is not tested | 8, 1, 8 |
| A link runs out near the end, and the missing end counts as short gaps | 7, 5, 6 | A piece that worked is asked for again. If it is refused too, the download stops and says so | 7, 2, 2 |
| A route change misses a connection that was still being made | 7, 3, 8 | Those end as well | 7, 1, 3 |
| Two copies of the app write the same lists | 6, 5, 7 | One copy per data folder. The second hands over its addresses | 6, 1, 2 |
| A background tab goes to sleep with typed text in it, or while it plays | 6, 5, 7 | It stays awake. Frames of other sites cannot be looked into | 6, 2, 6 |
| A server without byte ranges gives the whole file for every piece | 6, 3, 8 | The right slice is taken | 6, 1, 2 |
| An endless answer fills the memory | 6, 3, 7 | Checks stop at 64 KB, texts at 32 MB | 6, 1, 2 |
| A long title loses its extension, or the name is refused | 5, 4, 4 | The title is shortened, never the extension | 5, 1, 2 |
| A stream needs three times its size on disk | 5, 5, 3 | Twice, as the pieces go before ffmpeg runs | 5, 3, 3 |
| One slow connection holds up the end | 4, 7, 2 | A free one takes half of what is left | 4, 2, 2 |
| One build fails and the release goes out without it | 4, 3, 4 | One last job publishes all files together | 4, 1, 2 |

## Still open

- **Nobody has used this version by hand on Windows**, the main system (7,
  5, 6). CI builds and tests it there. Using it for an evening is the check
  that counts most before telling people about it.
- macOS cannot be asked whether a tab plays sound, so there a tab can still
  go to sleep while it plays.
- On Linux the engine reports a frame that goes to another address the same
  way as the page itself. Such a frame resets the tab's list of scripts and
  stops a file the page was saving.
- yt-dlp and Deno are checked against a sum from the same place they come
  from (`security.md`).
