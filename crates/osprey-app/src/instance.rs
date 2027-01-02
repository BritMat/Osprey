//! One running copy per data folder. Two would write the same lists over
//! each other, and the one that closes last would win.
//!
//! The first copy holds a lock on a file, which the system lets go of when
//! the program ends, also after a crash. A second start finds the lock
//! taken, hands its web addresses to the first copy and ends. The first
//! listens for that on 127.0.0.1 and asks for a token only the same person
//! can read.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _};

/// How long a second start waits for the first copy, which may be busy
/// starting up itself.
const PATIENCE: Duration = Duration::from_secs(20);
const MAX_ADDRESSES: usize = 50;
const MAX_MESSAGE: u64 = 256 * 1024;

/// Where the first copy listens.
#[derive(Serialize, Deserialize)]
struct Door {
    port: u16,
    token: String,
}

#[derive(Serialize, Deserialize)]
struct Message {
    token: String,
    open: Vec<String>,
}

/// The lock, for as long as this copy runs.
pub struct Instance {
    _lock: File,
    door: Option<(TcpListener, String)>,
}

pub enum Start {
    /// This is the only copy. None when the folder cannot be locked, as on
    /// some network drives. Then it starts anyway, as it always did.
    First(Option<Instance>),
    /// Another copy runs, and it took the addresses or did not answer.
    Another { answered: bool },
}

fn door_file(home: &Path) -> PathBuf {
    home.join("running.json")
}

pub fn start(home: &Path, addresses: &[String]) -> Start {
    start_within(home, addresses, PATIENCE)
}

fn start_within(home: &Path, addresses: &[String], patience: Duration) -> Start {
    let _ = std::fs::create_dir_all(home);
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("running.lock"));
    let Ok(lock) = lock else {
        return Start::First(None);
    };
    let until = Instant::now() + patience;
    // Both are tried again and again: the other copy may still be starting,
    // or be on its way out.
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(_)) => return Start::First(None),
        }
        if hand_over(home, addresses, until).is_some() {
            return Start::Another { answered: true };
        }
        if Instant::now() > until {
            return Start::Another { answered: false };
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let door = open_door(home);
    if let Err(e) = &door {
        eprintln!("a second start cannot hand over its addresses: {e}");
    }
    Start::First(Some(Instance {
        _lock: lock,
        door: door.ok(),
    }))
}

fn open_door(home: &Path) -> std::io::Result<(TcpListener, String)> {
    let file = door_file(home);
    let _ = std::fs::remove_file(&file);
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let door = Door {
        port: listener.local_addr()?.port(),
        token: crate::scripts::random_token(),
    };
    let mut new = OpenOptions::new();
    new.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    new.open(&file)?.write_all(&serde_json::to_vec(&door)?)?;
    Ok((listener, door.token))
}

/// Gives the addresses to the copy that runs. None when it does not answer.
fn hand_over(home: &Path, addresses: &[String], until: Instant) -> Option<()> {
    let door: Door = serde_json::from_slice(&std::fs::read(door_file(home)).ok()?).ok()?;
    let mut line = serde_json::to_vec(&Message {
        token: door.token,
        open: addresses.iter().take(MAX_ADDRESSES).cloned().collect(),
    })
    .ok()?;
    line.push(b'\n');
    let mut sock = TcpStream::connect(("127.0.0.1", door.port)).ok()?;
    let left = until.saturating_duration_since(Instant::now());
    sock.set_read_timeout(Some(left.max(Duration::from_millis(10))))
        .ok()?;
    sock.write_all(&line).ok()?;
    let mut answer = [0u8; 3];
    sock.read_exact(&mut answer).ok()?;
    (&answer == b"ok\n").then_some(())
}

impl Instance {
    /// Listens for later starts and calls `open` with their addresses.
    fn listen(&mut self, open: impl Fn(Vec<String>) + Send + 'static) {
        let Some((listener, token)) = self.door.take() else {
            return;
        };
        std::thread::spawn(move || {
            for sock in listener.incoming() {
                let Ok(mut sock) = sock else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                // Whoever says nothing must not keep the next one waiting.
                let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                let read = BufReader::new((&sock).take(MAX_MESSAGE)).read_line(&mut line);
                let message = read
                    .ok()
                    .and_then(|_| serde_json::from_str::<Message>(&line).ok())
                    .filter(|m| m.token == token);
                if let Some(mut m) = message {
                    let _ = sock.write_all(b"ok\n");
                    m.open.truncate(MAX_ADDRESSES);
                    open(m.open);
                }
            }
        });
    }

    /// Opens what later starts hand over in tabs of this window.
    pub fn serve(&mut self, app: AppHandle) {
        self.listen(move |addresses| {
            // Before the interface is up there are no tabs yet, and a new
            // one would keep the saved ones from coming back.
            let until = Instant::now() + PATIENCE;
            while !READY.load(Ordering::Relaxed) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(100));
            }
            for address in addresses {
                let _ = crate::create_tab(&app, Some(address), false);
            }
            if let Some(window) = app.get_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        });
    }
}

static READY: AtomicBool = AtomicBool::new(false);

/// The tabs from last time are back, so new ones can be added.
pub fn ready() {
    READY.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_hands_its_addresses_to_the_first() {
        let home = tempfile::tempdir().unwrap();
        // A file left by a copy that crashed must not get in the way.
        std::fs::write(door_file(home.path()), r#"{"port":1,"token":"old"}"#).unwrap();
        let Start::First(Some(mut first)) = start(home.path(), &[]) else {
            panic!("the first copy did not start");
        };
        let (tell, told) = std::sync::mpsc::channel();
        first.listen(move |open| tell.send(open).unwrap());

        // Somebody who does not know the token gets nowhere.
        let door: Door =
            serde_json::from_slice(&std::fs::read(door_file(home.path())).unwrap()).unwrap();
        let mut stranger = TcpStream::connect(("127.0.0.1", door.port)).unwrap();
        stranger
            .write_all(b"{\"token\":\"old\",\"open\":[\"https://evil.test/\"]}\n")
            .unwrap();
        let mut answer = Vec::new();
        let _ = stranger.read_to_end(&mut answer);
        assert!(answer.is_empty());

        let wanted = vec!["https://a.test/".to_string(), "b c\n".to_string()];
        let second = start(home.path(), &wanted);
        assert!(matches!(second, Start::Another { answered: true }));
        assert_eq!(told.recv().unwrap(), wanted);

        // Another data folder is another browser.
        let other = tempfile::tempdir().unwrap();
        assert!(matches!(start(other.path(), &[]), Start::First(Some(_))));
        // And once the first is gone the folder is free again.
        drop(first);
        assert!(matches!(start(home.path(), &[]), Start::First(Some(_))));
    }

    #[test]
    fn a_copy_that_hangs_is_not_waited_for_for_ever() {
        let home = tempfile::tempdir().unwrap();
        let Start::First(Some(_first)) = start(home.path(), &[]) else {
            panic!("the first copy did not start");
        };
        let second = start_within(home.path(), &[], Duration::from_millis(300));
        assert!(matches!(second, Start::Another { answered: false }));
    }

    /// Closing the browser and starting it again at once.
    #[test]
    fn a_copy_on_its_way_out_is_waited_for() {
        let home = tempfile::tempdir().unwrap();
        let Start::First(Some(mut first)) = start(home.path(), &[]) else {
            panic!("the first copy did not start");
        };
        first.door = None;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            drop(first);
        });
        assert!(matches!(start(home.path(), &[]), Start::First(Some(_))));
    }
}
