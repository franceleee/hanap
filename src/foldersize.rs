//! Folder sizes for the Preview.
//!
//! Normal drives are counted from the disk. Archive drives are never read for this: the size
//! comes from the saved file list, and only a manual refresh looks at the drive, re-reading
//! just the folders whose modified date changed.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};

use crate::db::Database;
use crate::models::DriveConfig;
use crate::scanner::{index_tuple_from_meta, is_path_ignored};

/// A folder must stay selected this long before its disk is read.
const SETTLE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    /// Items that could not be read (the total is incomplete when above zero).
    pub skipped: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// Counted from the disk just now.
    Live(Totals),
    /// From the saved file list. checked_ts is 0 when no complete check is recorded.
    Saved { totals: Totals, checked_ts: i64 },
    /// The saved list has nothing for this folder (never scanned, or empty).
    NothingSaved,
    /// The folder is on the ignored list, so scans leave it out.
    Ignored,
    /// A link or junction; it is not followed.
    Link,
    Failed(String),
}

impl Report {
    pub fn totals(&self) -> Option<Totals> {
        match self {
            Report::Live(t) => Some(*t),
            Report::Saved { totals, .. } => Some(*totals),
            _ => None,
        }
    }
}

/// The most specific configured drive/folder containing `path` decides whether it is archive.
pub fn is_archive_path(drives: &[DriveConfig], path: &str) -> bool {
    let p = format!("{}\\", path.trim_end_matches(['\\', '/']).to_lowercase());
    drives
        .iter()
        .filter(|d| {
            let root = format!("{}\\", d.root_path.trim_end_matches(['\\', '/']).to_lowercase());
            p.starts_with(&root)
        })
        .max_by_key(|d| d.root_path.trim_end_matches(['\\', '/']).len())
        .map(|d| d.is_archive)
        .unwrap_or(false)
}

/// Counts a folder from the disk. Hidden files count; links and junctions are not followed.
/// Returns None when cancelled.
pub fn count_live(root: &Path, cancel: &AtomicBool, mut progress: impl FnMut(Totals)) -> Option<Report> {
    match fs::symlink_metadata(root) {
        Ok(m) if m.file_type().is_symlink() => return Some(Report::Link),
        Ok(_) => {}
        Err(e) => return Some(Report::Failed(format!("Could not read folder: {}", e))),
    }
    let mut totals = Totals::default();
    let mut stack = vec![root.to_path_buf()];
    let mut last_tick = Instant::now();
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if dir == root => return Some(Report::Failed(format!("Could not read folder: {}", e))),
            Err(_) => {
                totals.skipped += 1;
                continue;
            }
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(entry) = entry else {
                totals.skipped += 1;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                totals.skipped += 1;
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                totals.folders += 1;
                stack.push(entry.path());
            } else {
                match entry.metadata() {
                    Ok(m) => {
                        totals.files += 1;
                        totals.bytes += m.len();
                    }
                    Err(_) => totals.skipped += 1,
                }
            }
            if last_tick.elapsed() >= Duration::from_millis(150) {
                last_tick = Instant::now();
                progress(totals);
            }
        }
    }
    Some(Report::Live(totals))
}

