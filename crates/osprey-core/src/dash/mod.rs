//! DASH downloading: read the manifest, pick a video quality and the sound
//! that goes with it, fetch every piece, and hand the two tracks to ffmpeg.
//!
//! Pieces go through the same downloader as HLS, so the speed limit,
//! progress, retries, resume and the tolerance for a few missing pieces
//! all work the same. A track that is one whole file goes through the
//! multi connection file downloader instead.

pub mod mpd;
pub mod sidx;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use tokio::fs;
use url::Url;

pub use mpd::{parse, Content, IndexRanges, Manifest, Period, Piece, Pieces, Track};

use crate::client::{ensure_success, Clients};
use crate::direct::DirectOptions;
use crate::error::{Error, Result};
use crate::hls::parser::{ByteRange, InitMap, MediaPlaylist, Segment};
use crate::hls::{self, HlsOptions, HlsOutput};
use crate::progress::{Progress, ProgressFn};

/// Downloads and reads a manifest. Returns the address after redirects
/// too, since relative addresses resolve against it.
pub async fn load(client: &reqwest::Client, url: &str) -> Result<(Manifest, Url)> {
    let mut resp = ensure_success(client.get(url).send().await?)?;
    let base = resp.url().clone();
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > mpd::MAX_MANIFEST {
            return Err(Error::Parse("the manifest is too big to be real".into()));
        }
    }
    let text = String::from_utf8_lossy(&body);
    Ok((parse(&text, &base)?, base))
}

/// Whether a track's id is the one asked for. yt-dlp names DASH formats
/// "dash-<id>", so a name ending in "-<id>" counts too.
pub fn matches_id(id: &str, wanted: &str) -> bool {
    !id.is_empty() && (wanted == id || wanted.ends_with(&format!("-{id}")))
}

fn usable(t: &Track) -> bool {
    t.drm.is_none()
}

fn watchable(t: &Track) -> bool {
    usable(t) && matches!(t.content, Content::Video | Content::Audio)
}

/// Picks a video like HLS does: the best at or below `max_height`, or the
/// smallest when none fit. At the same height an MP4 track wins over
/// WebM, since it joins into an MP4 without trouble.
pub fn pick_video(period: &Period, max_height: Option<u32>) -> Option<&Track> {
    let videos: Vec<&Track> = period
        .tracks
        .iter()
        .filter(|t| t.content == Content::Video && usable(t))
        .collect();
    let score = |t: &&Track| (t.height.unwrap_or(0), t.ext() == "mp4", t.bandwidth);
    match max_height {
        None => videos.iter().max_by_key(|t| score(t)).copied(),
        Some(h) => videos
            .iter()
            .filter(|t| t.height.is_some_and(|th| th <= h))
            .max_by_key(|t| score(t))
            .or_else(|| videos.iter().min_by_key(|t| score(t)))
            .copied(),
    }
}

/// The sound for a video: the main track first, then one in the same
/// container, then the higher bitrate. None when the video carries its
/// own sound.
pub fn pick_audio<'a>(period: &'a Period, video: Option<&Track>) -> Option<&'a Track> {
    if video.is_some_and(|v| v.muxed) {
        return None;
    }
    let family = video.map(Track::ext);
    period
        .tracks
        .iter()
        .filter(|t| t.content == Content::Audio && usable(t))
        .max_by_key(|t| (t.main, family.is_none_or(|f| f == t.ext()), t.bandwidth))
}

/// The tracks to fetch, one for each period that has them.
#[derive(Debug, Default)]
pub struct Choice<'a> {
    pub video: Vec<&'a Track>,
    pub audio: Vec<&'a Track>,
}

