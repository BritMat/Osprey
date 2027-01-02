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

use crate::client::{content_range, ensure_success, text_up_to, Client, Clients};
use crate::disk;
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
    /// Share of pieces that may be missing before the whole download
    /// fails. A missing piece is a short gap in the video, which is better
    /// than losing a long download. 0.02 means 2 percent.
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

/// The most a playlist may weigh. A long one is a few megabytes.
pub(crate) const MAX_PLAYLIST: usize = 32 * 1024 * 1024;
/// The most a key or an init section may weigh.
const MAX_SMALL: usize = 64 * 1024 * 1024;

/// Downloads and parses a playlist. Returns the URL after redirects too,
/// since relative segment paths resolve against it.
pub async fn load(client: &Client, url: &str) -> Result<(Playlist, Url)> {
    let resp = ensure_success(client.get(url).await.send().await?)?;
    let base = resp.url().clone();
    let text = text_up_to(resp, MAX_PLAYLIST).await?;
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

/// Called with each chunk as it arrives: reports bytes and applies the
/// speed limit while a piece downloads, not only after it is complete,
/// so the speed shown is smooth and the limit holds.
type OnChunk<'a> = &'a (dyn Fn(u64) -> futures::future::BoxFuture<'static, ()> + Send + Sync);

/// Whether asking again cannot help. Most refusals stay refusals.
fn final_answer(e: &Error) -> bool {
    match e {
        Error::Status { status, .. } => (400..500).contains(status) && !matches!(status, 408 | 429),
        Error::WebPage | Error::Unsupported(_) => true,
        _ => false,
    }
}

/// How much of an answer to leave out and how much to take, when `range`
/// was asked for. A server that does not know ranges sends the whole file,
/// and the piece is somewhere in it.
fn cut_out(resp: &reqwest::Response, range: parser::ByteRange, from: u64) -> Result<(u64, u64)> {
    let left = range.offset + range.length - from;
    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return Ok((from, left));
    }
    match content_range(resp) {
        Some((start, _)) if start != from => Err(Error::Unsupported(format!(
            "{} sent another part of the file than it was asked for",
            resp.url()
        ))),
        _ => Ok((0, left)),
    }
}

/// True for the start of a web page. Servers send one in place of a piece
/// when a login or a link ran out, often with status 200.
fn is_web_page(start: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&start[..start.len().min(256)]).to_ascii_lowercase();
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("<!doctype html") || text.starts_with("<html")
}

/// Fetches something small, a key or an init section, into memory.
async fn fetch_bytes(
    client: &Client,
    uri: &Url,
    range: Option<parser::ByteRange>,
    retries: u32,
) -> Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        let result = async {
            let mut req = client.get(uri).await;
            if let Some(r) = range {
                req = req.header(RANGE, r.header_value());
            }
            let mut resp = ensure_success(req.send().await?)?;
            let (mut skip, take) = match range {
                Some(r) => cut_out(&resp, r, r.offset)?,
                None => (0, u64::MAX),
            };
            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await? {
                let out = skip.min(chunk.len() as u64) as usize;
                skip -= out as u64;
                body.extend_from_slice(&chunk[out..]);
                if body.len() as u64 >= take {
                    break;
                }
                if body.len() > MAX_SMALL {
                    return Err(Error::Unsupported(format!(
                        "{uri} is too big for a key or the start of a video"
                    )));
                }
            }
            body.truncate(usize::try_from(take).unwrap_or(usize::MAX));
            if range.is_some() && (body.len() as u64) < take {
                return Err(closed_early());
            }
            if is_web_page(&body) {
                return Err(Error::WebPage);
            }
            Ok::<_, Error>(body)
        }
        .await;
        match result {
            Ok(b) => return Ok(b),
            Err(e) if attempt >= retries || final_answer(&e) => return Err(e),
            Err(_) => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt))).await;
            }
        }
    }
}

