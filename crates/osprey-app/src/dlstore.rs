//! The download list on disk, so it is still there after a restart.
//!
//! What is written is as little as does the job. A download from a private
//! tab is never written. A finished one keeps its name, place and size, not
//! the address or the page. An unfinished one needs its address and the
//! headers the player sent, but never the cookies or sign in header: those
//! are read from the browser again when it carries on.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::downloads::{Job, JobState};
use crate::player::DownloadRequest;

/// Finished downloads remembered. The oldest go first.
const KEEP: usize = 200;

/// What starting a download again takes.
#[derive(Clone, Serialize, Deserialize)]
pub struct Spec {
    pub req: DownloadRequest,
    pub out_dir: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Saved {
    pub job: Job,
    #[serde(default)]
    pub spec: Option<Spec>,
    #[serde(default)]
    pub leftovers: Vec<PathBuf>,
}

fn path(home: &Path) -> PathBuf {
    home.join("downloads.json")
}

fn is_secret(header: &str) -> bool {
    ["cookie", "authorization", "proxy-authorization"]
        .iter()
        .any(|h| header.eq_ignore_ascii_case(h))
}

/// Only what may be written, see above.
pub fn trim(items: Vec<Saved>) -> Vec<Saved> {
    let mut items: Vec<Saved> = items
        .into_iter()
        .filter(|s| !s.job.private)
        .map(|mut s| {
            s.job.busy.clear();
            s.job.speed = 0;
            s.job.eta = None;
            if s.job.state == JobState::Done {
                s.spec = None;
                s.leftovers.clear();
                s.job.url.clear();
                s.job.site.clear();
            }
            if let Some(spec) = &mut s.spec {
                spec.req.sent.retain(|(k, _)| !is_secret(k));
                spec.req.tab_label = None;
            }
            s
        })
        .collect();
    let done = items
        .iter()
        .filter(|s| s.job.state == JobState::Done)
        .count();
    let mut extra = done.saturating_sub(KEEP);
    items.retain(|s| {
        let drop = extra > 0 && s.job.state == JobState::Done;
        extra -= usize::from(drop);
        !drop
    });
    items
}

pub fn save(home: &Path, items: Vec<Saved>) {
    let items = trim(items);
    if items.is_empty() {
        return forget(home);
    }
    let Ok(text) = serde_json::to_vec(&items) else {
        return;
    };
    let to = path(home);
    let tmp = home.join("downloads.json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, to);
    }
}

pub fn forget(home: &Path) {
    let _ = std::fs::remove_file(path(home));
}

/// The list from last time. A damaged file is put aside, not overwritten.
pub fn load(home: &Path) -> Vec<Saved> {
    let from = path(home);
    let Ok(text) = std::fs::read(&from) else {
        return Vec::new();
    };
    match serde_json::from_slice(&text) {
        Ok(items) => items,
        Err(e) => {
            eprintln!(
                "the download list could not be read ({e}), it is kept as downloads.json.bad"
            );
            let _ = std::fs::rename(&from, home.join("downloads.json.bad"));
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::tests::req;
    use osprey_core::MediaKind;

    fn saved(id: u32, state: JobState, private: bool) -> Saved {
        let mut r = req(
            "https://cdn.test/v.m3u8?token=t",
            "https://site.test/w",
            MediaKind::Hls,
        );
        r.sent = vec![
            ("Referer".into(), "https://site.test/".into()),
            ("cookie".into(), "sid=secret".into()),
            ("Authorization".into(), "Bearer secret".into()),
        ];
        r.private = private;
        let mut job = Job::new(id, &r);
        job.state = state;
        job.name = format!("video {id}.mp4");
        job.map = "99".into();
        Saved {
            job,
            spec: Some(Spec {
                req: r,
                out_dir: "/d".into(),
            }),
            leftovers: vec!["/d/.osprey-0011223344556677".into()],
        }
    }

    #[test]
    fn a_restart_brings_the_list_back_without_secrets() {
        let dir = tempfile::tempdir().unwrap();
        save(
            dir.path(),
            vec![
                saved(1, JobState::Paused, false),
                saved(2, JobState::Done, false),
                saved(3, JobState::Running, true),
            ],
        );
        let text = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(!text.contains("secret"), "{text}");
        assert!(!text.contains("video 3"), "a private download was written");

        let back = load(dir.path());
        assert_eq!(back.len(), 2);
        let spec = back[0].spec.as_ref().unwrap();
        assert_eq!(spec.req.url, "https://cdn.test/v.m3u8?token=t");
        assert_eq!(spec.req.sent.len(), 1, "the referrer is still needed");
        assert_eq!(back[0].leftovers.len(), 1);
        // A finished one is a name and a place, nothing about the site.
        assert!(back[1].spec.is_none());
        let done = serde_json::to_string(&back[1]).unwrap();
        assert!(
            !done.contains("cdn.test") && !done.contains("site.test"),
            "{done}"
        );
    }

    #[test]
    fn nothing_worth_keeping_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), vec![saved(1, JobState::Done, false)]);
        assert!(path(dir.path()).exists());
        save(dir.path(), vec![saved(1, JobState::Done, true)]);
        assert!(!path(dir.path()).exists());
    }

    #[test]
    fn a_damaged_list_is_put_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path(dir.path()), "[{\"job\":").unwrap();
        assert!(load(dir.path()).is_empty());
        assert!(dir.path().join("downloads.json.bad").exists());
        assert!(load(dir.path()).is_empty());
    }

    #[test]
    fn only_the_oldest_finished_ones_are_dropped() {
        let mut all: Vec<Saved> = (0..KEEP as u32 + 5)
            .map(|i| saved(i, JobState::Done, false))
            .collect();
        all.insert(0, saved(900, JobState::Paused, false));
        let kept = trim(all);
        assert_eq!(kept.len(), KEEP + 1);
        assert_eq!((kept[0].job.id, kept[1].job.id), (900, 5));
    }
}
