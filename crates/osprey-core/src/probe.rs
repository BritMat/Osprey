use reqwest::header::{
    CONTENT_DISPOSITION, CONTENT_RANGE, CONTENT_TYPE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::StatusCode;
use serde::Serialize;

use crate::client::{ensure_success, Client};
use crate::detect::{classify, MediaKind};
use crate::error::Result;

#[derive(Debug, Clone, Serialize)]
pub struct ProbeInfo {
    pub url: String,
    /// The URL after redirects.
    pub final_url: String,
    pub kind: MediaKind,
    pub size: Option<u64>,
    /// True when the server honours `Range` requests, which is what makes
    /// multi connection downloads and resuming possible.
    pub accepts_ranges: bool,
    pub content_type: Option<String>,
    pub filename: Option<String>,
    /// The server's mark for this version of the file. A weak one (`W/`)
    /// does not promise the same bytes, so it is left out.
    pub etag: Option<String>,
    pub modified: Option<String>,
}

/// Asks the server about a URL without downloading it. A small range
/// request is used instead of HEAD because many CDNs answer HEAD badly.
/// The first bytes also show what the content really is: players often
/// serve playlists from addresses like `/source` with a generic type.
pub async fn probe(client: &Client, url: &str) -> Result<ProbeInfo> {
    let first = client
        .get(url)
        .await
        .header(RANGE, "bytes=0-511")
        .send()
        .await?;
    // Some servers reject range requests outright (416 for empty files,
    // 400/403 on fussy CDNs). Ask again the plain way before giving up.
    let resp = match first.status().as_u16() {
        400 | 403 | 416 | 501 => ensure_success(client.get(url).await.send().await?)?,
        _ => ensure_success(first)?,
    };
    let status = resp.status();
    let headers = resp.headers().clone();
    let final_url = resp.url().to_string();
    let header = |name| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };

    let content_type = header(CONTENT_TYPE);
    let disposition = headers.get(CONTENT_DISPOSITION).map(header_text);
    let (size, accepts_ranges) = if status == StatusCode::PARTIAL_CONTENT {
        let total = header(CONTENT_RANGE).and_then(|cr| total_from_content_range(&cr));
        (total, true)
    } else {
        // A 200 reply to a range request means ranges do not really work,
        // whatever the Accept-Ranges header claims.
        (resp.content_length(), false)
    };
    // Read only the start, even when the server ignored the range.
    let mut head = Vec::new();
    let mut resp = resp;
    while head.len() < 512 {
        match resp.chunk().await {
            Ok(Some(c)) => head.extend_from_slice(&c),
            _ => break,
        }
    }
    drop(resp);

    let filename = disposition
        .and_then(|cd| filename_from_disposition(&cd))
        .or_else(|| filename_from_url(&final_url));

    let etag = header(ETAG).filter(|e| !e.starts_with("W/") && !e.is_empty());
    let modified = header(LAST_MODIFIED);
    let kind = sniff_kind(&head)
        .or_else(|| classify(&final_url, content_type.as_deref()))
        .unwrap_or(MediaKind::Direct);

    Ok(ProbeInfo {
        url: url.to_string(),
        final_url,
        kind,
        size,
        accepts_ranges,
        content_type,
        filename,
        etag,
        modified,
    })
}

/// HLS and DASH by their first bytes, whatever the address or type says.
pub(crate) fn sniff_kind(head: &[u8]) -> Option<MediaKind> {
    let text = String::from_utf8_lossy(&head[..head.len().min(512)]);
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with("#EXTM3U") {
        Some(MediaKind::Hls)
    } else if t.starts_with("<?xml") && t.contains("<MPD") || t.starts_with("<MPD") {
        Some(MediaKind::Dash)
    } else {
        None
    }
}

fn total_from_content_range(v: &str) -> Option<u64> {
    // "bytes 0-0/12345" or "bytes 0-0/*"
    v.rsplit('/').next()?.trim().parse().ok()
}

/// The `name=value` parts of a header. A value in quotes may hold `;`.
fn parameters(v: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut rest = v;
    while let Some(at) = rest.find([';', '=']) {
        if rest[at..].starts_with(';') {
            rest = &rest[at + 1..];
            continue;
        }
        let key = rest[..at].trim().to_ascii_lowercase();
        rest = rest[at + 1..].trim_start();
        let mut value = String::new();
        if let Some(quoted) = rest.strip_prefix('"') {
            rest = "";
            let mut letters = quoted.char_indices().peekable();
            while let Some((i, c)) = letters.next() {
                match c {
                    '"' => {
                        rest = &quoted[i + 1..];
                        break;
                    }
                    // Only these two are escaped. Some servers send a whole
                    // Windows path here.
                    '\\' => match letters.next_if(|(_, next)| matches!(next, '"' | '\\')) {
                        Some((_, next)) => value.push(next),
                        None => value.push(c),
                    },
                    c => value.push(c),
                }
            }
        } else {
            let end = rest.find(';').unwrap_or(rest.len());
            value.push_str(rest[..end].trim());
            rest = &rest[end..];
        }
        found.push((key, value));
    }
    found
}

