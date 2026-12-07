//! Mangled input for the parsers that read what web servers send: HLS
//! playlists, DASH manifests and MP4 piece indexes. A hostile or broken
//! server must never crash BM Osprey or make it hang, so each parser gets
//! thousands of damaged copies of good input and must answer every one with
//! a result or an error, quickly.
//!
//! The damage is random but repeatable (a fixed seed). More rounds, and
//! extra starting files such as real manifests, can be given with
//! OSPREY_MANGLE_ROUNDS and OSPREY_MANGLE_SEEDS (a folder).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

use osprey_core::{dash, hls};
use url::Url;

/// A small repeatable random source (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// Values that tend to find mistakes: huge, negative, empty, odd formats.
const NASTY: &[&str] = &[
    "0",
    "-1",
    "18446744073709551615",
    "9223372036854775807",
    "4294967295",
    "99999999999999999999999",
    "1e308",
    "NaN",
    "-0",
    "0.0000001",
    "PT99999999999H",
    "P9999Y",
    "PT-5S",
    "$Number%0999999999d$",
    "$Time$$Number$$Bandwidth$$RepresentationID$",
    "$$",
    "%",
    "<S d=\"1\" r=\"-1\"/>",
    "<S t=\"18446744073709551615\" d=\"18446744073709551615\" r=\"4294967295\"/>",
    "</",
    "<Period>",
    "]]>",
    "&#0;",
    "\u{0}",
    "\u{feff}",
    "#EXT-X-BYTERANGE:18446744073709551615@18446744073709551615\n",
    "#EXT-X-KEY:METHOD=AES-128,URI=\"\",IV=0x\n",
    "#EXT-X-MAP:URI=\"\",BYTERANGE=\"9@99999999999999999999\"\n",
    "#EXTINF:-1,\n",
    "#EXT-X-STREAM-INF:BANDWIDTH=-1,RESOLUTION=99999999x0\n",
    "#EXT-X-MEDIA-SEQUENCE:18446744073709551615\n",
    "http://",
    "data:,x",
    "../../../../",
];

/// One random change to the text.
fn mangle(rng: &mut Rng, input: &[u8]) -> Vec<u8> {
    let mut b = input.to_vec();
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(b.len() + 1);
        match rng.below(7) {
            0 if !b.is_empty() => {
                let i = rng.below(b.len());
                b[i] ^= 1 << rng.below(8);
            }
            1 if !b.is_empty() => {
                let end = (at + 1 + rng.below(64)).min(b.len());
                b.drain(at.min(end)..end);
            }
            2 if !b.is_empty() => {
                let from = rng.below(b.len());
                let end = (from + 1 + rng.below(256)).min(b.len());
                let copy = b[from..end].to_vec();
                b.splice(at..at, copy);
            }
            3 => {
                let nasty = NASTY[rng.below(NASTY.len())].as_bytes();
                b.splice(at..at, nasty.iter().copied());
            }
            4 => {
                // Swap a number for a nasty one.
                let digits: Vec<usize> = (0..b.len()).filter(|&i| b[i].is_ascii_digit()).collect();
                if let Some(&i) = digits.get(rng.below(digits.len())) {
                    let end = (i..b.len())
                        .find(|&j| !b[j].is_ascii_digit())
                        .unwrap_or(b.len());
                    let nasty = NASTY[rng.below(NASTY.len())].as_bytes();
                    b.splice(i..end, nasty.iter().copied());
                }
            }
            5 => b.truncate(at),
            _ => b.insert(at, rng.next() as u8),
        }
    }
    b
}

fn rounds() -> usize {
    std::env::var("OSPREY_MANGLE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500)
}

/// Extra starting files from OSPREY_MANGLE_SEEDS whose names end in `ext`.
fn extra_seeds(ext: &str) -> Vec<Vec<u8>> {
    let Ok(dir) = std::env::var("OSPREY_MANGLE_SEEDS") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().ends_with(ext) {
            if let Ok(b) = std::fs::read(entry.path()) {
                out.push(b);
            }
        }
    }
    out
}

/// Runs `check` on every damaged copy and fails with the input that broke
/// it: a panic, or more than two seconds for one input.
fn hammer(name: &str, seeds: &[Vec<u8>], check: impl Fn(&[u8])) {
    let mut rng = Rng(0x05b2_e7a1_c3d4_f00d ^ name.len() as u64);
    let rounds = rounds();
    for seed in seeds {
        // The good input must parse cleanly too.
        check(seed);
        for _ in 0..rounds {
            let input = mangle(&mut rng, seed);
            let started = Instant::now();
            let outcome = catch_unwind(AssertUnwindSafe(|| check(&input)));
            let took = started.elapsed();
            let shown = String::from_utf8_lossy(&input[..input.len().min(4000)]).into_owned();
            assert!(outcome.is_ok(), "{name} panicked on this input:\n{shown}");
            assert!(
                took < Duration::from_secs(2),
                "{name} took {took:?} on this input:\n{shown}"
            );
        }
    }
}

