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
  connection, which shows what parallel connections bring. The fastest of
  two runs counts.
- **The app.** Time from start to a usable window (`OSPREY_TIMING=1` makes
  the app print it), memory of the app and its web engine processes, and
  CPU while idle over 10 s. With the new tab page, with 1, 5 and 10 live
  tabs, and with 10 tabs from last time (only the first wakes up). Memory
  is PSS on Linux and USS elsewhere, so memory the processes share is
  counted once. The pages are a plain local page.
- **Size.** The release downloads and the built programs.

The numbers depend on the machine. Compare runs from the same machine only.

## Results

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
