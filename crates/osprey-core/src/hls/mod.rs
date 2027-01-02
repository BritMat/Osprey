//! HLS downloading: fetch the playlist, pick a quality, download all
//! segments in parallel, decrypt AES-128 where needed and stitch the
//! pieces back together in order.

pub mod parser;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use futures::{stream, StreamExt};
use reqwest::header::RANGE;
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;
use url::Url;

pub use parser::{
    parse, pick_audio, pick_variant, MasterPlaylist, MediaPlaylist, Playlist, Segment,
};

use crate::client::{ensure_success, Client, Clients};
use crate::error::{Error, Result};
use crate::progress::{Progress, ProgressFn, Unit};

#[derive(Debug, Clone)]
pub struct HlsOptions {
    /// Segments downloaded at the same time.
    pub concurrency: usize,
    /// Highest video height wanted, for example 720. None means best.
    pub max_height: Option<u32>,
    pub retries: u32,
    /// Fetch like a video player: small random gaps between segments.
    /// Pair it with a low `concurrency` for the most natural pattern.
    pub natural: bool,
    /// Share of pieces allowed to fail (after retries) before the whole
    /// download fails. A missing piece is a short gap in the video, which
    /// is better than losing a long download. 0.02 means 2 percent.
    pub max_missing: f64,
    /// Shared speed limit, when one is set.
    pub limit: Option<std::sync::Arc<crate::limit::SpeedLimit>>,
    /// DASH only: the id of one track to fetch, when a quality row or a
    /// yt-dlp format named it. A sound track here means sound only.
    pub track: Option<String>,
}

impl Default for HlsOptions {
    fn default() -> Self {
        Self {
            concurrency: 8,
            max_height: None,
            retries: 4,
            natural: false,
            max_missing: 0.02,
            limit: None,
            track: None,
        }
    }
}

/// The raw stitched streams. These still need ffmpeg to become a tidy
/// MP4, which [`crate::fetch`] takes care of.
#[derive(Debug, Clone)]
pub struct HlsOutput {
    pub video: PathBuf,
    pub audio: Option<PathBuf>,
}

/// Downloads and parses a playlist. Returns the URL after redirects too,
/// since relative segment paths resolve against it.
pub async fn load(client: &Client, url: &str) -> Result<(Playlist, Url)> {
    let resp = ensure_success(client.get(url).await.send().await?)?;
    let base = resp.url().clone();
    let text = resp.text().await?;
    Ok((parse(&text, &base)?, base))
}

async fn load_media(client: &Client, url: &Url) -> Result<MediaPlaylist> {
    match load(client, url.as_str()).await?.0 {
        Playlist::Media(m) => Ok(m),
        Playlist::Master(_) => Err(Error::Parse(format!(
            "{url} is a master playlist inside a master playlist"
        ))),
    }
}

/// Downloads an HLS stream into `work_dir`. Already downloaded segments
/// are reused, so running it again after a failure resumes.
pub async fn download(
    clients: impl Into<Clients>,
    url: &str,
    work_dir: &Path,
    opts: &HlsOptions,
    progress: ProgressFn,
) -> Result<HlsOutput> {
    fs::create_dir_all(work_dir).await?;
    let clients: Clients = clients.into();
    let client = clients.first();
    let (playlist, _) = load(client, url).await?;

    let (video_pl, audio_pl) = match playlist {
        Playlist::Media(m) => (m, None),
        Playlist::Master(master) => {
            let variant = pick_variant(&master, opts.max_height)
                .ok_or_else(|| Error::Parse("no usable variant".into()))?;
            progress(Progress::Status(format!(
                "picked {} out of {} variants",
                variant.describe(),
                master.variants.len()
            )));
            let video = load_media(client, &variant.uri).await?;
            let audio = match pick_audio(&master, variant) {
                Some(r) => {
                    let uri = r
                        .uri
                        .as_ref()
                        .expect("pick_audio only returns renditions with a URI");
                    progress(Progress::Status(format!(
                        "separate audio track: {}",
                        r.name
                            .clone()
                            .or(r.language.clone())
                            .unwrap_or_else(|| r.group_id.clone())
                    )));
                    Some(load_media(client, uri).await?)
                }
                None => None,
            };
            (video, audio)
        }
    };

    if !video_pl.ended {
        progress(Progress::Status(
            "this is a live stream, grabbing the segments listed right now".into(),
        ));
    }

    let keys = KeyCache::default();
    let video = download_media(
        &clients,
        &video_pl,
        work_dir,
        "video",
        opts,
        &keys,
        progress.clone(),
        None,
    )
    .await?;
    let audio = match audio_pl {
        Some(pl) => Some(
            download_media(
                &clients,
                &pl,
                work_dir,
                "audio",
                opts,
                &keys,
                progress.clone(),
                None,
            )
            .await?,
        ),
        None => None,
    };
    Ok(HlsOutput { video, audio })
}

