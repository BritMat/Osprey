//! The download manager: the list, what runs, what waits, and what is left
//! from last time.
//!
//! How a request looks to the site is in `player`, what is written to disk
//! in `dlstore`, and the picture of what has arrived in `partmap`.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use osprey_core::limit::SpeedLimit;
use osprey_core::{MediaKind, Progress, Unit};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tokio::sync::{Notify, Semaphore};
use url::Url;

use crate::dlstore::{self, Saved, Spec};
use crate::emit_ui;
use crate::partmap::PartMap;
use crate::player::{self, DownloadRequest};

/// Downloads running at once. More would mostly compete for bandwidth.
const MAX_PARALLEL: usize = 3;

/// How often a lost connection is tried again before the download counts as
/// failed. Every new byte gives the tries back, so a bad connection that
/// still gets somewhere is never given up on.
const TRIES: u32 = 6;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Merging,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    fn unfinished(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Merging | Self::Paused
        )
    }
}

/// What `done` and `total` count.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Count {
    Bytes,
    Segments,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: u32,
    pub name: String,
    pub url: String,
    /// The site of the page it was found on.
    #[serde(default)]
    pub site: String,
    pub kind: MediaKind,
    pub private: bool,
    pub state: JobState,
    /// Progress in `unit`: bytes for files, pieces for streams.
    pub done: u64,
    pub total: Option<u64>,
    pub unit: Count,
    /// Bytes received so far in this run, for streams as well.
    pub bytes: u64,
    /// The finished file's size.
    #[serde(default)]
    pub size: Option<u64>,
    /// Bytes per second, averaged over the last few seconds.
    pub speed: u64,
    /// Seconds left, when it can be estimated.
    pub eta: Option<u64>,
    pub note: Option<String>,
    pub path: Option<String>,
    pub error: Option<String>,
    /// Automatic tries used since the last new byte.
    pub retries: u32,
    /// When it was added and when it finished, in seconds since 1970.
    #[serde(default)]
    pub added: u64,
    #[serde(default)]
    pub finished: Option<u64>,
    /// What has arrived, see `partmap`. Only while there is something to see.
    #[serde(default)]
    pub map: String,
    #[serde(default)]
    pub busy: Vec<usize>,
    /// Unfinished when BM Osprey was closed last time.
    #[serde(default)]
    pub from_before: bool,
}

/// The numbers of a running download. Sent on their own, so a long list is
/// not sent again for every step of one download.
#[derive(Debug, Clone, Serialize)]
pub struct Numbers {
    id: u32,
    done: u64,
    total: Option<u64>,
    bytes: u64,
    speed: u64,
    eta: Option<u64>,
    map: String,
    busy: Vec<usize>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn site_of(page: &str) -> String {
    Url::parse(page)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .map(|h| h.trim_start_matches("www.").to_string())
        .unwrap_or_default()
}

impl Job {
    pub fn new(id: u32, req: &DownloadRequest) -> Self {
        Self {
            url: req.url.clone(),
            site: site_of(&req.page),
            kind: req.kind,
            private: req.private,
            state: JobState::Queued,
            ..Self::blank(id, player::job_name(req))
        }
    }

    fn blank(id: u32, name: String) -> Self {
        Self {
            id,
            name,
            url: String::new(),
            site: String::new(),
            kind: MediaKind::Direct,
            private: false,
            state: JobState::Running,
            done: 0,
            total: None,
            unit: Count::Bytes,
            bytes: 0,
            size: None,
            speed: 0,
            eta: None,
            note: None,
            path: None,
            error: None,
            retries: 0,
            added: now_secs(),
            finished: None,
            map: String::new(),
            busy: Vec::new(),
            from_before: false,
        }
    }

    /// Nothing moves any more: no speed, no time left.
    fn rest(&mut self, state: JobState) {
        self.state = state;
        self.speed = 0;
        self.eta = None;
        self.busy.clear();
        if !matches!(state, JobState::Paused | JobState::Failed) {
            self.map.clear();
        }
    }

    fn numbers(&self) -> Numbers {
        Numbers {
            id: self.id,
            done: self.done,
            total: self.total,
            bytes: self.bytes,
            speed: self.speed,
            eta: self.eta,
            map: self.map.clone(),
            busy: self.busy.clone(),
        }
    }
}

/// One line of the list with what the interface does not see.
struct Entry {
    job: Job,
    /// Missing for a file a page saves itself, which cannot be started again.
    spec: Option<Spec>,
    map: Option<PartMap>,
    meter: Meter,
    leftovers: Vec<PathBuf>,
    /// The furthest any run got in this stage.
    best: u64,
}

impl Entry {
    fn new(job: Job, spec: Option<Spec>) -> Self {
        Self {
            job,
            spec,
            map: None,
            meter: Meter::new(Instant::now()),
            leftovers: Vec::new(),
            best: 0,
        }
    }