/// Picks what to fetch. `track` names one track exactly (a quality row in
/// the Media panel, or a yt-dlp format). When it names a sound track, only
/// the sound is fetched. Later periods follow the first choice: the same
/// id if they have it, else the same height.
pub fn choose<'a>(
    m: &'a Manifest,
    max_height: Option<u32>,
    track: Option<&str>,
) -> Result<Choice<'a>> {
    // A part that is all DRM would leave a hole, and with ads put in by the
    // server the clear parts may be only the ads. So the stream is refused.
    let locked = m.periods.iter().find(|p| {
        p.tracks
            .iter()
            .any(|t| matches!(t.content, Content::Video | Content::Audio))
            && !p.tracks.iter().any(watchable)
    });
    if let Some(p) = locked {
        let system = p.tracks.iter().find_map(|t| t.drm.clone());
        return Err(Error::Drm(system.unwrap_or_else(|| "encrypted".into())));
    }
    let mut out = Choice::default();
    let mut first: Option<&Track> = None;
    let mut sound_only = false;
    for p in &m.periods {
        if !p.tracks.iter().any(watchable) {
            continue;
        }
        let same_as_first =
            |t: &&Track| first.is_some_and(|f| t.id == f.id && t.content == f.content);
        let named = track
            .and_then(|w| {
                p.tracks
                    .iter()
                    .find(|t| watchable(t) && matches_id(&t.id, w))
            })
            .or_else(|| p.tracks.iter().filter(|t| watchable(t)).find(same_as_first));
        let height = first.and_then(|f| f.height).or(max_height);
        let (video, audio) = match named {
            Some(t) if t.content == Content::Audio => {
                sound_only = true;
                (None, Some(t))
            }
            Some(t) => (Some(t), pick_audio(p, Some(t))),
            None if sound_only => (None, pick_audio(p, None)),
            None => {
                let v = pick_video(p, height);
                (v, pick_audio(p, v))
            }
        };
        if first.is_none() {
            first = video.or(audio);
        }
        out.video.extend(video);
        out.audio.extend(audio);
    }
    if out.video.is_empty() && out.audio.is_empty() {
        let drm = m
            .periods
            .iter()
            .flat_map(|p| &p.tracks)
            .find_map(|t| t.drm.clone());
        return Err(match drm {
            Some(system) => Error::Drm(system),
            None => Error::Parse("the manifest has no video or sound to fetch".into()),
        });
    }
    Ok(out)
}

/// How one track is fetched.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Pieces, in the form the HLS downloader takes.
    Pieces(MediaPlaylist),
    /// One whole file.
    File(Url),
}

fn map_of(p: &Piece) -> InitMap {
    InitMap {
        uri: p.url.clone(),
        byte_range: p.range,
    }
}

/// Turns the tracks picked for each period into one download plan.
pub fn plan(tracks: &[&Track]) -> Result<Plan> {
    if let [only] = tracks {
        if let Pieces::File(url) = &only.pieces {
            return Ok(Plan::File(url.clone()));
        }
    }
    let mut pl = MediaPlaylist {
        ended: true,
        ..Default::default()
    };
    for t in tracks {
        let Pieces::List { init, pieces } = &t.pieces else {
            return Err(Error::Unsupported(
                "a DASH stream in several parts made of whole files is not supported yet".into(),
            ));
        };
        let map = init.as_ref().map(map_of);
        for piece in pieces {
            pl.target_duration = pl.target_duration.max(piece.duration);
            pl.segments.push(Segment {
                uri: piece.url.clone(),
                duration: piece.duration,
                sequence: pl.segments.len() as u64,
                byte_range: piece.range,
                key: None,
                map: map.clone(),
            });
        }
    }
    Ok(Plan::Pieces(pl))
}

/// A name for the work files that changes with the track, so a resume
/// never mixes pieces of two qualities.
fn work_name(label: &str, t: &Track) -> String {
    let id: String =
        t.id.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(40)
            .collect();
    format!(
        "{label}-{}-{}",
        if id.is_empty() { "track" } else { &id },
        t.bandwidth
    )
}

/// Downloads a DASH stream into `work_dir`. Pieces already saved are
/// reused, so running it again after a failure carries on.
pub async fn download(
    clients: impl Into<Clients>,
    url: &str,
    work_dir: &Path,
    opts: &HlsOptions,
    direct: &DirectOptions,
    progress: ProgressFn,
) -> Result<HlsOutput> {
    fs::create_dir_all(work_dir).await?;
    let clients: Clients = clients.into();
    let (manifest, _) = load(clients.first(), url).await?;
    let choice = choose(&manifest, opts.max_height, opts.track.as_deref())?;

    if let Some(v) = choice.video.first() {
        let count = manifest
            .periods
            .iter()
            .flat_map(|p| &p.tracks)
            .filter(|t| t.content == Content::Video && usable(t))
            .count();
        progress(Progress::Status(format!(
            "picked {} out of {count} video tracks",
            v.describe()
        )));
    }
    if let Some(a) = choice.audio.first() {
        let what = a.lang.clone().unwrap_or_else(|| a.describe());
        progress(Progress::Status(format!("separate sound track: {what}")));
    }
    if manifest.live {
        progress(Progress::Status(
            "this is a live stream, grabbing the pieces listed right now".into(),
        ));
    }

    let video = match choice.video.first() {
        Some(t) => Some(
            fetch_track(
                &clients,
                &choice.video,
                work_dir,
                &work_name("video", t),
                opts,
                direct,
                &progress,
            )
            .await?,
        ),
        None => None,
    };
    let audio = match choice.audio.first() {
        Some(t) => Some(
            fetch_track(
                &clients,
                &choice.audio,
                work_dir,
                &work_name("audio", t),
                opts,
                direct,
                &progress,
            )
            .await?,
        ),
        None => None,
    };
    match (video, audio) {
        (Some(video), audio) => Ok(HlsOutput { video, audio }),
        (None, Some(sound)) => Ok(HlsOutput {
            video: sound,
            audio: None,
        }),
        (None, None) => Err(Error::Parse("nothing was picked to fetch".into())),
    }
}

