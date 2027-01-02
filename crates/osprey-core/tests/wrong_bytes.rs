//! Servers that do not do what they were asked. Whatever they send, a
//! finished file is the right file, or the download says it failed.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use osprey_core::{
    build_client, fetch, hls, inspect, progress, DirectOptions, Error, FetchOptions, HlsOptions,
    RequestOptions,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What a request asked for.
struct Asked {
    path: String,
    /// First and last byte, when a range was asked for.
    range: Option<(usize, Option<usize>)>,
    /// How many requests for this path came before.
    nth: usize,
}

type Answer = (u16, String, Vec<u8>);

async fn server(answer: impl Fn(Asked) -> Answer + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let answer = Arc::new(answer);
    let seen: Arc<Mutex<Vec<String>>> = Default::default();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (answer, seen) = (answer.clone(), seen.clone());
            tokio::spawn(async move {
                let Some((path, range)) = read_head(&mut sock).await else {
                    return;
                };
                let nth = {
                    let mut seen = seen.lock().unwrap();
                    seen.push(path.clone());
                    seen.iter().filter(|p| **p == path).count() - 1
                };
                let (status, extra, body) = answer(Asked { path, range, nth });
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&body).await;
            });
        }
    });
    base
}

async fn read_head(sock: &mut TcpStream) -> Option<(String, Option<(usize, Option<usize>)>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let path = head.split(' ').nth(1)?.to_string();
    let range = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        let v = v.trim().strip_prefix("bytes=")?;
        let (a, b) = v.split_once('-')?;
        k.eq_ignore_ascii_case("range")
            .then(|| Some((a.parse().ok()?, b.parse().ok())))?
    });
    Some((path, range))
}

fn bytes(len: usize, seed: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i * 7 + i / 251 + seed) % 256) as u8)
        .collect()
}

/// A right answer: the part asked for, or everything.
fn right(body: &[u8], a: &Asked, mark: &str) -> Answer {
    match a.range {
        Some((from, to)) => {
            let to = to.unwrap_or(body.len() - 1).min(body.len() - 1);
            let extra = format!("Content-Range: bytes {from}-{to}/{}\r\n{mark}", body.len());
            (206, extra, body[from..=to].to_vec())
        }
        None => (200, mark.to_string(), body.to_vec()),
    }
}