fn filename_from_disposition(v: &str) -> Option<String> {
    let parameters = parameters(v);
    let value = |key: &str| parameters.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    // RFC 5987: UTF-8''name%20here
    let encoded = value("filename*")
        .map(|v| crate::percent_decode(v.split("''").nth(1).unwrap_or(v)))
        .filter(|name| !name.is_empty());
    encoded.or_else(|| value("filename").filter(|v| !v.is_empty()).cloned())
}

/// A header as text. Servers write names with other letters into it as they
/// are, mostly in UTF-8, and old ones in Latin-1.
fn header_text(v: &reqwest::header::HeaderValue) -> String {
    match std::str::from_utf8(v.as_bytes()) {
        Ok(text) => text.to_string(),
        Err(_) => v.as_bytes().iter().map(|b| char::from(*b)).collect(),
    }
}

pub(crate) fn filename_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let last = parsed.path_segments()?.rev().find(|s| !s.is_empty())?;
    let name = crate::percent_decode(last);
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_percent_signs_in_names_do_not_crash() {
        // Servers choose these names, so nothing in them may stop the app.
        for (given, want) in [
            ("a%20b.mp4", "a b.mp4"),
            ("100%€.mp4", "100%€.mp4"),
            ("%a€.mp4", "%a€.mp4"),
            ("50%", "50%"),
            ("%+5x.mp4", "%+5x.mp4"),
        ] {
            let got = filename_from_disposition(&format!("attachment; filename*=UTF-8''{given}"));
            assert_eq!(got.as_deref(), Some(want), "{given}");
        }
    }

    #[test]
    fn playlists_are_known_by_their_bytes() {
        assert_eq!(
            sniff_kind(b"#EXTM3U\n#EXT-X-VERSION:3"),
            Some(MediaKind::Hls)
        );
        assert_eq!(sniff_kind(b"\xef\xbb\xbf  #EXTM3U"), Some(MediaKind::Hls));
        assert_eq!(
            sniff_kind(b"<?xml version=\"1.0\"?><MPD xmlns="),
            Some(MediaKind::Dash)
        );
        assert_eq!(sniff_kind(b"\x00\x00\x00\x18ftypmp42"), None);
    }

    #[test]
    fn reads_content_range_total() {
        assert_eq!(total_from_content_range("bytes 0-0/12345"), Some(12345));
        assert_eq!(total_from_content_range("bytes 0-0/*"), None);
    }

    #[test]
    fn reads_filenames() {
        assert_eq!(
            filename_from_disposition(r#"attachment; filename="My Clip.mp4""#).as_deref(),
            Some("My Clip.mp4")
        );
        assert_eq!(
            filename_from_disposition("attachment; filename*=UTF-8''caf%C3%A9.mp3").as_deref(),
            Some("café.mp3")
        );
        for (given, want) in [
            (r#"attachment; filename="a; b.mp4"; size=5"#, "a; b.mp4"),
            (
                r#"attachment; filename="say \"hi\".mp4""#,
                r#"say "hi".mp4"#,
            ),
            (r#"attachment; filename="C:\new\a.mp4""#, r"C:\new\a.mp4"),
            (r#"attachment; FileName=plain.mp4 ; x=y"#, "plain.mp4"),
            (r#"attachment; filename="no end.mp4"#, "no end.mp4"),
        ] {
            let got = filename_from_disposition(given);
            assert_eq!(got.as_deref(), Some(want), "{given}");
        }
        for (bytes, want) in [
            ("filename=\"മലയാളം.mp4\"".as_bytes(), "മലയാളം.mp4"),
            (b"filename=\"caf\xe9.mp4\"", "café.mp4"),
        ] {
            let header = reqwest::header::HeaderValue::from_bytes(bytes).unwrap();
            let got = filename_from_disposition(&header_text(&header));
            assert_eq!(got.as_deref(), Some(want));
        }
        assert_eq!(
            filename_from_url("https://x.test/a/b/clip%201.mp4?x=1").as_deref(),
            Some("clip 1.mp4")
        );
        assert_eq!(filename_from_url("https://x.test/").as_deref(), None);
    }
}
