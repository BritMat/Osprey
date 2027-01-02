#!/usr/bin/env python3
"""Measures BM Osprey, so every release can be compared with the last one.

What it measures:

  downloads  Speed and CPU time of `osprey get` next to curl, aria2 and
             ffmpeg, for a file, an HLS stream and a DASH stream, on a local
             server. Once at full speed, once with every connection held to
             a set rate, the way many real servers hold each connection, and
             the file once more with one connection in eight much slower.
  app        Start up time to a usable window (cold and warm), memory with
             1, 5 and 10 tabs, and CPU use while idle.

It works on Windows, macOS and Linux with Python 3.9 or newer. With psutil
installed (pip install psutil) it also measures memory, and CPU on Windows.
ffmpeg is needed for the stream tests. curl and aria2 are used when found.
On Linux with no screen it runs the app under xvfb-run.

  python scripts/measure.py                      everything, release builds
  python scripts/measure.py --skip-app           downloads only
  python scripts/measure.py --append docs/performance.md

The results are printed as a Markdown section and saved as JSON in logs/.
Nothing here contacts anything outside this computer.
"""

import argparse
import datetime
import http.server
import itertools
import json
import os
import platform
import re
import shutil
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

try:
    import psutil
except ImportError:
    psutil = None

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if os.name == "nt" else ""
MB = 1024 * 1024


# ---------------------------------------------------------------- server

def make_handler(folder, rate, uneven=False):
    """A file server with byte ranges. With `rate` (bytes a second) each
    connection is held to that speed, and with `uneven` one in eight to an
    eighth of it."""

    numbers = itertools.count()

    types = {".m3u8": "application/vnd.apple.mpegurl", ".mpd": "application/dash+xml",
             ".ts": "video/mp2t", ".m4s": "video/iso.segment", ".mp4": "video/mp4"}

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def setup(self):
            super().setup()
            slow = uneven and next(numbers) % 8 == 3
            self.rate = rate / 8 if slow else rate

        def log_message(self, *a):
            pass

        def do_HEAD(self):
            self.serve(body=False)

        def do_GET(self):
            self.server.hits.append(self.path)
            self.serve(body=True)

        def serve(self, body):
            path = (folder / self.path.split("?")[0].lstrip("/")).resolve()
            if folder not in path.parents or not path.is_file():
                self.send_error(404)
                return
            size = path.stat().st_size
            start, end, status = 0, size - 1, 200
            m = re.match(r"bytes=(\d*)-(\d*)$", self.headers.get("Range", ""))
            if m and (m.group(1) or m.group(2)):
                if m.group(1):
                    start = int(m.group(1))
                    end = min(int(m.group(2)), size - 1) if m.group(2) else size - 1
                else:
                    start = max(0, size - int(m.group(2)))
                if start > end:
                    self.send_response(416)
                    self.send_header("Content-Range", f"bytes */{size}")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                status = 206
            self.send_response(status)
            self.send_header("Content-Type", types.get(path.suffix, "application/octet-stream"))
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Length", str(end - start + 1))
            if status == 206:
                self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
            self.end_headers()
            if not body:
                return
            left = end - start + 1
            began = time.perf_counter()
            sent = 0
            with open(path, "rb") as f:
                f.seek(start)
                while left > 0:
                    chunk = f.read(min(256 * 1024, left))
                    if not chunk:
                        break
                    try:
                        self.wfile.write(chunk)
                    except (BrokenPipeError, ConnectionResetError):
                        return
                    left -= len(chunk)
                    sent += len(chunk)
                    if self.rate:
                        ahead = sent / self.rate - (time.perf_counter() - began)
                        if ahead > 0:
                            time.sleep(ahead)

    return Handler


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True
    # With Python's own 5, eight connections at once are one too many now and
    # then, and the one left out tries again a whole second later.
    request_queue_size = 64


def start_server(folder, rate, uneven=False):
    server = Server(("127.0.0.1", 0), make_handler(folder.resolve(), rate, uneven))
    server.hits = []
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, f"http://127.0.0.1:{server.server_address[1]}"


# ---------------------------------------------------------------- runs

