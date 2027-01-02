//! Plain file downloads. When the server supports range requests the file
//! is split into parts that download in parallel over several connections
//! (the IDM / 1DM trick). A connection that is done takes over half of what
//! the slowest one has left, so they all finish at about the same time.
//! Progress is saved to `<file>.osprey.json`, with what the server says
//! about the file, so an interrupted download picks up where it stopped,
//! and only when it is still the same file.

use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use reqwest::header::{ETAG, LAST_MODIFIED, RANGE};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::client::{content_range, ensure_success, Client, Clients};
use crate::disk;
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
        // In this order, for a part that was taken over whole.
        (self.end + 1).saturating_sub(self.start)
    }
    fn left(&self) -> u64 {
        self.len().saturating_sub(self.done)
    }
    fn is_complete(&self) -> bool {
        self.left() == 0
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
        let same = self.same_marks(info.etag.as_deref(), info.modified.as_deref());
        if self.url == info.final_url {
            same != Some(false)
        } else {
            // A fresh link to the same file.
            same == Some(true) && path_of(&self.url) == path_of(&info.final_url)
        }
    }

    /// Whether the server's marks for the file are the ones noted here.
    /// None when there is nothing to compare. One match is enough: the
    /// copies of a file on a big site's servers can have marks of their own
    /// but share the date, or the reverse.
    fn same_marks(&self, etag: Option<&str>, modified: Option<&str>) -> Option<bool> {
        let same = |a: &Option<String>, b: Option<&str>| Some(a.as_deref()? == b?);
        let marks = [same(&self.etag, etag), same(&self.modified, modified)];
        marks
            .iter()
            .any(Option::is_some)
            .then(|| marks.contains(&Some(true)))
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

/// How often a download starts again because the file changed under it.
const STARTS: u32 = 3;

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

    let mut info = info.clone();
    let mut starts = 1;
    let in_parts = loop {
        let (true, Some(size)) = (info.accepts_ranges, info.size) else {
            break false;
        };
        let done = segmented(
            &clients,
            &info,
            size,
            &part_path,
            &state_path,
            opts,
            progress.clone(),
        )
        .await;
        match done {
            Ok(()) => break true,
            // Rare: it did parts when asked first. Whole, then.
            Err(Error::NoParts) => break false,
            Err(Error::Changed) if starts < STARTS => {
                starts += 1;
                progress(Progress::Status(
                    "the file changed on the server, starting again".into(),
                ));
                let _ = fs::remove_file(&state_path).await;
                info = crate::probe(clients.first(), &info.url).await?;
            }
            Err(e) => return Err(e),
        }
    };
    if !in_parts {
        whole(
            clients.first(),
            &info,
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

/// Notes what has arrived. The bytes go to the disk first: after a power
/// cut the notes must never speak of bytes that are not there, or the
/// finished file would have holes nobody sees.
async fn save_state(state_path: &Path, part_path: &Path, state: &State) -> Result<()> {
    disk::settle(part_path).await?;
    disk::write_whole_async(state_path, serde_json::to_vec(state)?).await?;
    Ok(())
}

/// This much new data gives a part its retries back.
const PROGRESS: u64 = 256 * 1024;
/// A part is only shared when its connection had this long to show its
/// speed, and would still need this long for the rest. A new request costs
/// a moment too.
const WORTH_SHARING: f64 = 2.0;
/// A rest smaller than this is not cut in half but taken over whole.
const TAKE_ALL: u64 = 64 * 1024;
/// How often a connection with nothing to do looks again.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// What the connections of one download share.
struct Shared {
    state: State,
    /// For each part, by number: since when a connection works on it, and
    /// how much of it was there then.
    busy: Vec<Option<(Instant, u64)>>,
}

/// What a connection should do now.
#[derive(Debug, PartialEq)]
enum Next {
    Part(usize),
    /// Nothing to take, but another connection may still get slow or fail.
    Wait,
    Done,
}

impl Shared {
    /// The next part for a connection with nothing to do: one nobody works
    /// on, or else half of what the slowest one has left. The connection
    /// that had it stops at the new end.
    fn next(&mut self, now: Instant) -> Next {
        let parts = &mut self.state.parts;
        if parts.iter().all(Part::is_complete) {
            return Next::Done;
        }
        let free = (0..parts.len()).find(|&i| self.busy[i].is_none() && !parts[i].is_complete());
        if let Some(i) = free {
            self.busy[i] = Some((now, parts[i].done));
            return Next::Part(i);
        }
        // Seconds the connection on a part still needs for it.
        let needs = |i: usize| {
            let (since, had) = self.busy[i].filter(|_| !parts[i].is_complete())?;
            let took = now.saturating_duration_since(since).as_secs_f64();
            let speed = parts[i].done.saturating_sub(had) as f64 / took;
            let secs = parts[i].left() as f64 / speed;
            (took >= WORTH_SHARING && secs > WORTH_SHARING).then_some((secs, i))
        };
        let slowest = (0..parts.len())
            .filter_map(needs)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, i)) = slowest else {
            return Next::Wait;
        };
        let (left, end) = (parts[i].left(), parts[i].end);
        // All but the first byte of the file, as no part can end before it.
        let take = if left <= TAKE_ALL {
            left.min(end)
        } else {
            left / 2
        };
        if take == 0 {
            return Next::Wait;
        }
        let start = end + 1 - take;
        parts[i].end = start - 1;
        parts.push(Part {
            start,
            end,
            done: 0,
        });
        self.busy.push(Some((now, 0)));
        Next::Part(parts.len() - 1)
    }
}

type SharedState = Arc<Mutex<Shared>>;

fn lock(shared: &SharedState) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().expect("parts")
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
    let connections = if size >= opts.min_split_size {
        opts.connections.max(1)
    } else {
        1
    };
    let state = match load_state(state_path, part_path, info).await {
        Some(s) => {
            progress(Progress::Status("resuming earlier download".into()));
            s
        }
        None => {
            let file = fs::File::create(part_path).await?;
            file.set_len(size).await?;
            let s = State::new(info, size, plan_parts(size, connections));
            save_state(state_path, part_path, &s).await?;
            s
        }
    };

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

    let shared: SharedState = Arc::new(Mutex::new(Shared {
        busy: vec![None; state.parts.len()],
        state,
    }));

    // Writes the notes once a second so a crash loses at most a second of
    // progress. It is stopped with a message, not aborted, so a save it
    // has started always ends before the last one below. An aborted save
    // could still rename its file afterwards, and take the last save's
    // file away from under it.
    let (stop_saver, mut saver_stopped) = tokio::sync::oneshot::channel::<()>();
    let saver = {
        let shared = shared.clone();
        let (state_path, part_path) = (state_path.to_path_buf(), part_path.to_path_buf());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut noted: Vec<Part> = Vec::new();
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    _ = &mut saver_stopped => break,
                }
                let now = lock(&shared).state.clone();
                if now.parts != noted && save_state(&state_path, &part_path, &now).await.is_ok() {
                    noted = now.parts;
                }
            }
        })
    };
    let mut own_tasks = TaskGuard(vec![saver.abort_handle()]);

    let mut workers = futures::stream::FuturesUnordered::new();
    for i in 0..connections {
        let worker = tokio::spawn(work(
            clients.pick(i).clone(),
            info.final_url.clone(),
            part_path.to_path_buf(),
            shared.clone(),
            opts.retries,
            progress.clone(),
            opts.limit.clone(),
        ));
        own_tasks.0.push(worker.abort_handle());
        workers.push(worker);
    }

    let mut first_error = None;
    while let Some(outcome) = workers.next().await {
        let error = match outcome {
            // Everything is there. A connection that was slow or stuck may
            // still be waiting for bytes that others fetched for it.
            Ok(Ok(())) => {
                for w in workers.iter() {
                    w.abort();
                }
                continue;
            }
            Ok(Err(e)) => e,
            Err(e) if e.is_cancelled() => continue,
            Err(e) => Error::Unsupported(format!("download task crashed: {e}")),
        };
        // What the others fetch now would be thrown away.
        if matches!(error, Error::NoParts | Error::Changed) {
            for w in workers.iter() {
                w.abort();
            }
            first_error = Some(error);
        } else {
            first_error.get_or_insert(error);
        }
    }

    let _ = stop_saver.send(());
    let _ = saver.await;
    drop(own_tasks);
    let end = lock(&shared).state.clone();
    save_state(state_path, part_path, &end).await?;
    // A part one connection could not get may have worked on another.
    if let Some(e) = first_error.filter(|_| !end.parts.iter().all(Part::is_complete)) {
        return Err(e);
    }
    progress(Progress::Finish);
    Ok(())
}

