//! osprey-core is the engine behind BM Osprey. It has no UI of its own, so the
//! command line tool and the browser share it.
//!
//! The usual entry point is [`fetch`], which probes a URL, picks the right
//! strategy (multi connection download or HLS assembly) and hands the
//! pieces to ffmpeg for the final file.

pub mod bypass;
pub mod client;
pub mod dash;
pub mod detect;
pub mod direct;
pub mod disk;
pub mod error;
pub mod ffmpeg;
pub mod filter;
pub mod gateway;
pub mod hls;
pub mod inspect;
pub mod limit;
pub mod names;
pub mod outside;
pub mod privacy;
pub mod probe;
pub mod progress;
pub mod settings;
pub mod textmode;
pub mod tools;
pub mod userscript;
pub mod ytdlp;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Reads the setting `OSPREY_<name>` from the environment. The app was
/// called BM Fetch before, so the old `BMF_<name>` still works for now.
pub fn env_var(name: &str) -> Option<OsString> {
    std::env::var_os(format!("OSPREY_{name}")).or_else(|| std::env::var_os(format!("BMF_{name}")))
}

/// When `new` is missing but `old` (the name BM Fetch used) exists, renames
/// old to new, so unfinished work from before the rename is picked up.
/// Does nothing if the rename fails, the work then starts over.
pub(crate) fn adopt_old_name(old: &Path, new: &Path) {
    if !new.exists() && old.exists() {
        let _ = std::fs::rename(old, new);
    }
}

/// What names a stream's work folder. Two qualities of one stream get a
/// folder each, so a resume never mixes pieces of different qualities.
fn work_key(url: &str, opts: &HlsOptions) -> String {
    match (opts.max_height, &opts.track) {
        (None, None) => url.to_string(),
        (height, track) => format!(
            "{url}\n{}\n{}",
            height.unwrap_or(0),
            track.as_deref().unwrap_or("")
        ),
    }
}

/// The folder where a stream's pieces are kept until they are joined.
fn work_dir(parent: &Path, url: &str) -> PathBuf {
    let id = fnv1a(url);
    let work = parent.join(format!(".osprey-{id:016x}"));
    adopt_old_name(&parent.join(format!(".bmf-{id:016x}")), &work);
    work
}

pub use bypass::{bypass, Bypassed};
pub use client::{build_client, Client, CookieLookup, RequestOptions};
pub use detect::{classify, scan_text, FoundMedia, MediaKind};
pub use direct::DirectOptions;
pub use error::{Error, Result};
pub use filter::{Filters, MediaRules, RequestKind};
pub use hls::HlsOptions;
pub use privacy::{DnsMode, Privacy, Route};
pub use probe::{probe, ProbeInfo};
pub use progress::{Progress, ProgressFn, Unit};

#[derive(Debug, Clone, Default)]
pub struct FetchOptions {
    pub request: RequestOptions,
    pub direct: DirectOptions,
    pub hls: HlsOptions,
    /// A file path, or an existing folder to save into. Defaults to the
    /// current folder with a name taken from the URL.
    pub output: Option<PathBuf>,
    /// When the sound is a separate address, it is fetched too and joined
    /// to the video in one file.
    pub audio: Option<SeparateAudio>,
}

/// The sound for a video that has none of its own.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeparateAudio {
    pub url: String,
    pub kind: MediaKind,
    /// The type of the joined file, like "mp4".
    pub ext: String,
}