    fn landed(&mut self, at: u64, n: u64) {
        self.job.done += n;
        if self.job.unit == Count::Bytes {
            self.job.bytes += n;
            self.meter.got(n);
        } else {
            self.meter.pieces += 1;
        }
        if let Some(m) = &mut self.map {
            m.add(at, n, Some(Instant::now()));
        }
        if self.job.done > self.best {
            self.best = self.job.done;
            self.job.retries = 0;
        }
    }

    fn on(&mut self, event: Progress) {
        match event {
            Progress::Place { file, leftovers } => {
                if let Some(name) = file.file_name() {
                    self.job.name = name.to_string_lossy().into_owned();
                }
                self.leftovers = leftovers;
            }
            Progress::Start { label, total, unit } => {
                self.job.unit = match unit {
                    Unit::Bytes => Count::Bytes,
                    Unit::Segments => Count::Segments,
                };
                self.job.total = total;
                self.job.done = 0;
                self.job.note = Some(label);
                self.map = total.map(PartMap::new);
                self.meter = Meter::new(Instant::now());
            }
            Progress::Have { at, n } => {
                self.job.done += n;
                self.best = self.best.max(self.job.done);
                if let Some(m) = &mut self.map {
                    m.add(at, n, None);
                }
            }
            Progress::Advance { at, n } => self.landed(at, n),
            Progress::Bytes(n) => {
                self.job.bytes += n;
                self.meter.got(n);
            }
            Progress::Joining => {
                self.job.rest(JobState::Merging);
                self.job.note = None;
            }
            Progress::Status(msg) => self.job.note = Some(msg),
            Progress::Finish => self.best = 0,
        }
    }

    /// Works out what the panel shows, from what came in since last time.
    fn refresh(&mut self, now: Instant) {
        if self.job.state != JobState::Running {
            return;
        }
        self.job.speed = self.meter.speed(now);
        let left = self
            .job
            .total
            .map(|t| t.saturating_sub(self.job.done))
            .and_then(|left| match self.job.unit {
                Count::Bytes => Some(left),
                // Pieces left times the average piece so far.
                Count::Segments => (self.meter.pieces > 0)
                    .then(|| left.saturating_mul(self.meter.bytes / self.meter.pieces)),
            });
        self.job.eta = left
            .filter(|_| self.job.speed > 0)
            .map(|b| b / self.job.speed);
        if let Some(m) = &self.map {
            self.job.map = m.digits();
            self.job.busy = m.busy(now);
        }
    }
}

/// Speed over the last few seconds rather than the last one. Parallel
/// connections and the speed limit deliver bytes in bursts, and a one
/// second reading would jump around with them.
struct Meter {
    /// Start of the time the kept readings cover.
    since: Instant,
    readings: VecDeque<(Instant, u64)>,
    fresh: u64,
    /// Everything in this run, for the size of an average piece.
    bytes: u64,
    pieces: u64,
}

impl Meter {
    const SPAN: Duration = Duration::from_secs(5);

    fn new(now: Instant) -> Self {
        Self {
            since: now,
            readings: VecDeque::new(),
            fresh: 0,
            bytes: 0,
            pieces: 0,
        }
    }

    fn got(&mut self, n: u64) {
        self.fresh += n;
        self.bytes += n;
    }

