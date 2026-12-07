//! Keeps the list of outside addresses honest. Reads the code that ships
//! (Rust outside its test modules, and the interface's own scripts and
//! pages) and fails when it names an outside address that is neither in
//! `outside::LIST` nor in `outside::NOT_CONTACTED`. Also checks that
//! `docs/privacy.md` names every address on the list.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use osprey_core::outside::{LIST, NOT_CONTACTED};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            // Third party code and test pages are not ours to list.
            if !matches!(
                name.as_str(),
                "vendor" | "tests" | "target" | "node_modules"
            ) {
                files(&path, out);
            }
        } else if [".rs", ".js", ".html"].iter().any(|e| name.ends_with(e)) {
            out.push(path);
        }
    }
}

/// The text with every `#[cfg(test)]` item cut out, up to the brace that
/// closes it. Lines are kept as blank lines, so line numbers stay right.
fn without_tests(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("#[cfg(test)]") {
        out.push_str(&rest[..at]);
        let item = &rest[at..];
        let mut depth = 0usize;
        let mut end = item.len();
        for (i, c) in item.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth == 1 => {
                    end = i + 1;
                    break;
                }
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        out.extend(item[..end].chars().filter(|c| *c == '\n'));
        rest = &item[end..];
    }
    out.push_str(rest);
    out
}

/// Outside hosts named in shipped code, with where they appear.
fn hosts_in_code() -> BTreeMap<String, Vec<String>> {
    let address = regex::Regex::new(r#"["'`](?:https?|wss?)://([A-Za-z0-9.\-]+)"#).unwrap();
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in [
        "crates/osprey-core/src",
        "crates/osprey-cli/src",
        "crates/osprey-app/src",
        "crates/osprey-app/ui",
        "crates/osprey-app/scripts",
    ] {
        files(&repo().join(dir), &mut found);
    }
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in found {
        let text = without_tests(&std::fs::read_to_string(&path).unwrap());
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") || code.starts_with("*") || code.starts_with("<!--") {
                continue;
            }
            for c in address.captures_iter(line) {
                let host = c[1].to_ascii_lowercase();
                let name = path.file_name().unwrap().to_string_lossy();
                out.entry(host)
                    .or_default()
                    .push(format!("{name}:{}", n + 1));
            }
        }
    }
    out
}

#[test]
fn every_outside_address_in_the_code_is_listed() {
    let found = hosts_in_code();
    assert!(
        found.contains_key("github.com"),
        "the scan found nothing, so it is broken"
    );
    let unlisted: Vec<String> = found
        .iter()
        .filter(|(host, _)| {
            !LIST.iter().any(|o| o.host == host.as_str()) && !NOT_CONTACTED.contains(&host.as_str())
        })
        .map(|(host, at)| format!("{host} ({})", at.join(", ")))
        .collect();
    assert!(
        unlisted.is_empty(),
        "these outside addresses are in the code but not in outside::LIST. \
         Add each with when and why it is contacted, and to docs/privacy.md: {unlisted:?}"
    );
}

#[test]
fn the_privacy_page_names_every_address() {
    let doc = std::fs::read_to_string(repo().join("docs/privacy.md")).unwrap();
    for o in LIST {
        assert!(
            doc.contains(&format!("`{}`", o.host)),
            "docs/privacy.md does not name {}",
            o.host
        );
    }
}
