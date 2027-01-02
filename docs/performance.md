# Performance

Numbers for each release, so a new one can be compared with the last. They
come from `scripts/measure.py`, which anyone can run again:

```
cargo build --release -p osprey-app -p osprey-cli
python scripts/measure.py --append docs/performance.md
```

It needs Python 3.9 or newer, and `pip install psutil` for memory and
(on Windows) CPU. ffmpeg is needed for the stream tests, curl and aria2 are
compared when they are found. On Linux with no screen it runs the app under
`xvfb-run`.

## What is measured

- **Downloads.** A 256 MB file and a 60 s 720p video (as HLS and as DASH)
  from a local server, with `osprey get` next to curl, aria2 and ffmpeg.
  First at full speed, which shows how much CPU each tool needs. Then with
  every connection held to 4 MB/s, the way many real servers treat each
  connection, which shows what parallel connections bring. Then the file
  once more with one connection in eight at an eighth of that, which shows
  whether a slow one holds up the rest. The fastest of two runs counts.
- **The app.** Time from start to a usable window (`OSPREY_TIMING=1` makes
  the app print it), memory of the app and its web engine processes, and
  CPU while idle over 10 s. With the new tab page, with 1, 5 and 10 live
  tabs, and with 10 tabs from last time (only the first wakes up). Memory
  is PSS on Linux and USS elsewhere, so memory the processes share is
  counted once. The pages are a plain local page.
- **Size.** The release downloads and the built programs.

The numbers depend on the machine. Compare runs from the same machine only.

## Results

### 2 Jan 2027, Linux cloud machine (parts that split again)

x86_64, 2 cores. The version before (`e172e64`, `main`) was measured right
before the new one (`4db4a5a`), on the same machine. File 64 MB, stream 60 s
of 720p, the fastest of three runs.

| Server | What | Before | After | aria2 |
|---|---|---|---|---|
| full speed | file | 0.11 s | 0.16 s | 0.21 s |
| full speed | HLS | 1.27 s | 1.46 s | - |
| full speed | DASH | 1.22 s | 1.28 s | - |
| 4 MB/s per connection | file | 1.98 s | 1.99 s | 2.03 s |
| 4 MB/s per connection | HLS | 4.15 s | 4.20 s | - |
| 4 MB/s per connection | DASH | 3.89 s | 4.12 s | - |
| the same, 1 in 8 much slower | file | 15.53 s | 3.03 s | 3.60 s |

- A free connection takes half of what the slowest one has left. On a server
  where the eight connections ran between 1 and 6 MB/s, a 128 MB file went
  from 16.7 s to 5.9 s.
- The small losses at full speed are the price of a power cut that cannot
  hurt: the bytes have to reach the disk before the notes about them. That
  depends on the disk, and an old hard drive may need more. Not measured.
- CPU and memory stayed the same. The start takes 1.04 to 1.09 s and memory
  with 10 tabs is 1080 MB, both as on 30 Dec.
- The test server of `measure.py` used to leave one of eight connections
  out now and then, which then came a second later. Older numbers for the
  held server can be up to a second too high.

### 30 Dec 2026, Linux cloud machine (the rebuild)

x86_64, 2 cores, 8 GB RAM. The old version (v0.3.0-14-g91947b1, branch
`v0.4-solid`) was built and measured again on the same machine half an hour
before, so the two can be compared. Downloads measured at `b734b17`, the
app one commit later.

| Server | What | Tool | Time | Speed | CPU | Peak memory |
|---|---|---|---|---|---|---|
| full speed | file | osprey get | 0.22 s | 1147 MB/s | 0.22 s | 30 MB |
| full speed | file | curl (1 connection) | 0.22 s | 1150 MB/s | 0.18 s | 10 MB |
| full speed | file | aria2 (8 connections) | 0.55 s | 466 MB/s | 0.30 s | 23 MB |
| full speed | HLS | osprey get | 1.03 s | 84 MB/s | 1.09 s | 85 MB |
| full speed | HLS | ffmpeg -c copy | 0.43 s | 201 MB/s | 0.49 s | 62 MB |
| full speed | DASH | osprey get | 1.03 s | 84 MB/s | 0.90 s | 81 MB |
| full speed | DASH | ffmpeg -c copy | 0.32 s | 267 MB/s | 0.31 s | 57 MB |
| 4 MB/s per connection | file | osprey get | 7.99 s | 32 MB/s | 0.39 s | 27 MB |
| 4 MB/s per connection | file | curl (1 connection) | 63.98 s | 4 MB/s | 0.35 s | 10 MB |
| 4 MB/s per connection | file | aria2 (8 connections) | 8.14 s | 31 MB/s | 0.34 s | 23 MB |
| 4 MB/s per connection | HLS | osprey get | 4.06 s | 21 MB/s | 1.38 s | 84 MB |
| 4 MB/s per connection | HLS | ffmpeg -c copy | 11.97 s | 7 MB/s | 0.75 s | 62 MB |
| 4 MB/s per connection | DASH | osprey get | 3.89 s | 22 MB/s | 1.09 s | 79 MB |
| 4 MB/s per connection | DASH | ffmpeg -c copy | 21.25 s | 4 MB/s | 0.52 s | 59 MB |

Downloads take the same time and memory as in the old version, within the
swing between runs.