    fn speed(&mut self, now: Instant) -> u64 {
        self.readings
            .push_back((now, std::mem::take(&mut self.fresh)));
        while let Some((t, _)) = self.readings.front() {
            if now.duration_since(*t) <= Self::SPAN {
                break;
            }
            self.since = *t;
            self.readings.pop_front();
        }
        let span = now.duration_since(self.since).as_secs_f64();
        if span < 1.0 {
            return 0;
        }
        let total: u64 = self.readings.iter().map(|(_, b)| b).sum();
        (total as f64 / span) as u64
    }
}

/// Whether a status note still matters once a download is finished.
fn worth_keeping(note: &str) -> bool {
    ["could not", "gaps", "not found", "separate", "raw"]
        .iter()
        .any(|w| note.contains(w))
}

/// Network trouble is worth another try. A refusal (403, 404), DRM, a full
/// disk or a broken stream is not. One exception: a refusal after bytes
/// came in is often a link that ran out, and starting again from the first
/// address gets a fresh one.
fn worth_retrying(e: &osprey_core::Error, tries: u32, got_some: bool) -> bool {
    use std::io::ErrorKind as Io;
    if tries >= TRIES {
        return false;
    }
    match e {
        osprey_core::Error::Http(_) => true,
        osprey_core::Error::Io(e) => matches!(
            e.kind(),
            Io::UnexpectedEof
                | Io::ConnectionReset
                | Io::ConnectionAborted
                | Io::ConnectionRefused
                | Io::BrokenPipe
                | Io::TimedOut
                | Io::Interrupted
        ),
        osprey_core::Error::Status { status, .. } => match *status {
            408 | 429 | 500.. => true,
            401 | 403 | 410 => got_some && tries == 0,
            _ => false,
        },
        // A login page where a piece should be, the same story.
        osprey_core::Error::WebPage => got_some && tries == 0,
        osprey_core::Error::Changed => true,
        _ => false,
    }
}

/// 3 seconds, then 12, then 27, and never more than a minute.
fn wait_before(try_number: u32) -> Duration {
    Duration::from_secs(u64::from(3 * try_number * try_number).min(60))
}

/// What went wrong for a moment, in a few words.
fn hiccup(e: &osprey_core::Error) -> String {
    match e {
        osprey_core::Error::Status {
            status: status @ (408 | 429 | 500..),
            ..
        } => format!("The server is busy ({status})"),
        osprey_core::Error::Status { .. } | osprey_core::Error::WebPage => {
            "The link may have run out".into()
        }
        osprey_core::Error::Changed => "The file changed on the server".into(),
        _ => "Connection lost".into(),
    }
}

/// The reason in plain words, with what to do when there is something.
fn explain(e: &osprey_core::Error) -> String {
    match e {
        osprey_core::Error::Io(io) if io.kind() == std::io::ErrorKind::StorageFull => {
            "The disk is full. Make room, then press Retry.".into()
        }
        osprey_core::Error::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied => {
            "BM Osprey may not write to this folder. Pick another one in Settings.".into()
        }
        osprey_core::Error::Status {
            status: status @ (401 | 403 | 404 | 410),
            ..
        } => format!(
            "The server refused the link ({status}). It may have run out. Open the page and pick the video again."
        ),
        other => other.to_string(),
    }
}

/// The newest run of a download.
struct Run {
    task: tauri::async_runtime::JoinHandle<()>,
    /// Held by a run until it is really gone. One that was stopped may
    /// still be writing its last bytes and holding its file name, so the
    /// next one waits for its turn.
    turn: Arc<tokio::sync::Mutex<()>>,
}

pub struct Manager {
    entries: Mutex<Vec<Entry>>,
    tasks: Mutex<HashMap<u32, Run>>,
    next: AtomicU32,
    /// The list itself changed: something was added, removed, renamed, or
    /// went from one state to another.
    changed: AtomicBool,
    /// There is something to show or to work out. With nothing going on the
    /// manager sleeps and sets no timers.
    wake: Notify,
    slots: Arc<Semaphore>,
    /// How many downloads may run at once, the size of `slots`.
    parallel: Mutex<usize>,
    /// Shared by every download. 0 means no limit.
    pub limit: Arc<SpeedLimit>,
    /// Where the list is saved. None in a test run of a page, which must
    /// not touch the person's own list.
    home: Option<PathBuf>,
    remember: AtomicBool,
}

impl Manager {
    /// With `home`, the list from last time is read from there and kept
    /// there, unless `remember` is off.
    pub fn new(home: Option<PathBuf>, remember: bool) -> Self {
        let me = Self {
            entries: Mutex::new(Vec::new()),
            tasks: Mutex::new(HashMap::new()),
            next: AtomicU32::new(1),
            changed: AtomicBool::new(false),
            wake: Notify::new(),
            slots: Arc::new(Semaphore::new(MAX_PARALLEL)),
            parallel: Mutex::new(MAX_PARALLEL),
            limit: Arc::new(SpeedLimit::new(0)),
            home,
            remember: AtomicBool::new(remember),
        };
        if let Some(home) = me.home.as_deref().filter(|_| remember) {
            me.take_back(dlstore::load(home));
        }
        me
    }