async fn fetch_track(
    clients: &Clients,
    tracks: &[&Track],
    work_dir: &Path,
    name: &str,
    opts: &HlsOptions,
    direct: &DirectOptions,
    progress: &ProgressFn,
) -> Result<PathBuf> {
    let ext = tracks[0].ext();
    match plan(tracks)? {
        Plan::Pieces(pl) => {
            hls::download_pieces(clients, &pl, work_dir, name, opts, progress.clone(), ext).await
        }
        Plan::File(url) => {
            let path = work_dir.join(format!("{name}.{ext}"));
            if fs::try_exists(&path).await.unwrap_or(false) {
                return Ok(path);
            }
            let info = crate::probe(clients.first(), url.as_str()).await?;
            crate::direct::download(clients.clone(), &info, &path, direct, progress.clone())
                .await?;
            Ok(path)
        }
    }
}

/// The most an index may weigh. Real ones are a few kilobytes.
const MAX_INDEX: u64 = 4 * 1024 * 1024;

/// Reads the piece index of every whole-file track that has one, so the
/// preview can play it in pieces together with its sound. A download does
/// not need this, since a whole file is fetched faster in one go. A track
/// whose index cannot be read stays a whole file. Returns how many tracks
/// were turned into pieces.
pub async fn read_indexes(client: &reqwest::Client, m: &mut Manifest) -> usize {
    let jobs: Vec<(&mut Track, Url, IndexRanges)> = m
        .periods
        .iter_mut()
        .flat_map(|p| p.tracks.iter_mut())
        .filter(|t| watchable(t) && t.ext() == "mp4")
        .filter_map(|t| {
            let Pieces::File(url) = &t.pieces else {
                return None;
            };
            let url = url.clone();
            let index = t.index?;
            Some((t, url, index))
        })
        .collect();
    let done = futures::future::join_all(jobs.into_iter().map(|(t, url, index)| async move {
        match index_pieces(client, &url, index).await {
            Some(pieces) => {
                t.pieces = pieces;
                true
            }
            None => false,
        }
    }))
    .await;
    done.into_iter().filter(|d| *d).count()
}

/// Fetches a whole-file track's index and lists its pieces as byte ranges.
async fn index_pieces(client: &reqwest::Client, url: &Url, ix: IndexRanges) -> Option<Pieces> {
    let want = ix.index.length;
    if want == 0 || want > MAX_INDEX {
        return None;
    }
    let end = ix.index.offset + want - 1;
    let mut resp = client
        .get(url.clone())
        .header(
            reqwest::header::RANGE,
            format!("bytes={}-{end}", ix.index.offset),
        )
        .send()
        .await
        .ok()?;
    // A server that ignores the range sends the whole file. It is not read.
    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        data.extend_from_slice(&chunk);
        if data.len() as u64 >= want {
            break;
        }
    }
    data.truncate(want as usize);
    let entries = sidx::parse(&data, ix.index.offset)?;
    let init = ix.init.unwrap_or(ByteRange {
        offset: 0,
        length: ix.index.offset,
    });
    if init.length == 0 {
        return None;
    }
    let piece = |range: ByteRange, duration: f64| Piece {
        url: url.clone(),
        range: Some(range),
        duration,
    };
    Some(Pieces::List {
        init: Some(piece(init, 0.0)),
        pieces: entries
            .into_iter()
            .map(|e| piece(e.range, e.duration))
            .collect(),
    })
}

/// What the preview player gets for a DASH stream.
#[derive(Debug, PartialEq)]
pub enum PreviewPlan {
    /// HLS playlists made from the manifest, so hls.js can play the
    /// pieces: a master named `master.m3u8` that points at the others by
    /// their names.
    Playlists(Vec<(String, String)>),
    /// The video is one whole file. A browser plays that by itself, but
    /// without the separate sound.
    File(Url),
}

