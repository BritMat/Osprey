//! Writing files so that a power cut cannot leave half of one.
//!
//! A rename can reach the disk before the bytes of the file it names. After
//! a power cut the name is then there, and the file is empty or full of
//! zeros. So the bytes go to the disk first, and the name follows.

use std::fs::File;
use std::io::{Result, Write as _};
use std::path::Path;

use crate::direct::with_suffix;

/// Writes `path` as a whole: afterwards it holds either what it held before
/// or all of `data`.
pub fn write_whole(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = with_suffix(path, ".tmp");
    let done = (|| {
        let mut file = File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The same from async code.
pub(crate) async fn write_whole_async(path: &Path, data: Vec<u8>) -> Result<()> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || write_whole(&path, &data))
        .await
        .map_err(std::io::Error::other)?
}

/// Makes sure what was written to `path` is on the disk.
pub(crate) async fn settle(path: &Path) -> Result<()> {
    // Windows only does this through a handle that may write.
    let file = tokio::fs::OpenOptions::new().write(true).open(path).await?;
    file.sync_data().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_leaves_the_old_file_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("list.json");
        write_whole(&path, b"old").unwrap();
        write_whole(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        // A folder with that name cannot be replaced by a file.
        let folder = dir.path().join("taken");
        std::fs::create_dir_all(folder.join("x")).unwrap();
        assert!(write_whole(&folder, b"data").is_err());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(left.len(), 2, "no .tmp stays behind");
    }
}
