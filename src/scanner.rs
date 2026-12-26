use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::UNIX_EPOCH;

use crossbeam_channel::Sender;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use walkdir::WalkDir;

use crate::db::Database;
use crate::drive_release::{self, HeldWatcher};
use crate::models::BgEvent;
use crate::util::{classify_extension, extract_drive_label};

pub fn scan_drive_in_background(
    db_path: PathBuf,
    root_path: String,
    ignored_names: Vec<String>,
    tx: Sender<BgEvent>,
) {
    thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Background);
        let root = PathBuf::from(&root_path);
        if !root.exists() {
            let _ = tx.send(BgEvent::StatusMessage(format!(
                "Drive or folder not found: {}",
                root_path
            )));
            return;
        }

        let mut db = match Database::open(&db_path) {
            Ok(d) => d,
            Err(e) => {
                let _ = tx.send(BgEvent::StatusMessage(e));
                return;
            }
        };

        let ignored_lower: HashSet<String> = ignored_names
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();

        let drive_code = extract_drive_label(&root);
        let scan_started_ts = chrono::Utc::now().timestamp();
        let mut batch = Vec::with_capacity(1000);
        let mut total_scanned: usize = 0;

        let walker = WalkDir::new(&root).into_iter().filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if is_db_or_data_path(entry.path(), &db_path) {
                return false;
            }
            if entry.file_type().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if ignored_lower.contains(&name.to_ascii_lowercase()) {
                        return false;
                    }
                }
            }
            true
        });

        for entry_res in walker {
            let entry = match entry_res {
                Ok(e) => e,
                Err(_) => continue, // Skip permission-denied system folders quietly
            };

            if entry.depth() == 0 {
                continue;
            }

            if let Some(row) = build_index_tuple(entry.path(), scan_started_ts) {
                batch.push(row);
                total_scanned += 1;

                if batch.len() >= 1000 {
                    if let Err(e) = db.upsert_file_batch(&batch) {
                        let _ = tx.send(BgEvent::StatusMessage(format!("Scan DB error: {}", e)));
                    }
                    batch.clear();
                    let _ = tx.send(BgEvent::ScanProgress {
                        drive: root_path.clone(),
                        scanned: total_scanned,
                    });
                }
            }
        }

        if !batch.is_empty() {
            if let Err(e) = db.upsert_file_batch(&batch) {
                let _ = tx.send(BgEvent::StatusMessage(format!("Scan DB error: {}", e)));
            }
            batch.clear();
        }

        let removed = db
            .prune_stale_for_drive(&root_path, &drive_code, scan_started_ts)
            .unwrap_or(0);
        let _ = db.checkpoint_truncate();

        let _ = tx.send(BgEvent::ScanFinished {
            drive: root_path,
            total_indexed: total_scanned,
            removed,
        });
    });
}

pub fn build_index_tuple(
    path: &Path,
    indexed_ts: i64,
) -> Option<(String, String, String, String, String, String, bool, i64, i64, i64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some(index_tuple_from_meta(path, &meta, indexed_ts))
}

pub fn index_tuple_from_meta(
    path: &Path,
    meta: &std::fs::Metadata,
    indexed_ts: i64,
) -> (String, String, String, String, String, String, bool, i64, i64, i64, i64) {
    let is_dir = meta.is_dir();
    let size_bytes = if is_dir { 0 } else { meta.len() as i64 };
    let modified_ts = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let created_ts = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let full_path = path.to_string_lossy().to_string();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| full_path.clone());
    let parent_dir = path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let drive = extract_drive_label(path);
    let ext = if is_dir {
        String::new()
    } else {
        path.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let category = classify_extension(&ext, is_dir).to_string();

    (
        full_path,
        name,
        parent_dir,
        drive,
        ext,
        category,
        is_dir,
        size_bytes,
        modified_ts,
        created_ts,
        indexed_ts,
    )
}