/// Size from the saved file list. Does not touch the drive.
pub fn saved_report(db: &Database, path: &str, ignored: &HashSet<String>) -> Report {
    if is_path_ignored(Path::new(path), ignored) {
        return Report::Ignored;
    }
    match db.saved_folder_totals(path) {
        Ok((totals, _)) if totals.files == 0 && totals.folders == 0 => Report::NothingSaved,
        Ok((totals, checked_ts)) => Report::Saved { totals, checked_ts },
        Err(e) => Report::Failed(format!("Could not read the saved list: {}", e)),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refresh {
    pub checked: u64,
    pub reread: u64,
    pub skipped: u64,
    pub stopped: bool,
}

fn modified_secs(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Brings the saved list up to date for one folder. Each folder's modified date is compared with
/// the saved one and only changed (or never listed) folders are read. A file that changes size
/// without being added, removed or renamed can be missed; a full drive scan catches it.
/// A folder's date is saved only after it has been read, so stopping part way loses nothing.
pub fn refresh_saved(
    db: &mut Database,
    root: &str,
    ignored: &HashSet<String>,
    cancel: &AtomicBool,
) -> Result<Refresh, String> {
    let root_path = PathBuf::from(root);
    let root_meta = fs::metadata(&root_path)
        .map_err(|e| format!("Drive or folder not available, saved size kept: {}", e))?;
    if !db.has_folder_row(root)? {
        // Date 0 / checked 0 until it has really been read.
        let mut row = index_tuple_from_meta(&root_path, &root_meta, 0);
        row.8 = 0;
        db.upsert_file_batch(&[row])?;
    }

    let now = chrono::Utc::now().timestamp();
    let mut out = Refresh::default();
    let mut visited: Vec<String> = Vec::new();
    let mut stack = vec![root_path.clone()];

    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            out.stopped = true;
            break;
        }
        let meta = match fs::symlink_metadata(&dir) {
            Ok(m) => m,
            Err(_) => {
                out.skipped += 1;
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let dir_str = dir.to_string_lossy().to_string();
        let mtime = modified_secs(&meta);
        let known = db.saved_children(&dir_str)?;
        out.checked += 1;

        if !known.is_empty() && db.folder_mtime(&dir_str)? == Some(mtime) {
            stack.extend(known.iter().filter(|c| c.is_dir).map(|c| PathBuf::from(&c.path)));
            visited.push(dir_str);
            continue;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => {
                out.skipped += 1;
                continue;
            }
        };
        out.reread += 1;

        let mut unseen: HashMap<&str, &crate::db::SavedChild> =
            known.iter().map(|c| (c.path.as_str(), c)).collect();
        let mut batch = Vec::new();
        let mut complete = true;
        for entry in entries {
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let path = entry.path();
            // Comes from the folder listing itself, so no extra disk read per file.
            let Ok(m) = entry.metadata() else {
                complete = false;
                continue;
            };
            let is_link = m.file_type().is_symlink();
            let is_dir = m.is_dir() || (is_link && path.is_dir());
            if is_dir && is_path_ignored(&path, ignored) {
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            let old = unseen.remove(path_str.as_str());
            let mut row = index_tuple_from_meta(&path, &m, now);
            if is_dir {
                if old.map(|o| !o.is_dir).unwrap_or(true) {
                    row.4 = String::new();
                    row.5 = "folder".to_string();
                    row.6 = true;
                    row.7 = 0;
                    row.8 = 0; // not listed yet
                    batch.push(row);
                }
                if !is_link {
                    stack.push(path);
                }
            } else if old
                .map(|o| o.is_dir || o.size_bytes != row.7 || o.modified_ts != row.8)
                .unwrap_or(true)
            {
                batch.push(row);
            }
        }

        if complete {
            // Gone from the disk (or replaced): drop from the saved list only.
            for gone in unseen.keys() {
                db.delete_saved_tree(gone)?;
            }
        }
        db.upsert_file_batch(&batch)?;
        if complete {
            db.set_folder_mtime(&dir_str, mtime)?;
            visited.push(dir_str);
        } else {
            out.skipped += 1;
        }
    }

    if !out.stopped && out.skipped == 0 {
        db.mark_folders_checked(&visited, now)?;
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Live,
    Saved,
    Refresh,
}

enum Msg {
    Progress(String, Totals),
    Done(String, Report),
    Note(String),
    Finished,
}

struct Job {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Msg>,
    mode: Mode,
}

/// One folder selected in the Preview.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub path: String,
    pub archive: bool,
}

/// State behind the Preview's size lines. Only the current selection is ever worked on.
#[derive(Default)]
pub struct FolderSizes {
    selection: Vec<Wanted>,
    selected_at: Option<Instant>,
    results: HashMap<Wanted, Report>,
    partial: HashMap<String, Totals>,
    refresh_queue: Vec<Wanted>,
    /// The user asked for a recount, so skip the settle delay.
    recount_now: bool,
    job: Option<Job>,
    shown_this_frame: bool,
}

impl FolderSizes {
    pub fn report(&self, wanted: &Wanted) -> Option<&Report> {
        self.results.get(wanted)
    }

    /// Cached total bytes for a folder path (if already counted or loaded from the index).
    pub fn cached_bytes(&self, path: &str) -> Option<u64> {
        self.results
            .iter()
            .find(|(w, _)| w.path.eq_ignore_ascii_case(path))
            .and_then(|(_, r)| r.totals().map(|t| t.bytes))
    }

    pub fn partial(&self, wanted: &Wanted) -> Option<Totals> {
        self.partial.get(&wanted.path).copied()
    }

    /// True while an archive folder is being checked against the drive.
    pub fn is_refreshing(&self) -> bool {
        !self.refresh_queue.is_empty()
            || self.job.as_ref().map(|j| j.mode == Mode::Refresh).unwrap_or(false)
    }

    /// Cancels the running job. Returns a message when that stopped a manual check.
    fn stop(&mut self) -> Option<String> {
        let refreshing = self.is_refreshing();
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.partial.clear();
        self.refresh_queue.clear();
        refreshing.then(|| "Folder check stopped. What was already checked is kept.".to_string())
    }

    /// Forget every result (after F5, file operations and drive scans).
    /// A manual check already running is left to finish and report.
    pub fn invalidate(&mut self) {
        if !self.is_refreshing() {
            let _ = self.stop();
        }
        self.results.clear();
    }

    /// The Refresh button: recount normal folders, check archive folders for changes.
    pub fn refresh_selection(&mut self) {
        let _ = self.stop();
        for w in &self.selection {
            if w.archive {
                self.refresh_queue.push(w.clone());
            } else {
                self.results.remove(w);
                self.recount_now = true;
            }
        }
    }

    /// Call from the Preview with the folders now selected. Returns a status line message.
    pub fn update(&mut self, wanted: Vec<Wanted>, db_path: &Path, ignored: &[String]) -> Option<String> {
        self.shown_this_frame = true;
        let mut note = None;
        if wanted != self.selection {
            note = self.stop();
            self.selection = wanted;
            self.selected_at = Some(Instant::now());
            self.recount_now = false;
        }

        let mut finished = false;
        if let Some(job) = &self.job {
            let mode = job.mode;
            loop {
                match job.rx.try_recv() {
                    Ok(Msg::Progress(path, t)) => {
                        self.partial.insert(path, t);
                    }
                    Ok(Msg::Done(path, report)) => {
                        self.partial.remove(&path);
                        let archive = mode != Mode::Live;
                        self.results.insert(Wanted { path, archive }, report);
                    }
                    Ok(Msg::Note(text)) => note = Some(text),
                    Ok(Msg::Finished) => finished = true,
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        if !finished {
                            note = Some("Folder size job ended unexpectedly. Press F5 to retry.".to_string());
                        }
                        finished = true;
                        break;
                    }
                }
            }
        }
        if finished {
            if self.job.take().map(|j| j.mode == Mode::Refresh).unwrap_or(false) {
                // Parent and child folders may have changed too; they are cheap to look up again.
                let selection = &self.selection;
                self.results.retain(|w, _| !w.archive || selection.contains(w));
            }
        }

        if self.job.is_none() {
            let missing = |archive: bool| -> Vec<String> {
                self.selection
                    .iter()
                    .filter(|w| w.archive == archive && !self.results.contains_key(*w))
                    .map(|w| w.path.clone())
                    .collect()
            };
            let saved = missing(true);
            let live = missing(false);
            let settled = self.recount_now
                || self.selected_at.map(|t| t.elapsed() >= SETTLE).unwrap_or(false);
            if !self.refresh_queue.is_empty() {
                let paths = self.refresh_queue.drain(..).map(|w| w.path).collect();
                self.start(Mode::Refresh, paths, db_path, ignored);
            } else if !saved.is_empty() {
                self.start(Mode::Saved, saved, db_path, ignored);
            } else if !live.is_empty() && settled {
                self.recount_now = false;
                self.start(Mode::Live, live, db_path, ignored);
            }
        }
        note
    }

    /// True while something is running or about to, so the window should keep repainting.
    pub fn needs_repaint(&self) -> bool {
        self.job.is_some()
            || !self.refresh_queue.is_empty()
            || self.selection.iter().any(|w| !self.results.contains_key(w))
    }

    /// Call once per frame after the UI. Work stops when the Preview is no longer on screen.
    pub fn end_frame(&mut self) -> Option<String> {
        if std::mem::take(&mut self.shown_this_frame) {
            return None;
        }
        self.selection.clear();
        self.stop()
    }

    fn start(&mut self, mode: Mode, paths: Vec<String>, db_path: &Path, ignored: &[String]) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = crossbeam_channel::unbounded();
        let db_path = db_path.to_path_buf();
        let ignored: HashSet<String> = ignored.iter().map(|s| s.to_ascii_lowercase()).collect();
        let flag = cancel.clone();
        thread::spawn(move || {
            crate::util::lower_this_thread(crate::util::WorkPriority::Background);
            run_job(mode, paths, &db_path, &ignored, &flag, &tx)
        });
        self.job = Some(Job { cancel, rx, mode });
    }
}

/// Sends fail only after the job was cancelled and nobody is listening, so they are ignored.
fn run_job(
    mode: Mode,
    paths: Vec<String>,
    db_path: &Path,
    ignored: &HashSet<String>,
    cancel: &AtomicBool,
    tx: &Sender<Msg>,
) {
    let mut db = match mode {
        Mode::Live => None,
        Mode::Saved | Mode::Refresh => match Database::open(db_path) {
            Ok(d) => Some(d),
            Err(e) => {
                for path in paths {
                    let _ = tx.send(Msg::Done(path, Report::Failed(e.clone())));
                }
                let _ = tx.send(Msg::Note(e));
                let _ = tx.send(Msg::Finished);
                return;
            }
        },
    };

    let mut sum = Refresh::default();
    let mut errors: Vec<String> = Vec::new();
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let report = match db.as_mut() {
            None => {
                let progress = |t| {
                    let _ = tx.send(Msg::Progress(path.clone(), t));
                };
                match count_live(Path::new(&path), cancel, progress) {
                    Some(r) => r,
                    None => return,
                }
            }
            Some(db) => {
                if mode == Mode::Refresh && !is_path_ignored(Path::new(&path), ignored) {
                    match refresh_saved(db, &path, ignored, cancel) {
                        Ok(r) => {
                            sum.checked += r.checked;
                            sum.reread += r.reread;
                            sum.skipped += r.skipped;
                        }
                        Err(e) => errors.push(e),
                    }
                }
                saved_report(db, &path, ignored)
            }
        };
        let _ = tx.send(Msg::Done(path, report));
    }

    if mode == Mode::Refresh {
        let mut text = format!(
            "Folder check done: {} folder(s) checked, {} re-read.",
            sum.checked, sum.reread
        );
        if sum.skipped > 0 {
            text.push_str(&format!(" {} could not be read.", sum.skipped));
        }
        if let Some(e) = errors.first() {
            text = e.clone();
        }
        let _ = tx.send(Msg::Note(text));
    }
    let _ = tx.send(Msg::Finished);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::build_index_tuple;

    fn scratch(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn index_tree(db: &mut Database, root: &Path) {
        for e in walkdir::WalkDir::new(root) {
            let row = build_index_tuple(e.unwrap().path(), 100).unwrap();
            db.upsert_file_batch(&[row]).unwrap();
        }
    }

    #[test]
    fn live_count_includes_nested_files() {
        let root = scratch("live");
        fs::create_dir_all(root.join("a").join("b")).unwrap();
        fs::write(root.join("one.bin"), [0u8; 10]).unwrap();
        fs::write(root.join("a").join("b").join("two.bin"), [0u8; 32]).unwrap();
        let report = count_live(&root, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(report, Report::Live(Totals { bytes: 42, files: 2, folders: 2, skipped: 0 }));
        assert!(count_live(&root, &AtomicBool::new(true), |_| {}).is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn saved_size_and_refresh_follow_changes() {
        let base = scratch("saved");
        let root = base.join("tree");
        fs::create_dir_all(root.join("keep")).unwrap();
        fs::create_dir_all(root.join("gone")).unwrap();
        fs::write(root.join("keep").join("k.bin"), [0u8; 5]).unwrap();
        fs::write(root.join("gone").join("g.bin"), [0u8; 7]).unwrap();
        let mut db = Database::open(&base.join("test.db")).unwrap();
        index_tree(&mut db, &root);
        let r = root.to_string_lossy().to_string();
        let none = HashSet::new();
        let go = AtomicBool::new(false);
        let bytes = |db: &Database| saved_report(db, &r, &none).totals().unwrap().bytes;
        assert_eq!(bytes(&db), 12);

        // Nothing changed: every folder is checked, none is read.
        let same = refresh_saved(&mut db, &r, &none, &go).unwrap();
        assert_eq!((same.checked, same.reread, same.skipped), (3, 0, 0));

        // Folder dates are stored in whole seconds.
        thread::sleep(Duration::from_millis(1100));
        fs::remove_dir_all(root.join("gone")).unwrap();
        fs::create_dir_all(root.join("new").join("deep")).unwrap();
        fs::write(root.join("new").join("deep").join("n.bin"), [0u8; 100]).unwrap();
        assert_eq!(bytes(&db), 12, "saved size must not read the disk");

        let changed = refresh_saved(&mut db, &r, &none, &go).unwrap();
        assert_eq!(changed.reread, 3, "root, new and deep only");
        assert_eq!(bytes(&db), 105);

        // Removing just a folder's own row (as a move inside Hanap does) must not leave its files counted.
        db.delete_by_path(&root.join("keep").to_string_lossy()).unwrap();
        assert_eq!(bytes(&db), 100);

        // Drive not available: error, and the saved list is left alone.
        fs::remove_dir_all(&root).unwrap();
        assert!(refresh_saved(&mut db, &r, &none, &go).is_err());
        assert_eq!(bytes(&db), 100);
        drop(db);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn most_specific_drive_decides_archive() {
        let drive = |root: &str, is_archive| DriveConfig {
            root_path: root.to_string(),
            label: String::new(),
            is_archive,
            watch_enabled: false,
        };
        let drives = [drive(r"B:\", true), drive(r"E:\", false), drive(r"E:\Old", true)];
        assert!(is_archive_path(&drives, r"b:\movies"));
        assert!(!is_archive_path(&drives, r"E:\Older"));
        assert!(is_archive_path(&drives, r"E:\Old\x"));
    }
}
