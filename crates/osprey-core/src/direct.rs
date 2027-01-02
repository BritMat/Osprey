//! Plain file downloads. When the server supports range requests the file
//! is split into parts that download in parallel over several connections
//! (the IDM / 1DM trick). Progress is saved to `<file>.osprey.json`, with
//! what the server says about the file, so an interrupted download picks up
//! where it stopped, and only when it is still the same file.

use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use reqwest::header::RANGE;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::client::{ensure_success, Client, Clients};
use crate::error::{Error, Result};
use crate::names::Leftover;
use crate::probe::ProbeInfo;
use crate::progress::{Progress, ProgressFn, Unit};

#[derive(Debug, Clone)]
pub struct DirectOptions {
    /// Number of parallel connections for one file.
    pub connections: usize,
    /// Files smaller than this are fetched over a single connection.
    pub min_split_size: u64,
    /// Retries per part before giving up.
    pub retries: u32,
    /// Shared speed limit, when one is set.
    pub limit: Option<std::sync::Arc<crate::limit::SpeedLimit>>,
}

impl Default for DirectOptions {
    fn default() -> Self {
        Self {
            connections: 8,
            min_split_size: 2 * 1024 * 1024,
            retries: 5,
            limit: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Part {
    start: u64,
    /// Inclusive end offset.
    end: u64,
    done: u64,
}

impl Part {
    fn len(&self) -> u64 {
        self.end - self.start + 1
    }
    fn is_complete(&self) -> bool {
        self.done >= self.len()
    }
}

/// The notes next to a half file.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct State {
    /// The address the bytes came from, after redirects.
    url: String,
    /// The address the download was started with. The one above often
    /// changes from visit to visit, this one does not.
    #[serde(default)]
    asked: String,
    size: u64,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    modified: Option<String>,
    parts: Vec<Part>,
}

/// The path of an address without its query, where links with a time limit
/// keep their token.
fn path_of(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

impl State {
    fn new(info: &ProbeInfo, size: u64, parts: Vec<Part>) -> Self {
        Self {
            url: info.final_url.clone(),
            asked: info.url.clone(),
            size,
            etag: info.etag.clone(),
            modified: info.modified.clone(),
            parts,
        }
    }

    /// True when the server still has the file these bytes are from, so
    /// the rest of it can be added to them.
    fn same_file(&self, info: &ProbeInfo) -> bool {
        if Some(self.size) != info.size {
            return false;
        }
        let same = |a: &Option<String>, b: &Option<String>| Some(a.as_ref()? == b.as_ref()?);
        let marks = [
            same(&self.etag, &info.etag),
            same(&self.modified, &info.modified),
        ];
        // One match is enough: the copies of a file on a big site's servers
        // can have marks of their own but share the date, or the reverse.
        let agrees = marks.contains(&Some(true));
        let told = marks.iter().any(Option::is_some);
        if self.url == info.final_url {
            agrees || !told
        } else {
            // A fresh link to the same file.
            agrees && path_of(&self.url) == path_of(&info.final_url)
        }
    }

    fn same_download(&self, info: &ProbeInfo) -> bool {
        self.asked == info.url || self.url == info.final_url || self.same_file(info)
    }
}

/// The files an unfinished download of `dest` leaves next to it.
pub(crate) fn leftovers(dest: &Path) -> Vec<PathBuf> {
    vec![
        with_suffix(dest, ".part"),
        with_suffix(dest, ".osprey.json"),
    ]
}

/// Whose half file lies next to `dest`, seen from the download of `info`.
pub(crate) fn leftover_for(info: &ProbeInfo, dest: &Path) -> Leftover {
    match read_state(&with_suffix(dest, ".osprey.json")) {
        Some(s) if s.same_download(info) => Leftover::Ours,
        Some(_) => Leftover::Another,
        None => Leftover::None,
    }
}

/// The same, seen from a stream, which keeps its pieces in a folder.
pub(crate) fn leftover_for_stream(dest: &Path) -> Leftover {
    match read_state(&with_suffix(dest, ".osprey.json")) {
        Some(_) => Leftover::Another,
        None => Leftover::None,
    }
}

fn read_state(state_path: &Path) -> Option<State> {
    serde_json::from_slice(&std::fs::read(state_path).ok()?).ok()
}

const WRITE_BUFFER: usize = 512 * 1024;

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn plan_parts(size: u64, connections: usize) -> Vec<Part> {
    let n = (connections.max(1) as u64).min(size.max(1));
    let chunk = size.div_ceil(n);
    let mut parts = Vec::new();
    let mut start = 0;
    while start < size {
        let end = (start + chunk).min(size) - 1;
        parts.push(Part {
            start,
            end,
            done: 0,
        });
        start = end + 1;
    }
    parts
}

/// Downloads `info.final_url` into `dest`. The data goes to `dest.part`
/// first and is renamed once complete.
pub async fn download(
    clients: impl Into<Clients>,
    info: &ProbeInfo,
    dest: &Path,
    opts: &DirectOptions,
    progress: ProgressFn,
) -> Result<()> {
    let clients: Clients = clients.into();
    let part_path = with_suffix(dest, ".part");
    let state_path = with_suffix(dest, ".osprey.json");
    crate::adopt_old_name(&with_suffix(dest, ".bmf.json"), &state_path);

    let in_parts = match (info.accepts_ranges, info.size) {
        (true, Some(size)) => {
            let clients = &clients;
            match segmented(
                clients,
                info,
                size,
                &part_path,
                &state_path,
                opts,
                progress.clone(),
            )
            .await
            {
                // Rare: it did parts when asked first. Whole, then.
                Err(Error::NoParts) => false,
                other => {
                    other?;
                    true
                }
            }
        }
        _ => false,
    };
    if !in_parts {
        whole(
            clients.first(),
            info,
            &part_path,
            progress,
            opts.limit.as_deref(),
        )
        .await?;
    }

    fs::rename(&part_path, dest).await?;
    let _ = fs::remove_file(&state_path).await;
    Ok(())
}

async fn load_state(state_path: &Path, part_path: &Path, info: &ProbeInfo) -> Option<State> {
    let raw = fs::read(state_path).await.ok()?;
    let mut state: State = serde_json::from_slice(&raw).ok()?;
    let part_ok = fs::metadata(part_path)
        .await
        .map(|m| m.len() == state.size)
        .unwrap_or(false);
    if !(state.same_file(info) && part_ok) {
        return None;
    }
    state.url = info.final_url.clone();
    state.asked = info.url.clone();
    Some(state)
}

async fn save_state(state_path: &Path, state: &State) -> Result<()> {
    let tmp = with_suffix(state_path, ".tmp");
    fs::write(&tmp, serde_json::to_vec(state)?).await?;
    fs::rename(&tmp, state_path).await?;
    Ok(())
}

/// Stops a download's own tasks when the download is dropped, which is how
/// a pause stops it. Spawned tasks do not end with the future that spawned
/// them, so without this a paused download carried on in the background.
struct TaskGuard(Vec<tokio::task::AbortHandle>);

impl Drop for TaskGuard {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

async fn segmented(
    clients: &Clients,
    info: &ProbeInfo,
    size: u64,
    part_path: &Path,
    state_path: &Path,
    opts: &DirectOptions,
    progress: ProgressFn,
) -> Result<()> {
    let url = info.final_url.as_str();
    let state = match load_state(state_path, part_path, info).await {
        Some(s) => {
            progress(Progress::Status("resuming earlier download".into()));
            s
        }
        None => {
            let file = fs::File::create(part_path).await?;
            file.set_len(size).await?;
            let connections = if size >= opts.min_split_size {
                opts.connections
            } else {
                1
            };
            let s = State::new(info, size, plan_parts(size, connections));
            save_state(state_path, &s).await?;
            s
        }
    };

    let connections = state.parts.iter().filter(|p| !p.is_complete()).count();
    progress(Progress::Start {
        label: match connections {
            1 => "download (1 connection)".into(),
            n => format!("download ({n} connections)"),
        },
        total: Some(size),
        unit: Unit::Bytes,
    });
    for p in state.parts.iter().filter(|p| p.done > 0) {
        progress(Progress::Have {
            at: p.start,
            n: p.done.min(p.len()),
        });
    }

    let state = Arc::new(Mutex::new(state));

    // Writes the state file once a second so a crash loses at most a
    // second of progress. It is stopped with a message, not aborted, so a
    // save it has started always ends before the last one below. An
    // aborted save could still rename its file afterwards, and take the
    // last save's file away from under it.
    let (stop_saver, mut saver_stopped) = tokio::sync::oneshot::channel::<()>();
    let saver = {
        let state = state.clone();
        let state_path = state_path.to_path_buf();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    _ = &mut saver_stopped => break,
                }
                let snapshot = state.lock().expect("state lock").clone();
                let _ = save_state(&state_path, &snapshot).await;
            }
        })
    };
    let mut own_tasks = TaskGuard(vec![saver.abort_handle()]);

