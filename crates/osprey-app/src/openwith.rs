//! What leaves BM Osprey: finished files that are opened with another
//! program, shown in their folder, or marked as coming from the web. Paths
//! come from BM Osprey's own lists, never from a page, and never go through
//! a shell.

use std::path::Path;
use std::process::Command;

/// Opens a file with the program for it, or a folder in the file manager.
pub fn open(path: &Path) -> Result<(), String> {
    run(path, false)
}

/// Shows a file in its folder, selected where the system can do that.
pub fn show(path: &Path) -> Result<(), String> {
    run(path, true)
}

fn run(path: &Path, select: bool) -> Result<(), String> {
    if !path.exists() {
        return Err("the file is no longer there".into());
    }
    let mut child = command(path, select).spawn().map_err(|e| e.to_string())?;
    // Somebody has to ask how it ended, or it stays in the process list.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Explorer reads its arguments its own way: a comma starts the next one,
/// and only the path may stand in quotes, not the option before it.
#[cfg(windows)]
fn command(path: &Path, select: bool) -> Command {
    use std::os::windows::process::CommandExt as _;
    let mut c = Command::new("explorer");
    c.raw_arg(explorer_argument(path, select));
    c
}

/// No Windows path can hold a quote, so there is none to escape.
#[cfg(any(windows, test))]
fn explorer_argument(path: &Path, select: bool) -> String {
    let option = if select { "/select," } else { "" };
    format!("{option}\"{}\"", path.display())
}

#[cfg(target_os = "macos")]
fn command(path: &Path, select: bool) -> Command {
    let mut c = Command::new("open");
    if select {
        c.arg("-R");
    }
    c.arg(path);
    c
}

#[cfg(not(any(windows, target_os = "macos")))]
fn command(path: &Path, select: bool) -> Command {
    let mut c = Command::new("xdg-open");
    c.arg(path.parent().filter(|_| select).unwrap_or(path));
    c
}

/// Tells Windows that a file came from the web, the way every browser does.
/// Windows then warns before it runs a program, and Office opens documents
/// with macros off. The address is left out, so it cannot be read from the
/// file later.
pub fn mark_as_from_the_web(path: &Path) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_os_string();
        stream.push(":Zone.Identifier");
        // Not every disk can hold it. A FAT stick cannot.
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(windows))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_gets_only_the_path_in_quotes() {
        let path = Path::new(r"C:\Users\Me\BM Osprey\one, two.mp4");
        assert_eq!(
            explorer_argument(path, true),
            r#"/select,"C:\Users\Me\BM Osprey\one, two.mp4""#
        );
        assert_eq!(
            explorer_argument(path, false),
            r#""C:\Users\Me\BM Osprey\one, two.mp4""#
        );
    }

    #[test]
    fn a_marked_file_keeps_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.exe");
        std::fs::write(&path, b"bytes").unwrap();
        mark_as_from_the_web(&path);
        assert_eq!(std::fs::read(&path).unwrap(), b"bytes");
        if cfg!(windows) {
            let mark = std::fs::read_to_string(dir.path().join("setup.exe:Zone.Identifier"));
            assert!(mark.unwrap().contains("ZoneId=3"));
        }
    }
}