fn closed_early() -> Error {
    std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "the connection closed before a piece was complete",
    )
    .into()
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
            let mut resp = ensure_success(resp)?;
            let carry_on = have > 0
                && resp.status() == reqwest::StatusCode::PARTIAL_CONTENT
                && content_range(&resp).is_some_and(|(from, _)| from == start);
            if have > 0 && !carry_on {
                // The server would not give just the rest.
                return Ok(false);
            }
            let (mut skip, mut left) = match range {
                Some(r) => cut_out(&resp, r, start)?,
                None => (0, u64::MAX),
            };
            let file = if carry_on {
                fs::OpenOptions::new().append(true).open(part).await?
            } else {
                fs::File::create(part).await?
            };
            let mut out = tokio::io::BufWriter::with_capacity(64 * 1024, file);
            let mut first = !carry_on;
            while left > 0 {
                let Some(chunk) = resp.chunk().await? else {
                    break;
                };
                let gone = skip.min(chunk.len() as u64);
                skip -= gone;
                let chunk = &chunk[gone as usize..];
                let chunk = &chunk[..left.min(chunk.len() as u64) as usize];
                if chunk.is_empty() {
                    continue;
                }
                if std::mem::take(&mut first) && is_web_page(chunk) {
                    return Err(Error::WebPage);
                }
                out.write_all(chunk).await?;
                left -= chunk.len() as u64;
                on_chunk(chunk.len() as u64).await;
            }
            out.flush().await?;
            if range.is_some() && left > 0 {
                return Err(closed_early());
            }
            Ok::<_, Error>(true)
        }
        .await;
        match result {
            Ok(true) => return Ok(()),
            // Start the piece again from nothing. This cannot go round for
            // ever: there is only something to throw away after a failure,
            // and those are counted below.
            Ok(false) => fs::remove_file(part).await?,
            // 416 means what is on disk does not fit the piece any more.
            Err(Error::Status { status: 416, .. }) if have > 0 => fs::remove_file(part).await?,
            Err(e) if attempt >= retries || final_answer(&e) => return Err(e),
            // A retry carries on from what arrived before the error.
            Err(_) => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt))).await;
            }
        }
    }
}