fn base() -> Url {
    Url::parse("https://cdn.test/path/stream/").unwrap()
}

const HLS_MASTER: &str = "#EXTM3U
#EXT-X-VERSION:6
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"audio/en.m3u8\"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",URI=\"subs/en.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=2500000,AVERAGE-BANDWIDTH=2000000,RESOLUTION=1280x720,FRAME-RATE=29.970,CODECS=\"avc1.64001f,mp4a.40.2\",AUDIO=\"aud\",SUBTITLES=\"subs\"
720/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360
https://other.test/360/index.m3u8?token=abc
#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=90000,URI=\"iframes.m3u8\"
";

const HLS_MEDIA: &str = "#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:6
#EXT-X-MEDIA-SEQUENCE:120
#EXT-X-PLAYLIST-TYPE:VOD
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"
#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.test/k1\",IV=0x0123456789abcdef0123456789abcdef
#EXTINF:6.006,
#EXT-X-BYTERANGE:500000@720
media.mp4
#EXTINF:6.006,
#EXT-X-BYTERANGE:480000
media.mp4
#EXT-X-DISCONTINUITY
#EXT-X-KEY:METHOD=NONE
#EXTINF:4.5,title
seg3.ts
#EXT-X-GAP
#EXTINF:2,
seg4.ts
#EXT-X-ENDLIST
";

const MPD_TEMPLATE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT1M2.5S" minBufferTime="PT2S">
  <BaseURL>https://cdn.test/v/</BaseURL>
  <Period id="1" start="PT0S">
    <AdaptationSet mimeType="video/mp4" segmentAlignment="true">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>
      <SegmentTemplate timescale="90000" initialization="$RepresentationID$/init.mp4" media="$RepresentationID$/$Number%05d$.m4s" startNumber="1" duration="360000" presentationTimeOffset="0"/>
      <Representation id="v720" bandwidth="2500000" width="1280" height="720" codecs="avc1.64001f" frameRate="30000/1001"/>
      <Representation id="v360" bandwidth="800000" width="640" height="360" codecs="avc1.4d401e"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4" lang="en">
      <SegmentTemplate timescale="48000" initialization="a/init.mp4" media="a/$Time$.m4s">
        <SegmentTimeline><S t="0" d="96000" r="29"/><S d="24000"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="a1" bandwidth="128000" codecs="mp4a.40.2" audioSamplingRate="48000"/>
    </AdaptationSet>
    <AdaptationSet mimeType="text/vtt" lang="en"><Representation id="s1" bandwidth="1"><BaseURL>subs.vtt</BaseURL></Representation></AdaptationSet>
  </Period>
</MPD>
"#;

const MPD_LIST_AND_BASE: &str = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT20S">
  <Period duration="PT10S">
    <AdaptationSet mimeType="video/mp4">
      <Representation id="1" bandwidth="1000" height="480">
        <BaseURL>video.mp4</BaseURL>
        <SegmentList timescale="1000" duration="2000">
          <Initialization sourceURL="video.mp4" range="0-799"/>
          <SegmentURL mediaRange="800-49999"/><SegmentURL mediaRange="50000-99999"/>
          <SegmentURL media="extra.m4s"/>
        </SegmentList>
      </Representation>
    </AdaptationSet>
  </Period>
  <Period duration="PT10S">
    <AdaptationSet mimeType="audio/mp4">
      <Representation id="2" bandwidth="64000"><BaseURL>audio.webm</BaseURL>
        <SegmentBase indexRange="300-900"><Initialization range="0-299"/></SegmentBase>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>
"#;

const MPD_LIVE: &str = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z" minimumUpdatePeriod="PT2S" timeShiftBufferDepth="PT30S">
  <Period start="PT0S"><AdaptationSet mimeType="video/mp4">
    <SegmentTemplate timescale="1000" media="live_$Time$.m4s" initialization="live_init.mp4">
      <SegmentTimeline><S t="1700000000000" d="2000" r="14"/></SegmentTimeline>
    </SegmentTemplate>
    <Representation id="live" bandwidth="3000000" height="1080"/>
  </AdaptationSet></Period>
</MPD>
"#;

/// A version 1 index with three pieces, as an MP4 file has it.
fn sidx_box() -> Vec<u8> {
    let mut body = vec![1, 0, 0, 0];
    body.extend(1u32.to_be_bytes());
    body.extend(90000u32.to_be_bytes());
    body.extend(0u64.to_be_bytes());
    body.extend(0u64.to_be_bytes());
    body.extend(0u16.to_be_bytes());
    body.extend(3u16.to_be_bytes());
    for size in [120_000u32, 98_000, 77_000] {
        body.extend(size.to_be_bytes());
        body.extend(180_000u32.to_be_bytes());
        body.extend(0x9000_0000u32.to_be_bytes());
    }
    let mut out = vec![0, 0, 0, 16, b'f', b'r', b'e', b'e', 0, 0, 0, 0, 0, 0, 0, 0];
    out.extend(((body.len() + 8) as u32).to_be_bytes());
    out.extend(b"sidx");
    out.extend(body);
    out
}

