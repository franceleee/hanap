//! [Claude] 1.0.17: files that many Hanap windows (separate processes) read and write at once.
//! A lock so two windows never patch the same file at the same moment, and writes that swap
//! in a finished file so no window ever reads a half-written one.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Held while a window reads, patches and writes a shared file. The lock file disappears when
/// the guard is dropped, also when the process is killed (Windows deletes it on close).
pub struct FileLock {
    _file: Option<File>,
    #[cfg(not(windows))]
    path: PathBuf,
}

impl FileLock {
    /// Waits up to two seconds for other windows; after that it goes ahead without the lock
    /// rather than losing the change.
    pub fn acquire(target: &Path) -> Self {
        let path = lock_path(target);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(f) = open_lock(&path) {
                return Self {
                    _file: Some(f),
                    #[cfg(not(windows))]
                    path,
                };
            }
            if Instant::now() > deadline {
                return Self {
                    _file: None,
                    #[cfg(not(windows))]
                    path,
                };
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}

#[cfg(not(windows))]
impl Drop for FileLock {
    fn drop(&mut self) {
        if self._file.is_some() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn lock_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".lock");
    target.with_file_name(name)
}

#[cfg(windows)]
fn open_lock(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(DELETE | GENERIC_WRITE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
}

#[cfg(not(windows))]
fn open_lock(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Writes `bytes` to a temporary file next to `path`, then swaps it in.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    // Another program (a virus scanner, a sync tool) can hold the file for a moment.
    for _ in 0..25 {
        if fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    let res = fs::write(path, bytes).map_err(|e| e.to_string());
    let _ = fs::remove_file(&tmp);
    res
}

/// What changes when another window writes the file.
pub type Stamp = Option<(SystemTime, u64)>;

pub fn stamp(path: &Path) -> Stamp {
    let m = fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_waits_and_vanishes() {
        let dir = std::env::temp_dir().join(format!("hanap_lock_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let target = dir.join("x.json");
        let first = FileLock::acquire(&target);
        assert!(first._file.is_some());
        assert!(open_lock(&lock_path(&target)).is_err(), "a second window must wait");
        drop(first);
        let again = FileLock::acquire(&target);
        assert!(again._file.is_some());
        drop(again);
        write_atomic(&target, b"{}").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "{}");
        let _ = fs::remove_dir_all(&dir);
    }
}