/// One connection: fetches part after part until everything is there.
#[allow(clippy::too_many_arguments)]
async fn work(
    client: Client,
    url: String,
    part_path: PathBuf,
    shared: SharedState,
    retries: u32,
    progress: ProgressFn,
    limit: Option<Arc<crate::limit::SpeedLimit>>,
) -> Result<()> {
    loop {
        let next = lock(&shared).next(Instant::now());
        let idx = match next {
            Next::Part(idx) => idx,
            Next::Wait => {
                tokio::time::sleep(LOOK_AGAIN).await;
                continue;
            }
            Next::Done => return Ok(()),
        };
        let done = fetch_part(
            &client,
            &url,
            &part_path,
            idx,
            &shared,
            retries,
            &progress,
            limit.as_deref(),
        )
        .await;
        lock(&shared).busy[idx] = None;
        done?;
    }
}

#[allow(clippy::too_many_arguments)]
async fn fetch_part(
    client: &Client,
    url: &str,
    part_path: &Path,
    idx: usize,
    shared: &SharedState,
    retries: u32,
    progress: &ProgressFn,
    limit: Option<&crate::limit::SpeedLimit>,
) -> Result<()> {
    let done = || lock(shared).state.parts[idx].done;
    let mut attempt = 0;
    loop {
        let before = done();
        let result = fetch_range(client, url, part_path, idx, shared, progress, limit).await;
        if lock(shared).state.parts[idx].is_complete() {
            return Ok(());
        }
        if done() - before >= PROGRESS {
            attempt = 0;
        }
        match result {
            // The server closed early. Treat it like any other failure.
            Ok(()) if attempt >= retries => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "the server keeps closing the connection early",
                )
                .into())
            }
            Ok(()) => {}
            Err(e @ (Error::NoParts | Error::Changed)) => return Err(e),
            // A refusal does not get better by asking again.
            Err(Error::Status { status, url })
                if (400..500).contains(&status) && !matches!(status, 408 | 429) =>
            {
                return Err(Error::Status { status, url })
            }
            Err(e) if attempt >= retries => return Err(e),
            Err(_) => {}
        }
        attempt += 1;
        tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
    }
}

