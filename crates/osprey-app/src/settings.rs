//! Browser settings, saved as browser.json in the BM Osprey home folder.

use std::path::{Path, PathBuf};

use osprey_core::gateway::{Upstream, WARP_PROXY};
use osprey_core::privacy::DnsMode;
use serde::{Deserialize, Serialize};

/// How the browser reaches the internet. Ordered from fastest to most
/// anonymous.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum NetMode {
    /// Your normal connection.
    #[default]
    Direct,
    /// Normal connection, but site names are looked up over encrypted
    /// DNS, so your ISP cannot read them.
    SecureDns { provider: String },
    /// Cloudflare WARP in proxy mode. Fast and free. Sites see a
    /// Cloudflare address, your ISP sees only encrypted traffic to
    /// Cloudflare. Cloudflare itself can see where you go.
    Warp,
    /// Your VPN provider's proxy, or any SOCKS5 or HTTP proxy. As fast as
    /// the VPN. The provider can see where you go.
    Vpn { proxy: String },
    /// Tor. The strongest anonymity, and the slowest.
    Tor,
    /// The saved choice could not be read. Nothing goes out until a new one
    /// is made, since going direct could show an address somebody hides.
    Closed,
}

impl NetMode {
    /// True when sites see another address instead of yours. WebRTC is
    /// then switched off in every tab, since it could reveal your real one.
    pub fn hides_ip(&self) -> bool {
        matches!(
            self,
            Self::Warp | Self::Vpn { .. } | Self::Tor | Self::Closed
        )
    }

    pub fn label(&self) -> String {
        match self {
            Self::Direct => "Direct".into(),
            Self::SecureDns { provider } => {
                // A server of your own shows by its name, not the whole address.
                let name = url::Url::parse(provider)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string));
                format!("Secure DNS · {}", name.as_deref().unwrap_or(provider))
            }
            Self::Warp => "WARP".into(),
            Self::Vpn { .. } => "VPN".into(),
            Self::Tor => "Tor".into(),
            Self::Closed => "No connection".into(),
        }
    }

    pub fn key(&self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::SecureDns { .. } => "secure_dns",
            Self::Warp => "warp",
            Self::Vpn { .. } => "vpn",
            Self::Tor => "tor",
            Self::Closed => "closed",
        }
    }

    /// The gateway route for this mode. `tor_addr` is where Tor was
    /// found, if it was. When Tor is not running the usual Tor Browser
    /// port is used anyway, so connections fail instead of going direct.
    pub fn upstream(&self, tor_addr: Option<&str>) -> Result<Upstream, String> {
        Ok(match self {
            Self::Direct => Upstream::Direct {
                dns: DnsMode::System,
            },
            Self::SecureDns { provider } => Upstream::Direct {
                dns: provider.parse::<DnsMode>().map_err(|e| e.to_string())?,
            },
            Self::Warp => Upstream::Socks5 {
                addr: WARP_PROXY.into(),
                user: None,
                pass: None,
            },
            Self::Vpn { proxy } => Upstream::from_proxy_url(proxy).map_err(|e| e.to_string())?,
            Self::Tor => Upstream::Socks5 {
                addr: tor_addr.unwrap_or("127.0.0.1:9150").to_string(),
                user: None,
                pass: None,
            },
            Self::Closed => Upstream::Closed {
                why: "The saved connection could not be read, so nothing is sent. \
                      Pick one here to carry on."
                    .into(),
            },
        })
    }

    /// The route at start up. When the saved one does not work any more it
    /// is closed, never direct.
    pub fn start(&self, tor_addr: Option<&str>) -> Upstream {
        self.upstream(tor_addr).unwrap_or_else(|e| Upstream::Closed {
            why: format!("The saved connection does not work: {e}. Nothing is sent until you change it here."),
        })
    }
}

/// How downloads fetch media.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStyle {
    /// Like the page's own player: four connections at a time with small
    /// random pauses. Hardest for a site to tell apart from watching.
    #[default]
    Natural,
    /// Eight connections (more over Tor, two per circuit), no pauses.
    /// Much faster, and easier to spot.
    Fast,
}