def child_cpu():
    """CPU seconds used by finished child processes (Unix only)."""
    if os.name == "nt":
        return None
    import resource
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def run(cmd, env=None, timeout=900):
    """Runs a command and measures wall time, CPU time and peak memory."""
    env = {**os.environ, "NO_PROXY": "127.0.0.1,localhost", "no_proxy": "127.0.0.1,localhost", **(env or {})}
    cpu0 = child_cpu()
    began = time.perf_counter()
    peak = 0
    cpu_seen = None
    if psutil:
        p = psutil.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        while p.poll() is None:
            try:
                procs = [p] + p.children(recursive=True)
                peak = max(peak, sum(x.memory_info().rss for x in procs))
                if os.name == "nt":
                    t = p.cpu_times()
                    cpu_seen = t.user + t.system
            except psutil.Error:
                pass
            time.sleep(0.05)
            if time.perf_counter() - began > timeout:
                p.kill()
        err = p.stderr.read().decode(errors="replace")
        code = p.returncode
    else:
        r = subprocess.run(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=timeout)
        err, code = r.stderr.decode(errors="replace"), r.returncode
    wall = time.perf_counter() - began
    cpu1 = child_cpu()
    cpu = (cpu1 - cpu0) if cpu0 is not None else cpu_seen
    return {"ok": code == 0, "wall": wall, "cpu": cpu, "peak_mb": peak / MB if peak else None,
            "error": None if code == 0 else err.strip().splitlines()[-1:] or [f"exit {code}"]}


def best_of(n, make_cmd, out, **kw):
    """Runs `n` times and keeps the fastest run that worked."""
    best = None
    for _ in range(n):
        if out.exists():
            out.unlink()
        for leftover in out.parent.glob(".osprey-*"):
            shutil.rmtree(leftover, ignore_errors=True)
        r = run(make_cmd(), **kw)
        if r["ok"] and not out.exists():
            r["ok"], r["error"] = False, ["no output file"]
        if r["ok"]:
            r["out_mb"] = out.stat().st_size / MB
        if best is None or (r["ok"] and (not best["ok"] or r["wall"] < best["wall"])):
            best = r
    return best


def version(cmd):
    try:
        out = subprocess.run(cmd, capture_output=True, timeout=20).stdout.decode(errors="replace")
        return out.strip().splitlines()[0] if out.strip() else None
    except (OSError, subprocess.SubprocessError):
        return None


# ---------------------------------------------------------------- downloads

def make_media(folder, size_mb, ffmpeg):
    """A file of random bytes, and a 60 s video as HLS and DASH."""
    big = folder / "file.bin"
    with open(big, "wb") as f:
        for _ in range(size_mb):
            f.write(os.urandom(MB))
    if not ffmpeg:
        return False
    src = folder / "source.mp4"
    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
                    "-f", "lavfi", "-i", "testsrc2=d=60:s=1280x720:r=30",
                    "-f", "lavfi", "-i", "sine=d=60",
                    "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "12M", "-g", "60",
                    "-c:a", "aac", "-shortest", str(src)], check=True)
    (folder / "hls").mkdir()
    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", str(src), "-c", "copy",
                    "-f", "hls", "-hls_time", "4", "-hls_playlist_type", "vod",
                    str(folder / "hls" / "index.m3u8")], check=True)
    (folder / "dash").mkdir()
    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", str(src),
                    "-map", "0:v", "-map", "0:a", "-c", "copy", "-f", "dash", "-seg_duration", "4",
                    "-adaptation_sets", "id=0,streams=v id=1,streams=a",
                    str(folder / "dash" / "out.mpd")], check=True)
    return True