/// Asks again for the start of a piece that came through before. It tells
/// a piece the server cannot give, a short gap, from a link or a login
/// that ran out or a connection that is gone. Then the missing pieces are
/// still there, and the download must not pass as finished without them.
async fn still_served(client: &Client, seg: &parser::Segment) -> bool {
    let offset = seg.byte_range.map_or(0, |r| r.offset);
    let ask = async {
        let req = client.get(&seg.uri).await;
        let range = format!("bytes={offset}-{}", offset + 255);
        let mut resp = ensure_success(req.header(RANGE, range).send().await?)?;
        let start = resp.chunk().await?.unwrap_or_default();
        Ok::<_, Error>(!start.is_empty() && !is_web_page(&start))
    };
    ask.await.unwrap_or(false)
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
fn mark_of_list(pl: &MediaPlaylist) -> String {
    let lengths: Vec<String> = pl
        .segments
        .iter()
        .map(|s| format!("{:.3}", s.duration))
        .collect();
    format!(
        "{} {:016x}",
        lengths.len(),
        crate::fnv1a(&lengths.join(" "))
    )
}

async fn keep_pieces_of_this_list(seg_dir: &Path, pl: &MediaPlaylist) -> Result<()> {
    let now = mark_of_list(pl);
    let note = seg_dir.join("list.txt");
    let before = fs::read_to_string(&note).await.ok();
    if before.as_deref() == Some(now.as_str()) {
        return Ok(());
    }
    if before.is_some() {
        fs::remove_dir_all(seg_dir).await?;
        fs::create_dir_all(seg_dir).await?;
    }
    disk::write_whole_async(&note, now.into_bytes()).await?;
    Ok(())
}

/// Tells about pieces that are missing for good.
fn tell_gaps(missing: usize, of: usize, progress: &ProgressFn) {
    if missing > 0 {
        progress(Progress::Status(format!(
            "{missing} of {of} pieces could not be fetched, the video has short gaps there"
        )));
    }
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
    let count = pl.segments.len();
    let has_init = pl.segments.iter().any(|s| s.map.is_some());
    let ext = ext.unwrap_or(if has_init { "mp4" } else { "ts" });
    let out_path = work_dir.join(format!("{name}.{ext}"));
    progress(Progress::Start {
        label: name.to_string(),
        total: Some(count as u64),
        unit: Unit::Segments,
    });

    // An earlier run may have got as far as joining the pieces. The note
    // says which list they were from, and how many were missing.
    let joined_note = work_dir.join(format!("{name}.joined"));
    let note = fs::read_to_string(&joined_note).await.unwrap_or_default();
    if let Some((mark, missing)) = note.rsplit_once(' ') {
        if mark == mark_of_list(pl) && fs::try_exists(&out_path).await? {
            progress(Progress::Have {
                at: 0,
                n: count as u64,
            });
            progress(Progress::Finish);
            tell_gaps(missing.parse().unwrap_or(0), count, &progress);
            return Ok(out_path);
        }
    }
    let _ = fs::remove_file(&joined_note).await;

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
            disk::write_whole_async(&path, data).await?;
        }
        map_files.insert(m.clone(), path);
    }

    let allowed_missing = (count as f64 * opts.max_missing.clamp(0.0, 0.2)).floor() as usize;
    let failed: std::sync::Mutex<Vec<(usize, Error)>> = std::sync::Mutex::new(Vec::new());
    let too_many = || failed.lock().expect("failed lock").len() > allowed_missing;
    let piece_path = |i: usize| seg_dir.join(format!("{i:06}.seg"));

    let fetch_piece = |i: usize| {
        let (path, part) = (piece_path(i), seg_dir.join(format!("{i:06}.part")));
        let (seg, client) = (&pl.segments[i], clients.pick(i));
        let (progress, failed, too_many) = (&progress, &failed, &too_many);
        async move {
            // Stop starting new pieces once too many have failed.
            if too_many() {
                return;
            }
            let reusable = fs::metadata(&path)
                .await
                .map(|m| m.len() > 0)
                .unwrap_or(false);
            if reusable {
                progress(Progress::Have { at: i as u64, n: 1 });
                return;
            }
            if opts.natural {
                // Small random gaps, like a player filling its buffer.
                tokio::time::sleep(natural_gap(i)).await;
            }
            let on_chunk = {
                let progress = progress.clone();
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
                let range = seg.byte_range;
                fetch_to_file(client, &seg.uri, range, &part, opts.retries, &on_chunk).await?;
                let Some(k) = &seg.key else {
                    disk::settle(&part).await?;
                    fs::rename(&part, &path).await?;
                    return Ok(());
                };
                let key = keys.get(client, &k.uri, opts.retries).await?;
                let iv = k.iv.unwrap_or_else(|| sequence_iv(seg.sequence));
                let plain = decrypt(&fs::read(&part).await?, &key, &iv);
                // A damaged piece goes too, or the next try would find it
                // and take it for whole.
                let _ = fs::remove_file(&part).await;
                disk::write_whole_async(&path, plain?).await?;
                Ok::<(), Error>(())
            };
            match piece.await {
                Ok(()) => progress(Progress::Advance { at: i as u64, n: 1 }),
                Err(e) => failed.lock().expect("failed lock").push((i, e)),
            }
        }
    };
    let at_once = opts.concurrency.max(1);
    stream::iter(0..count)
        .for_each_concurrent(at_once, fetch_piece)
        .await;
    // What failed gets one more chance at the end, when a server that was
    // busy for a moment has had time to recover.
    if !too_many() {
        let again = std::mem::take(&mut *failed.lock().expect("failed lock"));
        stream::iter(again.into_iter().map(|(i, _)| i))
            .for_each_concurrent(at_once, fetch_piece)
            .await;
    }
    let too_many = too_many();
    let failed = failed.into_inner().expect("failed lock");
    let missing: std::collections::HashSet<usize> = failed.iter().map(|(i, _)| *i).collect();
    if let Some((_, first)) = failed.into_iter().next() {
        let arrived = (0..count).rev().find(|i| !missing.contains(i));
        let only_gaps = match arrived {
            Some(i) if !too_many => still_served(client, &pl.segments[i]).await,
            _ => false,
        };
        if !only_gaps {
            return Err(first);
        }
    }
    progress(Progress::Finish);
    tell_gaps(missing.len(), count, &progress);

    // Join everything in playlist order, inserting init sections where
    // they start or change.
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
        let mut f = fs::File::open(piece_path(i)).await?;
        tokio::io::copy(&mut f, &mut out).await?;
    }
    out.flush().await?;
    out.sync_data().await?;
    drop(out);
    // ffmpeg needs room for another copy, so the pieces go first.
    let note = format!("{} {}", mark_of_list(pl), missing.len());
    disk::write_whole_async(&joined_note, note.into_bytes()).await?;
    let _ = fs::remove_dir_all(&seg_dir).await;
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
