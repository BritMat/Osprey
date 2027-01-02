//! What a request for a page's media looks like to the site.
//!
//! Checks, previews and downloads copy the identity of the tab the media
//! came from: the same user agent, browser hints, languages, cookies and
//! referring page, and they leave through the same gateway route. To the
//! site it is the page's own player fetching the media, not another tool.

use std::path::PathBuf;

use osprey_core::privacy::{Privacy, Route};
use osprey_core::{CookieLookup, FetchOptions, MediaKind, RequestOptions};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _, Webview};
use url::Url;

use crate::capture;
use crate::settings::DownloadStyle;

/// What a tab knows about itself, sent with every media report.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserIdentity {
    pub user_agent: String,
    pub languages: Vec<String>,
    pub platform: String,
    pub mobile: bool,
    pub brands: Vec<(String, String)>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub url: String,
    pub kind: MediaKind,
    /// The page or frame the media was found in.
    pub page: String,
    pub identity: BrowserIdentity,
    pub tab_label: Option<String>,
    pub private: bool,
    /// The tab's title, used to name streams. Not used for private tabs,
    /// so the file name does not tell which site it came from.
    pub title: Option<String>,
    /// For streams: the quality picked in the Media panel (picture height).
    pub max_height: Option<u32>,
    /// The headers the player really sent, when the web engine showed
    /// them. They replace the ones BM Osprey would work out itself.
    pub sent: Vec<(String, String)>,
    /// Sound to fetch and join, for a video that has none of its own.
    pub audio: Option<osprey_core::SeparateAudio>,
    /// Added to the file name, when two choices would otherwise share one.
    pub tag: Option<String>,
    /// The file name a user script asked for.
    pub file_name: Option<String>,
    /// DASH: the track to fetch, when a quality row or format named one.
    pub track: Option<String>,
    /// The file type to save as, when the format decides it (sound only).
    pub ext: Option<String>,
}

/// The name shown in the panel: the page title (and quality) for streams.
pub fn job_name(req: &DownloadRequest) -> String {
    if let Some(name) = &req.file_name {
        return name.clone();
    }
    let stream = matches!(req.kind, MediaKind::Hls | MediaKind::Dash);
    match req
        .title
        .as_deref()
        .filter(|t| stream && !t.trim().is_empty())
    {
        Some(t) => format!(
            "{t}{}",
            req.max_height.map(|h| format!(" {h}p")).unwrap_or_default()
        ),
        None => name_for(&req.url, req.kind),
    }
}

fn name_for(url: &str, kind: MediaKind) -> String {
    let parsed = Url::parse(url).ok();
    let last = parsed
        .as_ref()
        .and_then(|u| u.path_segments())
        .and_then(|mut s| s.next_back().map(str::to_string))
        .unwrap_or_default();
    if kind == MediaKind::Hls || kind == MediaKind::Dash || last.is_empty() {
        let host = parsed
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();
        return format!("stream from {host}");
    }
    last
}