#[derive(Default, Clone)]
struct KeyCache(Arc<Mutex<HashMap<Url, [u8; 16]>>>);

impl KeyCache {
    async fn get(&self, client: &Client, uri: &Url, retries: u32) -> Result<[u8; 16]> {
        let mut map = self.0.lock().await;
        if let Some(k) = map.get(uri) {
            return Ok(*k);
        }
        let bytes = fetch_bytes(client, uri, None, retries).await?;
        let key: [u8; 16] = bytes.as_slice().try_into().map_err(|_| {
            Error::Parse(format!(
                "key at {uri} is {} bytes, expected 16",
                bytes.len()
            ))
        })?;
        map.insert(uri.clone(), key);
        Ok(key)
    }
}

/// A pause of 50 to 250 ms that differs per segment without needing a
/// random number library. Short enough to keep downloads quick, uneven
/// enough to look like a player rather than a burst.
fn natural_gap(i: usize) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let mut x = nanos ^ ((i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    Duration::from_millis(50 + x % 200)
}

/// When a key has no IV, HLS uses the segment's media sequence number.
fn sequence_iv(sequence: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[8..].copy_from_slice(&sequence.to_be_bytes());
    iv
}

pub(crate) fn decrypt(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>> {
    cbc::Decryptor::<aes::Aes128>::new(key.into(), iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(data)
        .map_err(|_| Error::Parse("segment decryption failed, wrong key or damaged data".into()))
}

async fn fetch_bytes(
    client: &Client,
    uri: &Url,
    range: Option<parser::ByteRange>,
    retries: u32,
) -> Result<Vec<u8>> {
    fetch_counted(client, uri, range, retries, None).await
}

/// Called with each chunk as it arrives: reports bytes and applies the
/// speed limit while a piece downloads, not only after it is complete,
/// so the speed shown is smooth and the limit holds.
type OnChunk<'a> = &'a (dyn Fn(u64) -> futures::future::BoxFuture<'static, ()> + Send + Sync);

async fn fetch_counted(
    client: &Client,
    uri: &Url,
    range: Option<parser::ByteRange>,
    retries: u32,
    on_chunk: Option<OnChunk<'_>>,
) -> Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        let mut req = client.get(uri).await;
        if let Some(r) = range {
            req = req.header(RANGE, r.header_value());
        }
        let result = async {
            let mut resp = ensure_success(req.send().await?)?;
            let mut body =
                Vec::with_capacity(resp.content_length().unwrap_or(0).min(64 << 20) as usize);
            while let Some(chunk) = resp.chunk().await? {
                body.extend_from_slice(&chunk);
                if let Some(f) = on_chunk {
                    f(chunk.len() as u64).await;
                }
            }
            Ok::<_, Error>(body)
        }
        .await;
        match result {
            Ok(b) => return Ok(b),
            // 4xx other than 429 will not get better by retrying.
            Err(Error::Status { status, .. }) if (400..500).contains(&status) && status != 429 => {
                return result;
            }
            Err(e) if attempt >= retries => return Err(e),
            Err(_) => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt))).await;
            }
        }
    }
}