fn into(dir: &std::path::Path) -> FetchOptions {
    FetchOptions {
        output: Some(dir.join("out.bin")),
        direct: DirectOptions {
            connections: 4,
            min_split_size: 1024,
            retries: 1,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn no_retries() -> HlsOptions {
    HlsOptions {
        retries: 0,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_part_from_the_wrong_place_is_not_used() {
    let body = bytes(400_000, 0);
    let served = body.clone();
    let base = server(move |a| {
        // The second part always comes from the start of the file, as some
        // caches do, and the answer even says so.
        if a.range
            .is_some_and(|(from, _)| (100_000..200_000).contains(&from))
        {
            let extra = "Content-Range: bytes 0-99999/400000\r\n".to_string();
            return (206, extra, served[..100_000].to_vec());
        }
        right(&served, &a, "")
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    // A failure is fine. A finished file with the wrong bytes is not.
    if let Ok(path) = fetch(
        &format!("{base}/f.bin"),
        &into(dir.path()),
        progress::silent(),
    )
    .await
    {
        assert!(
            std::fs::read(path).unwrap() == body,
            "wrong bytes in a finished file"
        );
    }
}

#[tokio::test]
async fn a_file_that_changes_halfway_is_never_a_mix() {
    let (old, new) = (bytes(400_000, 0), bytes(400_000, 99));
    let (o, n) = (old.clone(), new.clone());
    let base = server(move |a| {
        // The server gets a new version after three answers.
        if a.nth < 3 {
            right(&o, &a, "ETag: \"old\"\r\n")
        } else {
            right(&n, &a, "ETag: \"new\"\r\n")
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/f.bin");
    let mut done = None;
    for _ in 0..3 {
        if let Ok(p) = fetch(&url, &into(dir.path()), progress::silent()).await {
            done = Some(p);
            break;
        }
    }
    let got = std::fs::read(done.expect("another try gets the new version")).unwrap();
    assert!(got == old || got == new, "a mix of two versions");
}

fn playlist(lines: &str) -> Vec<u8> {
    format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n{lines}#EXT-X-ENDLIST\n").into_bytes()
}

#[tokio::test]
async fn a_stream_in_one_file_works_on_a_server_without_ranges() {
    let all = bytes(3000, 1);
    let served = all.clone();
    let list = playlist(
        "#EXTINF:4,\n#EXT-X-BYTERANGE:1000@0\nall.ts\n#EXTINF:4,\n#EXT-X-BYTERANGE:1000@1000\nall.ts\n\
         #EXTINF:4,\n#EXT-X-BYTERANGE:1000@2000\nall.ts\n",
    );
    let base = server(move |a| match a.path.as_str() {
        "/l.m3u8" => (200, String::new(), list.clone()),
        _ => (200, String::new(), served.clone()),
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = build_client(&RequestOptions::default()).unwrap();
    let out = hls::download(
        client,
        &format!("{base}/l.m3u8"),
        dir.path(),
        &no_retries(),
        progress::silent(),
    )
    .await;
    let got = std::fs::read(out.unwrap().video).unwrap();
    assert!(
        got == all,
        "got {} bytes, not the 3000 of the stream",
        got.len()
    );
}

fn hundred() -> Vec<u8> {
    let lines: String = (0..100).map(|i| format!("#EXTINF:4,\n{i}.ts\n")).collect();
    playlist(&lines)
}

/// Runs a 100 piece stream where the last piece answers `status`, or a
/// login page for 200. With `from_then_on` so does every piece after it,
/// the way it goes when a link or a login runs out.
async fn the_end_answers(status: u16, from_then_on: bool) -> osprey_core::Result<usize> {
    let over = AtomicUsize::new(0);
    let base = server(move |a| {
        let last = a.path == "/99.ts";
        if last && from_then_on {
            over.store(1, Ordering::SeqCst);
        }
        if a.path == "/l.m3u8" {
            (200, String::new(), hundred())
        } else if !last && over.load(Ordering::SeqCst) == 0 {
            (200, String::new(), vec![0x47; 188])
        } else if status == 200 {
            let page = b"\n<!DOCTYPE html><title>Log in</title>";
            (200, "Content-Type: text/html\r\n".into(), page.to_vec())
        } else {
            (status, String::new(), Vec::new())
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = build_client(&RequestOptions::default()).unwrap();
    let out = hls::download(
        client,
        &format!("{base}/l.m3u8"),
        dir.path(),
        &no_retries(),
        progress::silent(),
    )
    .await?;
    Ok(std::fs::read(out.video).unwrap().len())
}

#[tokio::test]
async fn an_ending_the_server_refuses_is_not_a_gap() {
    // Only this piece fails: a short gap is better than no video.
    for status in [404, 403, 500, 200] {
        let got = the_end_answers(status, false).await;
        assert_eq!(got.unwrap(), 99 * 188, "{status}");
    }
    // The link ran out near the end. The pieces are still there, so the
    // download must not pass as finished without them.
    for status in [401, 403, 429, 503] {
        let e = the_end_answers(status, true).await.unwrap_err();
        assert!(
            matches!(e, Error::Status { status: s, .. } if s == status),
            "{status}: {e}"
        );
    }
    // A login page is not a piece of video.
    assert!(
        the_end_answers(200, true).await.is_err(),
        "a web page in the video"
    );
}

#[tokio::test]
async fn a_piece_that_fails_for_a_moment_gets_another_chance_at_the_end() {
    let base = server(move |a| match a.path.as_str() {
        "/l.m3u8" => (200, String::new(), hundred()),
        "/5.ts" if a.nth == 0 => (503, String::new(), Vec::new()),
        _ => (200, String::new(), vec![0x47; 188]),
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = build_client(&RequestOptions::default()).unwrap();
    let out = hls::download(
        client,
        &format!("{base}/l.m3u8"),
        dir.path(),
        &no_retries(),
        progress::silent(),
    )
    .await;
    assert_eq!(std::fs::read(out.unwrap().video).unwrap().len(), 100 * 188);
}

/// A server that ignores ranges and never stops sending, like web radio.
#[tokio::test]
async fn a_check_reads_a_little_and_not_the_whole_thing() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let sent = Arc::new(AtomicUsize::new(0));
    let count = sent.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let count = count.clone();
            tokio::spawn(async move {
                let _ = read_head(&mut sock).await;
                let head =
                    "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(head.as_bytes()).await;
                let block = vec![1u8; 64 * 1024];
                while sock.write_all(&block).await.is_ok() {
                    count.fetch_add(block.len(), Ordering::Relaxed);
                }
            });
        }
    });
    let client = build_client(&RequestOptions::default()).unwrap();
    let url = format!("{base}/live.mp4");
    let check = tokio::time::timeout(Duration::from_secs(3), inspect::inspect(&client, &url)).await;
    let mb = sent.load(Ordering::Relaxed) >> 20;
    assert!(check.is_ok(), "still reading after 3 s, {mb} MB so far");
    assert!(mb < 20, "read {mb} MB for one check");
}

/// One of four connections is slow and then stops sending. The others
/// fetch what it still had, so it does not hold up the end.
#[tokio::test]
async fn a_stuck_connection_does_not_hold_up_the_end() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let body = Arc::new(bytes(8_000_000, 3));
    let served = body.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let body = served.clone();
            tokio::spawn(async move {
                let Some((_, Some((from, to)))) = read_head(&mut sock).await else {
                    return;
                };
                let to = to.unwrap_or(body.len() - 1).min(body.len() - 1);
                let head = format!(
                    "HTTP/1.1 206 X\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{to}/{}\r\n\
                     Connection: close\r\n\r\n",
                    to + 1 - from,
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                // The second of the four parts.
                if from == 2_000_000 {
                    for block in body[from..from + 300_000].chunks(20_000) {
                        let _ = sock.write_all(block).await;
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    std::future::pending::<()>().await;
                }
                let _ = sock.write_all(&body[from..=to]).await;
            });
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let (url, opts) = (format!("{base}/big.bin"), into(dir.path()));
    let got = fetch(&url, &opts, progress::silent());
    let got = tokio::time::timeout(Duration::from_secs(10), got).await;
    let path = got.expect("still waiting for the stuck one").unwrap();
    assert!(std::fs::read(path).unwrap() == *body, "not the same file");
}

/// Once the pieces are one file they are deleted, so there is room for
/// what ffmpeg writes. A run that stopped after that fetches no piece twice.
#[tokio::test]
async fn joined_pieces_are_gone_and_not_fetched_again() {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let base = server(move |a| {
        if a.path == "/l.m3u8" {
            return (200, String::new(), hundred());
        }
        count.fetch_add(1, Ordering::SeqCst);
        (200, String::new(), vec![0x47; 188])
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = build_client(&RequestOptions::default()).unwrap();
    for _ in 0..2 {
        let out = hls::download(
            client.clone(),
            &format!("{base}/l.m3u8"),
            dir.path(),
            &no_retries(),
            progress::silent(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(out.video).unwrap().len(), 100 * 188);
        assert!(!dir.path().join("video_segments").exists());
        assert_eq!(asked.load(Ordering::SeqCst), 100);
    }
}

/// Pages are read in the encoding they say they have, and one that never
/// ends is given up on.
#[tokio::test]
async fn a_page_keeps_its_letters_and_has_an_end() {
    let base = server(|a| match a.path.as_str() {
        "/old" => (
            200,
            "Content-Type: text/html; charset=windows-1251\r\n".into(),
            b"<p>\xcf\xf0\xe8\xe2\xe5\xf2</p>".to_vec(),
        ),
        _ => (200, String::new(), vec![b'a'; 40 << 20]),
    })
    .await;
    let client = build_client(&RequestOptions::default()).unwrap();
    let load = osprey_core::textmode::load_page;
    let (_, text) = load(&client, &format!("{base}/old")).await.unwrap();
    assert_eq!(text, "<p>\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}</p>");
    let e = load(&client, &format!("{base}/big")).await.unwrap_err();
    assert!(e.to_string().contains("32 MB"), "{e}");
}
