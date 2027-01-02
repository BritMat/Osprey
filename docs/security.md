# Security checks

How BM Osprey watches the code it is built from and the tools it runs, and
the holes that were found in BM Osprey itself.

## Found in BM Osprey

| Versions | Fixed in | Problem |
|---|---|---|
| 0.2.0, 0.3.0 | 0.4.0 | **Cookies went to servers they do not belong to.** To check, preview or save a video, BM Osprey sends the page's cookies and login, as the player does. It sent them with every request of that download. A playlist can name its pieces, keys and sound on any server, and a redirect can lead to one, so a hostile page could get the cookies of the site the video was asked from, and use that account. The check runs by itself for what a page plays, so nothing had to be clicked. Now every address gets only its own cookies, asked from the browser for that address, and a login header only goes to the host it was for (`client.rs`, `tests/secrets.rs`) |
| 0.2.0, 0.3.0 | 0.4.0 | A settings file that could not be read, or a saved proxy that no longer works, started BM Osprey with a direct connection. Now nothing is sent until a route is picked |
| 0.2.0, 0.3.0 | 0.4.0 | The name and password for a proxy with an `https://` address were sent to it unprotected. Such a proxy is refused now, since BM Osprey cannot speak TLS to it |

Found by reading the code on 31 Dec 2026 and 2 Jan 2027. The first was shown
with tests that failed before the fix, and all three have tests now. No report of any of it being used has come in.
People who still have 0.2.0 or 0.3.0 should update. The rest of what was found is
in `what-can-fail.md`.

## Crates

Every pull request and every push to main runs `cargo audit` (the
"crate security audit" job in `.github/workflows/ci.yml`). It compares
`Cargo.lock` with the RustSec database of known problems and fails the
build when a crate has a known vulnerability. Run it locally with
`cargo install cargo-audit` and then `cargo audit`.

Fixed on 7 Dec 2026, by updating to the patched versions:

| Crate | Was | Now | Problem |
|---|---|---|---|
| `url` | 2.5.8 | 2.5.9 | Stack overflow in `Url::origin()` on nested `blob:` addresses (RUSTSEC-2026-0592) |
| `serde_json` | 1.0.154 | 1.0.157 | Stack overflow when parsing hostile JSON (RUSTSEC-2026-0650), and `RawValue` read from a map skipped its checks (RUSTSEC-2026-0649) |
| `cookie` | 0.18.2 | 0.18.3 | Private cookie nonces can repeat in processes that fork (RUSTSEC-2026-0594) |
| `pin-project-lite` | 0.2.17 | 0.2.19 | The old version was yanked |
| `indicatif` | 0.17 | 0.18 | Drops `number_prefix`, which is unmaintained (RUSTSEC-2025-0119) |

Fixed on 30 Dec 2026:

| Crate | Was | Now | Problem |
|---|---|---|---|
| `html2text` | 0.17.4 | 0.17.5 | A link on a page could carry terminal codes into the output (RUSTSEC-2026-0736). It worked in `osprey text`, when the code was written as an HTML entity. The new version also encodes every address a second time, so `textmode::to_text` takes that off again. Everything the command line tool prints from a site now goes through `without_controls` |
| `serde` | 1.0.229 | 1.0.230 | The old version was yanked |

Warnings that stay, because they come from crates BM Osprey does not
choose itself:

| Crate | Warning | Comes in through | Why it stays |
|---|---|---|---|
| `glib` 0.18 | Unsound iterator over `VariantStrIter` (RUSTSEC-2024-0429) | Tauri's GTK 0.18 stack on Linux | BM Osprey's own code never calls that function (Tauri's was not checked). It goes when Tauri moves to a newer GTK binding |
| `proc-macro-error` 1.0 | Unmaintained (RUSTSEC-2024-0370) | `glib-macros` 0.18, the same stack | Runs at build time only |
| `chrono` 0.4 | Unmaintained (RUSTSEC-2026-0543) | `serde_with`, used by Tauri | Nothing to update to yet |

## Tools BM Osprey downloads

yt-dlp and Deno are only downloaded after you say yes (see
`docs/privacy.md`). Each download is checked against the SHA-256 sum
published with the release. That catches a damaged download but not a
hacked release, since the sum comes from the same place. Checking
yt-dlp's GPG signature as well is planned (roadmap v0.6).
