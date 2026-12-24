//! [Claude] 1.0.17: which windows come back next time (Franz).
//!
//! Every Hanap window is its own process and keeps its own small file in hanap_windows\ next
//! to hanap.exe: its tabs, which one is in front, and when it was closed. While the window runs
//! it also holds <id>.alive open, so other windows can tell it is still running; a window that
//! is ended (Task Manager) or crashes lets go of it without writing a closing time.
//!
//! When Hanap starts and no other window is running:
//!   - windows that were ended without closing (End task, a crash, Windows shutting down) all
//!     come back, each as its own window;
//!   - otherwise only the window closed last comes back, plus any closed within a few seconds
//!     of it (closed together, for example by Task Manager), so closing windows one at a
//!     time brings back just the last one.
//! The files of that session are then removed; a new session starts.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::shared_file;

/// Windows closed within this many milliseconds of the last one count as closed together.
pub const CLOSED_TOGETHER_MS: i64 = 3000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub tabs: Vec<String>,
    pub active: usize,
    /// Last write, milliseconds since 1970.
    pub updated: i64,
    /// Set when the window was closed normally.
    #[serde(default)]
    pub closed_at: Option<i64>,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// hanap_windows\ next to the config file.
pub fn dir_next_to(config_file: &Path) -> PathBuf {
    config_file
        .parent()
        .map(|p| p.join("hanap_windows"))
        .unwrap_or_else(|| PathBuf::from("hanap_windows"))
}

/// What a starting window finds.
#[derive(Debug, PartialEq)]
pub enum LastSession {
    /// Another Hanap window is running: this one restores nothing.
    OthersRunning,
    /// Nothing saved yet (first start with this version).
    NothingSaved,
    /// The windows to bring back (maybe none), the one closed last first.
    Windows(Vec<SavedWindow>),
}

/// One running window's memory.
pub struct WindowMemory {
    dir: PathBuf,
    id: String,
    _alive: Option<File>,
    last_prune: i64,
}

impl WindowMemory {
    /// Looks at the last session and registers this window, under a lock so two windows
    /// starting at the same moment do not both restore it.
    pub fn start(dir: &Path) -> (Self, LastSession) {
        let _ = fs::create_dir_all(dir);
        let _lock = shared_file::FileLock::acquire(&dir.join("session"));
        let last = take_last_session(dir);
        // The counter keeps two started in the same millisecond apart (tests).
        static STARTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nth = STARTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!("{}-{}-{}", std::process::id(), now_ms(), nth);
        let alive = hold_alive(&dir.join(format!("{}.alive", id)));
        let mem = Self {
            dir: dir.to_path_buf(),
            id,
            _alive: alive,
            last_prune: now_ms(),
        };
        (mem, last)
    }

    fn file(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.id))
    }

    fn write(&self, w: &SavedWindow) {
        if let Ok(text) = serde_json::to_string(w) {
            let _ = shared_file::write_atomic(&self.file(), text.as_bytes());
        }
    }

    /// The tabs changed.
    pub fn save(&mut self, tabs: Vec<String>, active: usize) {
        self.write(&SavedWindow {
            tabs,
            active,
            updated: now_ms(),
            closed_at: None,
        });
        // Now and then: forget windows that were ended while others kept running.
        if now_ms() - self.last_prune > 60_000 {
            self.last_prune = now_ms();
            prune(&self.dir, &self.id, false);
        }
    }

    /// The window is closing normally.
    pub fn closing(&mut self, tabs: Vec<String>, active: usize) {
        let now = now_ms();
        self.write(&SavedWindow {
            tabs,
            active,
            updated: now,
            closed_at: Some(now),
        });
        prune(&self.dir, &self.id, true);
    }
}

/// Opens <id>.alive so nobody else can delete it while this process runs.
fn hold_alive(path: &Path) -> Option<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(path)
            .ok()
    }
    #[cfg(not(windows))]
    {
        OpenOptions::new().write(true).create(true).truncate(true).open(path).ok()
    }
}

/// True while the window that owns this id runs (its .alive file cannot be removed).
fn is_alive(dir: &Path, id: &str) -> bool {
    let alive = dir.join(format!("{}.alive", id));
    match fs::remove_file(&alive) {
        Ok(()) => false,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => alive.exists(),
    }
}

fn saved_ids(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.strip_suffix(".json").map(|s| s.to_string())
        })
        .filter(|id| !id.contains('.'))
        .collect()
}

fn read(dir: &Path, id: &str) -> Option<SavedWindow> {
    let raw = fs::read_to_string(dir.join(format!("{}.json", id))).ok()?;
    serde_json::from_str(&raw).ok()
}

fn remove(dir: &Path, id: &str) {
    let _ = fs::remove_file(dir.join(format!("{}.json", id)));
    let _ = fs::remove_file(dir.join(format!("{}.alive", id)));
}

/// Removes the files of windows that are gone and can no longer matter: ended ones (not at
/// the end of a session, since this window still runs) and, when `closing`, ones closed more
/// than a few seconds ago (this window closes later, so they were not closed last).
fn prune(dir: &Path, me: &str, closing: bool) {
    let now = now_ms();
    for id in saved_ids(dir) {
        if id == me || is_alive(dir, &id) {
            continue;
        }
        match read(dir, &id).and_then(|w| w.closed_at) {
            None => remove(dir, &id),
            Some(t) if closing && t < now - CLOSED_TOGETHER_MS => remove(dir, &id),
            _ => {}
        }
    }
}