/// Downloads whatever media lives at `url` and returns the path of the
/// finished file.
pub async fn fetch(url: &str, opts: &FetchOptions, progress: ProgressFn) -> Result<PathBuf> {
    if let Some(audio) = &opts.audio {
        return fetch_joined(url, audio, opts, progress).await;
    }
    let clients = client::build_clients(&opts.request)?;
    let client = clients.first().clone();
    let info = probe(&client, url).await?;

    match info.kind {
        MediaKind::Direct => {
            let name = info.filename.clone().unwrap_or_else(|| "download".into());
            let wanted = resolve_output(opts.output.as_deref(), &sanitize_filename(&name)).await?;
            let about = info.clone();
            let dest =
                names::claim_file(wanted, move |p| direct::leftover_for(&about, p)).await?;
            progress(Progress::Place {
                file: dest.path.clone(),
                leftovers: direct::leftovers(&dest.path),
            });
            direct::download(&clients, &info, &dest.path, &opts.direct, progress).await?;
            Ok(dest.path.clone())
        }
        MediaKind::Hls | MediaKind::Dash => {
            let stem = sanitize_filename(&stream_name(&info.final_url));
            let key = work_key(url, &opts.hls);
            let place = Place::new(opts, &format!("{stem}.mp4"), &key, &progress).await?;
            let out = if info.kind == MediaKind::Hls {
                hls::download(
                    &clients,
                    &info.final_url,
                    &place.work.path,
                    &opts.hls,
                    progress.clone(),
                )
                .await?
            } else {
                dash::download(
                    &clients,
                    &info.final_url,
                    &place.work.path,
                    &opts.hls,
                    &opts.direct,
                    progress.clone(),
                )
                .await?
            };
            finish_stream(&out, &place, progress).await
        }
        MediaKind::Page => Err(Error::Unsupported(format!(
            "{url} is a web page, not media. Try `osprey sniff` to list the media on it or `osprey bypass` if it is a short link"
        ))),
    }
}

/// The names a stream holds while it runs: the file it becomes, and the
/// folder its pieces are in until then.
struct Place {
    dest: names::Claim,
    work: names::Claim,
}

impl Place {
    async fn new(
        opts: &FetchOptions,
        default_name: &str,
        key: &str,
        progress: &ProgressFn,
    ) -> Result<Self> {
        let wanted = resolve_output(opts.output.as_deref(), default_name).await?;
        let parent = wanted.parent().map(Path::to_path_buf).unwrap_or_default();
        let dest = names::claim_file(wanted, direct::leftover_for_stream).await?;
        let work = names::claim_folder(work_dir(&parent, key));
        progress(Progress::Place {
            file: dest.path.clone(),
            leftovers: vec![work.path.clone()],
        });
        Ok(Self { dest, work })
    }
}

/// Fetches a video and its separate sound, each as a file or a stream, and
/// joins them. Unfinished work stays in the work folder, so a retry or a
/// resume carries on from there.
async fn fetch_joined(
    url: &str,
    audio: &SeparateAudio,
    opts: &FetchOptions,
    progress: ProgressFn,
) -> Result<PathBuf> {
    let clients = client::build_clients(&opts.request)?;
    let stem = sanitize_filename(&stream_name(url));
    let default_name = format!("{stem}.{}", audio.ext);
    let place = Place::new(opts, &default_name, &work_key(url, &opts.hls), &progress).await?;
    let work = &place.work.path;
    let video = fetch_track(&clients, url, &work.join("video"), opts, &progress).await?;
    let audio = fetch_track(&clients, &audio.url, &work.join("audio"), opts, &progress).await?;
    let out = hls::HlsOutput {
        video,
        audio: Some(audio),
    };
    finish_stream(&out, &place, progress).await
}

/// Saves one track in `dir`, and returns where it landed.
async fn fetch_track(
    clients: &client::Clients,
    url: &str,
    dir: &Path,
    opts: &FetchOptions,
    progress: &ProgressFn,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dir).await?;
    let info = probe(clients.first(), url).await?;
    match info.kind {
        MediaKind::Hls => {
            let out = hls::download(
                clients.clone(),
                &info.final_url,
                dir,
                &opts.hls,
                progress.clone(),
            )
            .await?;
            Ok(out.video)
        }
        MediaKind::Dash => {
            let out = dash::download(
                clients.clone(),
                &info.final_url,
                dir,
                &opts.hls,
                &opts.direct,
                progress.clone(),
            )
            .await?;
            Ok(out.video)
        }
        MediaKind::Direct => {
            let file = dir.join("track");
            direct::download(
                clients.clone(),
                &info,
                &file,
                &opts.direct,
                progress.clone(),
            )
            .await?;
            Ok(file)
        }
        other => Err(Error::Unsupported(format!(
            "cannot fetch a {other:?} track yet"
        ))),
    }
}