async fn fetch_range(
    client: &Client,
    url: &str,
    part_path: &Path,
    idx: usize,
    shared: &SharedState,
    progress: &ProgressFn,
    limit: Option<&crate::limit::SpeedLimit>,
) -> Result<()> {
    let (from, end) = {
        let p = &lock(shared).state.parts[idx];
        (p.start + p.done, p.end)
    };
    let request = client.get(url).await;
    let resp = request
        .header(RANGE, format!("bytes={from}-{end}"))
        .send()
        .await?;
    let resp = ensure_success(resp)?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        return Err(Error::NoParts);
    }
    if let Some((start, size)) = content_range(&resp) {
        // Another place in the file than asked for.
        if start != from {
            return Err(Error::NoParts);
        }
        if size.is_some_and(|s| s != lock(shared).state.size) {
            return Err(Error::Changed);
        }
    }
    let mark = |name| resp.headers().get(name).and_then(|v| v.to_str().ok());
    let etag = mark(ETAG).filter(|e| !e.starts_with("W/"));
    if lock(shared).state.same_marks(etag, mark(LAST_MODIFIED)) == Some(false) {
        return Err(Error::Changed);
    }

    let mut file = OpenOptions::new().write(true).open(part_path).await?;
    file.seek(SeekFrom::Start(from)).await?;

    let mut buf: Vec<u8> = Vec::with_capacity(WRITE_BUFFER);
    let mut stream = resp.bytes_stream();
    let mut stream_error = None;
    // The end moves closer when another connection takes half of the rest.
    let wanted = |buffered: usize| {
        let left = lock(shared).state.parts[idx].left();
        left.saturating_sub(buffered as u64)
    };
    while wanted(buf.len()) > 0 {
        match stream.next().await {
            Some(Ok(chunk)) => {
                buf.extend_from_slice(&chunk);
                if buf.len() >= limit.map_or(WRITE_BUFFER, |l| l.step(WRITE_BUFFER)) {
                    let n = flush(&mut file, &mut buf, idx, shared, progress).await?;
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
    flush(&mut file, &mut buf, idx, shared, progress).await?;

    match stream_error {
        Some(e) => Err(e.into()),
        None => Ok(()),
    }
}

/// Writes what was buffered, without going past the end of the part, and
/// counts it. Returns how many bytes that was.
async fn flush(
    file: &mut fs::File,
    buf: &mut Vec<u8>,
    idx: usize,
    shared: &SharedState,
    progress: &ProgressFn,
) -> Result<u64> {
    let left = lock(shared).state.parts[idx].left();
    buf.truncate(usize::try_from(left).unwrap_or(usize::MAX));
    if buf.is_empty() {
        return Ok(0);
    }
    file.write_all(buf).await?;
    file.flush().await?;
    let (at, n) = {
        let part = &mut lock(shared).state.parts[idx];
        let at = part.start + part.done;
        let n = (buf.len() as u64).min(part.left());
        part.done += n;
        (at, n)
    };
    buf.clear();
    progress(Progress::Advance { at, n });
    Ok(n)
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
    file.sync_data().await?;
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

    /// Connections of very different speeds that take over from each other
    /// still fetch every byte exactly once, and end together.
    #[test]
    fn sharing_the_rest_leaves_no_gap_and_no_overlap() {
        let start = Instant::now();
        for speeds in [
            vec![9],
            vec![100, 1],
            vec![3, 50, 50, 50],
            vec![1, 2, 40, 0],
            vec![0, 20],
        ] {
            // The first byte stays with the first connection. In real life
            // its request times out and is sent again.
            let stuck = u64::from(speeds[0] == 0);
            let size = 40_000_003;
            let state = State::new(
                &info("https://cdn.test/f", size, None, None),
                size,
                plan_parts(size, speeds.len()),
            );
            let mut s = Shared {
                busy: vec![None; state.parts.len()],
                state,
            };
            let mut at: Vec<Option<usize>> = vec![None; speeds.len()];
            let mut done = vec![false; speeds.len()];
            let mut ticks = 0;
            while s.state.parts.iter().map(Part::left).sum::<u64>() > stuck {
                ticks += 1;
                let now = start + Duration::from_millis(100 * ticks);
                for (w, speed) in speeds.iter().enumerate() {
                    if at[w].is_none() && !done[w] {
                        match s.next(now) {
                            Next::Part(i) => at[w] = Some(i),
                            Next::Wait => {}
                            Next::Done => done[w] = true,
                        }
                    }
                    if let Some(i) = at[w].filter(|_| *speed > 0) {
                        // Thousands of bytes per tick of 0.1 s.
                        let part = &mut s.state.parts[i];
                        part.done += (speed * 1000).min(part.left());
                        if part.is_complete() {
                            s.busy[i] = None;
                            at[w] = None;
                        }
                    }
                }
            }
            let mut parts = s.state.parts.clone();
            parts.sort_by_key(|p| p.start);
            assert_eq!((parts[0].start, parts[parts.len() - 1].end), (0, size - 1));
            assert!(parts.windows(2).all(|w| w[0].end + 1 == w[1].start));
            // Close to what all of them together could do at best, also
            // with one that gets nothing at all.
            let best = size / (1000 * speeds.iter().sum::<u64>());
            assert!(ticks < best + 100, "{speeds:?}: {ticks} ticks, best {best}");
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