#[test]
fn hls_playlists_survive_damage() {
    let mut seeds = vec![
        HLS_MASTER.as_bytes().to_vec(),
        HLS_MEDIA.as_bytes().to_vec(),
    ];
    seeds.extend(extra_seeds(".m3u8"));
    hammer("the HLS parser", &seeds, |b| {
        let _ = hls::parser::parse(&String::from_utf8_lossy(b), &base());
    });
}

#[test]
fn dash_manifests_survive_damage() {
    let mut seeds: Vec<Vec<u8>> = [MPD_TEMPLATE, MPD_LIST_AND_BASE, MPD_LIVE]
        .iter()
        .map(|s| s.as_bytes().to_vec())
        .collect();
    seeds.extend(extra_seeds(".mpd"));
    hammer("the DASH reader", &seeds, |b| {
        let Ok(m) = dash::parse(&String::from_utf8_lossy(b), &base()) else {
            return;
        };
        // What the app does next with a manifest must hold up too.
        let _ = dash::choose(&m, Some(720), None);
        let _ = dash::choose(&m, None, Some("a1"));
        let _ = dash::preview_plan(&m);
    });
}

#[test]
fn piece_indexes_survive_damage() {
    hammer("the sidx reader", &[sidx_box()], |b| {
        let _ = dash::sidx::parse(b, 818);
        let _ = dash::sidx::parse(b, u64::MAX - 10);
    });
}

#[test]
fn durations_survive_damage() {
    let seeds: Vec<Vec<u8>> = ["PT1H2M3.5S", "P1DT12H", "PT0.04S", "-PT5S"]
        .iter()
        .map(|s| s.as_bytes().to_vec())
        .collect();
    hammer("the duration reader", &seeds, |b| {
        let _ = dash::mpd::parse_duration(&String::from_utf8_lossy(b));
    });
}

/// The inputs that broke the parsers when these tests were first run, kept
/// so they stay fixed. Each one used to panic on an overflow.
#[test]
fn what_broke_before_stays_fixed() {
    // A byte range that runs past the end of a 64 bit number.
    let hls = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\n#EXT-X-BYTERANGE:18446744073709551615@2\nv.ts\n#EXT-X-ENDLIST\n";
    assert!(hls::parser::parse(hls, &base()).is_err());
    // A zero length byte range.
    let hls = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\n#EXT-X-BYTERANGE:0@0\nv.ts\n#EXT-X-ENDLIST\n";
    assert!(hls::parser::parse(hls, &base()).is_err());
    // A timeline whose times run past 64 bits.
    let mpd = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT10S"><Period>
      <AdaptationSet mimeType="video/mp4"><SegmentTemplate media="$Time$.m4s">
      <SegmentTimeline><S t="18446744073709551000" d="1000" r="5"/></SegmentTimeline></SegmentTemplate>
      <Representation id="v" bandwidth="1"/></AdaptationSet></Period></MPD>"#;
    assert!(dash::parse(mpd, &base()).is_err());
    // A piece number that runs past 64 bits.
    let mpd = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT10S"><Period>
      <AdaptationSet mimeType="video/mp4"><SegmentTemplate media="$Number$.m4s" duration="2" startNumber="18446744073709551615"/>
      <Representation id="v" bandwidth="1"/></AdaptationSet></Period></MPD>"#;
    assert!(dash::parse(mpd, &base()).is_err());
    // A pad wider than any number, which used to build a gigabyte string.
    let mpd = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT4S"><Period>
      <AdaptationSet mimeType="video/mp4"><SegmentTemplate media="$Number%0999999999d$.m4s" duration="2"/>
      <Representation id="v" bandwidth="1"/></AdaptationSet></Period></MPD>"#;
    let m = dash::parse(mpd, &base()).unwrap();
    let dash::Pieces::List { pieces, .. } = &m.periods[0].tracks[0].pieces else {
        panic!("a list of pieces");
    };
    assert!(pieces[0].url.as_str().len() < 200, "{}", pieces[0].url);
    // Bandwidths that add up past 64 bits, in the preview's master playlist.
    let mpd = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" mediaPresentationDuration="PT4S"><Period>
      <AdaptationSet mimeType="video/mp4"><SegmentTemplate media="v$Number$.m4s" duration="2"/>
      <Representation id="v" bandwidth="18446744073709551615" height="720"/></AdaptationSet>
      <AdaptationSet mimeType="audio/mp4"><SegmentTemplate media="a$Number$.m4s" duration="2"/>
      <Representation id="a" bandwidth="1000"/></AdaptationSet></Period></MPD>"#;
    let m = dash::parse(mpd, &base()).unwrap();
    assert!(dash::preview_plan(&m).is_some());
}
