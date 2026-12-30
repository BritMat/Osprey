//! Every outside address BM Osprey contacts that is not a page the person
//! opened or a file they chose to save. Settings, About shows this list,
//! and `docs/privacy.md` explains it. The test `tests/outside.rs` reads the
//! source code and fails when it names an outside address that is not
//! here, so the list cannot fall behind the code.

use serde::Serialize;

/// One outside address, with when and why it is contacted.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Outside {
    pub host: &'static str,
    pub when: &'static str,
    pub why: &'static str,
}

/// The list, in the order Settings shows it.
pub const LIST: &[Outside] = &[
    Outside {
        host: "github.com",
        when: "Only after you say yes to yt-dlp and Deno (the Media panel asks once), then at most once a day",
        why: "Gets yt-dlp and Deno, and later their new versions. The download itself comes from GitHub's file server",
    },
    Outside {
        host: "easylist.to",
        when: "When you press Update now under Ad and content filters",
        why: "EasyList and EasyPrivacy, the ad and tracker lists",
    },
    Outside {
        host: "raw.githubusercontent.com",
        when: "When you press Update now under Ad and content filters",
        why: "Spare copies of the filter lists, if the main address fails",
    },
    Outside {
        host: "ublockorigin.github.io",
        when: "When you press Update now under Ad and content filters",
        why: "uBlock Origin's own filter lists",
    },
    Outside {
        host: "pgl.yoyo.org",
        when: "When you press Update now under Ad and content filters",
        why: "Peter Lowe's list of ad and tracking servers",
    },
    Outside {
        host: "cloudflare-dns.com",
        when: "For every address lookup with Secure DNS set to Cloudflare, and once to find a DNS server of your own given by name",
        why: "Encrypted DNS, so your internet provider does not see the names you look up",
    },
    Outside {
        host: "dns.quad9.net",
        when: "For every address lookup, only with Secure DNS set to Quad9",
        why: "Encrypted DNS, as above",
    },
    Outside {
        host: "dns.google",
        when: "For every address lookup, only with Secure DNS set to Google",
        why: "Encrypted DNS, as above",
    },
    Outside {
        host: "api.bypass.vip",
        when: "Only when you saved a bypass.vip key, turned it on, and a link could not be followed otherwise. Never in private tabs",
        why: "Their paid service that follows link shorteners",
    },
    Outside {
        host: "bypass.vip",
        when: "Only when you press Open in bypass.vip",
        why: "Opens their page in a tab",
    },
    Outside {
        host: "duckduckgo.com",
        when: "Only when you search from the address bar or a new tab, unless you pick another engine",
        why: "The search engine for words that are not an address",
    },
    Outside {
        host: "www.startpage.com",
        when: "Only when you search and picked Startpage in the network panel",
        why: "A search engine you can choose instead",
    },
    Outside {
        host: "search.brave.com",
        when: "Only when you search and picked Brave Search in the network panel",
        why: "A search engine you can choose instead",
    },
    Outside {
        host: "www.mojeek.com",
        when: "Only when you search and picked Mojeek in the network panel",
        why: "A search engine you can choose instead",
    },
    Outside {
        host: "check.torproject.org",
        when: "Only when you run osprey privacy check on the command line",
        why: "Tells whether your requests come out of Tor",
    },
    Outside {
        host: "www.cloudflare.com",
        when: "Only when you run osprey privacy check on the command line",
        why: "Shows the address the outside world sees",
    },
];

/// Addresses the code names that are never contacted outside the computer:
/// the app's own local pages, the self-test, which sends its requests into a
/// gateway that blocks them or has no way out, and `shortcut.invalid`, how the
/// private new tab page passes on a shortcut. The app stops that one itself.
pub const NOT_CONTACTED: &[&str] = &[
    "127.0.0.1",
    "localhost",
    "tauri.localhost",
    "ospreytext.localhost",
    "shortcut.invalid",
    "example.com",
    "pubads.g.doubleclick.net",
    "site",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_is_filled_in_and_listed_once() {
        let mut seen = std::collections::HashSet::new();
        for o in LIST {
            assert!(seen.insert(o.host), "{} is listed twice", o.host);
            assert!(!o.when.is_empty() && !o.why.is_empty(), "{}", o.host);
            assert!(!NOT_CONTACTED.contains(&o.host), "{}", o.host);
        }
    }
}