def measure_downloads(args, tmp):
    cli = Path(args.cli)
    curl, aria2, ffmpeg = shutil.which("curl"), shutil.which("aria2c"), shutil.which("ffmpeg")
    media = tmp / "media"
    media.mkdir()
    print(f"Making test media ({args.size_mb} MB file, 60 s 720p video)...", flush=True)
    streams = make_media(media, args.size_mb, ffmpeg)
    out = tmp / "out"
    out.mkdir()
    home = tmp / "cli-home"
    home.mkdir()
    osprey_env = {"OSPREY_HOME": str(home)}
    file_mb = (media / "file.bin").stat().st_size / MB
    stream_mb = (media / "source.mp4").stat().st_size / MB if streams else None
    results = []
    held = int(args.rate_mb * MB)
    modes = [("full speed", None, False), (f"{args.rate_mb:g} MB/s per connection", held, False),
             ("the same, 1 in 8 much slower", held, True)]
    for mode, rate, uneven in modes:
        server, base = start_server(media, rate, uneven)
        try:
            jobs = []
            f = out / "file.bin"
            jobs.append(("file", "osprey get", lambda f=f: [str(cli), "get", "--direct", "-c", "8", f"{base}/file.bin", "-o", str(f)], f, osprey_env, file_mb))
            # curl has one connection, so its time would be a matter of luck.
            if curl and not uneven:
                jobs.append(("file", "curl (1 connection)", lambda f=f: [curl, "-s", "-o", str(f), f"{base}/file.bin"], f, None, file_mb))
            if aria2:
                jobs.append(("file", "aria2 (8 connections)", lambda f=f: [aria2, "-q", "-x8", "-s8", "-k1M", "--allow-overwrite=true",
                                                                        "-d", str(f.parent), "-o", f.name, f"{base}/file.bin"], f, None, file_mb))
            if streams and not uneven:
                for kind, path in (("HLS", "hls/index.m3u8"), ("DASH", "dash/out.mpd")):
                    s = out / f"{kind.lower()}.mp4"
                    jobs.append((kind, "osprey get", lambda s=s, p=path: [str(cli), "get", "--direct", "-c", "8", f"{base}/{p}", "-o", str(s)], s, osprey_env, stream_mb))
                    jobs.append((kind, "ffmpeg -c copy", lambda s=s, p=path: [ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", f"{base}/{p}", "-c", "copy", str(s)], s, None, stream_mb))
            for what, tool, cmd, target, env, size in jobs:
                print(f"  {mode}: {what} with {tool}", flush=True)
                r = best_of(args.runs, cmd, target, env=env)
                r.update({"mode": mode, "what": what, "tool": tool, "source_mb": size,
                          "mb_per_s": size / r["wall"] if r["ok"] else None})
                results.append(r)
        finally:
            server.shutdown()
    return {"file_mb": file_mb, "stream_mb": stream_mb, "runs": results,
            "versions": {"osprey": version([str(cli), "--version"]), "curl": version([curl, "--version"]) if curl else None,
                         "aria2": version([aria2, "--version"]) if aria2 else None,
                         "ffmpeg": version([ffmpeg, "-version"]) if ffmpeg else None}}


# ---------------------------------------------------------------- app

def tree_of(proc, name):
    """The app's process and its helpers, found by name under `proc` (which
    may be a wrapper such as xvfb-run)."""
    for p in [proc] + proc.children(recursive=True):
        try:
            if p.name().lower().startswith(name):
                return [p] + p.children(recursive=True)
        except psutil.Error:
            pass
    return []


def tree_numbers(procs):
    """Memory and CPU seconds of a group of processes. Memory is PSS on
    Linux and USS elsewhere, which count memory the processes share once,
    where adding up RSS would count it in every process."""
    mem, cpu = 0, 0.0
    for p in procs:
        try:
            full = p.memory_full_info()
            mem += getattr(full, "pss", None) or full.uss
        except (psutil.Error, AttributeError):
            try:
                mem += p.memory_info().rss
            except psutil.Error:
                pass
        try:
            t = p.cpu_times()
            cpu += t.user + t.system
        except psutil.Error:
            pass
    return mem, cpu


def app_once(args, home, idle_s, open_urls=(), restore=()):
    """Starts the app, times it, and measures memory and idle CPU.
    `open_urls` open as live tabs. `restore` is saved as last session's
    tabs, which come back asleep except the first."""
    session = home / "session.json"
    if restore:
        session.write_text(json.dumps({"tabs": list(restore), "active": 0}))
    elif session.exists():
        session.unlink()
    env = {**os.environ, "OSPREY_HOME": str(home), "OSPREY_TIMING": "1",
           "NO_PROXY": "127.0.0.1,localhost", "no_proxy": "127.0.0.1,localhost"}
    cmd = [str(Path(args.app))] + list(open_urls)
    if sys.platform.startswith("linux") and not os.environ.get("DISPLAY") and shutil.which("xvfb-run"):
        cmd = ["xvfb-run", "-a", "-s", "-screen 0 1280x800x24", "dbus-run-session", "--"] + cmd
    # Both streams together: xvfb-run sends the app's errors to stdout.
    proc = psutil.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    ready_ms = None
    lines = []

    def read():
        nonlocal ready_ms
        for raw in proc.stdout:
            line = raw.decode(errors="replace")
            lines.append(line)
            m = re.search(r"osprey-timing ui-ready-ms=(\d+)", line)
            if m:
                ready_ms = int(m.group(1))

    threading.Thread(target=read, daemon=True).start()
    try:
        began = time.time()
        while ready_ms is None and time.time() - began < 60 and proc.poll() is None:
            time.sleep(0.05)
        if ready_ms is None:
            return {"ok": False, "error": "".join(lines[-3:]).strip() or "no ready line in 60 s"}
        # Let the tabs load and settle before measuring.
        time.sleep(args.settle)
        procs = tree_of(proc, Path(args.app).stem.lower())
        rss, cpu0 = tree_numbers(procs)
        time.sleep(idle_s)
        _, cpu1 = tree_numbers(procs)
        return {"ok": True, "ready_ms": ready_ms, "memory_mb": rss / MB, "processes": len(procs),
                "idle_cpu_percent": 100 * (cpu1 - cpu0) / idle_s}
    finally:
        for p in [proc] + proc.children(recursive=True):
            try:
                p.kill()
            except psutil.Error:
                pass
        proc.wait(10)


def measure_app(args, tmp):
    if not psutil:
        return {"skipped": "install psutil (pip install psutil) to measure the app"}
    if not Path(args.app).is_file():
        return {"skipped": f"no app at {args.app}, build it first (cargo build --release -p osprey-app)"}
    page = tmp / "page"
    page.mkdir()
    (page / "index.html").write_text("<!doctype html><title>Measure</title><h1>A plain page</h1><p>"
                                     + "Text to lay out. " * 200 + "</p>")
    server, base = start_server(page, None)
    urls = [f"{base}/index.html?tab={i}" for i in range(10)]
    try:
        home = tmp / "app-home"
        home.mkdir()
        print("  app: cold start", flush=True)
        cold = app_once(args, home, args.idle)
        print("  app: warm start", flush=True)
        warm = app_once(args, home, args.idle)
        tabs = {}
        for n in (1, 5, 10):
            print(f"  app: {n} tabs open", flush=True)
            server.hits.clear()
            tabs[n] = app_once(args, home, args.idle, open_urls=urls[:n])
            tabs[n]["pages_loaded"] = len(set(server.hits))
        print("  app: 10 tabs from last time", flush=True)
        server.hits.clear()
        restored = app_once(args, home, args.idle, restore=urls)
        restored["pages_loaded"] = len(set(server.hits))
        return {"cold": cold, "warm": warm, "tabs": tabs, "restored": restored,
                "memory_kind": "PSS" if sys.platform.startswith("linux") else "USS"}
    finally:
        server.shutdown()


# ---------------------------------------------------------------- report

def fmt(v, digits=1, unit=""):
    return "-" if v is None else f"{v:.{digits}f}{unit}"


def markdown(res):
    lines = [f"### {res['date']}, {res['machine']['system']}", ""]
    m = res["machine"]
    lines.append(f"{m['cpu']}, {m['cores']} cores, {fmt(m['ram_gb'], 0, ' GB')} RAM. "
                 f"BM Osprey {res['git']}. Builds: `{res['cli_build']}`, `{res['app_build']}`.")
    lines.append("")
    d = res.get("downloads")
    if d and "runs" in d:
        lines += [f"Downloads from a local server. File {d['file_mb']:.0f} MB"
                  + (f", stream 60 s of 720p, {d['stream_mb']:.0f} MB." if d["stream_mb"] else "."), "",
                  "| Server | What | Tool | Time | Speed | CPU | Peak memory |", "|---|---|---|---|---|---|---|"]
        for r in d["runs"]:
            if r["ok"]:
                lines.append(f"| {r['mode']} | {r['what']} | {r['tool']} | {fmt(r['wall'], 2, ' s')} | "
                             f"{fmt(r['mb_per_s'], 0, ' MB/s')} | {fmt(r['cpu'], 2, ' s')} | {fmt(r['peak_mb'], 0, ' MB')} |")
            else:
                lines.append(f"| {r['mode']} | {r['what']} | {r['tool']} | failed: {' '.join(r['error'] or [])[:80]} | | | |")
        lines.append("")
    a = res.get("app")
    if a:
        if "skipped" in a:
            lines += [f"App: not measured, {a['skipped']}.", ""]
        else:
            lines += [f"| App | Ready after | Memory ({a['memory_kind']}) | Processes | Pages loaded | CPU when idle |", "|---|---|---|---|---|---|"]
            rows = [("Cold start, new tab page", a["cold"]), ("Warm start, new tab page", a["warm"])]
            # Keys are numbers here and text after a trip through JSON.
            rows += [(f"{n} tab{'s' if n != 1 else ''} open", a["tabs"].get(n) or a["tabs"].get(str(n)) or {})
                     for n in (1, 5, 10)]
            rows += [("10 tabs from last time, 9 asleep", a["restored"])]
            for label, r in rows:
                if r.get("ok"):
                    lines.append(f"| {label} | {r['ready_ms']} ms | {fmt(r['memory_mb'], 0, ' MB')} | {r['processes']} | "
                                 f"{r.get('pages_loaded', '-')} | {fmt(r['idle_cpu_percent'], 1, ' %')} |")
                else:
                    lines.append(f"| {label} | failed: {r.get('error', '')[:80]} | | | | |")
            lines.append("")
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--cli", default=str(ROOT / "target" / "release" / f"osprey{EXE}"))
    ap.add_argument("--app", default=str(ROOT / "target" / "release" / f"bm-osprey{EXE}"))
    ap.add_argument("--size-mb", type=int, default=256, help="size of the test file")
    ap.add_argument("--rate-mb", type=float, default=4, help="per connection limit in the held run")
    ap.add_argument("--runs", type=int, default=2, help="runs per test, the fastest counts")
    ap.add_argument("--settle", type=float, default=5, help="seconds to let tabs load")
    ap.add_argument("--idle", type=float, default=10, help="seconds of idle CPU to measure")
    ap.add_argument("--skip-app", action="store_true")
    ap.add_argument("--skip-downloads", action="store_true")
    ap.add_argument("--append", help="add the Markdown section to this file")
    ap.add_argument("--report", help="only print the Markdown for a saved JSON file")
    args = ap.parse_args()
    if args.report:
        print(markdown(json.loads(Path(args.report).read_text())))
        return

    ram = psutil.virtual_memory().total / 1024 ** 3 if psutil else None
    res = {"date": datetime.date.today().isoformat(),
           "git": version(["git", "-C", str(ROOT), "describe", "--always", "--dirty", "--tags"]),
           "cli_build": Path(args.cli).name, "app_build": Path(args.app).name,
           "machine": {"system": f"{platform.system()} {platform.release()}", "cpu": platform.processor() or platform.machine(),
                       "cores": os.cpu_count(), "ram_gb": ram, "python": platform.python_version()}}
    with tempfile.TemporaryDirectory(prefix="osprey-measure-") as t:
        tmp = Path(t)
        if not args.skip_downloads:
            if not Path(args.cli).is_file():
                sys.exit(f"no CLI at {args.cli}, build it first (cargo build --release -p osprey-cli)")
            print("Downloads", flush=True)
            res["downloads"] = measure_downloads(args, tmp)
        if not args.skip_app:
            print("App", flush=True)
            res["app"] = measure_app(args, tmp)
    logs = ROOT / "logs"
    logs.mkdir(exist_ok=True)
    out = logs / f"measure-{datetime.datetime.now():%Y%m%d-%H%M%S}.json"
    out.write_text(json.dumps(res, indent=1, default=str))
    md = markdown(res)
    print()
    print(md)
    print(f"Saved {out}")
    if args.append:
        with open(args.append, "a", encoding="utf-8") as f:
            f.write("\n" + md + "\n")
        print(f"Added to {args.append}")


if __name__ == "__main__":
    main()