/// Builds what the preview needs from the longest period: every video
/// quality, so the player can switch, and the sound track. WebM pieces
/// are left out, since hls.js cannot play them.
pub fn preview_plan(m: &Manifest) -> Option<PreviewPlan> {
    let period = m
        .periods
        .iter()
        .filter(|p| p.tracks.iter().any(watchable))
        .max_by(|a, b| {
            a.duration
                .unwrap_or(0.0)
                .total_cmp(&b.duration.unwrap_or(0.0))
        })?;
    let playable =
        |t: &&Track| matches!(t.pieces, Pieces::List { .. }) && t.ext() == "mp4" && usable(t);
    let mut videos: Vec<&Track> = period
        .tracks
        .iter()
        .filter(|t| t.content == Content::Video)
        .filter(playable)
        .collect();
    videos.sort_by_key(|t| (t.height, t.bandwidth));
    let audio = period
        .tracks
        .iter()
        .filter(|t| t.content == Content::Audio)
        .filter(playable)
        .max_by_key(|t| (t.main, t.bandwidth));

    if videos.is_empty() {
        // A sound only stream, or whole files.
        if let Some(a) = audio {
            return Some(PreviewPlan::Playlists(vec![(
                "master.m3u8".into(),
                media_playlist(a),
            )]));
        }
        let v = pick_video(period, None)?;
        return match &v.pieces {
            Pieces::File(url) => Some(PreviewPlan::File(url.clone())),
            Pieces::List { .. } => None,
        };
    }

    let mut files = Vec::new();
    let mut master = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    if let Some(a) = audio {
        master.push_str("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Sound\",DEFAULT=YES,AUTOSELECT=YES,URI=\"a.m3u8\"\n");
        files.push(("a.m3u8".to_string(), media_playlist(a)));
    }
    for (i, v) in videos.iter().enumerate() {
        let sound = audio.filter(|_| !v.muxed);
        let bandwidth = v.bandwidth.saturating_add(sound.map_or(0, |a| a.bandwidth));
        let _ = write!(master, "#EXT-X-STREAM-INF:BANDWIDTH={}", bandwidth.max(1));
        if let (Some(w), Some(h)) = (v.width, v.height) {
            let _ = write!(master, ",RESOLUTION={w}x{h}");
        }
        let codecs: Option<String> = match (&v.codecs, sound.map(|a| &a.codecs)) {
            (Some(vc), None) => Some(vc.clone()),
            (Some(vc), Some(Some(ac))) => Some(format!("{vc},{ac}")),
            _ => None,
        };
        if let Some(c) = codecs {
            let _ = write!(master, ",CODECS=\"{c}\"");
        }
        if sound.is_some() {
            master.push_str(",AUDIO=\"a\"");
        }
        let _ = writeln!(master, "\nv{i}.m3u8");
        files.push((format!("v{i}.m3u8"), media_playlist(v)));
    }
    files.insert(0, ("master.m3u8".to_string(), master));
    Some(PreviewPlan::Playlists(files))
}