/// Whether BM Osprey may download yt-dlp and Deno and keep them current.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolsChoice {
    /// Not asked yet. Nothing is downloaded until the person answers.
    #[default]
    Ask,
    Yes,
    No,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub net: NetMode,
    /// Block ad and tracker domains, and hide ads in text-only mode.
    pub block_ads: bool,
    /// Where downloads go. Default: Downloads/BM Osprey.
    pub downloads_dir: Option<PathBuf>,
    /// Minutes before a background tab is put to sleep to save memory
    /// and CPU. 0 turns it off. Private tabs never sleep, because that
    /// would end their session.
    pub sleep_after_minutes: u64,
    /// Private mode: every new tab is a private tab.
    pub always_private: bool,
    pub download_style: DownloadStyle,
    /// In Tor mode, how many Tor circuits one download may use at once.
    /// More circuits are faster, since each has its own path.
    pub tor_circuits: u8,
    /// Speed limit for all downloads together, in KB/s. 0 means none.
    pub speed_limit_kbps: u32,
    /// Open the tabs from last time when the browser starts. Private tabs
    /// are never saved.
    pub restore_tabs: bool,
    /// Send links the local rules cannot resolve to bypass.vip's paid API.
    /// Needs `bypass_vip_key`. Never in private mode.
    pub bypass_vip: bool,
    /// The user's own bypass.vip key. Kept in this file as plain text, and
    /// never sent to the interface, which only learns that one is set.
    pub bypass_vip_key: Option<String>,
    /// Colour theme: sea, ember, aurora or slate.
    pub theme: String,
    /// No blur, glow or animation in the interface.
    pub reduce_effects: bool,
    /// Downloads that run at the same time.
    pub parallel_downloads: u8,
    /// Keep the download list for next time. Never what private tabs save.
    pub remember_downloads: bool,
    /// Hardware acceleration in tabs. Only Windows uses it so far, and it
    /// takes effect at the next start.
    pub hardware_acceleration: bool,
    /// Disk cache limit for tabs in MB. 0 leaves it to the web engine.
    /// Windows only so far, at the next start.
    pub cache_mb: u32,
    /// Ids of filter lists that are switched off.
    pub lists_off: Vec<String>,
    /// yt-dlp and Deno: asked once, before anything is downloaded.
    pub tools: ToolsChoice,
    /// Global Privacy Control: tell sites not to sell or share what they
    /// learn about you. Always on in private tabs.
    pub gpc: bool,
    /// Search engine for words typed in the address bar: an id from
    /// `search::ENGINES` or "custom".
    pub search: String,
    /// The person's own search address, with %s for the words.
    pub search_custom: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            net: NetMode::Direct,
            block_ads: true,
            downloads_dir: None,
            sleep_after_minutes: 20,
            always_private: false,
            download_style: DownloadStyle::Natural,
            tor_circuits: 3,
            speed_limit_kbps: 0,
            restore_tabs: true,
            bypass_vip: false,
            bypass_vip_key: None,
            theme: "sea".into(),
            reduce_effects: false,
            parallel_downloads: 3,
            remember_downloads: true,
            hardware_acceleration: true,
            cache_mb: 0,
            lists_off: Vec::new(),
            tools: ToolsChoice::Ask,
            gpc: true,
            search: crate::search::DEFAULT.into(),
            search_custom: None,
        }
    }
}

impl AppSettings {
    fn path(home: &Path) -> PathBuf {
        home.join("browser.json")
    }