    let count = state.lock().expect("state lock").parts.len();
    let mut tasks = Vec::new();
    for idx in 0..count {
        if state.lock().expect("state lock").parts[idx].is_complete() {
            continue;
        }
        let task = tokio::spawn(fetch_part(
            clients.pick(idx).clone(),
            url.to_string(),
            part_path.to_path_buf(),
            idx,
            state.clone(),
            opts.retries,
            progress.clone(),
            opts.limit.clone(),
        ));
        own_tasks.0.push(task.abort_handle());
        tasks.push(task);
    }

    let mut first_error = None;
    for t in tasks {
        let outcome = match t.await {
            Ok(r) => r,
            Err(e) => Err(Error::Unsupported(format!("download task crashed: {e}"))),
        };
        if let Err(e) = outcome {
            first_error.get_or_insert(e);
        }
    }

    let _ = stop_saver.send(());
    let _ = saver.await;
    drop(own_tasks);
    let snapshot = state.lock().expect("state lock").clone();
    save_state(state_path, &snapshot).await?;
    if let Some(e) = first_error {
        return Err(e);
    }
    progress(Progress::Finish);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn fetch_part(
    client: Client,
    url: String,
    part_path: PathBuf,
    idx: usize,
    state: Arc<Mutex<State>>,
    retries: u32,
    progress: ProgressFn,
    limit: Option<Arc<crate::limit::SpeedLimit>>,
) -> Result<()> {
    let mut attempt = 0;
    loop {
        let (start, end, done) = {
            let s = state.lock().expect("state lock");
            let p = &s.parts[idx];
            (p.start, p.end, p.done)
        };
        if start + done > end {
            return Ok(());
        }
        let from = start + done;

        match fetch_range(
            &client,
            &url,
            &part_path,
            idx,
            from,
            end,
            &state,
            &progress,
            limit.as_deref(),
        )
        .await
        {
            Ok(()) => {
                let complete = state.lock().expect("state lock").parts[idx].is_complete();
                if complete {
                    return Ok(());
                }
                // The server closed early. Treat it like any other failure.
            }
            Err(e @ Error::NoParts) => return Err(e),
            Err(e) if attempt >= retries => return Err(e),
            Err(_) => {}
        }
        attempt += 1;
        tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn fetch_range(
    client: &Client,
    url: &str,
    part_path: &Path,
    idx: usize,
    from: u64,
    end: u64,
    state: &Arc<Mutex<State>>,
    progress: &ProgressFn,
    limit: Option<&crate::limit::SpeedLimit>,
) -> Result<()> {
    let resp = ensure_success(
        client
            .get(url)
            .await
            .header(RANGE, format!("bytes={from}-{end}"))
            .send()
            .await?,
    )?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        return Err(Error::NoParts);
    }

    let mut file = OpenOptions::new().write(true).open(part_path).await?;
    file.seek(SeekFrom::Start(from)).await?;

    let wanted = end - from + 1;
    let mut written: u64 = 0;
    let mut buf: Vec<u8> = Vec::with_capacity(WRITE_BUFFER);
    let mut stream = resp.bytes_stream();
    let mut stream_error = None;

    while written + (buf.len() as u64) < wanted {
        match stream.next().await {
            Some(Ok(chunk)) => {
                let room = (wanted - written - buf.len() as u64) as usize;
                buf.extend_from_slice(&chunk[..chunk.len().min(room)]);
                if buf.len() >= WRITE_BUFFER {
                    let n = buf.len() as u64;
                    flush(&mut file, &mut buf, &mut written, idx, state, progress).await?;
                    if let Some(l) = limit {
                        l.take(n).await;
                    }
                }
            }
            Some(Err(e)) => {
                stream_error = Some(e);
                break;
            }
            None => break,
        }
    }
    // Keep whatever arrived before an error. It is valid data.
    flush(&mut file, &mut buf, &mut written, idx, state, progress).await?;

    match stream_error {
        Some(e) => Err(e.into()),
        None => Ok(()),
    }
}

async fn flush(
    file: &mut fs::File,
    buf: &mut Vec<u8>,
    written: &mut u64,
    idx: usize,
    state: &Arc<Mutex<State>>,
    progress: &ProgressFn,
) -> Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    file.write_all(buf).await?;
    file.flush().await?;
    let n = buf.len() as u64;
    *written += n;
    let at = {
        let part = &mut state.lock().expect("state lock").parts[idx];
        let at = part.start + part.done;
        part.done += n;
        at
    };
    progress(Progress::Advance { at, n });
    buf.clear();
    Ok(())
}

/// The whole file over one connection, for a server that does not send
/// parts or does not say how big the file is. There is no way to ask such a
/// server for the rest of a file, so this always starts at the beginning.
async fn whole(
    client: &Client,
    info: &ProbeInfo,
    part_path: &Path,
    progress: ProgressFn,
    limit: Option<&crate::limit::SpeedLimit>,
) -> Result<()> {
    let resp = ensure_success(client.get(&info.final_url).await.send().await?)?;
    let mut file = fs::File::create(part_path).await?;
    progress(Progress::Start {
        label: "download".into(),
        total: info.size,
        unit: Unit::Bytes,
    });

    let mut at = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
        let n = chunk.len() as u64;
        progress(Progress::Advance { at, n });
        at += n;
        if let Some(l) = limit {
            l.take(n).await;
        }
    }
    file.flush().await?;
    if info.size.is_some_and(|size| at < size) {
        // Closed early without an error. Half a file must not pass as whole.
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "the connection closed before the whole file arrived",
        )
        .into());
    }
    progress(Progress::Finish);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(url: &str, size: u64, etag: Option<&str>, modified: Option<&str>) -> ProbeInfo {
        ProbeInfo {
            url: url.into(),
            final_url: url.into(),
            kind: crate::MediaKind::Direct,
            size: Some(size),
            accepts_ranges: true,
            content_type: None,
            filename: None,
            etag: etag.map(str::to_string),
            modified: modified.map(str::to_string),
        }
    }

    #[test]
    fn bytes_are_only_added_to_the_same_file() {
        let url = "https://cdn.test/v/clip.mp4?token=1";
        let fresh = "https://cdn.test/v/clip.mp4?token=2";
        let other = "https://cdn.test/w/clip.mp4?token=1";
        let old = State::new(&info(url, 9, Some("\"a\""), Some("Mon")), 9, vec![]);
        let plain = State::new(&info(url, 9, None, None), 9, vec![]);
        for (state, now, same, why) in [
            (
                &old,
                info(url, 9, Some("\"a\""), Some("Mon")),
                true,
                "nothing changed",
            ),
            (
                &old,
                info(url, 8, Some("\"a\""), Some("Mon")),
                false,
                "another size",
            ),
            (
                &old,
                info(url, 9, Some("\"b\""), Some("Tue")),
                false,
                "a new version",
            ),
            (
                &old,
                info(url, 9, Some("\"b\""), Some("Mon")),
                true,
                "another copy of it",
            ),
            (
                &old,
                info(url, 9, None, None),
                true,
                "the server says less now",
            ),
            (
                &old,
                info(fresh, 9, Some("\"a\""), None),
                true,
                "a fresh link",
            ),
            (
                &old,
                info(fresh, 9, None, None),
                false,
                "a fresh link, nothing to go by",
            ),
            (
                &old,
                info(other, 9, Some("\"a\""), Some("Mon")),
                false,
                "another file",
            ),
            (
                &plain,
                info(url, 9, None, None),
                true,
                "only the address to go by",
            ),
            (
                &plain,
                info(fresh, 9, Some("\"a\""), None),
                false,
                "a guess is not enough",
            ),
        ] {
            assert_eq!(state.same_file(&now), same, "{why}");
        }
    }

    #[test]
    fn parts_cover_the_whole_file_without_overlap() {
        for (size, n) in [
            (10u64, 3usize),
            (1, 8),
            (8 * 1024 * 1024 + 7, 8),
            (5, 5),
            (3, 8),
        ] {
            let parts = plan_parts(size, n);
            assert_eq!(parts.first().unwrap().start, 0);
            assert_eq!(parts.last().unwrap().end, size - 1);
            for w in parts.windows(2) {
                assert_eq!(w[0].end + 1, w[1].start);
            }
            assert_eq!(parts.iter().map(Part::len).sum::<u64>(), size);
            assert!(parts.len() <= n);
        }
    }
}