/// An HLS media playlist for one track made of pieces.
fn media_playlist(t: &Track) -> String {
    let Pieces::List { init, pieces } = &t.pieces else {
        return String::new();
    };
    let longest = pieces.iter().map(|p| p.duration).fold(1.0f64, f64::max);
    let mut out = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{}\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MEDIA-SEQUENCE:0\n",
        longest.ceil() as u64
    );
    if let Some(i) = init {
        let _ = write!(out, "#EXT-X-MAP:URI=\"{}\"", i.url);
        if let Some(r) = i.range {
            let _ = write!(out, ",BYTERANGE=\"{}@{}\"", r.length, r.offset);
        }
        out.push('\n');
    }
    for p in pieces {
        let _ = writeln!(out, "#EXTINF:{:.3},", p.duration);
        if let Some(r) = p.range {
            let _ = writeln!(out, "#EXT-X-BYTERANGE:{}@{}", r.length, r.offset);
        }
        let _ = writeln!(out, "{}", p.url);
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hls::parser::{parse as parse_hls, Playlist};

    fn manifest(text: &str) -> Manifest {
        parse(
            text,
            &Url::parse("https://cdn.test/v/manifest.mpd").unwrap(),
        )
        .unwrap()
    }

    /// Three video qualities in MP4 and one in WebM, two sound tracks, a
    /// Widevine set that must never be picked.
    const SETS: &str = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT8S"><Period>
      <AdaptationSet mimeType="video/mp4">
        <SegmentTemplate timescale="1" duration="4" initialization="$RepresentationID$-init.mp4" media="$RepresentationID$-$Number$.m4s"/>
        <Representation id="v360" bandwidth="700000" width="640" height="360" codecs="avc1.4d401e"/>
        <Representation id="v720" bandwidth="2400000" width="1280" height="720" codecs="avc1.64001f"/>
        <Representation id="v1080" bandwidth="4500000" width="1920" height="1080" codecs="avc1.640028"/>
      </AdaptationSet>
      <AdaptationSet mimeType="video/webm">
        <Representation id="w720" bandwidth="3000000" width="1280" height="720" codecs="vp9"><BaseURL>w720.webm</BaseURL></Representation>
      </AdaptationSet>
      <AdaptationSet mimeType="video/mp4">
        <ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/>
        <Representation id="v4k" bandwidth="16000000" width="3840" height="2160"><BaseURL>4k.mp4</BaseURL></Representation>
      </AdaptationSet>
      <AdaptationSet mimeType="audio/mp4" lang="ja">
        <Role schemeIdUri="urn:mpeg:dash:role:2011" value="dub"/>
        <SegmentTemplate timescale="1" duration="4" initialization="$RepresentationID$-init.mp4" media="$RepresentationID$-$Number$.m4s"/>
        <Representation id="dub" bandwidth="256000" codecs="mp4a.40.2"/>
      </AdaptationSet>
      <AdaptationSet mimeType="audio/mp4" lang="en">
        <SegmentTemplate timescale="1" duration="4" initialization="$RepresentationID$-init.mp4" media="$RepresentationID$-$Number$.m4s"/>
        <Representation id="en" bandwidth="128000" codecs="mp4a.40.2"/>
      </AdaptationSet>
    </Period></MPD>"#;

    #[test]
    fn picks_like_hls_and_never_drm() {
        let m = manifest(SETS);
        let p = &m.periods[0];
        assert_eq!(
            pick_video(p, None).unwrap().id,
            "v1080",
            "the 4K track is DRM"
        );
        assert_eq!(
            pick_video(p, Some(720)).unwrap().id,
            "v720",
            "MP4 wins at one height"
        );
        assert_eq!(pick_video(p, Some(480)).unwrap().id, "v360");
        assert_eq!(
            pick_video(p, Some(144)).unwrap().id,
            "v360",
            "smallest when none fit"
        );
        let v = pick_video(p, Some(720));
        assert_eq!(pick_audio(p, v).unwrap().id, "en", "main track over a dub");
    }

    #[test]
    fn a_named_track_is_fetched_exactly() {
        let m = manifest(SETS);
        let c = choose(&m, Some(1080), Some("w720")).unwrap();
        assert_eq!(c.video[0].id, "w720");
        // yt-dlp's names have a prefix.
        let c = choose(&m, None, Some("dash-v360")).unwrap();
        assert_eq!(c.video[0].id, "v360");
        // A sound track on its own.
        let c = choose(&m, None, Some("dub")).unwrap();
        assert!(c.video.is_empty());
        assert_eq!(c.audio[0].id, "dub");
        // A name that is not there falls back to the height.
        let c = choose(&m, Some(720), Some("gone")).unwrap();
        assert_eq!(c.video[0].id, "v720");
        assert!(!matches_id("", "x"));
        assert!(!matches_id("1", "dash-11"));
    }

    #[test]
    fn only_drm_is_refused_as_drm() {
        let m = manifest(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT4S"><Period>
          <AdaptationSet mimeType="video/mp4"><ContentProtection schemeIdUri="urn:uuid:9a04f079-9840-4286-ab92-e65be0885f95"/>
          <Representation id="v" bandwidth="1" height="720"><BaseURL>v.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>"#,
        );
        let err = choose(&m, None, None).unwrap_err();
        assert!(matches!(&err, Error::Drm(s) if s == "PlayReady"), "{err}");
    }

    #[test]
    fn a_stream_with_a_locked_part_is_refused() {
        let m = manifest(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT10S">
          <Period start="PT0S"><AdaptationSet mimeType="video/mp4">
            <SegmentTemplate duration="2" media="ad-$Number$.m4s"/>
            <Representation id="ad" bandwidth="1" height="720"/></AdaptationSet></Period>
          <Period start="PT4S"><AdaptationSet mimeType="video/mp4">
            <ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/>
            <Representation id="show" bandwidth="1" height="720"><BaseURL>show.mp4</BaseURL></Representation></AdaptationSet></Period>
        </MPD>"#,
        );
        let err = choose(&m, None, None).unwrap_err();
        assert!(matches!(&err, Error::Drm(s) if s == "Widevine"), "{err}");
    }

    #[test]
    fn periods_are_joined_in_order() {
        let m = manifest(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT10S">
          <Period start="PT0S" duration="PT4S"><AdaptationSet mimeType="video/mp4">
            <SegmentTemplate duration="2" initialization="a-init.mp4" media="a-$Number$.m4s"/>
            <Representation id="v1" bandwidth="1" height="480"/><Representation id="v2" bandwidth="2" height="720"/></AdaptationSet></Period>
          <Period start="PT4S"><AdaptationSet mimeType="video/mp4">
            <SegmentTemplate duration="2" initialization="b-init.mp4" media="b-$Number$.m4s"/>
            <Representation id="x" bandwidth="1" height="480"/><Representation id="y" bandwidth="2" height="1080"/></AdaptationSet></Period>
        </MPD>"#,
        );
        let c = choose(&m, Some(720), None).unwrap();
        let ids: Vec<&str> = c.video.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["v2", "x"],
            "the second part follows the first one's height"
        );
        let Plan::Pieces(pl) = plan(&c.video).unwrap() else {
            panic!("pieces")
        };
        assert_eq!(pl.segments.len(), 2 + 3);
        assert_eq!(
            pl.segments[1].map.as_ref().unwrap().uri.as_str(),
            "https://cdn.test/v/a-init.mp4"
        );
        assert_eq!(
            pl.segments[2].map.as_ref().unwrap().uri.as_str(),
            "https://cdn.test/v/b-init.mp4"
        );
        assert_eq!(pl.segments[4].uri.as_str(), "https://cdn.test/v/b-3.m4s");
    }

    #[test]
    fn a_whole_file_track_is_one_file() {
        let m = manifest(SETS);
        let c = choose(&m, None, Some("w720")).unwrap();
        assert_eq!(
            plan(&c.video).unwrap(),
            Plan::File(Url::parse("https://cdn.test/v/w720.webm").unwrap())
        );
        assert!(plan(&[c.video[0], c.video[0]]).is_err());
    }

    #[test]
    fn preview_playlists_are_valid_hls() {
        let m = manifest(SETS);
        let Some(PreviewPlan::Playlists(files)) = preview_plan(&m) else {
            panic!("playlists")
        };
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            ["master.m3u8", "a.m3u8", "v0.m3u8", "v1.m3u8", "v2.m3u8"]
        );
        let base = Url::parse("http://127.0.0.1:1/j/t/master.m3u8").unwrap();
        let Playlist::Master(master) = parse_hls(&files[0].1, &base).unwrap() else {
            panic!("master")
        };
        assert_eq!(master.variants.len(), 3, "WebM and DRM tracks are left out");
        assert_eq!(master.variants[2].resolution, Some((1920, 1080)));
        assert_eq!(master.variants[2].bandwidth, 4_500_000 + 128_000);
        assert_eq!(
            master.variants[2].codecs.as_deref(),
            Some("avc1.640028,mp4a.40.2")
        );
        assert_eq!(
            master.audio[0].uri.as_ref().unwrap().as_str(),
            "http://127.0.0.1:1/j/t/a.m3u8"
        );
        let Playlist::Media(v) = parse_hls(&files[4].1, &base).unwrap() else {
            panic!("media")
        };
        assert!(v.ended);
        assert_eq!(v.segments.len(), 2);
        assert_eq!(v.segments[0].uri.as_str(), "https://cdn.test/v/v1080-1.m4s");
        assert_eq!(
            v.segments[0].map.as_ref().unwrap().uri.as_str(),
            "https://cdn.test/v/v1080-init.mp4"
        );
    }

    #[test]
    fn preview_of_whole_files_plays_the_video_file() {
        let m = manifest(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT4S"><Period>
          <AdaptationSet mimeType="video/mp4"><Representation id="v" bandwidth="1" height="720"><BaseURL>v.mp4</BaseURL><SegmentBase indexRange="10-20"/></Representation></AdaptationSet>
          <AdaptationSet mimeType="audio/mp4"><Representation id="a" bandwidth="1"><BaseURL>a.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>"#,
        );
        assert_eq!(
            preview_plan(&m),
            Some(PreviewPlan::File(
                Url::parse("https://cdn.test/v/v.mp4").unwrap()
            ))
        );
    }
}
