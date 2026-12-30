//! Downloads that share a file name, and downloads that carry on. A file
//! must never end up with bytes from another one.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use osprey_core::{fetch, progress, FetchOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone)]
struct Item {
    body: Vec<u8>,
    etag: Option<&'static str>,
    /// Wait this long between blocks of 64 KB.
    pace: Duration,
    /// Stop sending after this many bytes, like a cut connection.
    cut: Option<usize>,
    /// Close there instead of going quiet.
    hang_up: bool,
    /// Send parts only this many times, then always the whole file.
    parts: usize,
}

fn item(body: Vec<u8>) -> Item {
    Item {
        body,
        etag: None,
        pace: Duration::ZERO,
        cut: None,
        hang_up: false,
        parts: usize::MAX,
    }
}

/// Every request seen: path with query, and the Range header.
type Log = Arc<Mutex<Vec<(String, String)>>>;

async fn serve(items: HashMap<&'static str, Item>) -> (SocketAddr, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let log: Log = Arc::default();
    let seen = log.clone();
    let items = Arc::new(items);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (items, seen) = (items.clone(), seen.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let target = head.split(' ').nth(1).unwrap_or("/").to_string();
                let range = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("range: ")
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                seen.lock().unwrap().push((target.clone(), range.clone()));
                let path = target.split('?').next().unwrap();
                let Some(it) = items.get(path) else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    return;
                };
                let len = it.body.len();
                let asked = seen
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(t, _)| *t == target)
                    .count();
                let whole = asked > it.parts;
                let (a, b) = range
                    .strip_prefix("bytes=")
                    .filter(|_| !whole)
                    .and_then(|r| r.split_once('-'))
                    .map(|(a, b)| {
                        let a: usize = a.parse().unwrap();
                        (a, b.parse::<usize>().unwrap_or(len - 1).min(len - 1))
                    })
                    .unwrap_or((0, len - 1));
                let part = &it.body[a..=b];
                let tag = it
                    .etag
                    .map(|e| format!("ETag: {e}\r\n"))
                    .unwrap_or_default();
                let status = if whole {
                    "200 OK\r\n".to_string()
                } else {
                    format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{len}\r\n")
                };
                let kind = if path.ends_with(".m3u8") {
                    "application/vnd.apple.mpegurl"
                } else {
                    "application/octet-stream"
                };
                let head = format!(
                    "HTTP/1.1 {status}Content-Type: {kind}\r\nContent-Length: {}\r\n{tag}\
                     Connection: close\r\n\r\n",
                    part.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let mut sent = 0;
                for block in part.chunks(64 * 1024) {
                    if it.cut.is_some_and(|c| sent >= c) {
                        if it.hang_up {
                            return;
                        }
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    }
                    if sock.write_all(block).await.is_err() {
                        return;
                    }
                    sent += block.len();
                    if !it.pace.is_zero() {
                        tokio::time::sleep(it.pace).await;
                    }
                }
            });
        }
    });
    (addr, log)
}

fn body(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i % 249) as u8 ^ seed).collect()
}

fn into(dir: &Path) -> FetchOptions {
    FetchOptions {
        output: Some(dir.to_path_buf()),
        ..Default::default()
    }
}

