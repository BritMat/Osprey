//! Cookies and logins belong to one site. A playlist can name pieces, keys
//! and sound on any other server, and those must never get them.
//!
//! The other server is 127.0.0.2, which macOS does not have by itself.
#![cfg(not(target_os = "macos"))]

use std::sync::{Arc, Mutex};

use osprey_core::{
    build_client, fetch, hls, inspect, progress, DirectOptions, FetchOptions, HlsOptions,
    RequestOptions,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Log = Arc<Mutex<Vec<String>>>;

/// Answers `path` with `body` from `files`, or a redirect when the body
/// starts with "->". Logs the path and the secrets of every request.
async fn server(
    ip: &str,
    files: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static,
) -> (String, Log) {
    let listener = TcpListener::bind((ip, 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Default::default();
    let seen = log.clone();
    let files = Arc::new(files);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (files, seen) = (files.clone(), seen.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split(' ').nth(1).unwrap_or("/").to_string();
                let secret = head.lines().filter(|l| {
                    let l = l.to_ascii_lowercase();
                    l.starts_with("cookie:") || l.starts_with("authorization:")
                });
                let secrets: Vec<String> = secret.map(|l| l.to_ascii_lowercase()).collect();
                seen.lock()
                    .unwrap()
                    .push(format!("{path} {}", secrets.join(" ")));
                let body = files(&path);
                let reply = match body.strip_prefix(b"->") {
                    Some(to) => format!(
                        "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        String::from_utf8_lossy(to)
                    )
                    .into_bytes(),
                    None => {
                        let mut r = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes();
                        r.extend_from_slice(&body);
                        r
                    }
                };
                let _ = sock.write_all(&reply).await;
            });
        }
    });
    (base, log)
}

fn logged_in() -> RequestOptions {
    RequestOptions {
        headers: vec![
            ("Cookie".into(), "session=mine".into()),
            ("Authorization".into(), "Bearer mine".into()),
            ("Referer".into(), "http://site.test/".into()),
        ],
        ..Default::default()
    }
}

fn leaked(log: &Log) -> Vec<String> {
    let log = log.lock().unwrap();
    log.iter().filter(|l| l.contains("mine")).cloned().collect()
}

/// 127.0.0.2 is another host than 127.0.0.1. Linux and Windows answer on both.
#[tokio::test]
async fn a_playlist_cannot_send_cookies_to_another_server() {
    let (other, other_log) = server("127.0.0.2", |p| match p {
        "/key" => vec![7; 16],
        _ => vec![0x47; 1880],
    })
    .await;
    let playlist = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n{other}/one.ts\n#EXTINF:4,\n/two.ts\n\
         #EXT-X-KEY:METHOD=AES-128,URI=\"{other}/key\"\n#EXTINF:4,\n{other}/three.ts\n#EXT-X-ENDLIST\n"
    );
    let (home, home_log) = server("127.0.0.1", move |p| match p {
        "/list.m3u8" => playlist.clone().into_bytes(),
        _ => vec![0x47; 1880],
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = build_client(&logged_in()).unwrap();
    let opts = HlsOptions {
        retries: 0,
        max_missing: 0.2,
        ..Default::default()
    };
    let list = format!("{home}/list.m3u8");
    let _ = hls::download(client, &list, dir.path(), &opts, progress::silent()).await;
    assert!(
        !other_log.lock().unwrap().is_empty(),
        "the pieces were asked for"
    );
    assert_eq!(leaked(&other_log), Vec::<String>::new());
    assert_eq!(leaked(&home_log).len(), 2, "its own site still gets them");
}

#[tokio::test]
async fn neither_a_check_nor_a_redirect_sends_them_on() {
    let (other, other_log) = server("127.0.0.2", |p| match p {
        "/low.m3u8" => b"#EXTM3U\n#EXTINF:4,\na.ts\n#EXT-X-ENDLIST\n".to_vec(),
        _ => vec![1; 300 * 1024],
    })
    .await;
    let (master, file) = (
        format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n{other}/low.m3u8\n"),
        format!("->{other}/file.mp4"),
    );
    let (home, _) = server("127.0.0.1", move |p| match p {
        "/master.m3u8" => master.clone().into_bytes(),
        _ => file.clone().into_bytes(),
    })
    .await;
    // The check BM Osprey makes by itself for everything a page plays.
    let client = build_client(&logged_in()).unwrap();
    inspect::inspect(&client, &format!("{home}/master.m3u8"))
        .await
        .unwrap();
    // A plain file that turns out to live somewhere else.
    let dir = tempfile::tempdir().unwrap();
    let opts = FetchOptions {
        request: logged_in(),
        direct: DirectOptions::default(),
        output: Some(dir.path().to_path_buf()),
        ..Default::default()
    };
    fetch(&format!("{home}/go"), &opts, progress::silent())
        .await
        .unwrap();
    assert!(other_log.lock().unwrap().len() >= 3);
    assert_eq!(leaked(&other_log), Vec::<String>::new());
}

/// What the app does: it knows the site the secrets are for, and looks up
/// the cookies for any other one, as the browser would.
#[tokio::test]
async fn another_site_gets_its_own_cookies_and_each_folder_is_looked_up_once() {
    let (other, other_log) = server("127.0.0.2", |_| vec![1; 10]).await;
    let (home, home_log) = server("127.0.0.1", |_| vec![1; 10]).await;
    let asked: Log = Default::default();
    let log = asked.clone();
    let client = build_client(&RequestOptions {
        secrets_for: Some(format!("{home}/v/list.m3u8")),
        cookies: Some(Arc::new(move |url| {
            log.lock().unwrap().push(url.path().to_string());
            Box::pin(async move { format!("for={}", url.host_str().unwrap()) })
        })),
        ..logged_in()
    })
    .unwrap();
    // The other site is asked first, and still does not count as home.
    for path in ["/s/1.ts", "/s/2.ts?x=1", "/t/3.ts"] {
        client
            .get(format!("{other}{path}"))
            .await
            .send()
            .await
            .unwrap();
    }
    client
        .get(format!("{home}/v/list.m3u8"))
        .await
        .send()
        .await
        .unwrap();
    assert_eq!(leaked(&other_log), Vec::<String>::new());
    let got = other_log.lock().unwrap().clone();
    assert!(
        got.iter().all(|l| l.ends_with(" cookie: for=127.0.0.2")),
        "{got:?}"
    );
    assert_eq!(*asked.lock().unwrap(), ["/s/1.ts", "/t/3.ts"]);
    assert!(home_log.lock().unwrap()[0].contains("session=mine"));
}