/// The cookies a web view would send to `url` from `page`. Read on a worker
/// thread: on Windows, reading them on the main thread would freeze the app.
async fn cookies_of(wv: Webview, target: Url, page: Option<Url>) -> String {
    use tauri::webview::cookie::SameSite;
    // Cookies marked for their own site stay home when another site's page
    // asks, as in the browser. The check of a video a page names would
    // otherwise be a visit to that address with the person logged in.
    let other_site = page.is_some_and(|p| !crate::media::same_site(&p, &target));
    tokio::task::spawn_blocking(move || wv.cookies_for_url(target))
        .await
        .ok()
        .and_then(|r| r.ok())
        .unwrap_or_default()
        .iter()
        .filter(|c| {
            let own_site_only = matches!(c.same_site(), Some(SameSite::Lax | SameSite::Strict));
            !(other_site && own_site_only)
        })
        .map(|c| format!("{}={}", c.name(), c.value()))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The cookies a tab would send to `url`.
pub async fn tab_cookies(app: &AppHandle, label: Option<&str>, url: &str) -> String {
    let (Some(label), Ok(target)) = (label, Url::parse(url)) else {
        return String::new();
    };
    match app.get_webview(label) {
        Some(wv) => cookies_of(wv, target, None).await,
        None => String::new(),
    }
}

/// Finds the cookies for each address `req` leads to: the playlist, and the
/// pieces and keys on other servers. The tab may be asleep or closed, or
/// from before a restart. Normal tabs share one cookie store, so any other
/// one can answer for it. A private tab's cookies are gone with the tab.
pub fn cookies(app: &AppHandle, req: &DownloadRequest) -> CookieLookup {
    let (app, label, private) = (app.clone(), req.tab_label.clone(), req.private);
    let page = Url::parse(&req.page).ok();
    std::sync::Arc::new(move |target| {
        let own = label.as_deref().and_then(|l| app.get_webview(l));
        let wv = match own {
            Some(wv) => Some(wv),
            None if private => None,
            None => crate::any_normal_tab(&app),
        };
        let page = page.clone();
        Box::pin(async move {
            match wv {
                Some(wv) => cookies_of(wv, target, page).await,
                None => String::new(),
            }
        })
    })
}

/// Request settings that make a check or download look like the tab's
/// own player: same identity, cookies and referrer, same route. What the
/// player really sent is used when it is known. Its cookies and login only
/// go to the site it sent them to.
pub fn player_request(
    req: &DownloadRequest,
    cookies: Option<CookieLookup>,
    gateway_url: String,
) -> RequestOptions {
    let user_agent = capture::header(&req.sent, "User-Agent")
        .map(str::to_string)
        .or(Some(req.identity.user_agent.clone()))
        .filter(|u| !u.is_empty());
    RequestOptions {
        headers: browser_headers(req),
        user_agent,
        privacy: Privacy {
            route: Route::Proxy(gateway_url),
            ..Default::default()
        },
        circuit: None,
        secrets_for: Some(req.url.clone()),
        cookies,
    }
}

/// How one download should run.
#[derive(Debug, Clone, Copy)]
pub struct How {
    pub style: DownloadStyle,
    /// Tor circuits to spread over. 0 or 1 when not in Tor mode.
    pub circuits: u8,
}

pub fn fetch_options(
    req: &DownloadRequest,
    cookies: Option<CookieLookup>,
    gateway_url: String,
    out_dir: PathBuf,
    how: How,
) -> FetchOptions {
    let natural = how.style == DownloadStyle::Natural;
    // Over Tor each circuit is slow on its own, so give each one work.
    let fast = 8usize.max(how.circuits as usize * 2);
    let connections = if natural { 4 } else { fast };
    let mut request = player_request(req, cookies, gateway_url);
    request.privacy.circuits = how.circuits;
    FetchOptions {
        request,
        output: Some(match &req.title {
            // A user script chose the name. Only its last part counts, so
            // the file stays in the downloads folder.
            _ if req.file_name.is_some() => {
                let name = req.file_name.as_deref().unwrap_or_default();
                let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
                out_dir.join(osprey_core::sanitize_filename(last))
            }
            // Streams have no file name of their own. Use the page title.
            Some(t)
                if req.audio.is_some() || matches!(req.kind, MediaKind::Hls | MediaKind::Dash) =>
            {
                let quality = req.max_height.map(|h| format!(" {h}p")).unwrap_or_default();
                let tag = req
                    .tag
                    .as_deref()
                    .map(|t| format!(" {t}"))
                    .unwrap_or_default();
                let ext = req
                    .ext
                    .as_deref()
                    .or(req.audio.as_ref().map(|a| a.ext.as_str()))
                    .unwrap_or("mp4");
                // A long title gives way, not the quality behind it.
                let ending = format!("{quality}{tag}.{ext}");
                let room = osprey_core::MAX_NAME.saturating_sub(ending.len());
                let name = format!("{}{ending}", osprey_core::shorten(t, room));
                out_dir.join(osprey_core::sanitize_filename(&name))
            }
            _ => out_dir,
        }),
        audio: req.audio.clone(),
        direct: osprey_core::DirectOptions {
            connections,
            ..Default::default()
        },
        hls: osprey_core::HlsOptions {
            concurrency: connections,
            natural,
            max_height: req.max_height,
            track: req.track.clone(),
            ..Default::default()
        },
    }
}

/// How the site and the media relate, as browsers report it in
/// Sec-Fetch-Site.
fn fetch_site(page: &Url, media: &Url) -> &'static str {
    if page.origin() == media.origin() {
        return "same-origin";
    }
    let site = |u: &Url| {
        let host = u.host_str().unwrap_or("");
        let parts: Vec<&str> = host.rsplit('.').take(2).collect();
        format!(
            "{}://{}",
            u.scheme(),
            parts.into_iter().rev().collect::<Vec<_>>().join(".")
        )
    };
    if site(page) == site(media) {
        "same-site"
    } else {
        "cross-site"
    }
}