    /// The saved settings. No file yet means the defaults. From a damaged
    /// one everything that can still be read is kept, and the file itself
    /// is put aside as browser.json.bad.
    pub fn load(home: &Path) -> Self {
        let path = Self::path(home);
        let text = match std::fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            // There, but not readable: not the same as never saved.
            Err(_) => String::new(),
        };
        let (settings, bad) = Self::read(&text);
        if !bad.is_empty() {
            eprintln!(
                "could not read these settings: {}. The old file is kept as browser.json.bad",
                bad.join(", ")
            );
            let _ = std::fs::copy(&path, home.join("browser.json.bad"));
        }
        settings
    }

    /// Reads settings one by one, so one that makes no sense does not take
    /// the others with it. Returns the names of those left at their default.
    /// The connection is the exception: it is closed, not direct.
    fn read(text: &str) -> (Self, Vec<String>) {
        use serde_json::Value;
        let closed = || Self {
            net: NetMode::Closed,
            ..Self::default()
        };
        let (Ok(Value::Object(saved)), Ok(Value::Object(mut all))) =
            (serde_json::from_str(text), serde_json::to_value(closed()))
        else {
            return (closed(), vec!["all of them".into()]);
        };
        // An older file without some of them is fine, and was direct before
        // there was a choice.
        if let Ok(s) = serde_json::from_value(Value::Object(saved.clone())) {
            return (s, Vec::new());
        }
        let mut bad = Vec::new();
        for (name, value) in saved {
            let before = all.insert(name.clone(), value);
            if serde_json::from_value::<Self>(Value::Object(all.clone())).is_err() {
                match before {
                    Some(b) => all.insert(name.clone(), b),
                    None => all.remove(&name),
                };
                bad.push(name);
            }
        }
        let read = serde_json::from_value(Value::Object(all));
        (read.unwrap_or_else(|_| closed()), bad)
    }

    pub fn save(&self, home: &Path) {
        let _ = std::fs::create_dir_all(home);
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return;
        };
        if let Err(e) = osprey_core::disk::write_whole(&Self::path(home), text.as_bytes()) {
            eprintln!("the settings could not be saved: {e}");
        }
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.downloads_dir.clone().unwrap_or_else(|| {
            dirs::download_dir()
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Downloads"))
                .join("BM Osprey")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_never_means_direct() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("browser.json");
        let closed = |s: &AppSettings| {
            s.net == NetMode::Closed && matches!(s.net.start(None), Upstream::Closed { .. })
        };
        // Never saved: the defaults, as on a first start.
        assert_eq!(AppSettings::load(dir.path()).net, NetMode::Direct);
        // Empty after a power cut, cut off, or something else entirely.
        for text in [
            "",
            "\0\0\0\0",
            r#"{"net": {"mode": "tor"}, "theme": "#,
            "[]",
        ] {
            std::fs::write(&file, text).unwrap();
            assert!(closed(&AppSettings::load(dir.path())), "{text:?}");
        }
        // A connection this version does not know, from a newer one.
        std::fs::write(&file, r#"{"net": {"mode": "warp9"}, "theme": "ember"}"#).unwrap();
        let s = AppSettings::load(dir.path());
        assert!(closed(&s));
        assert_eq!(s.theme, "ember", "the rest is kept");
        assert!(dir.path().join("browser.json.bad").exists());
        // Saving something else does not turn closed into direct.
        s.save(dir.path());
        assert!(closed(&AppSettings::load(dir.path())));
    }

    #[test]
    fn one_bad_setting_does_not_take_the_others_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let text = r#"{"net": {"mode": "tor"}, "always_private": true, "cache_mb": "lots",
                       "download_style": "fast", "from_the_future": 1}"#;
        std::fs::write(dir.path().join("browser.json"), text).unwrap();
        let s = AppSettings::load(dir.path());
        assert_eq!(
            (s.net, s.always_private, s.cache_mb),
            (NetMode::Tor, true, 0)
        );
        assert_eq!(s.download_style, DownloadStyle::Fast);
    }

    #[test]
    fn a_saved_proxy_that_does_not_work_any_more_is_closed() {
        let proxy = "https://me:secret@vpn.example".to_string();
        let up = NetMode::Vpn { proxy }.start(None);
        assert!(
            matches!(&up, Upstream::Closed { why } if !why.contains("secret")),
            "{up:?}"
        );
    }

    #[test]
    fn modes_map_to_routes() {
        assert_eq!(
            NetMode::Direct.upstream(None).unwrap(),
            Upstream::Direct {
                dns: DnsMode::System
            }
        );
        assert_eq!(
            NetMode::SecureDns {
                provider: "1.1.1.1".into()
            }
            .upstream(None)
            .unwrap(),
            Upstream::Direct {
                dns: DnsMode::Cloudflare
            }
        );
        let own = NetMode::SecureDns {
            provider: "https://dns.example/dns-query".into(),
        };
        assert_eq!(
            own.upstream(None).unwrap(),
            Upstream::Direct {
                dns: DnsMode::Own("https://dns.example/dns-query".into())
            }
        );
        assert_eq!(own.label(), "Secure DNS · dns.example");
        assert!(NetMode::SecureDns {
            provider: "http://dns.example/dns-query".into()
        }
        .upstream(None)
        .is_err());
        assert!(
            matches!(NetMode::Warp.upstream(None).unwrap(), Upstream::Socks5 { addr, .. } if addr == "127.0.0.1:40000")
        );
        assert!(
            matches!(NetMode::Tor.upstream(Some("127.0.0.1:9050")).unwrap(), Upstream::Socks5 { addr, .. } if addr == "127.0.0.1:9050")
        );
        // Tor not found: still a Tor port, never direct.
        assert!(matches!(
            NetMode::Tor.upstream(None).unwrap(),
            Upstream::Socks5 { .. }
        ));
        assert!(NetMode::Vpn {
            proxy: "nonsense".into()
        }
        .upstream(None)
        .is_err());
    }

    #[test]
    fn settings_round_trip_through_json() {
        let s = AppSettings {
            net: NetMode::Vpn {
                proxy: "socks5://10.64.0.1:1080".into(),
            },
            ..Default::default()
        };
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains(r#""mode":"vpn""#));
        let back: AppSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.net, s.net);
        // Unknown or missing fields fall back to defaults.
        let partial: AppSettings = serde_json::from_str(r#"{"block_ads":false}"#).unwrap();
        assert_eq!(partial.net, NetMode::Direct);
        assert_eq!(partial.sleep_after_minutes, 20);
        assert_eq!(partial.download_style, DownloadStyle::Natural);
        assert_eq!(partial.tor_circuits, 3);
        assert!(!partial.always_private);
        assert!(NetMode::Tor.hides_ip() && NetMode::Warp.hides_ip());
        assert!(!NetMode::SecureDns {
            provider: "quad9".into()
        }
        .hides_ip());
    }
}