/// Starts a lightweight live filesystem watcher on active (non-archive) drives.
/// Returns the watcher handle so the caller can keep it alive.
pub fn start_live_watcher(
    db_path: PathBuf,
    watch_roots: Vec<String>,
    ignored_names: Vec<String>,
    tx: Sender<BgEvent>,
) -> Option<HeldWatcher> {
    if watch_roots.is_empty() {
        return None;
    }

    let (raw_tx, raw_rx) = crossbeam_channel::unbounded::<Event>();

    let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        if let Ok(event) = res {
            let _ = raw_tx.send(event);
        }
    })
    .ok()?;

    let mut watched = Vec::new();
    for root in &watch_roots {
        let p = Path::new(root);
        if !drive_release::is_paused(root) && p.exists() && watcher.watch(p, RecursiveMode::Recursive).is_ok() {
            watched.push(p.to_path_buf());
        }
    }

    if watched.is_empty() {
        return None;
    }

    let ignored_lower: HashSet<String> = ignored_names
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Background);
        let mut db = match Database::open(&db_path) {
            Ok(d) => d,
            Err(_) => return,
        };

        // [Claude] 1.0.14: tell the window at most every 2 s; programs writing files (builds,
        // downloads, browsers) send a stream of events.
        // [Antigravity] 1.0.32: ignore Hanap's own database/data folder so watching the drive
        // that holds hanap.db cannot trigger a self-indexing WAL loop, and checkpoint once quiet.
        const MIN_GAP: std::time::Duration = std::time::Duration::from_secs(2);
        const CHECKPOINT_IDLE: std::time::Duration = std::time::Duration::from_secs(5);
        let mut pending = false;
        let mut last_sent: Option<std::time::Instant> = None;
        let mut needs_checkpoint = false;
        let mut last_write: Option<std::time::Instant> = None;
        loop {
            let event = match raw_rx.recv_timeout(std::time::Duration::from_millis(500)) {
                Ok(ev) => Some(ev),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            };
            if pending && last_sent.map_or(true, |t| t.elapsed() >= MIN_GAP) {
                if tx.send(BgEvent::WatcherChanged).is_err() {
                    break;
                }
                pending = false;
                last_sent = Some(std::time::Instant::now());
            }
            if event.is_none()
                && needs_checkpoint
                && last_write.map_or(false, |t| t.elapsed() >= CHECKPOINT_IDLE)
            {
                let _ = db.checkpoint_truncate();
                needs_checkpoint = false;
            }
            let Some(event) = event else {
                continue;
            };
            let mut changed = false;
            let now = chrono::Utc::now().timestamp();

            for path in &event.paths {
                if is_db_or_data_path(path, &db_path) || is_path_ignored(path, &ignored_lower) {
                    continue;
                }

                match event.kind {
                    EventKind::Remove(_) => {
                        let p_str = path.to_string_lossy();
                        if db.delete_by_path(&p_str).is_ok() {
                            changed = true;
                        }
                    }
                    EventKind::Create(_) | EventKind::Modify(_) => {
                        if path.exists() {
                            if let Some(row) = build_index_tuple(path, now) {
                                if db.upsert_file_batch(&[row]).is_ok() {
                                    changed = true;
                                }
                            }
                        } else {
                            let p_str = path.to_string_lossy();
                            if db.delete_by_path(&p_str).is_ok() {
                                changed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }

            if changed {
                pending = true;
                needs_checkpoint = true;
                last_write = Some(std::time::Instant::now());
            }
        }
        let _ = db.checkpoint_truncate();
    });

    Some(drive_release::hold(watcher, watched))
}

pub fn is_path_ignored(path: &Path, ignored_lower: &HashSet<String>) -> bool {
    for comp in path.components() {
        let s = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if ignored_lower.contains(&s) {
            return true;
        }
    }
    false
}

fn normalize_path_key(path: &Path) -> String {
    let mut s = path.to_string_lossy().into_owned();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    if cfg!(windows) {
        s = s.replace('/', "\\").to_ascii_lowercase();
    }
    while s.len() > 1 && (s.ends_with('\\') || s.ends_with('/')) {
        // Keep drive root like "e:\" intact (len 3, second char ':').
        if cfg!(windows) && s.len() == 3 && s.as_bytes()[1] == b':' {
            break;
        }
        s.pop();
    }
    s
}

/// Returns true if `path` is Hanap's own SQLite database, one of its WAL/SHM/journal sidecar
/// files, or anywhere inside Hanap's data directory (`db_path.parent()`).
/// Prevents the live filesystem watcher from indexing `hanap.db-wal` in a self-writing loop.
pub fn is_db_or_data_path(path: &Path, db_path: &Path) -> bool {
    let p = normalize_path_key(path);
    let db = normalize_path_key(db_path);
    if p == db
        || p == format!("{}-wal", db)
        || p == format!("{}-shm", db)
        || p == format!("{}-journal", db)
    {
        return true;
    }
    if let Some(parent) = db_path.parent() {
        let dir = normalize_path_key(parent);
        let is_bare_root = dir.is_empty()
            || dir == "/"
            || dir == "\\"
            || (cfg!(windows) && dir.len() <= 3 && dir.as_bytes().get(1) == Some(&b':'));
        if !is_bare_root {
            let sep = if cfg!(windows) { '\\' } else { '/' };
            if p == dir
                || (p.starts_with(&dir) && p.as_bytes().get(dir.len()) == Some(&(sep as u8)))
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_hanap_db_wal_and_data_dir_without_false_prefix_matches() {
        let db = Path::new(r"E:\dev\hanap_data\hanap.db");
        assert!(is_db_or_data_path(Path::new(r"E:\dev\hanap_data\hanap.db"), db));
        assert!(is_db_or_data_path(Path::new(r"E:\dev\hanap_data\hanap.db-wal"), db));
        assert!(is_db_or_data_path(Path::new(r"E:\dev\hanap_data\hanap.db-shm"), db));
        assert!(is_db_or_data_path(Path::new(r"E:\dev\hanap_data\hanap.db-journal"), db));
        assert!(is_db_or_data_path(Path::new(r"e:\DEV\HANAP_DATA\HANAP.DB-WAL"), db));
        assert!(is_db_or_data_path(Path::new(r"\\?\E:\dev\hanap_data\hanap.db-wal"), db));
        assert!(is_db_or_data_path(Path::new(r"E:\dev\hanap_data\thumbs\abc.jpg"), db));
        assert!(is_db_or_data_path(Path::new(r"E:\dev\hanap_data"), db));

        // Sibling folder sharing the prefix must NOT be ignored.
        assert!(!is_db_or_data_path(
            Path::new(r"E:\dev\hanap_data_backup\notes.txt"),
            db
        ));
        assert!(!is_db_or_data_path(Path::new(r"E:\dev\Programs\hanap\Cargo.toml"), db));
    }

    #[test]
    fn root_db_still_ignores_sidecars_without_ignoring_whole_drive() {
        let db = Path::new(r"E:\hanap.db");
        assert!(is_db_or_data_path(Path::new(r"E:\hanap.db-wal"), db));
        assert!(!is_db_or_data_path(Path::new(r"E:\Videos\clip.mp4"), db));
    }
}