    /// Puts the list from last time back. What was running waits for the
    /// person to say go: nothing is fetched just because the app started.
    fn take_back(&self, saved: Vec<Saved>) {
        let mut entries = self.entries();
        let mut abandoned = Vec::new();
        for s in saved {
            let mut e = Entry::new(s.job, s.spec);
            e.leftovers = s.leftovers;
            if e.job.state == JobState::Cancelled {
                abandoned.extend(e.leftovers);
                continue;
            }
            if e.job.state.unfinished() {
                if e.spec.is_none() {
                    continue;
                }
                e.job.rest(JobState::Paused);
                e.job.note = None;
                e.job.from_before = true;
            }
            e.job.id = self.next.fetch_add(1, Ordering::Relaxed);
            entries.push(e);
        }
        drop(entries);
        if !abandoned.is_empty() {
            tauri::async_runtime::spawn(async move {
                osprey_core::names::remove_leftovers(&abandoned).await;
            });
        }
    }

    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().expect("downloads")
    }

    /// Changes one entry, and works out by itself whether the list has to
    /// be sent and saved again or only the numbers moved.
    fn update(&self, id: u32, f: impl FnOnce(&mut Entry)) {
        let mut entries = self.entries();
        let Some(e) = entries.iter_mut().find(|e| e.job.id == id) else {
            return;
        };
        let shape = |j: &Job| {
            (
                j.state,
                j.name.clone(),
                j.note.clone(),
                j.error.clone(),
                j.path.clone(),
                j.retries,
                j.unit,
            )
        };
        let before = shape(&e.job);
        f(e);
        if shape(&e.job) != before {
            self.changed.store(true, Ordering::Relaxed);
            self.wake.notify_one();
        }
    }

    fn state_of(&self, id: u32) -> Option<JobState> {
        self.entries()
            .iter()
            .find(|e| e.job.id == id)
            .map(|e| e.job.state)
    }

    fn touch(&self) {
        self.changed.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }

    /// Changes how many downloads run at once. More starts waiting ones
    /// now. Fewer takes effect as running downloads finish, none is stopped.
    pub fn set_parallel(&self, n: usize) {
        let n = n.clamp(1, 10);
        let mut now = self.parallel.lock().expect("parallel");
        if n > *now {
            self.slots.add_permits(n - *now);
        } else if n < *now {
            let fewer = (*now - n) as u32;
            let slots = self.slots.clone();
            tauri::async_runtime::spawn(async move {
                if let Ok(p) = slots.acquire_many_owned(fewer).await {
                    p.forget();
                }
            });
        }
        *now = n;
    }

    /// Remember the list across restarts or not. Off also deletes what was
    /// saved, at once.
    pub fn set_remember(&self, on: bool) {
        self.remember.store(on, Ordering::Relaxed);
        if let (false, Some(home)) = (on, &self.home) {
            dlstore::forget(home);
        }
        self.touch();
    }

    // ----- files a page or a script saves itself -----