/// The headers a browser sends when its player loads this media. Cookies
/// come on top, see [`cookies`].
fn browser_headers(req: &DownloadRequest) -> Vec<(String, String)> {
    if !req.sent.is_empty() {
        return req
            .sent
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("user-agent"))
            .cloned()
            .collect();
    }
    let mut h: Vec<(String, String)> = Vec::new();
    let id = &req.identity;
    let page = Url::parse(&req.page).ok();
    let media = Url::parse(&req.url).ok();

    let langs = if id.languages.is_empty() {
        "en-US,en;q=0.9".to_string()
    } else {
        id.languages
            .iter()
            .enumerate()
            .map(|(i, l)| {
                if i == 0 {
                    l.clone()
                } else {
                    format!("{l};q=0.{}", 9 - i.min(8))
                }
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    h.push(("Accept".into(), "*/*".into()));
    h.push(("Accept-Language".into(), langs));
    if let Some(p) = &page {
        // Browsers send only the origin as Referer to other sites.
        let referer = match &media {
            Some(m) if m.origin() != p.origin() => p.origin().ascii_serialization() + "/",
            _ => p.to_string(),
        };
        h.push(("Referer".into(), referer));
    }

    // Streams are loaded by script players (fetch or XHR), plain files by
    // a <video> or <audio> element. Browsers label the two differently.
    let streamed = matches!(req.kind, MediaKind::Hls | MediaKind::Dash);
    let is_audio = req
        .url
        .to_ascii_lowercase()
        .split(['?', '#'])
        .next()
        .is_some_and(|p| {
            [
                ".mp3", ".m4a", ".aac", ".ogg", ".oga", ".opus", ".flac", ".wav",
            ]
            .iter()
            .any(|e| p.ends_with(e))
        });
    if let (Some(p), Some(m)) = (&page, &media) {
        let site = fetch_site(p, m);
        if streamed {
            if site != "same-origin" {
                h.push(("Origin".into(), p.origin().ascii_serialization()));
            }
            h.push(("Sec-Fetch-Dest".into(), "empty".into()));
            h.push(("Sec-Fetch-Mode".into(), "cors".into()));
        } else {
            h.push((
                "Sec-Fetch-Dest".into(),
                if is_audio { "audio" } else { "video" }.into(),
            ));
            h.push(("Sec-Fetch-Mode".into(), "no-cors".into()));
        }
        h.push(("Sec-Fetch-Site".into(), site.into()));
    }

    // Chromium based engines (WebView2) also send these hints.
    if !id.brands.is_empty() {
        let list = id
            .brands
            .iter()
            .map(|(b, v)| format!("\"{b}\";v=\"{v}\""))
            .collect::<Vec<_>>()
            .join(", ");
        h.push(("sec-ch-ua".into(), list));
        h.push((
            "sec-ch-ua-mobile".into(),
            if id.mobile { "?1" } else { "?0" }.into(),
        ));
        if !id.platform.is_empty() {
            h.push(("sec-ch-ua-platform".into(), format!("\"{}\"", id.platform)));
        }
    }
    h
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn req(url: &str, page: &str, kind: MediaKind) -> DownloadRequest {
        DownloadRequest {
            url: url.into(),
            kind,
            page: page.into(),
            identity: BrowserIdentity {
                user_agent: "UA".into(),
                languages: vec!["en-IE".into(), "en".into()],
                platform: "Windows".into(),
                mobile: false,
                brands: vec![("Microsoft Edge WebView2".into(), "140".into())],
            },
            tab_label: None,
            private: false,
            title: Some("Episode 7: The Gateway".into()),
            max_height: None,
            sent: Vec::new(),
            audio: None,
            tag: None,
            file_name: None,
            track: None,
            ext: None,
        }
    }

    fn get<'a>(h: &'a [(String, String)], k: &str) -> Option<&'a str> {
        h.iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn stream_from_another_site_looks_like_a_script_player() {
        let r = req(
            "https://cdn.video.test/s/master.m3u8",
            "https://www.site.test/watch/1",
            MediaKind::Hls,
        );
        let h = browser_headers(&r);
        assert_eq!(get(&h, "Origin"), Some("https://www.site.test"));
        assert_eq!(get(&h, "Referer"), Some("https://www.site.test/"));
        assert_eq!(get(&h, "Sec-Fetch-Mode"), Some("cors"));
        assert_eq!(get(&h, "Sec-Fetch-Site"), Some("cross-site"));
        assert_eq!(get(&h, "Accept-Language"), Some("en-IE,en;q=0.8"));
        assert_eq!(
            get(&h, "sec-ch-ua"),
            Some("\"Microsoft Edge WebView2\";v=\"140\"")
        );
        assert_eq!(get(&h, "sec-ch-ua-platform"), Some("\"Windows\""));
    }

    #[test]
    fn file_on_the_same_site_looks_like_a_video_element() {
        let r = req(
            "https://media.site.test/v/clip.mp4",
            "https://www.site.test/watch/1",
            MediaKind::Direct,
        );
        let h = browser_headers(&r);
        assert_eq!(get(&h, "Origin"), None);
        assert_eq!(get(&h, "Sec-Fetch-Dest"), Some("video"));
        assert_eq!(get(&h, "Sec-Fetch-Mode"), Some("no-cors"));
        assert_eq!(get(&h, "Sec-Fetch-Site"), Some("same-site"));
        assert_eq!(get(&h, "Cookie"), None);

        let same = req(
            "https://www.site.test/a.mp3",
            "https://www.site.test/watch/1",
            MediaKind::Direct,
        );
        let h = browser_headers(&same);
        assert_eq!(get(&h, "Sec-Fetch-Dest"), Some("audio"));
        assert_eq!(get(&h, "Sec-Fetch-Site"), Some("same-origin"));
        assert_eq!(get(&h, "Referer"), Some("https://www.site.test/watch/1"));
    }

    #[test]
    fn natural_and_fast_styles() {
        let r = req(
            "https://cdn.test/m.m3u8",
            "https://site.test/w",
            MediaKind::Hls,
        );
        let n = fetch_options(
            &r,
            None,
            "socks5h://127.0.0.1:1".into(),
            "/tmp".into(),
            How {
                style: DownloadStyle::Natural,
                circuits: 0,
            },
        );
        assert!(n.hls.natural);
        assert_eq!((n.hls.concurrency, n.direct.connections), (4, 4));
        let f = fetch_options(
            &r,
            None,
            "socks5h://127.0.0.1:1".into(),
            "/tmp".into(),
            How {
                style: DownloadStyle::Fast,
                circuits: 4,
            },
        );
        assert!(!f.hls.natural);
        assert_eq!(f.hls.concurrency, 8);
        assert_eq!(f.request.privacy.circuits, 4);
        assert_eq!(
            f.output.unwrap(),
            PathBuf::from("/tmp/Episode 7_ The Gateway.mp4")
        );

        // A quality picked in the Media panel goes to the engine and the name.
        let mut picked = req(
            "https://cdn.test/m.m3u8",
            "https://site.test/w",
            MediaKind::Hls,
        );
        picked.max_height = Some(720);
        let p = fetch_options(
            &picked,
            None,
            "socks5h://127.0.0.1:1".into(),
            "/tmp".into(),
            How {
                style: DownloadStyle::Fast,
                circuits: 0,
            },
        );
        assert_eq!(p.hls.max_height, Some(720));
        assert_eq!(
            p.output.unwrap(),
            PathBuf::from("/tmp/Episode 7_ The Gateway 720p.mp4")
        );
    }

    #[test]
    fn a_joined_download_is_named_after_the_page() {
        let mut r = req(
            "https://cdn.test/v",
            "https://site.test/w",
            MediaKind::Direct,
        );
        r.max_height = Some(1080);
        r.tag = Some("AV1".into());
        r.audio = Some(osprey_core::SeparateAudio {
            url: "https://cdn.test/a".into(),
            kind: MediaKind::Direct,
            ext: "mkv".into(),
        });
        let how = How {
            style: DownloadStyle::Natural,
            circuits: 0,
        };
        let opts = fetch_options(&r, None, "socks5h://127.0.0.1:1".into(), "out".into(), how);
        assert_eq!(
            opts.output.unwrap().file_name().unwrap().to_string_lossy(),
            "Episode 7_ The Gateway 1080p AV1.mkv"
        );
        assert!(opts.audio.is_some());
    }

    #[test]
    fn a_dash_track_reaches_the_engine_and_sound_keeps_its_type() {
        let mut r = req(
            "https://cdn.test/manifest.mpd",
            "https://site.test/w",
            MediaKind::Dash,
        );
        r.track = Some("dash-a".into());
        r.ext = Some("webm".into());
        let how = How {
            style: DownloadStyle::Fast,
            circuits: 0,
        };
        let opts = fetch_options(&r, None, "socks5h://127.0.0.1:1".into(), "out".into(), how);
        assert_eq!(opts.hls.track.as_deref(), Some("dash-a"));
        assert_eq!(
            opts.output.unwrap().file_name().unwrap().to_string_lossy(),
            "Episode 7_ The Gateway.webm"
        );
    }

    #[test]
    fn real_headers_replace_worked_out_ones() {
        let mut r = req("https://cdn.test/m", "https://site.test/w", MediaKind::Hls);
        r.identity.user_agent = "guess".into();
        r.sent = vec![
            ("Referer".into(), "https://player.test/".into()),
            ("User-Agent".into(), "real".into()),
            ("X-Token".into(), "abc".into()),
        ];
        let opts = player_request(&r, None, "socks5h://127.0.0.1:1".into());
        assert_eq!(opts.user_agent.as_deref(), Some("real"));
        assert_eq!(
            capture::header(&opts.headers, "Referer"),
            Some("https://player.test/"),
            "not the page the item was found on"
        );
        assert_eq!(capture::header(&opts.headers, "X-Token"), Some("abc"));
        assert_eq!(capture::header(&opts.headers, "User-Agent"), None);
        assert_eq!(capture::header(&opts.headers, "Sec-Fetch-Mode"), None);

        // What is secret in them belongs to the address they were sent to.
        assert_eq!(opts.secrets_for.as_deref(), Some("https://cdn.test/m"));

        // Without captured headers nothing changes.
        r.sent.clear();
        let opts = player_request(&r, None, "socks5h://127.0.0.1:1".into());
        assert_eq!(opts.user_agent.as_deref(), Some("guess"));
        assert_eq!(
            capture::header(&opts.headers, "Referer"),
            Some("https://site.test/")
        );
    }

    #[test]
    fn names() {
        assert_eq!(
            name_for("https://x.test/a/clip.mp4?t=1", MediaKind::Direct),
            "clip.mp4"
        );
        assert_eq!(
            name_for("https://cdn.x.test/master.m3u8", MediaKind::Hls),
            "stream from cdn.x.test"
        );
    }
}