/// The names in a folder, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    n.sort();
    n
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_downloads_with_one_name_stay_apart() {
    for size in [3 * 1024 * 1024, 600 * 1024] {
        let slow = |seed| Item {
            pace: Duration::from_millis(15),
            ..item(body(size, seed))
        };
        let (addr, _) = serve(HashMap::from([
            ("/a/video.mp4", slow(1)),
            ("/b/video.mp4", slow(2)),
        ]))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let opts = into(dir.path());
        let (ua, ub) = (
            format!("http://{addr}/a/video.mp4"),
            format!("http://{addr}/b/video.mp4"),
        );
        let (a, b) = tokio::join!(
            fetch(&ua, &opts, progress::silent()),
            fetch(&ub, &opts, progress::silent())
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_ne!(a, b, "both were saved as {}", a.display());
        assert!(
            std::fs::read(&a).unwrap() == body(size, 1),
            "{size}: a is damaged"
        );
        assert!(
            std::fs::read(&b).unwrap() == body(size, 2),
            "{size}: b is damaged"
        );
        assert_eq!(names(dir.path()), ["video (1).mp4", "video.mp4"]);
    }
}

/// Starts a download and drops it after `ms`, the way a pause does.
async fn stop_after(ms: u64, url: &str, opts: &FetchOptions) {
    let r = tokio::time::timeout(
        Duration::from_millis(ms),
        fetch(url, opts, progress::silent()),
    )
    .await;
    assert!(r.is_err(), "it should still have been running: {r:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_half_file_is_never_finished_with_another_ones_bytes() {
    for size in [3 * 1024 * 1024, 600 * 1024] {
        let (addr, _) = serve(HashMap::from([
            (
                "/a/clip.mp4",
                Item {
                    cut: Some(256 * 1024),
                    ..item(body(size, 1))
                },
            ),
            ("/b/clip.mp4", item(body(size, 2))),
        ]))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let opts = into(dir.path());
        stop_after(700, &format!("http://{addr}/a/clip.mp4"), &opts).await;
        let b = fetch(
            &format!("http://{addr}/b/clip.mp4"),
            &opts,
            progress::silent(),
        )
        .await
        .unwrap();
        assert!(
            std::fs::read(&b).unwrap() == body(size, 2),
            "{size}: b holds bytes of a"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fresh_link_carries_on_and_a_changed_file_starts_over() {
    let size = 3 * 1024 * 1024;
    let halfway = |seed, etag| Item {
        cut: Some(1024 * 1024),
        etag: Some(etag),
        ..item(body(size, seed))
    };
    let dir = tempfile::tempdir().unwrap();
    let mut opts = into(dir.path());
    opts.direct.connections = 1;
    let name = "/v/film.mp4";

    let (addr, _) = serve(HashMap::from([(name, halfway(1, "\"one\""))])).await;
    // The same address every time, so only the token in it changes.
    let link = |token: u32| format!("http://{addr}{name}?token={token}");
    stop_after(1800, &link(1), &opts).await;
    let kept = std::fs::read(dir.path().join("film.mp4.part")).unwrap();
    assert!(kept[..512 * 1024] == body(size, 1)[..512 * 1024]);

    // The rest from a new link to the same file: the start is not asked
    // for again. Both servers must answer at one address, so the first
    // server gets its limit taken off by way of a second item.
    let state = dir.path().join("film.mp4.osprey.json");
    let notes = std::fs::read_to_string(&state).unwrap();
    let (addr2, log) = serve(HashMap::from([(
        name,
        Item {
            etag: Some("\"one\""),
            ..item(body(size, 1))
        },
    )]))
    .await;
    let moved = notes.replace(&addr.to_string(), &addr2.to_string());
    std::fs::write(&state, &moved).unwrap();
    std::fs::copy(dir.path().join("film.mp4.part"), dir.path().join("copy")).unwrap();
    let done = fetch(
        &format!("http://{addr2}{name}?token=2"),
        &opts,
        progress::silent(),
    )
    .await
    .unwrap();
    assert_eq!(done, dir.path().join("film.mp4"));
    assert!(std::fs::read(&done).unwrap() == body(size, 1));
    let ranges: Vec<String> = log.lock().unwrap().iter().map(|(_, r)| r.clone()).collect();
    assert_eq!(ranges.len(), 2, "{ranges:?}");
    assert!(
        !ranges[1].starts_with("bytes=0-"),
        "started over: {ranges:?}"
    );

    // The same half file again, but the server has a new version of it.
    std::fs::remove_file(&done).unwrap();
    let (addr3, _) = serve(HashMap::from([(
        name,
        Item {
            etag: Some("\"two\""),
            ..item(body(size, 9))
        },
    )]))
    .await;
    std::fs::rename(dir.path().join("copy"), dir.path().join("film.mp4.part")).unwrap();
    std::fs::write(&state, notes.replace(&addr.to_string(), &addr3.to_string())).unwrap();
    let done = fetch(
        &format!("http://{addr3}{name}?token=1"),
        &opts,
        progress::silent(),
    )
    .await
    .unwrap();
    assert!(
        std::fs::read(&done).unwrap() == body(size, 9),
        "two versions got mixed"
    );
    assert_eq!(names(dir.path()), ["film.mp4"], "nothing is left behind");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_that_stops_sending_parts_still_gives_the_file() {
    let size = 3 * 1024 * 1024;
    let (addr, _) = serve(HashMap::from([(
        "/v/odd.mp4",
        Item {
            parts: 1,
            ..item(body(size, 5))
        },
    )]))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let done = fetch(
        &format!("http://{addr}/v/odd.mp4"),
        &into(dir.path()),
        progress::silent(),
    )
    .await
    .unwrap();
    assert!(std::fs::read(&done).unwrap() == body(size, 5));
    assert_eq!(names(dir.path()), ["odd.mp4"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn half_a_file_is_not_passed_off_as_whole() {
    let (addr, _) = serve(HashMap::from([(
        "/v/short.mp4",
        Item {
            parts: 0,
            cut: Some(128 * 1024),
            hang_up: true,
            ..item(body(600 * 1024, 5))
        },
    )]))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let r = fetch(
        &format!("http://{addr}/v/short.mp4"),
        &into(dir.path()),
        progress::silent(),
    )
    .await;
    assert!(r.is_err(), "{r:?}");
    assert!(!names(dir.path()).contains(&"short.mp4".to_string()));
}

/// A playlist of `n` pieces of `secs` seconds each.
fn playlist(n: usize, secs: f32) -> Vec<u8> {
    let mut t = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    for i in 0..n {
        t += &format!("#EXTINF:{secs:.3},\n/s/{i}.ts\n");
    }
    (t + "#EXT-X-ENDLIST\n").into_bytes()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_stream_twice_at_once_does_not_share_a_folder() {
    let piece = |seed| Item {
        pace: Duration::from_millis(20),
        ..item(body(200 * 1024, seed))
    };
    let (addr, _) = serve(HashMap::from([
        ("/s/list.m3u8", item(playlist(3, 4.0))),
        ("/s/0.ts", piece(1)),
        ("/s/1.ts", piece(2)),
        ("/s/2.ts", piece(3)),
    ]))
    .await;
    let dir = tempfile::tempdir().unwrap();
    let opts = into(dir.path());
    let url = format!("http://{addr}/s/list.m3u8");
    let places: Arc<Mutex<Vec<_>>> = Arc::default();
    let watch = |p: Arc<Mutex<Vec<_>>>| -> osprey_core::ProgressFn {
        Arc::new(move |e| {
            if let osprey_core::Progress::Place { file, leftovers } = e {
                p.lock().unwrap().push((file, leftovers));
            }
        })
    };
    let (a, b) = tokio::join!(
        fetch(&url, &opts, watch(places.clone())),
        fetch(&url, &opts, watch(places.clone()))
    );
    // These pieces are not real video, so ffmpeg refuses them and the raw
    // stream is kept. What counts here is that every byte is right.
    let want: Vec<u8> = [1, 2, 3]
        .iter()
        .flat_map(|s| body(200 * 1024, *s))
        .collect();
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a, b);
    assert!(std::fs::read(&a).unwrap() == want && std::fs::read(&b).unwrap() == want);
    let p = places.lock().unwrap();
    assert!(p[0].0 != p[1].0 && p[0].1 != p[1].1, "{p:?}");
    assert_eq!(names(dir.path()).len(), 2, "{:?}", names(dir.path()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pieces_from_another_list_are_not_reused() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let opts = osprey_core::HlsOptions::default();
    let client = osprey_core::build_client(&Default::default()).unwrap();
    for (secs, seed) in [(4.0, 1u8), (4.0, 1), (3.0, 7)] {
        let (addr, log) = serve(HashMap::from([
            ("/s/list.m3u8", item(playlist(2, secs))),
            ("/s/0.ts", item(body(9000, seed))),
            ("/s/1.ts", item(body(9000, seed + 1))),
        ]))
        .await;
        let had = work.exists();
        let out = osprey_core::hls::download(
            client.clone(),
            &format!("http://{addr}/s/list.m3u8"),
            &work,
            &opts,
            progress::silent(),
        )
        .await
        .unwrap();
        let want: Vec<u8> = [seed, seed + 1]
            .iter()
            .flat_map(|s| body(9000, *s))
            .collect();
        assert!(
            std::fs::read(&out.video).unwrap() == want,
            "{secs} s pieces"
        );
        let pieces = log
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p.ends_with(".ts"))
            .count();
        let expected = if had && secs == 4.0 { 0 } else { 2 };
        assert_eq!(pieces, expected, "{secs} s pieces, had some: {had}");
    }
}