    /// Adds a file a page or script is saving itself. There is nothing to
    /// fetch, so pause and resume do not apply.
    pub fn begin_local(&self, name: String, size: u64) -> u32 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut job = Job::blank(id, name);
        job.total = (size > 0).then_some(size);
        self.entries().push(Entry::new(job, None));
        self.touch();
        id
    }

    pub fn local_progress(&self, id: u32, written: u64) {
        self.update(id, |e| {
            let more = written.saturating_sub(e.job.done);
            e.meter.got(more);
            e.job.done = written;
            e.job.bytes = written;
        });
    }

    pub fn local_done(&self, id: u32, path: String) {
        self.update(id, |e| {
            e.job.size = Some(e.job.done);
            e.job.rest(JobState::Done);
            e.job.finished = Some(now_secs());
            e.job.path = Some(path);
        });
    }

    pub fn local_failed(&self, id: u32, why: &str) {
        self.update(id, |e| {
            if e.job.state != JobState::Cancelled {
                e.job.rest(JobState::Failed);
                e.job.error = Some(why.to_string());
            }
        });
    }

    pub fn is_cancelled(&self, id: u32) -> bool {
        !matches!(self.state_of(id), Some(s) if s != JobState::Cancelled)
    }

    // ----- what the interface asks -----

    pub fn snapshot(&self) -> Vec<Job> {
        self.entries().iter().map(|e| e.job.clone()).collect()
    }

    pub fn path_of(&self, id: u32) -> Option<String> {
        self.entries()
            .iter()
            .find(|e| e.job.id == id)
            .and_then(|e| e.job.path.clone())
    }

    /// The page a download was found on, to pick the video there again.
    pub fn page_of(&self, id: u32) -> Option<(String, bool)> {
        self.entries()
            .iter()
            .find(|e| e.job.id == id)
            .and_then(|e| e.spec.as_ref())
            .map(|s| (s.req.page.clone(), s.req.private))
            .filter(|(p, _)| p.starts_with("http"))
    }

    fn saved(&self) -> Vec<Saved> {
        self.entries()
            .iter()
            // A page's own save cannot be finished after a restart.
            .filter(|e| e.spec.is_some() || e.job.state == JobState::Done)
            .map(|e| Saved {
                job: e.job.clone(),
                spec: e.spec.clone(),
                leftovers: e.leftovers.clone(),
            })
            .collect()
    }

    /// Writes the list to disk now. Called when it changes and on exit.
    pub fn save(&self) {
        if let Some(home) = &self.home {
            if self.remember.load(Ordering::Relaxed) {
                dlstore::save(home, self.saved());
            }
        }
    }

    /// Keeps the interface and the saved list current: the whole list when
    /// it changed, only the numbers of what runs otherwise, twice a second
    /// at most, and nothing at all when nothing runs.
    pub fn spawn_emitter(self: &Arc<Self>, app: AppHandle) {
        const TICK: Duration = Duration::from_millis(500);
        // So a crash or a power cut does not take the numbers back to 0.
        // The half files keep their own notes every second.
        const SAVE: Duration = Duration::from_secs(15);
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut saved = Instant::now();
            loop {
                let changed = me.changed.swap(false, Ordering::Relaxed);
                let running: Vec<Numbers> = {
                    let now = Instant::now();
                    let mut entries = me.entries();
                    entries
                        .iter_mut()
                        .filter(|e| e.job.state == JobState::Running)
                        .map(|e| {
                            e.refresh(now);
                            e.job.numbers()
                        })
                        .collect()
                };
                if changed {
                    emit_ui(&app, "downloads", me.snapshot());
                } else if !running.is_empty() {
                    emit_ui(&app, "download-numbers", running.clone());
                }
                if changed || (!running.is_empty() && saved.elapsed() > SAVE) {
                    // Off this thread: it waits for the disk.
                    let me = me.clone();
                    let _ = tokio::task::spawn_blocking(move || me.save()).await;
                    saved = Instant::now();
                }
                if changed || !running.is_empty() {
                    tokio::time::sleep(TICK).await;
                } else {
                    me.wake.notified().await;
                }
            }
        });
    }

    // ----- what the person asks -----

    fn stop_task(&self, id: u32) {
        if let Some(run) = self.tasks.lock().expect("tasks").get(&id) {
            run.task.abort();
        }
    }

    /// Gives a download up. What it has stays until it is removed from the
    /// list, so a slip of the hand can be taken back with Retry.
    pub fn cancel(&self, id: u32) {
        if !self.state_of(id).is_some_and(JobState::unfinished) {
            return;
        }
        self.stop_task(id);
        self.update(id, |e| {
            e.job.rest(JobState::Cancelled);
            e.job.note = None;
            e.job.from_before = false;
        });
    }

    /// Stops a download and keeps what it has. Not while ffmpeg is
    /// joining the pieces, which only takes a moment.
    pub fn pause(&self, id: u32) -> Result<(), String> {
        match self.state_of(id) {
            Some(JobState::Queued | JobState::Running) => {}
            Some(JobState::Merging) => return Err("almost done, joining the pieces".into()),
            _ => return Ok(()),
        }
        if !self
            .entries()
            .iter()
            .any(|e| e.job.id == id && e.spec.is_some())
        {
            return Err("the page is saving this file itself, it cannot be paused".into());
        }
        self.stop_task(id);
        self.update(id, |e| {
            e.refresh(Instant::now());
            e.job.rest(JobState::Paused);
            e.job.note = None;
        });
        Ok(())
    }

    /// Resumes a paused download, or retries a failed or cancelled one.
    /// What is already on disk is reused, so it continues where it was.
    pub fn resume(self: &Arc<Self>, app: &AppHandle, id: u32) -> Result<(), String> {
        match self.state_of(id) {
            Some(JobState::Paused | JobState::Failed | JobState::Cancelled) => {}
            _ => return Ok(()),
        }
        if !self
            .entries()
            .iter()
            .any(|e| e.job.id == id && e.spec.is_some())
        {
            return Err("this download can no longer be resumed".into());
        }
        self.update(id, |e| {
            e.job.state = JobState::Queued;
            e.job.error = None;
            e.job.note = None;
            e.job.retries = 0;
            e.job.from_before = false;
        });
        self.run(app.clone(), id);
        Ok(())
    }

    fn ids(&self, which: impl Fn(&Entry) -> bool) -> Vec<u32> {
        self.entries()
            .iter()
            .filter(|e| which(e))
            .map(|e| e.job.id)
            .collect()
    }

    pub fn pause_all(&self) {
        // The waiting ones first, or they would take the free places.
        for state in [JobState::Queued, JobState::Running] {
            for id in self.ids(|e| e.job.state == state && e.spec.is_some()) {
                let _ = self.pause(id);
            }
        }
    }

    /// Starts everything that is paused, and what failed.
    pub fn resume_all(self: &Arc<Self>, app: &AppHandle) {
        for id in self
            .ids(|e| matches!(e.job.state, JobState::Paused | JobState::Failed) && e.spec.is_some())
        {
            let _ = self.resume(app, id);
        }
    }

    /// Takes a download off the list. A finished file stays where it is.
    /// What an unfinished one left on disk is deleted.
    pub fn remove(self: &Arc<Self>, id: u32) {
        self.stop_task(id);
        let last = self.tasks.lock().expect("tasks").remove(&id);
        let gone = {
            let mut entries = self.entries();
            let at = entries.iter().position(|e| e.job.id == id);
            at.map(|i| entries.remove(i))
        };
        self.touch();
        let Some(e) = gone else { return };
        if e.job.state == JobState::Done || e.leftovers.is_empty() {
            return;
        }
        tauri::async_runtime::spawn(async move {
            // The last write may still be on its way to the disk.
            if let Some(run) = last {
                drop(run.turn.lock().await);
            }
            for wait in [200, 2000] {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                osprey_core::names::remove_leftovers(&e.leftovers).await;
            }
        });
    }

    /// Takes everything finished or given up off the list. Failed ones stay,
    /// they can still be retried.
    pub fn clear_ended(self: &Arc<Self>) {
        for id in self.ids(|e| matches!(e.job.state, JobState::Done | JobState::Cancelled)) {
            self.remove(id);
        }
    }

    pub fn start(self: &Arc<Self>, app: AppHandle, req: DownloadRequest, out_dir: PathBuf) -> u32 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let job = Job::new(id, &req);
        self.entries()
            .push(Entry::new(job, Some(Spec { req, out_dir })));
        self.touch();
        self.run(app, id);
        id
    }

    fn run(self: &Arc<Self>, app: AppHandle, id: u32) {
        let me = self.clone();
        self.replace_task(id, async move {
            let _slot = me.slots.clone().acquire_owned().await;
            me.work(&app, id).await;
        });
    }

    /// Starts a run once the one before it is really over.
    fn replace_task(&self, id: u32, run: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks.lock().expect("tasks");
        let turn = tasks.get(&id).map(|r| r.turn.clone()).unwrap_or_default();
        let task = tauri::async_runtime::spawn({
            let turn = turn.clone();
            async move {
                let _turn = turn.lock_owned().await;
                run.await;
            }
        });
        tasks.insert(id, Run { task, turn });
    }

    async fn work(self: &Arc<Self>, app: &AppHandle, id: u32) {
        let spec = self
            .entries()
            .iter()
            .find(|e| e.job.id == id)
            .and_then(|e| e.spec.clone());
        let Some(spec) = spec else { return };
        if let Err(e) = tokio::fs::create_dir_all(&spec.out_dir).await {
            let why = format!("Could not make the folder {}: {e}", spec.out_dir.display());
            self.update(id, |e| {
                e.job.rest(JobState::Failed);
                e.job.error = Some(why);
            });
            return;
        }
        loop {
            self.update(id, |e| {
                e.job.state = JobState::Running;
                e.job.bytes = 0;
            });
            // Read again each time: cookies, the route and the download
            // style may all have changed since the last run.
            let cookies = Some(player::cookies(app, &spec.req));
            let (gateway, how) = crate::download_setup(app);
            let mut opts =
                player::fetch_options(&spec.req, cookies, gateway, spec.out_dir.clone(), how);
            opts.direct.limit = Some(self.limit.clone());
            opts.hls.limit = Some(self.limit.clone());

            let progress = {
                let me = self.clone();
                Arc::new(move |event| me.update(id, |e| e.on(event)))
            };
            match osprey_core::fetch(&spec.req.url, &opts, progress).await {
                Ok(path) => {
                    crate::openwith::mark_as_from_the_web(&path);
                    let size = tokio::fs::metadata(&path).await.ok().map(|m| m.len());
                    self.update(id, |e| {
                        e.job.rest(JobState::Done);
                        e.job.size = size;
                        e.job.finished = Some(now_secs());
                        // Keep only notes worth reading afterwards, such
                        // as gaps or a raw stream kept, not stage names.
                        if !e.job.note.as_deref().is_some_and(worth_keeping) {
                            e.job.note = None;
                        }
                        e.job.name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        e.job.path = Some(path.display().to_string());
                        e.leftovers.clear();
                    });
                    return;
                }
                Err(err) => {
                    let mut wait = None;
                    self.update(id, |e| {
                        let got_some = e.job.bytes > 0;
                        if worth_retrying(&err, e.job.retries, got_some) {
                            e.job.retries += 1;
                            let w = wait_before(e.job.retries);
                            wait = Some(w);
                            e.job.speed = 0;
                            e.job.eta = None;
                            e.job.busy.clear();
                            e.meter = Meter::new(Instant::now());
                            e.job.note = Some(format!(
                                "{}. Trying again in {} s ({} of {TRIES})",
                                hiccup(&err),
                                w.as_secs(),
                                e.job.retries
                            ));
                        } else {
                            e.refresh(Instant::now());
                            e.job.rest(JobState::Failed);
                            e.job.note = None;
                            e.job.error = Some(explain(&err));
                        }
                    });
                    match wait {
                        Some(w) => tokio::time::sleep(w).await,
                        None => return,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::tests::req;

    fn entry(state: JobState) -> Entry {
        let r = req(
            "https://cdn.test/a.mp4",
            "https://www.site.test/w",
            MediaKind::Direct,
        );
        let mut job = Job::new(1, &r);
        job.state = state;
        Entry::new(
            job,
            Some(Spec {
                req: r,
                out_dir: "/d".into(),
            }),
        )
    }

    fn start(total: u64, unit: Unit) -> Progress {
        Progress::Start {
            label: "download".into(),
            total: Some(total),
            unit,
        }
    }

    /// Pause and then Resume at once: the run that was stopped still holds
    /// the file name until it is gone, and the next must not miss that.
    #[test]
    fn a_new_run_waits_until_the_stopped_one_is_gone() {
        struct Name(Arc<AtomicBool>);
        impl Drop for Name {
            fn drop(&mut self) {
                std::thread::sleep(Duration::from_millis(50));
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let held = Arc::new(AtomicBool::new(false));
        let me = Manager::new(None, false);
        let name = held.clone();
        me.replace_task(1, async move {
            name.store(true, Ordering::SeqCst);
            let _name = Name(name);
            // Busy for a moment, so the stop comes in the middle of it.
            std::thread::sleep(Duration::from_millis(50));
            tokio::time::sleep(Duration::from_secs(60)).await;
        });
        while !held.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        me.stop_task(1);
        // One that is stopped while it waits must not let the next one in.
        me.replace_task(1, std::future::pending());
        me.stop_task(1);
        let (tell, told) = std::sync::mpsc::channel();
        me.replace_task(1, async move {
            let _ = tell.send(held.load(Ordering::SeqCst));
        });
        let still_held = told.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!still_held, "the name was still taken");
        // And the newest run is the one a stop reaches.
        me.replace_task(1, std::future::pending());
        me.stop_task(1);
        let last = me.tasks.lock().unwrap().remove(&1).unwrap();
        let ended = tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(5), last.task).await
        });
        assert!(ended.is_ok(), "still running");
    }

    #[test]
    fn what_was_there_before_is_not_speed() {
        let mut e = entry(JobState::Running);
        e.on(start(1000, Unit::Bytes));
        e.on(Progress::Have { at: 0, n: 600 });
        e.on(Progress::Advance { at: 600, n: 100 });
        let later = e.meter.since + Duration::from_secs(2);
        e.refresh(later);
        assert_eq!((e.job.done, e.job.speed, e.job.eta), (700, 50, Some(6)));
        // Nothing for a while: the speed goes down to nothing, and no time
        // left is made up.
        e.refresh(later + Duration::from_secs(10));
        assert_eq!((e.job.speed, e.job.eta), (0, None));
    }

    #[test]
    fn a_streams_time_left_ignores_pieces_from_before() {
        let mut e = entry(JobState::Running);
        e.on(start(10, Unit::Segments));
        for at in 0..4 {
            e.on(Progress::Have { at, n: 1 });
        }
        for at in 4..6 {
            e.on(Progress::Bytes(1000));
            e.on(Progress::Advance { at, n: 1 });
        }
        e.refresh(e.meter.since + Duration::from_secs(2));
        assert_eq!(e.job.speed, 1000);
        assert_eq!(e.job.eta, Some(4), "4 pieces of 1000 bytes left");
        assert_eq!(e.job.map, "9999990000");
    }

    #[test]
    fn tries_come_back_with_every_new_byte() {
        let gone = || osprey_core::Error::Io(std::io::ErrorKind::ConnectionReset.into());
        assert!(worth_retrying(&gone(), 0, false));
        assert!(!worth_retrying(&gone(), TRIES, true));
        let mut e = entry(JobState::Running);
        e.job.retries = 4;
        e.on(start(100, Unit::Bytes));
        e.on(Progress::Advance { at: 0, n: 10 });
        assert_eq!(e.job.retries, 0);
        // A server that can only start over must not go round for ever: the
        // same bytes again are not progress.
        e.job.retries = 3;
        e.on(start(100, Unit::Bytes));
        e.on(Progress::Advance { at: 0, n: 10 });
        assert_eq!(e.job.retries, 3);
        e.on(Progress::Advance { at: 10, n: 1 });
        assert_eq!(e.job.retries, 0);
    }

    #[test]
    fn refusals_and_a_full_disk_are_not_retried() {
        let status = |status| osprey_core::Error::Status {
            status,
            url: String::new(),
        };
        for s in [429, 500, 503] {
            assert!(worth_retrying(&status(s), 0, false), "{s}");
        }
        assert!(!worth_retrying(&status(404), 0, true));
        assert!(!worth_retrying(&status(403), 0, false));
        assert!(
            worth_retrying(&status(403), 0, true),
            "the link may have run out"
        );
        assert!(!worth_retrying(&status(403), 1, true), "but only once");
        let full = osprey_core::Error::Io(std::io::ErrorKind::StorageFull.into());
        assert!(!worth_retrying(&full, 0, true));
        assert!(explain(&full).contains("disk is full"));
        let waits: Vec<u64> = (1..=TRIES).map(|n| wait_before(n).as_secs()).collect();
        assert_eq!(waits, [3, 12, 27, 48, 60, 60]);
    }

    #[test]
    fn last_times_downloads_come_back_paused() {
        let dir = tempfile::tempdir().unwrap();
        let home = Some(dir.path().to_path_buf());
        let m = Manager::new(home.clone(), true);
        for (i, state) in [
            JobState::Running,
            JobState::Done,
            JobState::Failed,
            JobState::Cancelled,
        ]
        .into_iter()
        .enumerate()
        {
            let mut e = entry(state);
            e.job.id = i as u32 + 1;
            e.job.done = 40;
            e.job.total = Some(100);
            m.entries().push(e);
        }
        // A file a page was saving itself cannot come back.
        m.begin_local("from a page.bin".into(), 10);
        m.save();

        let back = Manager::new(home.clone(), true);
        let jobs = back.snapshot();
        let states: Vec<_> = jobs.iter().map(|j| (j.id, j.state)).collect();
        assert_eq!(
            states,
            [
                (1, JobState::Paused),
                (2, JobState::Done),
                (3, JobState::Failed)
            ]
        );
        assert!(jobs[0].from_before && !jobs[1].from_before);
        assert_eq!((jobs[0].done, jobs[0].total), (40, Some(100)));
        assert_eq!(jobs[0].site, "site.test");
        assert_eq!(
            back.page_of(1),
            Some(("https://www.site.test/w".into(), false))
        );

        // Turned off: nothing is read, and what was there is deleted.
        back.set_remember(false);
        assert!(!dir.path().join("downloads.json").exists());
        back.save();
        assert!(Manager::new(home, true).snapshot().is_empty());
    }

    #[test]
    fn pausing_keeps_the_picture_and_stops_the_clock() {
        let m = Manager::new(None, true);
        let mut e = entry(JobState::Running);
        e.on(start(96, Unit::Bytes));
        e.on(Progress::Advance { at: 0, n: 48 });
        e.job.speed = 5;
        m.entries().push(e);
        m.pause(1).unwrap();
        let j = &m.snapshot()[0];
        assert_eq!((j.state, j.speed, j.eta), (JobState::Paused, 0, None));
        assert_eq!(j.map, "9".repeat(48) + &"0".repeat(48));
        assert!(j.busy.is_empty());
        m.cancel(1);
        assert!(m.is_cancelled(1));
        assert!(m.is_cancelled(99), "one that is gone counts as cancelled");
    }
}