/// Turns finished tracks into the final file.
async fn finish_stream(
    out: &hls::HlsOutput,
    place: &Place,
    progress: ProgressFn,
) -> Result<PathBuf> {
    let (dest, work) = (&place.dest.path, &place.work.path);
    if ffmpeg::is_available().await {
        progress(Progress::Joining);
        // Made in the work folder and moved out when it is whole, so half a
        // video never carries the finished name.
        let mut name = std::ffi::OsString::from("joined.");
        name.push(dest.extension().unwrap_or("mp4".as_ref()));
        let joined = work.join(name);
        let merged = match &out.audio {
            Some(audio) => ffmpeg::mux(&out.video, audio, &joined).await,
            None => ffmpeg::remux(&out.video, &joined).await,
        };
        let merged = match merged {
            Ok(()) => tokio::fs::rename(&joined, dest).await.map_err(Error::from),
            Err(e) => Err(e),
        };
        match merged {
            Ok(()) => {
                let _ = tokio::fs::remove_dir_all(work).await;
                Ok(dest.to_path_buf())
            }
            Err(e) => {
                // Like 1DM's fallback: keep the joined raw stream,
                // which most players open, rather than lose it.
                let _ = tokio::fs::remove_file(&joined).await;
                let saved = keep_raw(out, dest, work).await?;
                progress(Progress::Status(format!(
                    "ffmpeg could not make an MP4 ({e}), so the raw stream was kept"
                )));
                Ok(saved)
            }
        }
    } else {
        let saved = keep_raw(out, dest, work).await?;
        progress(Progress::Status(if out.audio.is_some() {
            "ffmpeg not found, so video and audio were saved as separate files".into()
        } else {
            "ffmpeg not found, saved the raw stream".into()
        }));
        Ok(saved)
    }
}

/// Moves the joined raw stream (and separate audio, if any) next to
/// `dest` and removes the work folder. Returns the video file's path.
async fn keep_raw(out: &hls::HlsOutput, dest: &Path, work: &Path) -> Result<PathBuf> {
    let raw_ext = out
        .video
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("ts");
    let video_dest = if out.audio.is_some() {
        dest.with_extension(format!("video.{raw_ext}"))
    } else {
        dest.with_extension(raw_ext)
    };
    let free = |path| names::claim_file(path, |_| names::Leftover::None);
    let video_dest = free(video_dest).await?;
    tokio::fs::rename(&out.video, &video_dest.path).await?;
    if let Some(audio) = &out.audio {
        let a_ext = audio.extension().and_then(|e| e.to_str()).unwrap_or("ts");
        let audio_dest = free(dest.with_extension(format!("audio.{a_ext}"))).await?;
        tokio::fs::rename(audio, &audio_dest.path).await?;
    }
    let _ = tokio::fs::remove_dir_all(work).await;
    Ok(video_dest.path.clone())
}

/// Picks a readable name for a stream. Playlists are usually called
/// master.m3u8 or index.m3u8, so the folder name is often more useful.
fn stream_name(url: &str) -> String {
    const GENERIC: &[&str] = &[
        "master",
        "index",
        "playlist",
        "prog_index",
        "chunklist",
        "manifest",
        "main",
        "video",
    ];
    let Ok(parsed) = url::Url::parse(url) else {
        return "video".into();
    };
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    for seg in segs.iter().rev() {
        let stem = seg.rsplit_once('.').map(|(s, _)| s).unwrap_or(seg);
        if !stem.is_empty() && !GENERIC.contains(&stem.to_ascii_lowercase().as_str()) {
            return stem.to_string();
        }
    }
    "video".into()
}

/// Turns `%20` style codes back into text. Anything that is not a proper
/// code stays as it is.
pub(crate) fn percent_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

/// The longest file name BM Osprey gives, in bytes. Linux and macOS stop at
/// 255, and a running download adds endings of its own.
pub const MAX_NAME: usize = 200;

