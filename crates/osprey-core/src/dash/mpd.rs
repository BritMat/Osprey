//! Reads a DASH manifest (.mpd) into tracks and the pieces each one is
//! made of. It covers the three ways a manifest can describe pieces:
//!
//! - SegmentTemplate, with `$Number$` or `$Time$` addresses, with or
//!   without a SegmentTimeline
//! - SegmentList, a plain list of addresses or byte ranges
//! - SegmentBase, or a bare BaseURL: the whole track is one file
//!
//! Settings can sit on the Period, the AdaptationSet or the
//! Representation, and the lower level wins, as the standard says. The
//! same goes for BaseURL, where each level is relative to the one above.

use roxmltree::{Document, Node};
use url::Url;

use crate::error::{Error, Result};
use crate::hls::parser::ByteRange;

/// A manifest bigger than this is not a real one.
pub const MAX_MANIFEST: usize = 16 * 1024 * 1024;
/// More pieces than this in one track means a broken template.
const MAX_PIECES: u64 = 200_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Content {
    Video,
    Audio,
    Text,
    /// Thumbnails, trick play and anything else that is not watched.
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    /// `type="dynamic"`: a live stream.
    pub live: bool,
    /// Seconds, from `mediaPresentationDuration`.
    pub duration: Option<f64>,
    pub periods: Vec<Period>,
}

impl Manifest {
    /// The length in seconds: the stated one, or the periods added up.
    pub fn length(&self) -> Option<f64> {
        self.duration.or_else(|| {
            let sum: f64 = self.periods.iter().filter_map(|p| p.duration).sum();
            (sum > 0.0).then_some(sum)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    pub id: Option<String>,
    /// Seconds, when it can be worked out.
    pub duration: Option<f64>,
    pub tracks: Vec<Track>,
}

/// One Representation: a quality of the video, a sound track, subtitles.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: String,
    pub content: Content,
    /// Bits per second, as the manifest states it.
    pub bandwidth: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f64>,
    pub codecs: Option<String>,
    pub mime: Option<String>,
    pub lang: Option<String>,
    /// Picture and sound in the same track.
    pub muxed: bool,
    /// The set has no Role, or Role "main". Commentary and dubs do not.
    pub main: bool,
    /// The protection system, when the track is encrypted.
    pub drm: Option<String>,
    pub pieces: Pieces,
    /// Where a whole-file track keeps its piece index, when the manifest
    /// says (SegmentBase with `indexRange`).
    pub index: Option<IndexRanges>,
}

/// The byte ranges of a whole-file track's setup and its `sidx` box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexRanges {
    /// The setup (ftyp and moov). When the manifest does not say, it is
    /// everything before the index.
    pub init: Option<ByteRange>,
    pub index: ByteRange,
}

impl Track {
    pub fn describe(&self) -> String {
        let what = match (self.width, self.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            _ if self.content == Content::Audio => "audio".to_string(),
            _ => "unknown size".to_string(),
        };
        format!("{what} @ {} kbps", self.bandwidth / 1000)
    }