| App | Ready after, old | new | Memory, old | new | Idle CPU, old | new |
|---|---|---|---|---|---|---|
| Cold start, new tab page | 1463 ms | 1028 ms | 505 MB | 511 MB | 4.1 % | 4.0 % |
| Warm start, new tab page | 1022 ms | 995 ms | 507 MB | 514 MB | 4.2 % | 4.5 % |
| 1 tab open | 1018 ms | 1055 ms | 490 MB | 492 MB | 0.5 % | 0.2 % |
| 5 tabs open | 999 ms | 958 ms | 752 MB | 755 MB | 0.4 % | 0.1 % |
| 10 tabs open | 1053 ms | 1053 ms | 1074 MB | 1080 MB | 0.3 % | 0.3 % |
| 10 tabs from last time, 9 asleep | 1020 ms | 1092 ms | 491 MB | 494 MB | 0.1 % | 0.2 % |

Each start was measured once, so the times swing by a tenth of a second or
more. Read them as "no slower", not as faster. Memory is 2 to 7 MB higher.
`bm-osprey` is 22.9 MB, 0.4 MB more, and `osprey` 15.1 MB.

What makes the new tab page use CPU when idle was a guess in the first run
and is measured now:

- It is the blinking cursor. Without focus in the search box the page uses
  0.1 %.
- The first version of the new page used 9 %, twice the old one. The cause
  was `position: fixed`, which makes WebKit repaint more for each blink.
  With `absolute` it looks the same and uses 4 %. The interface checks now
  refuse a fixed element on that page.
- Hiding the cursor with `caret-color` does not help, WebKit repaints
  anyway. A read-only box does (0.1 %), but the first letter typed could
  get lost with some keyboards, so that is not done.

This is with a processor doing the drawing. A PC with a graphics card may
differ, and Windows uses another engine. Neither was measured.

### 7 Dec 2026, Linux cloud machine (first baseline)

x86_64, 2 cores, 8 GB RAM. BM Osprey v0.3.0-7-gccbf7cc-dirty. Builds: `osprey`, `bm-osprey`.

Downloads from a local server. File 256 MB, stream 60 s of 720p, 87 MB.

| Server | What | Tool | Time | Speed | CPU | Peak memory |
|---|---|---|---|---|---|---|
| full speed | file | osprey get | 0.22 s | 1143 MB/s | 0.23 s | 32 MB |
| full speed | file | curl (1 connection) | 0.21 s | 1219 MB/s | 0.19 s | 10 MB |
| full speed | file | aria2 (8 connections) | 0.80 s | 319 MB/s | 0.32 s | 24 MB |
| full speed | HLS | osprey get | 1.04 s | 84 MB/s | 1.07 s | 89 MB |
| full speed | HLS | ffmpeg -c copy | 0.47 s | 186 MB/s | 0.49 s | 63 MB |
| full speed | DASH | osprey get | 1.00 s | 87 MB/s | 0.85 s | 85 MB |
| full speed | DASH | ffmpeg -c copy | 0.42 s | 208 MB/s | 0.40 s | 58 MB |
| 4 MB/s per connection | file | osprey get | 8.02 s | 32 MB/s | 0.36 s | 29 MB |
| 4 MB/s per connection | file | curl (1 connection) | 63.96 s | 4 MB/s | 0.30 s | 10 MB |
| 4 MB/s per connection | file | aria2 (8 connections) | 8.33 s | 31 MB/s | 0.27 s | 23 MB |
| 4 MB/s per connection | HLS | osprey get | 3.99 s | 22 MB/s | 1.21 s | 86 MB |
| 4 MB/s per connection | HLS | ffmpeg -c copy | 11.95 s | 7 MB/s | 0.64 s | 63 MB |
| 4 MB/s per connection | DASH | osprey get | 3.77 s | 23 MB/s | 0.88 s | 81 MB |
| 4 MB/s per connection | DASH | ffmpeg -c copy | 21.18 s | 4 MB/s | 0.40 s | 58 MB |

| App | Ready after | Memory (PSS) | Processes | Pages loaded | CPU when idle |
|---|---|---|---|---|---|
| Cold start, new tab page | 1015 ms | 505 MB | 5 | - | 3.5 % |
| Warm start, new tab page | 971 ms | 506 MB | 5 | - | 3.5 % |
| 1 tab open | 1056 ms | 488 MB | 5 | 1 | 0.1 % |
| 5 tabs open | 947 ms | 744 MB | 9 | 5 | 0.2 % |
| 10 tabs open | 1020 ms | 1056 MB | 14 | 10 | 0.2 % |
| 10 tabs from last time, 9 asleep | 1005 ms | 490 MB | 5 | 1 | 0.1 % |

Sizes for v0.3.0, in MB of 1024 × 1024 bytes like the tables: release
downloads 14.5 MB (Windows zip), 14.6 MB (Linux), 15.4 MB (Intel Mac) and
14.8 MB (Apple Silicon Mac). Built on Linux: `bm-osprey` 22.5 MB and
`osprey` 15.0 MB.

What this first run shows, and what v0.8 can work on:

- With servers that hold each connection, `osprey get` matches aria2 on a
  file (32 against 31 MB/s, the ceiling of 8 connections at 4 MB/s), and
  is 3 to 6 times faster than ffmpeg on HLS and DASH.
- At full speed, streams take about twice the CPU of ffmpeg (1.07 s
  against 0.49 s for 87 MB of HLS). The pieces are written, joined, then
  copied again by ffmpeg. Joining with fewer copies is the clear target.
- The new tab page uses 3.5 % CPU when idle, a plain page 0.1 %. The page
  has no animation or timer. The likely cause is the blinking cursor in its
  search box, which has focus, redrawn in software under Xvfb. Not checked
  further, and Windows with a graphics card may differ.
- Each extra live tab adds about 60 MB. Tabs from last time cost nothing
  until they are opened, since they come back asleep.

This machine is a cloud Linux box with 2 cores, no graphics card (Xvfb
draws in software) and WebKitGTK. Windows numbers, where most use happens,
are still to be measured on Bristo's PC.