/// Makes a name safe on Windows, macOS and Linux. A long one loses the end
/// of its title, never its extension.
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !turns_text_around(*c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let mut cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    let stem = cleaned.split('.').next().unwrap_or("").trim_end();
    if cleaned.is_empty() || is_reserved(stem) {
        cleaned.insert(0, '_');
    }
    if cleaned.len() <= MAX_NAME {
        return cleaned;
    }
    let is_ext = |e: &str| (1..=10).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_graphic());
    match cleaned.rsplit_once('.').filter(|(_, e)| is_ext(e)) {
        Some((title, ext)) => format!("{}.{ext}", shorten(title, MAX_NAME - ext.len() - 1)),
        None => shorten(&cleaned, MAX_NAME).to_string(),
    }
}

/// Invisible characters that change the direction of the text after them.
/// With one of them `gpj.exe` can be shown as `exe.jpg`.
fn turns_text_around(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Names Windows keeps for devices, whatever comes after the dot.
fn is_reserved(stem: &str) -> bool {
    let stem = stem.to_ascii_uppercase();
    let port = |p: &str| {
        let number = stem.strip_prefix(p);
        number.is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || port("COM") || port("LPT")
}

/// The start of `text`, at most `max` bytes and never half a letter.
pub fn shorten(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end_matches(['.', ' '])
}

async fn resolve_output(output: Option<&Path>, default_name: &str) -> Result<PathBuf> {
    let path = match output {
        Some(p)
            if tokio::fs::metadata(p)
                .await
                .map(|m| m.is_dir())
                .unwrap_or(false) =>
        {
            p.join(default_name)
        }
        // "videos/" means a folder, even when it does not exist yet.
        Some(p) if p.as_os_str().to_string_lossy().ends_with(['/', '\\']) => {
            tokio::fs::create_dir_all(p).await?;
            p.join(default_name)
        }
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir()?.join(default_name),
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }
    Ok(path)
}

/// Stable hash used to name the resume folder for a URL.
pub(crate) fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_streams_sensibly() {
        assert_eq!(
            stream_name("https://cdn.test/shows/my-episode/master.m3u8"),
            "my-episode"
        );
        assert_eq!(stream_name("https://cdn.test/v/clip42.m3u8?x=1"), "clip42");
        assert_eq!(stream_name("https://cdn.test/index.m3u8"), "video");
    }

    #[tokio::test]
    async fn output_folders_that_do_not_exist_yet() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("new folder").display().to_string() + "/";
        let p = resolve_output(Some(Path::new(&wanted)), "clip.mp4")
            .await
            .unwrap();
        assert_eq!(p, dir.path().join("new folder").join("clip.mp4"));
        assert!(dir.path().join("new folder").is_dir());

        let file = dir.path().join("named.mp4");
        assert_eq!(resolve_output(Some(&file), "x.mp4").await.unwrap(), file);
    }

    #[test]
    fn each_quality_has_its_own_work_folder() {
        let url = "https://cdn.test/a/master.m3u8";
        let mut opts = HlsOptions::default();
        assert_eq!(
            work_key(url, &opts),
            url,
            "unfinished work from before still resumes"
        );
        opts.max_height = Some(720);
        let hd = work_key(url, &opts);
        opts.max_height = Some(1080);
        assert_ne!(work_key(url, &opts), hd);
        opts.track = Some("v1".into());
        assert_ne!(work_key(url, &opts), hd);
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_filename("a/b:c?.mp4"), "a_b_c_.mp4");
        assert_eq!(sanitize_filename("CON.mp4"), "_CON.mp4");
        assert_eq!(sanitize_filename("  "), "_");
        assert_eq!(sanitize_filename("clip. "), "clip");
        assert_eq!(sanitize_filename("com7 .txt"), "_com7 .txt");
        assert_eq!(sanitize_filename("com10.txt"), "com10.txt");
        assert_eq!(sanitize_filename("gpj\u{202e}.exe"), "gpj.exe");
        // Three bytes a letter, as Malayalam and Chinese have.
        for title in ["\u{0d15}".repeat(150), "a".repeat(300), "x. ".repeat(90)] {
            let name = sanitize_filename(&format!("{title}.mp4"));
            assert!(name.len() <= MAX_NAME && name.ends_with(".mp4"), "{name}");
            assert!(!name.ends_with(" .mp4"), "{name}");
        }
        assert!(sanitize_filename(&"\u{4e00}".repeat(100)).len() <= MAX_NAME);
    }
}