    /// "webm" for WebM tracks, "mp4" for everything else (fMP4).
    pub fn ext(&self) -> &'static str {
        let webm = self.mime.as_deref().is_some_and(|m| m.contains("webm"));
        if webm {
            "webm"
        } else {
            "mp4"
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pieces {
    /// The whole track is one file (SegmentBase, or only a BaseURL).
    File(Url),
    /// Separate pieces with their own address or byte range.
    List {
        init: Option<Piece>,
        pieces: Vec<Piece>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub url: Url,
    pub range: Option<ByteRange>,
    /// Seconds.
    pub duration: f64,
}

pub fn parse(text: &str, manifest_url: &Url) -> Result<Manifest> {
    if text.len() > MAX_MANIFEST {
        return Err(Error::Parse("the manifest is too big to be real".into()));
    }
    let text = text.trim_start_matches('\u{feff}');
    let bad = |e: roxmltree::Error| Error::Parse(format!("not a valid DASH manifest: {e}"));
    // roxmltree refuses a DTD, so entity tricks cannot blow up memory.
    let declared;
    let doc = match Document::parse(text) {
        Ok(doc) => doc,
        // Real manifests use prefixes like `mspr:` without declaring them.
        Err(roxmltree::Error::UnknownNamespace(..)) => {
            declared = declare_prefixes(text);
            Document::parse(&declared).map_err(bad)?
        }
        Err(e) => return Err(bad(e)),
    };
    let mpd = doc.root_element();
    if mpd.tag_name().name() != "MPD" {
        return Err(Error::Parse("not a DASH manifest, no <MPD>".into()));
    }
    let live = mpd.attribute("type") == Some("dynamic");
    let duration = mpd
        .attribute("mediaPresentationDuration")
        .and_then(parse_duration);
    let base = base_of(mpd, manifest_url);

    let period_nodes: Vec<Node> = children(mpd, "Period").collect();
    if period_nodes.is_empty() {
        return Err(Error::Parse("the manifest has no Period".into()));
    }
    let starts: Vec<Option<f64>> = period_nodes
        .iter()
        .map(|p| p.attribute("start").and_then(parse_duration))
        .collect();

    let mut periods = Vec::new();
    for (i, p) in period_nodes.iter().enumerate() {
        let start = starts[i].unwrap_or(0.0);
        let length = p
            .attribute("duration")
            .and_then(parse_duration)
            .or_else(|| {
                starts
                    .get(i + 1)
                    .copied()
                    .flatten()
                    .map(|next| next - start)
            })
            .or_else(|| {
                (i + 1 == period_nodes.len())
                    .then(|| duration.map(|d| d - start))
                    .flatten()
            })
            .filter(|d| *d > 0.0);
        periods.push(read_period(*p, &base, length, live)?);
    }
    Ok(Manifest {
        live,
        duration,
        periods,
    })
}

/// Adds a declaration for every namespace prefix the manifest uses but
/// never declares, so it can be read. What the prefixed elements hold is
/// not used, so any address will do.
fn declare_prefixes(text: &str) -> String {
    let used = regex::Regex::new(r"[<\s/]([A-Za-z_][A-Za-z0-9_.-]*):[A-Za-z_]").expect("valid");
    let mut missing: Vec<&str> = Vec::new();
    for c in used.captures_iter(text) {
        let prefix = c.get(1).map_or("", |m| m.as_str());
        let known = matches!(prefix, "xml" | "xmlns")
            || missing.contains(&prefix)
            || text.contains(&format!("xmlns:{prefix}="));
        if !known {
            missing.push(prefix);
        }
    }
    let Some(at) = text.find("<MPD").map(|i| i + 4) else {
        return text.to_string();
    };
    let extra: String = missing
        .iter()
        .map(|p| format!(" xmlns:{p}=\"urn:osprey:undeclared:{p}\""))
        .collect();
    format!("{}{extra}{}", &text[..at], &text[at..])
}

fn children<'a, 'i: 'a>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn child<'a, 'i: 'a>(n: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    children(n, name).next()
}

/// The BaseURL for this level, relative to the one above. Only the first
/// is used when there are several (they are mirrors).
fn base_of(n: Node, parent: &Url) -> Url {
    child(n, "BaseURL")
        .and_then(|b| b.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .and_then(|t| parent.join(t).ok())
        .unwrap_or_else(|| parent.clone())
}

fn read_period(p: Node, mpd_base: &Url, length: Option<f64>, live: bool) -> Result<Period> {
    let base = base_of(p, mpd_base);
    let mut tracks = Vec::new();
    for set in children(p, "AdaptationSet") {
        let set_base = base_of(set, &base);
        for rep in children(set, "Representation") {
            let rep_base = base_of(rep, &set_base);
            tracks.push(read_track(p, set, rep, rep_base, length, live)?);
        }
    }
    Ok(Period {
        id: p.attribute("id").map(str::to_string),
        duration: length,
        tracks,
    })
}

/// An attribute from the Representation, or else its AdaptationSet.
fn inherited<'a>(set: Node<'a, '_>, rep: Node<'a, '_>, name: &str) -> Option<&'a str> {
    rep.attribute(name).or_else(|| set.attribute(name))
}

fn read_track(
    period: Node,
    set: Node,
    rep: Node,
    base: Url,
    length: Option<f64>,
    live: bool,
) -> Result<Track> {
    let id = rep.attribute("id").unwrap_or("").to_string();
    let codecs = inherited(set, rep, "codecs").map(str::to_string);
    let mime = inherited(set, rep, "mimeType").map(|m| m.to_ascii_lowercase());
    let width = inherited(set, rep, "width").and_then(|v| v.parse().ok());
    let height = inherited(set, rep, "height").and_then(|v| v.parse().ok());
    let frame_rate = inherited(set, rep, "frameRate").and_then(parse_rate);
    let lang = inherited(set, rep, "lang").map(str::to_string);
    let bandwidth = rep
        .attribute("bandwidth")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    let (content, muxed) = content_of(set, rep, codecs.as_deref(), mime.as_deref(), height);
    let main = children(set, "Role")
        .chain(children(rep, "Role"))
        .all(|r| r.attribute("value").is_none_or(|v| v == "main"));
    let drm = drm_of(set).or_else(|| drm_of(rep));

    let vars = Vars { id: &id, bandwidth };
    let pieces = read_pieces(period, set, rep, &base, length, live, &vars)?;
    let index = match pieces {
        Pieces::File(_) => read_index(period, set, rep),
        Pieces::List { .. } => None,
    };
    Ok(Track {
        id,
        content,
        bandwidth,
        width,
        height,
        frame_rate,
        codecs,
        mime,
        lang,
        muxed,
        main,
        drm,
        pieces,
        index,
    })
}

/// What a track holds, from the set's contentType, the MIME type, the
/// codecs and the picture size, in that order. The second value is true
/// when one track holds both picture and sound.
fn content_of(
    set: Node,
    rep: Node,
    codecs: Option<&str>,
    mime: Option<&str>,
    height: Option<u32>,
) -> (Content, bool) {
    let trick = children(set, "EssentialProperty")
        .chain(children(rep, "EssentialProperty"))
        .any(|p| {
            p.attribute("schemeIdUri")
                .is_some_and(|s| s.contains("trickmode") || s.contains("thumbnail_tile"))
        });
    if trick {
        return (Content::Other, false);
    }
    let codec_list: Vec<String> = codecs
        .unwrap_or("")
        .split(',')
        .map(|c| c.trim().to_ascii_lowercase())
        .filter(|c| !c.is_empty())
        .collect();
    let video_codec = codec_list.iter().any(|c| {
        [
            "avc", "hvc", "hev", "vp8", "vp9", "vp09", "av01", "dvh", "dva",
        ]
        .iter()
        .any(|p| c.starts_with(p))
    });
    let audio_codec = codec_list.iter().any(|c| {
        [
            "mp4a", "opus", "vorbis", "ac-3", "ec-3", "ac-4", "flac", "mp3", "dtsc", "alac",
        ]
        .iter()
        .any(|p| c.starts_with(p))
    });
    let text_codec = codec_list
        .iter()
        .any(|c| c.starts_with("stpp") || c.starts_with("wvtt"));

    let declared = set.attribute("contentType").map(|c| c.to_ascii_lowercase());
    let mime = mime.unwrap_or("");
    let content = match declared.as_deref() {
        Some("video") => Content::Video,
        Some("audio") => Content::Audio,
        Some("text") => Content::Text,
        Some("image") => Content::Other,
        _ if mime.starts_with("image/") => Content::Other,
        _ if mime.starts_with("video/") => Content::Video,
        _ if mime.starts_with("audio/") => Content::Audio,
        _ if mime.starts_with("text/") || mime.contains("ttml") || text_codec => Content::Text,
        _ if video_codec || height.is_some() => Content::Video,
        _ if audio_codec => Content::Audio,
        _ => Content::Other,
    };
    (content, content == Content::Video && audio_codec)
}

/// The protection system, if the element says the track is encrypted.
fn drm_of(n: Node) -> Option<String> {
    let schemes: Vec<String> = children(n, "ContentProtection")
        .filter_map(|c| c.attribute("schemeIdUri"))
        .map(|s| s.to_ascii_lowercase())
        .collect();
    if schemes.is_empty() {
        return None;
    }
    let named = [
        ("edef8ba9-79d6-4ace-a3c8-27dcd51d21ed", "Widevine"),
        ("9a04f079-9840-4286-ab92-e65be0885f95", "PlayReady"),
        ("94ce86fb-07ff-4f43-adb8-93d2fa968ca2", "FairPlay"),
        ("e2719d58-a985-b3c9-781a-b030af78d30e", "ClearKey"),
        ("1077efec-c0b2-4d02-ace3-3c1e52e2fb4b", "ClearKey"),
    ];
    let mut names: Vec<&str> = named
        .iter()
        .filter(|(uuid, _)| schemes.iter().any(|s| s.contains(uuid)))
        .map(|(_, name)| *name)
        .collect();
    names.dedup();
    Some(if names.is_empty() {
        "encrypted".to_string()
    } else {
        names.join(", ")
    })
}

/// Values that fill a template's `$...$` places.
struct Vars<'a> {
    id: &'a str,
    bandwidth: u64,
}

/// The piece settings of one kind (template, list or base) merged from
/// Period down to Representation. A lower level's attribute wins.
#[derive(Default)]
struct Merged<'a, 'i> {
    attrs: Vec<(String, String)>,
    timeline: Option<Node<'a, 'i>>,
    init: Option<Node<'a, 'i>>,
    urls: Vec<Node<'a, 'i>>,
}

impl Merged<'_, '_> {
    fn get(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn number(&self, name: &str) -> Option<u64> {
        self.get(name).and_then(|v| v.trim().parse().ok())
    }

    /// A length in timescale units. The standard says a whole number, but
    /// real manifests write `2000000.0` too.
    fn length(&self, name: &str) -> Option<f64> {
        self.get(name)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|d| d.is_finite() && *d > 0.0)
    }
}

fn merge<'a, 'i>(levels: &[Node<'a, 'i>], kind: &'static str) -> Option<Merged<'a, 'i>> {
    let mut out = Merged::default();
    let mut found = false;
    for level in levels {
        let Some(n) = child(*level, kind) else {
            continue;
        };
        found = true;
        for a in n.attributes() {
            out.attrs
                .push((a.name().to_string(), a.value().to_string()));
        }
        if let Some(t) = child(n, "SegmentTimeline") {
            out.timeline = Some(t);
        }
        if let Some(i) = child(n, "Initialization") {
            out.init = Some(i);
        }
        let urls: Vec<Node> = children(n, "SegmentURL").collect();
        if !urls.is_empty() {
            out.urls = urls;
        }
    }
    found.then_some(out)
}

fn read_pieces(
    period: Node,
    set: Node,
    rep: Node,
    base: &Url,
    length: Option<f64>,
    live: bool,
    vars: &Vars,
) -> Result<Pieces> {
    let levels = [period, set, rep];
    // The lowest level that says anything decides the kind.
    let kind = levels.iter().rev().find_map(|l| {
        ["SegmentTemplate", "SegmentList", "SegmentBase"]
            .into_iter()
            .find(|k| child(*l, k).is_some())
    });
    match kind {
        Some("SegmentTemplate") => {
            let m = merge(&levels, "SegmentTemplate").expect("kind was found");
            from_template(&m, base, length, live, vars)
        }
        Some("SegmentList") => {
            let m = merge(&levels, "SegmentList").expect("kind was found");
            from_list(&m, base, length)
        }
        // SegmentBase, or nothing at all: the BaseURL is the whole track.
        _ => Ok(Pieces::File(base.clone())),
    }
}

/// The index of a whole-file track, from its SegmentBase.
fn read_index(period: Node, set: Node, rep: Node) -> Option<IndexRanges> {
    let m = merge(&[period, set, rep], "SegmentBase")?;
    let index = m.get("indexRange").and_then(parse_range)?;
    let init = m
        .init
        .and_then(|n| n.attribute("range"))
        .and_then(parse_range);
    Some(IndexRanges { init, index })
}

/// `start-end`, both inclusive, as DASH writes byte ranges.
fn parse_range(v: &str) -> Option<ByteRange> {
    let (a, b) = v.trim().split_once('-')?;
    let (start, end): (u64, u64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    let length = end.checked_sub(start)?.checked_add(1)?;
    Some(ByteRange {
        offset: start,
        length,
    })
}

fn init_from_element(n: Node, base: &Url) -> Result<Piece> {
    let url = match n.attribute("sourceURL") {
        Some(s) => base.join(s)?,
        None => base.clone(),
    };
    Ok(Piece {
        url,
        range: n.attribute("range").and_then(parse_range),
        duration: 0.0,
    })
}

/// One entry of a SegmentTimeline, already expanded: start and length in
/// timescale units.
fn timeline_entries(
    timeline: Node,
    timescale: u64,
    pto: u64,
    length: Option<f64>,
) -> Result<Vec<(u64, u64)>> {
    let entries: Vec<Node> = children(timeline, "S").collect();
    let period_end = length.map(|l| pto.saturating_add((l * timescale as f64).round() as u64));
    let mut out = Vec::new();
    let mut time = pto;
    for (i, s) in entries.iter().enumerate() {
        let d: u64 = s
            .attribute("d")
            .and_then(|v| v.parse().ok())
            .filter(|d| *d > 0)
            .ok_or_else(|| Error::Parse("a SegmentTimeline entry has no length".into()))?;
        if let Some(t) = s.attribute("t").and_then(|v| v.parse().ok()) {
            time = t;
        }
        let r: i64 = s.attribute("r").and_then(|v| v.parse().ok()).unwrap_or(0);
        let count = if r >= 0 {
            r as u64 + 1
        } else {
            // -1 repeats until the next entry starts or the period ends.
            let until = entries
                .get(i + 1)
                .and_then(|n| n.attribute("t"))
                .and_then(|v| v.parse::<u64>().ok())
                .or(period_end)
                .ok_or_else(|| {
                    Error::Unsupported("this live DASH stream repeats pieces without an end".into())
                })?;
            until.saturating_sub(time).div_ceil(d)
        };
        if out.len() as u64 + count > MAX_PIECES {
            return Err(Error::Parse("the manifest lists too many pieces".into()));
        }
        for _ in 0..count {
            out.push((time, d));
            time = time.checked_add(d).ok_or_else(too_far)?;
        }
    }
    Ok(out)
}

/// A number in the manifest that runs past what fits in 64 bits.
fn too_far() -> Error {
    Error::Parse("a number in the manifest is too large".into())
}

fn from_template(
    m: &Merged,
    base: &Url,
    length: Option<f64>,
    live: bool,
    vars: &Vars,
) -> Result<Pieces> {
    let media = m
        .get("media")
        .ok_or_else(|| Error::Parse("a SegmentTemplate has no media address".into()))?;
    let timescale = m.number("timescale").filter(|t| *t > 0).unwrap_or(1);
    let start = m.number("startNumber").unwrap_or(1);
    let pto = m.number("presentationTimeOffset").unwrap_or(0);

    let init = match (m.get("initialization"), m.init) {
        (Some(t), _) => Some(Piece {
            url: base.join(&fill(t, vars, None, None))?,
            range: None,
            duration: 0.0,
        }),
        (None, Some(n)) => Some(init_from_element(n, base)?),
        (None, None) => None,
    };

    let mut pieces = Vec::new();
    if let Some(timeline) = m.timeline {
        for (i, (time, d)) in timeline_entries(timeline, timescale, pto, length)?
            .into_iter()
            .enumerate()
        {
            let number = start.checked_add(i as u64).ok_or_else(too_far)?;
            let url = base.join(&fill(media, vars, Some(number), Some(time)))?;
            pieces.push(Piece {
                url,
                range: None,
                duration: d as f64 / timescale as f64,
            });
        }
    } else {
        let d = m
            .length("duration")
            .ok_or_else(|| Error::Parse("a SegmentTemplate has no piece length".into()))?;
        let count = match (m.number("endNumber"), length) {
            (Some(end), _) if end >= start => (end - start).checked_add(1).ok_or_else(too_far)?,
            (_, Some(len)) => ((len * timescale as f64) / d).ceil() as u64,
            _ if live => {
                return Err(Error::Unsupported(
                    "live DASH streams without a segment timeline are not supported yet".into(),
                ))
            }
            _ => {
                return Err(Error::Parse(
                    "the manifest does not say how long the video is".into(),
                ))
            }
        };
        if count > MAX_PIECES {
            return Err(Error::Parse("the manifest lists too many pieces".into()));
        }
        let piece_secs = d / timescale as f64;
        for i in 0..count {
            let time = pto
                .checked_add((i as f64 * d).round() as u64)
                .ok_or_else(too_far)?;
            let number = start.checked_add(i).ok_or_else(too_far)?;
            let url = base.join(&fill(media, vars, Some(number), Some(time)))?;
            // The last piece is usually shorter.
            let left = length.map(|l| l - i as f64 * piece_secs);
            pieces.push(Piece {
                url,
                range: None,
                duration: left.map_or(piece_secs, |l| l.clamp(0.0, piece_secs)),
            });
        }
    }
    if pieces.is_empty() {
        return Err(Error::Parse("the manifest lists no pieces".into()));
    }
    Ok(Pieces::List { init, pieces })
}

fn from_list(m: &Merged, base: &Url, length: Option<f64>) -> Result<Pieces> {
    let timescale = m.number("timescale").filter(|t| *t > 0).unwrap_or(1);
    let pto = m.number("presentationTimeOffset").unwrap_or(0);
    let init = m.init.map(|n| init_from_element(n, base)).transpose()?;
    let lengths: Vec<f64> = match m.timeline {
        Some(t) => timeline_entries(t, timescale, pto, length)?
            .into_iter()
            .map(|(_, d)| d as f64 / timescale as f64)
            .collect(),
        None => Vec::new(),
    };
    let each = m.length("duration").map(|d| d / timescale as f64);
    let mut pieces = Vec::new();
    for (i, u) in m.urls.iter().enumerate() {
        let url = match u.attribute("media") {
            Some(s) => base.join(s)?,
            None => base.clone(),
        };
        pieces.push(Piece {
            url,
            range: u.attribute("mediaRange").and_then(parse_range),
            duration: lengths.get(i).copied().or(each).unwrap_or(0.0),
        });
    }
    if pieces.is_empty() {
        return Err(Error::Parse("a SegmentList lists no pieces".into()));
    }
    Ok(Pieces::List { init, pieces })
}

/// Fills `$RepresentationID$`, `$Number$`, `$Time$` and `$Bandwidth$` in a
/// template, with widths like `$Number%05d$`. `$$` is a dollar sign.
fn fill(template: &str, vars: &Vars, number: Option<u64>, time: Option<u64>) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('$') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('$') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let tag = &after[..close];
        rest = &after[close + 1..];
        if tag.is_empty() {
            out.push('$');
            continue;
        }
        let (name, format) = match tag.split_once('%') {
            Some((n, f)) => (n, Some(f)),
            None => (tag, None),
        };
        let value = match name {
            "RepresentationID" => {
                out.push_str(vars.id);
                continue;
            }
            "Number" => number,
            "Time" => time,
            "Bandwidth" => Some(vars.bandwidth),
            _ => None,
        };
        match value {
            Some(v) => out.push_str(&pad(v, format)),
            // Not something we know: leave it as it was.
            None => {
                out.push('$');
                out.push_str(tag);
                out.push('$');
            }
        }
    }
    out.push_str(rest);
    out
}

/// Applies a printf width like `05d` or `x`.
fn pad(v: u64, format: Option<&str>) -> String {
    let Some(f) = format else {
        return v.to_string();
    };
    let kind = f.chars().last().unwrap_or('d');
    // A 64 bit number has at most 20 digits, so a wider pad is nonsense
    // (and `%0999999999d` would build a gigabyte string).
    let width: usize = f
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .trim_start_matches('0')
        .parse()
        .unwrap_or(0)
        .min(32);
    match kind {
        'x' => format!("{v:0width$x}"),
        'X' => format!("{v:0width$X}"),
        _ => format!("{v:0width$}"),
    }
}

/// Reads an ISO 8601 length like `PT1H2M3.5S` or `P1DT2H` into seconds.
pub fn parse_duration(v: &str) -> Option<f64> {
    let v = v.trim();
    let rest = v.strip_prefix('P')?;
    let (date, time) = match rest.split_once('T') {
        Some((d, t)) => (d, t),
        None => (rest, ""),
    };
    let mut secs = 0.0;
    let mut read = |part: &str, units: &[(char, f64)]| -> Option<()> {
        let mut num = String::new();
        for c in part.chars() {
            if c.is_ascii_digit() || c == '.' {
                num.push(c);
            } else {
                let scale = units.iter().find(|(u, _)| *u == c)?.1;
                secs += num.parse::<f64>().ok()? * scale;
                num.clear();
            }
        }
        num.is_empty().then_some(())
    };
    read(
        date,
        &[
            ('Y', 365.0 * 86400.0),
            ('M', 30.0 * 86400.0),
            ('W', 7.0 * 86400.0),
            ('D', 86400.0),
        ],
    )?;
    read(time, &[('H', 3600.0), ('M', 60.0), ('S', 1.0)])?;
    Some(secs)
}

/// `30`, `29.97` or `30000/1001`.
fn parse_rate(v: &str) -> Option<f64> {
    match v.split_once('/') {
        Some((a, b)) => {
            let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            (b > 0.0).then_some(a / b)
        }
        None => v.trim().parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url() -> Url {
        Url::parse("https://cdn.test/vod/show/manifest.mpd?sig=abc").unwrap()
    }

    fn list(t: &Track) -> (&Option<Piece>, &Vec<Piece>) {
        match &t.pieces {
            Pieces::List { init, pieces } => (init, pieces),
            other => panic!("expected pieces, got {other:?}"),
        }
    }

    #[test]
    fn lengths() {
        assert_eq!(parse_duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(parse_duration("PT634.566S"), Some(634.566));
        assert_eq!(parse_duration("P0Y0M0DT0H3M30.000S"), Some(210.0));
        assert_eq!(parse_duration("P1DT1S"), Some(86401.0));
        assert_eq!(parse_duration("PT5M"), Some(300.0));
        assert_eq!(parse_duration("5 minutes"), None);
        assert_eq!(parse_duration("PT5X"), None);
        assert_eq!(
            parse_rate("30000/1001").map(|r| (r * 100.0).round()),
            Some(2997.0)
        );
    }

    #[test]
    fn templates_fill_their_places() {
        let v = Vars {
            id: "v720",
            bandwidth: 2_500_000,
        };
        assert_eq!(
            fill("$RepresentationID$/seg-$Number%05d$.m4s", &v, Some(7), None),
            "v720/seg-00007.m4s"
        );
        assert_eq!(
            fill("t$Time$_$Bandwidth$.mp4", &v, None, Some(9000)),
            "t9000_2500000.mp4"
        );
        assert_eq!(fill("a$$b$Unknown$c", &v, None, None), "a$b$Unknown$c");
        assert_eq!(fill("odd$Number", &v, Some(1), None), "odd$Number");
        assert_eq!(pad(255, Some("04x")), "00ff");
    }

    /// A manifest like ffmpeg and most CDNs write: one template for the
    /// set, numbered pieces, video in two qualities and one sound track.
    const NUMBERED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT0H0M9.5S" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-live:2011">
  <Period id="0" start="PT0S">
    <AdaptationSet contentType="video" mimeType="video/mp4" segmentAlignment="true">
      <SegmentTemplate timescale="1000" duration="4000" initialization="init-$RepresentationID$.m4s" media="chunk-$RepresentationID$-$Number%05d$.m4s" startNumber="1"/>
      <Representation id="360" codecs="avc1.4d401e" bandwidth="800000" width="640" height="360" frameRate="25"/>
      <Representation id="720" codecs="avc1.64001f" bandwidth="2500000" width="1280" height="720" frameRate="25"/>
    </AdaptationSet>
    <AdaptationSet contentType="audio" mimeType="audio/mp4" lang="en">
      <Role schemeIdUri="urn:mpeg:dash:role:2011" value="main"/>
      <SegmentTemplate timescale="48000" duration="192000" initialization="init-$RepresentationID$.m4s" media="chunk-$RepresentationID$-$Number%05d$.m4s"/>
      <Representation id="a" codecs="mp4a.40.2" bandwidth="128000" audioSamplingRate="48000"/>
    </AdaptationSet>
  </Period>
</MPD>"#;

    #[test]
    fn numbered_template() {
        let m = parse(NUMBERED, &url()).unwrap();
        assert!(!m.live);
        assert_eq!(m.duration, Some(9.5));
        let tracks = &m.periods[0].tracks;
        assert_eq!(tracks.len(), 3);
        let hd = &tracks[1];
        assert_eq!(
            (hd.content, hd.width, hd.height),
            (Content::Video, Some(1280), Some(720))
        );
        assert_eq!(hd.describe(), "1280x720 @ 2500 kbps");
        assert_eq!(hd.frame_rate, Some(25.0));
        let (init, pieces) = list(hd);
        assert_eq!(
            init.as_ref().unwrap().url.as_str(),
            "https://cdn.test/vod/show/init-720.m4s"
        );
        // 9.5 s in 4 s pieces is three pieces, the last one 1.5 s.
        assert_eq!(pieces.len(), 3);
        assert_eq!(
            pieces[2].url.as_str(),
            "https://cdn.test/vod/show/chunk-720-00003.m4s"
        );
        assert_eq!(pieces[0].duration, 4.0);
        assert!((pieces[2].duration - 1.5).abs() < 1e-9);

        let audio = &tracks[2];
        assert_eq!(audio.content, Content::Audio);
        assert_eq!(audio.lang.as_deref(), Some("en"));
        assert!(audio.main && !audio.muxed && audio.drm.is_none());
        assert_eq!(list(audio).1.len(), 3);
    }

    /// Timeline with repeats, $Time$ addresses and BaseURLs on three levels.
    const TIMELINE: &str = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT20S">
  <BaseURL>https://media.test/root/</BaseURL>
  <Period>
    <BaseURL>p1/</BaseURL>
    <AdaptationSet mimeType="video/mp4" codecs="avc1.640028">
      <BaseURL>video/</BaseURL>
      <SegmentTemplate timescale="90000" presentationTimeOffset="900" initialization="$RepresentationID$/init.mp4" media="$RepresentationID$/$Time$.m4s">
        <SegmentTimeline>
          <S t="900" d="180000" r="2"/>
          <S d="90000" r="1"/>
          <S d="180000" r="-1"/>
        </SegmentTimeline>
      </SegmentTemplate>
      <Representation id="hd" bandwidth="4000000" width="1920" height="1080"/>
    </AdaptationSet>
  </Period>
</MPD>"#;

    #[test]
    fn timeline_template() {
        let m = parse(TIMELINE, &url()).unwrap();
        let t = &m.periods[0].tracks[0];
        let (init, pieces) = list(t);
        assert_eq!(
            init.as_ref().unwrap().url.as_str(),
            "https://media.test/root/p1/video/hd/init.mp4"
        );
        // 3 x 2 s, 2 x 1 s, then 2 s pieces until 20 s: 6 + 2 + 12 = 20 s.
        let total: f64 = pieces.iter().map(|p| p.duration).sum();
        assert!((total - 20.0).abs() < 1e-9, "{total}");
        assert_eq!(pieces.len(), 3 + 2 + 6);
        assert_eq!(
            pieces[0].url.as_str(),
            "https://media.test/root/p1/video/hd/900.m4s"
        );
        assert_eq!(
            pieces[3].url.as_str(),
            "https://media.test/root/p1/video/hd/540900.m4s"
        );
        assert_eq!(
            pieces[4].url.as_str(),
            "https://media.test/root/p1/video/hd/630900.m4s"
        );
    }

    /// One file per track, with byte ranges for the pieces, and one with
    /// only a SegmentBase (VK and YouTube style).
    const RANGES: &str = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT8S">
  <Period duration="PT8S">
    <AdaptationSet mimeType="video/mp4">
      <Representation id="1" bandwidth="1000000" width="854" height="480" codecs="avc1.4d401f">
        <BaseURL>v480.mp4</BaseURL>
        <SegmentList timescale="1000" duration="4000">
          <Initialization range="0-799"/>
          <SegmentURL mediaRange="800-50799"/>
          <SegmentURL mediaRange="50800-90000"/>
        </SegmentList>
      </Representation>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/webm" codecs="opus">
      <Representation id="2" bandwidth="96000">
        <BaseURL>https://other.test/a.webm?x=1&amp;y=2</BaseURL>
        <SegmentBase indexRange="300-900"><Initialization range="0-299"/></SegmentBase>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;

    #[test]
    fn byte_ranges_and_whole_files() {
        let m = parse(RANGES, &url()).unwrap();
        let video = &m.periods[0].tracks[0];
        let (init, pieces) = list(video);
        let init = init.as_ref().unwrap();
        assert_eq!(init.url.as_str(), "https://cdn.test/vod/show/v480.mp4");
        assert_eq!(
            init.range,
            Some(ByteRange {
                offset: 0,
                length: 800
            })
        );
        assert_eq!(
            pieces[1].range,
            Some(ByteRange {
                offset: 50800,
                length: 39201
            })
        );
        assert_eq!(pieces[1].duration, 4.0);

        let audio = &m.periods[0].tracks[1];
        assert_eq!(audio.content, Content::Audio);
        assert_eq!(audio.ext(), "webm");
        assert_eq!(
            audio.pieces,
            Pieces::File(Url::parse("https://other.test/a.webm?x=1&y=2").unwrap())
        );
        assert_eq!(
            audio.index,
            Some(IndexRanges {
                init: Some(ByteRange {
                    offset: 0,
                    length: 300
                }),
                index: ByteRange {
                    offset: 300,
                    length: 601
                },
            })
        );
        assert_eq!(video.index, None, "a list of pieces needs no index");
    }

    #[test]
    fn protected_tracks_say_which_system() {
        let text = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT4S"><Period>
          <AdaptationSet mimeType="video/mp4">
            <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>
            <ContentProtection schemeIdUri="urn:uuid:EDEF8BA9-79D6-4ACE-A3C8-27DCD51D21ED"/>
            <Representation id="v" bandwidth="1" height="720"><BaseURL>v.mp4</BaseURL></Representation>
          </AdaptationSet>
          <AdaptationSet mimeType="audio/mp4">
            <Representation id="a" bandwidth="1"><BaseURL>a.mp4</BaseURL></Representation>
          </AdaptationSet></Period></MPD>"#;
        let m = parse(text, &url()).unwrap();
        assert_eq!(m.periods[0].tracks[0].drm.as_deref(), Some("Widevine"));
        assert_eq!(m.periods[0].tracks[1].drm, None);
    }

    #[test]
    fn what_each_track_holds() {
        let text = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT4S"><Period>
          <AdaptationSet><Representation id="muxed" bandwidth="1" codecs="avc1.42c01e,mp4a.40.2" width="320" height="240"><BaseURL>m.mp4</BaseURL></Representation></AdaptationSet>
          <AdaptationSet mimeType="image/jpeg"><Representation id="thumbs" bandwidth="1"><BaseURL>t.jpg</BaseURL></Representation></AdaptationSet>
          <AdaptationSet mimeType="video/mp4"><EssentialProperty schemeIdUri="http://dashif.org/guidelines/trickmode" value="1"/><Representation id="trick" bandwidth="1" height="90"><BaseURL>k.mp4</BaseURL></Representation></AdaptationSet>
          <AdaptationSet mimeType="application/mp4" codecs="wvtt"><Representation id="subs" bandwidth="1"><BaseURL>s.mp4</BaseURL></Representation></AdaptationSet>
          <AdaptationSet mimeType="audio/mp4" lang="fr"><Role schemeIdUri="urn:mpeg:dash:role:2011" value="dub"/><Representation id="dub" bandwidth="1"><BaseURL>d.mp4</BaseURL></Representation></AdaptationSet>
        </Period></MPD>"#;
        let m = parse(text, &url()).unwrap();
        let t = &m.periods[0].tracks;
        assert_eq!((t[0].content, t[0].muxed), (Content::Video, true));
        assert_eq!(t[1].content, Content::Other);
        assert_eq!(t[2].content, Content::Other);
        assert_eq!(t[3].content, Content::Text);
        assert_eq!(t[4].content, Content::Audio);
        assert!(!t[4].main);
    }

    #[test]
    fn several_periods_get_their_own_lengths() {
        let text = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT10S">
          <Period id="ad" start="PT0S"><AdaptationSet mimeType="video/mp4">
            <SegmentTemplate duration="2" media="ad-$Number$.m4s"/>
            <Representation id="v" bandwidth="1" height="720"/></AdaptationSet></Period>
          <Period id="main" start="PT4S"><AdaptationSet mimeType="video/mp4">
            <SegmentTemplate duration="2" media="main-$Number$.m4s"/>
            <Representation id="v" bandwidth="1" height="720"/></AdaptationSet></Period>
        </MPD>"#;
        let m = parse(text, &url()).unwrap();
        assert_eq!(m.periods[0].duration, Some(4.0));
        assert_eq!(m.periods[1].duration, Some(6.0));
        assert_eq!(list(&m.periods[0].tracks[0]).1.len(), 2);
        assert_eq!(list(&m.periods[1].tracks[0]).1.len(), 3);
        assert_eq!(m.length(), Some(10.0));
    }

    #[test]
    fn undeclared_prefixes_and_decimal_lengths_are_read() {
        // A PlayReady block with a prefix that is never declared, as some
        // CDNs write it, and a piece length with a decimal point.
        let text = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT6S"><Period>
          <AdaptationSet mimeType="video/mp4">
            <ContentProtection schemeIdUri="urn:uuid:9a04f079-9840-4286-ab92-e65be0885f95"><mspr:pro>AAAA</mspr:pro></ContentProtection>
            <Representation id="locked" bandwidth="1" height="720"><BaseURL>v.mp4</BaseURL></Representation>
          </AdaptationSet>
          <AdaptationSet mimeType="video/mp4">
            <SegmentTemplate timescale="1000000" duration="2000000.0" startNumber="0" media="v_$Number$_$Time$.mp4"/>
            <Representation id="v" bandwidth="1" height="480"/>
          </AdaptationSet></Period></MPD>"#;
        let m = parse(text, &url()).unwrap();
        let t = &m.periods[0].tracks;
        assert_eq!(t[0].drm.as_deref(), Some("PlayReady"));
        let (_, pieces) = list(&t[1]);
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces[2].duration, 2.0);
        assert!(
            pieces[2].url.as_str().ends_with("/v_2_4000000.mp4"),
            "{}",
            pieces[2].url
        );
        assert!(declare_prefixes("<MPD xmlns:a=\"x\"><a:b/><c:d/></MPD>").contains("xmlns:c="));
    }

    #[test]
    fn live_without_a_timeline_is_not_guessed() {
        let text = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z"><Period start="PT0S">
          <AdaptationSet mimeType="video/mp4"><SegmentTemplate duration="2" media="$Number$.m4s"/>
          <Representation id="v" bandwidth="1" height="720"/></AdaptationSet></Period></MPD>"#;
        let err = parse(text, &url()).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
    }

    #[test]
    fn broken_manifests_are_refused() {
        assert!(parse("<html><body>no</body></html>", &url()).is_err());
        assert!(parse("<MPD></MPD>", &url()).is_err());
        assert!(parse("not xml", &url()).is_err());
        // A DTD could expand entities without end. It is refused.
        let dtd = r#"<?xml version="1.0"?><!DOCTYPE MPD [<!ENTITY a "aaaa">]><MPD><Period/></MPD>"#;
        assert!(parse(dtd, &url()).is_err());
        let endless = r#"<MPD mediaPresentationDuration="PT100000H"><Period><AdaptationSet mimeType="video/mp4">
          <SegmentTemplate duration="1" media="$Number$.m4s"/><Representation id="v" bandwidth="1"/></AdaptationSet></Period></MPD>"#;
        assert!(parse(endless, &url()).is_err());
    }
}