/// Decides which windows of the last session come back, and clears that session.
fn take_last_session(dir: &Path) -> LastSession {
    let ids = saved_ids(dir);
    if ids.is_empty() {
        return LastSession::NothingSaved;
    }
    if ids.iter().any(|id| is_alive(dir, id)) {
        return LastSession::OthersRunning;
    }
    let saved: Vec<SavedWindow> = ids.iter().filter_map(|id| read(dir, id)).collect();
    for id in &ids {
        remove(dir, id);
    }
    LastSession::Windows(choose(saved))
}

/// The rule itself (see the top of this file).
pub fn choose(saved: Vec<SavedWindow>) -> Vec<SavedWindow> {
    let (mut ended, closed): (Vec<_>, Vec<_>) = saved.into_iter().partition(|w| w.closed_at.is_none());
    if !ended.is_empty() {
        ended.sort_by_key(|w| std::cmp::Reverse(w.updated));
        return ended;
    }
    let Some(last) = closed.iter().filter_map(|w| w.closed_at).max() else {
        return Vec::new();
    };
    let mut back: Vec<SavedWindow> = closed
        .into_iter()
        .filter(|w| w.closed_at.is_some_and(|t| t >= last - CLOSED_TOGETHER_MS))
        .collect();
    back.sort_by_key(|w| std::cmp::Reverse(w.closed_at));
    back
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hanap_windows_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn w(tab: &str, updated: i64, closed_at: Option<i64>) -> SavedWindow {
        SavedWindow { tabs: vec![tab.into()], active: 0, updated, closed_at }
    }

    #[test]
    fn closing_one_at_a_time_keeps_only_the_last() {
        let back = choose(vec![w("A", 1, Some(10_000)), w("B", 1, Some(60_000)), w("C", 1, Some(30_000))]);
        assert_eq!(back, vec![w("B", 1, Some(60_000))]);
        // Closed together (within a few seconds): all of them, last closed first.
        let back = choose(vec![w("A", 1, Some(60_000)), w("B", 1, Some(61_000)), w("C", 1, Some(20_000))]);
        let tabs: Vec<&str> = back.iter().map(|w| w.tabs[0].as_str()).collect();
        assert_eq!(tabs, vec!["B", "A"]);
    }

    #[test]
    fn ended_windows_all_come_back() {
        let back = choose(vec![w("A", 5, None), w("B", 9, None), w("C", 1, Some(70_000))]);
        let tabs: Vec<&str> = back.iter().map(|w| w.tabs[0].as_str()).collect();
        assert_eq!(tabs, vec!["B", "A"]);
    }

    #[test]
    fn windows_of_a_session_end_to_end() {
        let dir = temp_dir("session");
        // First start ever.
        let (mut a, last) = WindowMemory::start(&dir);
        assert_eq!(last, LastSession::NothingSaved);
        a.save(vec!["E:\\A".into()], 0);
        // A second window sees the first one running.
        let (mut b, last) = WindowMemory::start(&dir);
        assert_eq!(last, LastSession::OthersRunning);
        b.save(vec!["E:\\B".into(), "::thispc".into()], 1);
        let (mut c, _) = WindowMemory::start(&dir);
        c.save(vec!["E:\\C".into()], 0);
        // C is closed by hand while A and B keep running.
        c.closing(vec!["E:\\C".into()], 0);
        drop(c);
        // A and B are ended together (no closing time): both come back, C does not.
        drop(a);
        drop(b);
        let (d, last) = WindowMemory::start(&dir);
        let LastSession::Windows(back) = last else { panic!("expected windows") };
        let mut tabs: Vec<String> = back.iter().map(|w| w.tabs[0].clone()).collect();
        tabs.sort();
        assert_eq!(tabs, vec!["E:\\A".to_string(), "E:\\B".to_string()]);
        assert_eq!(back.iter().find(|w| w.tabs[0] == "E:\\B").unwrap().active, 1);
        // That session is used up: the next start (D closed) brings back only D.
        let mut d = d;
        d.save(vec!["E:\\D".into()], 0);
        d.closing(vec!["E:\\D".into()], 0);
        drop(d);
        let (_e, last) = WindowMemory::start(&dir);
        let LastSession::Windows(back) = last else { panic!("expected windows") };
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].tabs, vec!["E:\\D".to_string()]);
        drop(_e);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_one_by_one_on_disk() {
        let dir = temp_dir("onebyone");
        let (mut a, _) = WindowMemory::start(&dir);
        let (mut b, _) = WindowMemory::start(&dir);
        a.save(vec!["E:\\A".into()], 0);
        b.save(vec!["E:\\B".into()], 0);
        // A closed by hand long before B (its closing time is set back to look old).
        a.write(&SavedWindow { tabs: vec!["E:\\A".into()], active: 0, updated: 1, closed_at: Some(now_ms() - 60_000) });
        drop(a);
        b.closing(vec!["E:\\B".into()], 0);
        drop(b);
        let (_c, last) = WindowMemory::start(&dir);
        let LastSession::Windows(back) = last else { panic!("expected windows") };
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].tabs, vec!["E:\\B".to_string()]);
        drop(_c);
        let _ = fs::remove_dir_all(&dir);
    }
}