/// The start of a `Content-Range: bytes START-END/SIZE` answer.
fn content_range_start(resp: &reqwest::Response) -> Option<u64> {
    let value = resp.headers().get(reqwest::header::CONTENT_RANGE)?;
    let rest = value.to_str().ok()?.trim().strip_prefix("bytes ")?;
    rest.split('-').next()?.trim().parse().ok()
}

/// Fetches one piece into `part` as it arrives, carrying on from what is
/// already there. A pause, a crash or a dropped connection then loses
/// nothing that was fetched. The rest is only appended when the server
/// sends exactly the bytes asked for. Otherwise the piece starts over.
async fn fetch_to_file(
    client: &Client,
    uri: &Url,
    range: Option<parser::ByteRange>,
    part: &Path,
    retries: u32,
    on_chunk: OnChunk<'_>,
) -> Result<()> {
    use tokio::io::AsyncWriteExt as _;
    let mut attempt = 0;
    let mut started_over = false;
    loop {
        let mut have = fs::metadata(part).await.map(|m| m.len()).unwrap_or(0);
        if let Some(r) = range {
            if have == r.length {
                return Ok(());
            }
            if have > r.length {
                have = 0;
            }
        }
        // The bytes to ask for: the rest of the piece.
        let start = range.map_or(0, |r| r.offset) + have;
        let end = range.map(|r| r.offset + r.length - 1);
        let mut req = client.get(uri).await;
        if have > 0 || range.is_some() {
            let value = match end {
                Some(end) => format!("bytes={start}-{end}"),
                None => format!("bytes={start}-"),
            };
            req = req.header(RANGE, value);
        }
        let result = async {
            let resp = req.send().await?;
            let resp = ensure_success(resp)?;
            let carry_on = have > 0
                && resp.status() == reqwest::StatusCode::PARTIAL_CONTENT
                && content_range_start(&resp) == Some(start);
            if have > 0 && !carry_on {
                // The server would not give just the rest. Start the piece
                // again from nothing, once.
                return Ok(false);
            }
            let file = if carry_on {
                fs::OpenOptions::new().append(true).open(part).await?
            } else {
                fs::File::create(part).await?
            };
            let mut out = tokio::io::BufWriter::with_capacity(64 * 1024, file);
            let mut resp = resp;
            while let Some(chunk) = resp.chunk().await? {
                out.write_all(&chunk).await?;
                on_chunk(chunk.len() as u64).await;
            }
            out.flush().await?;
            Ok::<_, Error>(true)
        }
        .await;
        match result {
            Ok(true) => return Ok(()),
            Ok(false) if !started_over => {
                started_over = true;
                let _ = fs::remove_file(part).await;
            }
            Ok(false) => {
                return Err(Error::Unsupported(format!(
                    "{uri} did not send the rest of a piece"
                )))
            }
            // 416 means what is on disk does not fit the piece any more.
            Err(Error::Status { status: 416, .. }) if have > 0 && !started_over => {
                started_over = true;
                let _ = fs::remove_file(part).await;
            }
            // 4xx other than 429 will not get better by retrying.
            Err(Error::Status { status, .. }) if (400..500).contains(&status) && status != 429 => {
                return result.map(|_| ());
            }
            Err(e) if attempt >= retries => return Err(e),
            // A retry carries on from what arrived before the error.
            Err(_) => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt))).await;
            }
        }
    }
}

async fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = crate::direct::with_suffix(path, ".tmp");
    fs::write(&tmp, data).await?;
    fs::rename(&tmp, path).await?;
    Ok(())
}

