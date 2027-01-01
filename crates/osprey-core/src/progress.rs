//! Progress reporting. The engine never prints anything itself. It sends
//! events to a callback, so the command line and the browser can each show
//! them their own way.

use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Bytes,
    Segments,
}

#[derive(Debug, Clone)]
pub enum Progress {
    /// A new stage started (for example "video" or "audio").
    Start {
        label: String,
        total: Option<u64>,
        unit: Unit,
    },
    /// Where the file will be saved, and what is on disk for it until it
    /// is done. `names::remove_leftovers` clears that away when the person
    /// gives the download up.
    Place {
        file: PathBuf,
        leftovers: Vec<PathBuf>,
    },
    /// Work an earlier run already finished: `n` units from `at` on, in the
    /// unit given by `Start`.
    Have { at: u64, n: u64 },
    /// Work that just finished: `n` units from `at` on. For a stream `at`
    /// is the number of the piece.
    Advance { at: u64, n: u64 },
    /// Bytes received. Sent by stream downloads, whose `Advance` counts
    /// pieces, so speed and time left can be shown in bytes too.
    Bytes(u64),
    /// Everything is here, and ffmpeg is making one file of it.
    Joining,
    /// A human readable note, such as "picked 1280x720 variant".
    Status(String),
    /// The current stage is done.
    Finish,
}

pub type ProgressFn = Arc<dyn Fn(Progress) + Send + Sync>;

/// A callback that ignores everything. Handy for tests and library users.
pub fn silent() -> ProgressFn {
    Arc::new(|_| {})
}
