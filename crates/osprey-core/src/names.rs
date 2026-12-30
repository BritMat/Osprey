//! Where a download is saved, and who may write there.
//!
//! Two downloads can want the same name: `video.mp4` is a common one. The
//! finished file shows that a name is taken, but while a download runs only
//! its half file exists. So a running download holds its name here, and a
//! half file left by another download counts as taken too. A file can then
//! never hold bytes from two downloads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::Result;

/// What lies next to a name from an earlier, unfinished download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leftover {
    None,
    /// This same download, so it carries on there.
    Ours,
    /// Another one, which may still be resumed.
    Another,
}

static HELD: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// A name held by a running download. Dropping it lets the name go.
#[derive(Debug)]
pub(crate) struct Claim {
    pub path: PathBuf,
}

/// Windows and macOS see `A.mp4` and `a.mp4` as one file.
fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

impl Claim {
    /// None when a running download holds the name.
    fn new(path: PathBuf) -> Option<Self> {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        let free = held.get_or_insert_with(HashSet::new).insert(key(&path));
        // Only made when the name was free: dropping one lets the name go.
        free.then(|| Self { path })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(held) = held.as_mut() {
            held.remove(&key(&self.path));
        }
    }
}

/// `clip.mp4`, then `clip (1).mp4`, `clip (2).mp4` and so on.
fn numbered(path: &Path, n: u32) -> PathBuf {
    if n == 0 {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    path.with_file_name(format!("{stem} ({n}){ext}"))
}

/// Holds a free name for a file, `path` itself when it can. `leftover`
/// tells what an unfinished download left next to a name.
pub(crate) async fn claim_file(
    path: PathBuf,
    leftover: impl Fn(&Path) -> Leftover + Send + 'static,
) -> Result<Claim> {
    let picked = tokio::task::spawn_blocking(move || {
        // The half file of this download may sit under a later number, when
        // the first name was taken at the time and is free again now.
        const LOOK_BACK: u32 = 32;
        for n in 0..LOOK_BACK {
            let name = numbered(&path, n);
            if leftover(&name) == Leftover::Ours && !name.exists() {
                if let Some(c) = Claim::new(name) {
                    return c;
                }
            }
        }
        for n in 0.. {
            let name = numbered(&path, n);
            if !name.exists() && leftover(&name) != Leftover::Another {
                if let Some(c) = Claim::new(name) {
                    return c;
                }
            }
        }
        unreachable!("the numbers do not run out")
    })
    .await;
    picked.map_err(|e| std::io::Error::other(e).into())
}

/// Holds the folder for a stream's pieces. It may exist already, that is
/// how a download carries on. Only a running download keeps others out.
pub(crate) fn claim_folder(path: PathBuf) -> Claim {
    (0..)
        .find_map(|n| Claim::new(numbered(&path, n)))
        .expect("the numbers do not run out")
}

/// True for the names BM Osprey gives to unfinished work: half files, their
/// notes and the folders with a stream's pieces.
fn is_leftover(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return false;
    };
    let folder = name
        .strip_prefix(".osprey-")
        .and_then(|id| id.get(..16))
        .is_some_and(|id| id.bytes().all(|b| b.is_ascii_hexdigit()));
    folder || name.ends_with(".part") || name.ends_with(".osprey.json")
}

/// Deletes what an unfinished download left behind. Anything that does not
/// carry one of BM Osprey's own names is left alone, whatever the list says.
pub async fn remove_leftovers(paths: &[PathBuf]) {
    for p in paths.iter().filter(|p| is_leftover(p)) {
        let _ = match tokio::fs::symlink_metadata(p).await {
            Ok(m) if m.is_dir() => tokio::fs::remove_dir_all(p).await,
            Ok(_) => tokio::fs::remove_file(p).await,
            Err(_) => Ok(()),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_before_the_extension() {
        let p = Path::new("/d/a.b.mp4");
        assert_eq!(numbered(p, 0), p);
        assert_eq!(numbered(p, 2), Path::new("/d/a.b (2).mp4"));
        assert_eq!(numbered(Path::new("/d/file"), 1), Path::new("/d/file (1)"));
    }

    #[tokio::test]
    async fn a_held_name_goes_to_nobody_else() {
        let dir = tempfile::tempdir().unwrap();
        let want = dir.path().join("Clip.mp4");
        let none = |_: &Path| Leftover::None;
        let a = claim_file(want.clone(), none).await.unwrap();
        assert_eq!(a.path, want);
        let b = claim_file(dir.path().join("clip.mp4"), none).await.unwrap();
        assert_eq!(
            b.path,
            dir.path().join("clip (1).mp4"),
            "same file on Windows"
        );
        drop(a);
        let c = claim_file(want.clone(), none).await.unwrap();
        assert_eq!(c.path, want, "free again once it is let go");
    }

    #[tokio::test]
    async fn a_download_finds_its_own_half_file_again() {
        let dir = tempfile::tempdir().unwrap();
        let want = dir.path().join("clip.mp4");
        let mine = dir.path().join("clip (2).mp4");
        let look = {
            let mine = mine.clone();
            move |p: &Path| {
                if p == mine {
                    Leftover::Ours
                } else {
                    Leftover::None
                }
            }
        };
        let c = claim_file(want.clone(), look).await.unwrap();
        assert_eq!(c.path, mine);
        // Someone else's half file is left alone.
        let first = want.clone();
        let taken = move |p: &Path| {
            if p == first {
                Leftover::Another
            } else {
                Leftover::None
            }
        };
        let c = claim_file(want, taken).await.unwrap();
        assert_eq!(c.path, dir.path().join("clip (1).mp4"));
    }

    #[tokio::test]
    async fn only_own_leftovers_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        for f in ["a.mp4", "a.mp4.part", "a.mp4.osprey.json", "notes.txt"] {
            std::fs::write(at(f), "x").unwrap();
        }
        let pieces = at(".osprey-00ff00ff00ff00ff");
        for d in [
            pieces.clone(),
            at("holiday"),
            at(".osprey-backup-of-things"),
        ] {
            std::fs::create_dir(&d).unwrap();
            std::fs::write(d.join("f"), "x").unwrap();
        }
        remove_leftovers(&[
            at("a.mp4"),
            at("a.mp4.part"),
            at("a.mp4.osprey.json"),
            at("notes.txt"),
            pieces,
            at("holiday"),
            at(".osprey-backup-of-things"),
            at("not there.part"),
        ])
        .await;
        let mut left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [".osprey-backup-of-things", "a.mp4", "holiday", "notes.txt"]
        );
    }
}