/// Downloads the pieces of a playlist made elsewhere (DASH) and joins
/// them. `ext` is the type of the joined file.
pub(crate) async fn download_pieces(
    clients: &Clients,
    pl: &MediaPlaylist,
    work_dir: &Path,
    name: &str,
    opts: &HlsOptions,
    progress: ProgressFn,
    ext: &str,
) -> Result<PathBuf> {
    let keys = KeyCache::default();
    download_media(
        clients,
        pl,
        work_dir,
        name,
        opts,
        &keys,
        progress,
        Some(ext),
    )
    .await
}

/// Pieces are saved by number, so the ones from an earlier run are only
/// good while the list of pieces is still the same. A site can send another
/// list for the same address, with other ads in it for example. The lengths
/// of the pieces tell: their addresses often change from visit to visit.
async fn keep_pieces_of_this_list(seg_dir: &Path, pl: &MediaPlaylist) -> Result<()> {
    let lengths: Vec<String> = pl
        .segments
        .iter()
        .map(|s| format!("{:.3}", s.duration))
        .collect();
    let now = format!(
        "{} {:016x}",
        lengths.len(),
        crate::fnv1a(&lengths.join(" "))
    );
    let note = seg_dir.join("list.txt");
    let before = fs::read_to_string(&note).await.ok();
    if before.as_deref() == Some(now.as_str()) {
        return Ok(());
    }
    if before.is_some() {
        fs::remove_dir_all(seg_dir).await?;
        fs::create_dir_all(seg_dir).await?;
    }
    write_atomic(&note, now.as_bytes()).await
}

#[allow(clippy::too_many_arguments)]
async fn download_media(
    clients: &Clients,
    pl: &MediaPlaylist,
    work_dir: &Path,
    name: &str,
    opts: &HlsOptions,
    keys: &KeyCache,
    progress: ProgressFn,
    ext: Option<&str>,
) -> Result<PathBuf> {
    let client = clients.first();
    let seg_dir = work_dir.join(format!("{name}_segments"));
    fs::create_dir_all(&seg_dir).await?;
    keep_pieces_of_this_list(&seg_dir, pl).await?;

    // fMP4 streams start with an init section. Collect each distinct one.
    let mut maps: Vec<parser::InitMap> = Vec::new();
    for s in &pl.segments {
        if let Some(m) = &s.map {
            if !maps.contains(m) {
                maps.push(m.clone());
            }
        }
    }
    let mut map_files = HashMap::new();
    for (i, m) in maps.iter().enumerate() {
        let path = seg_dir.join(format!("init_{i}.mp4"));
        if !fs::try_exists(&path).await? {
            let data = fetch_bytes(client, &m.uri, m.byte_range, opts.retries).await?;
            write_atomic(&path, &data).await?;
        }
        map_files.insert(m.clone(), path);
    }

    progress(Progress::Start {
        label: name.to_string(),
        total: Some(pl.segments.len() as u64),
        unit: Unit::Segments,
    });

    let seg_dir_ref = &seg_dir;
    let progress_ref = &progress;
    let failed: std::sync::Mutex<Vec<(usize, Error)>> = std::sync::Mutex::new(Vec::new());
    let failed_ref = &failed;
    let allowed_missing =
        (pl.segments.len() as f64 * opts.max_missing.clamp(0.0, 0.2)).floor() as usize;
    stream::iter(pl.segments.iter().enumerate())
        .for_each_concurrent(opts.concurrency.max(1), |(i, seg)| async move {
            // Stop starting new pieces once too many have failed.
            if failed_ref.lock().expect("failed lock").len() > allowed_missing {
                return;
            }
            let path = seg_dir_ref.join(format!("{i:06}.seg"));
            let reusable = fs::metadata(&path)
                .await
                .map(|m| m.len() > 0)
                .unwrap_or(false);
            if reusable {
                progress_ref(Progress::Have { at: i as u64, n: 1 });
            } else {
                if opts.natural {
                    // Small random gaps, like a player filling its buffer.
                    tokio::time::sleep(natural_gap(i)).await;
                }
                let client = clients.pick(i);
                let on_chunk = {
                    let progress = progress_ref.clone();
                    let limit = opts.limit.clone();
                    move |n: u64| -> futures::future::BoxFuture<'static, ()> {
                        progress(Progress::Bytes(n));
                        let limit = limit.clone();
                        Box::pin(async move {
                            if let Some(l) = limit {
                                l.take(n).await;
                            }
                        })
                    }
                };
                let piece = async {
                    // Half-fetched pieces stay in `.part` across a pause.
                    let part = seg_dir_ref.join(format!("{i:06}.part"));
                    fetch_to_file(
                        client,
                        &seg.uri,
                        seg.byte_range,
                        &part,
                        opts.retries,
                        &on_chunk,
                    )
                    .await?;
                    match &seg.key {
                        Some(k) => {
                            let key = keys.get(client, &k.uri, opts.retries).await?;
                            let iv = k.iv.unwrap_or_else(|| sequence_iv(seg.sequence));
                            let raw = fs::read(&part).await?;
                            write_atomic(&path, &decrypt(&raw, &key, &iv)?).await?;
                            let _ = fs::remove_file(&part).await;
                        }
                        None => fs::rename(&part, &path).await?,
                    }
                    Ok::<(), Error>(())
                };
                match piece.await {
                    Ok(()) => {}
                    Err(e) => {
                        failed_ref.lock().expect("failed lock").push((i, e));
                        return;
                    }
                }
                progress_ref(Progress::Advance { at: i as u64, n: 1 });
            }
        })
        .await;
    progress(Progress::Finish);

    let failed = failed.into_inner().expect("failed lock");
    if failed.len() > allowed_missing {
        let (_, first) = failed.into_iter().next().expect("at least one failure");
        return Err(first);
    }
    let missing: std::collections::HashSet<usize> = failed.iter().map(|(i, _)| *i).collect();
    if !missing.is_empty() {
        progress(Progress::Status(format!(
            "{} of {} pieces could not be fetched, the video has short gaps there",
            missing.len(),
            pl.segments.len()
        )));
    }

    // Join everything in playlist order, inserting init sections where
    // they start or change.
    let ext = ext.unwrap_or(if maps.is_empty() { "ts" } else { "mp4" });
    let out_path = work_dir.join(format!("{name}.{ext}"));
    let mut out = fs::File::create(&out_path).await?;
    let mut current_map: Option<&parser::InitMap> = None;
    for (i, seg) in pl.segments.iter().enumerate() {
        if let Some(m) = &seg.map {
            if current_map != Some(m) {
                let mut f = fs::File::open(&map_files[m]).await?;
                tokio::io::copy(&mut f, &mut out).await?;
                current_map = Some(m);
            }
        }
        if missing.contains(&i) {
            continue;
        }
        let mut f = fs::File::open(seg_dir.join(format!("{i:06}.seg"))).await?;
        tokio::io::copy(&mut f, &mut out).await?;
    }
    out.flush().await?;
    Ok(out_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncryptMut;

    #[test]
    fn sequence_iv_is_big_endian() {
        let iv = sequence_iv(0x0102);
        assert_eq!(&iv[..14], &[0u8; 14]);
        assert_eq!(&iv[14..], &[1, 2]);
    }

    /// Serves `body` at any path and records each Range header asked for
    /// (`-` when there was none). With `ranges` false it always sends all.
    async fn piece_server(
        body: Vec<u8>,
        ranges: bool,
    ) -> (Url, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/piece", listener.local_addr().unwrap())).unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let range = head
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("range: ")
                            .or_else(|| l.strip_prefix("Range: "))
                    })
                    .map(|v| v.trim().to_string());
                log.lock()
                    .unwrap()
                    .push(range.clone().unwrap_or_else(|| "-".into()));
                let span = range.filter(|_| ranges).and_then(|r| {
                    let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
                    let a: usize = a.parse().ok()?;
                    let b: usize = if b.is_empty() {
                        body.len() - 1
                    } else {
                        b.parse().ok()?
                    };
                    Some((a, b.min(body.len() - 1)))
                });
                let (status, extra, part) = match span {
                    Some((a, b)) => (
                        "206 Partial Content",
                        format!("Content-Range: bytes {a}-{b}/{}\r\n", body.len()),
                        &body[a..=b],
                    ),
                    None => ("200 OK", String::new(), &body[..]),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                    part.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.write_all(part).await;
            }
        });
        (url, seen)
    }

    fn quiet(_: u64) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    fn body() -> Vec<u8> {
        (0..1000u32).map(|i| (i % 251) as u8).collect()
    }

    #[tokio::test]
    async fn a_half_fetched_piece_carries_on() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("000000.part");
        std::fs::write(&part, &body()[..400]).unwrap();
        let (url, seen) = piece_server(body(), true).await;
        let client = Client::from(reqwest::Client::new());
        fetch_to_file(&client, &url, None, &part, 0, &quiet)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body());
        assert_eq!(*seen.lock().unwrap(), ["bytes=400-"]);
    }

    #[tokio::test]
    async fn a_byte_range_piece_carries_on_inside_its_range() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("000001.part");
        std::fs::write(&part, &body()[100..150]).unwrap();
        let (url, seen) = piece_server(body(), true).await;
        let range = parser::ByteRange {
            offset: 100,
            length: 300,
        };
        let client = Client::from(reqwest::Client::new());
        fetch_to_file(&client, &url, Some(range), &part, 0, &quiet)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), &body()[100..400]);
        assert_eq!(*seen.lock().unwrap(), ["bytes=150-399"]);
        // Already whole: nothing is asked again.
        fetch_to_file(&client, &url, Some(range), &part, 0, &quiet)
            .await
            .unwrap();
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_server_that_sends_everything_gets_the_piece_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("000002.part");
        // Not even the right bytes: it must not be kept.
        std::fs::write(&part, vec![9u8; 400]).unwrap();
        let (url, seen) = piece_server(body(), false).await;
        let client = Client::from(reqwest::Client::new());
        fetch_to_file(&client, &url, None, &part, 0, &quiet)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body());
        assert_eq!(*seen.lock().unwrap(), ["bytes=400-", "-"]);
    }

    /// Sends the first 200 KB of `body`, then stalls, like a connection
    /// that is cut off. Nothing else is answered.
    async fn stalling_server(body: Vec<u8>) -> Url {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/piece", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&body[..200 * 1024]).await;
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn a_piece_stopped_halfway_keeps_what_arrived() {
        let big: Vec<u8> = (0..300 * 1024u32).map(|i| (i % 253) as u8).collect();
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("000003.part");
        let client = Client::from(reqwest::Client::new());

        // Stopped the way a pause stops it: the future is dropped.
        let url = stalling_server(big.clone()).await;
        let stopped = tokio::time::timeout(
            Duration::from_millis(500),
            fetch_to_file(&client, &url, None, &part, 0, &quiet),
        )
        .await;
        assert!(stopped.is_err(), "it should still have been waiting");
        let kept = std::fs::read(&part).unwrap();
        assert!(kept.len() >= 128 * 1024, "kept {} bytes", kept.len());
        assert_eq!(
            kept[..],
            big[..kept.len()],
            "what is kept is the start of the piece"
        );

        // Started again: only the rest is asked for.
        let (url, seen) = piece_server(big.clone(), true).await;
        fetch_to_file(&client, &url, None, &part, 0, &quiet)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), big);
        assert_eq!(*seen.lock().unwrap(), [format!("bytes={}-", kept.len())]);
    }

    #[test]
    fn decrypt_round_trip() {
        let key = [7u8; 16];
        let iv = sequence_iv(5);
        let plain = b"segment payload that is not block aligned".to_vec();
        let enc = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(&plain);
        assert_eq!(decrypt(&enc, &key, &iv).unwrap(), plain);
        let wrong = decrypt(&enc, &[8u8; 16], &iv);
        assert!(wrong.map(|d| d != plain).unwrap_or(true));
    }
}
