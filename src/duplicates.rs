use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::Sender;

use crate::db::Database;
use crate::models::{BgEvent, DuplicateGroup};

const PARTIAL_CHUNK: usize = 64 * 1024; // 64 KB start + 64 KB end

/// 3-stage exact duplicate finder:
///   1. SQLite groups files with the exact same byte size (instant).
///   2. Fast 64 KB start+end fingerprint eliminates almost all non-duplicates.
///   3. Streaming full BLAKE3 hash confirms 100% exact duplicates (1 MB RAM buffer).
pub fn run_duplicate_scan_in_background(
    db_path: PathBuf,
    min_kb: u64,
    excluded: Vec<String>,
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    tx: Sender<BgEvent>,
) {
    thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Background);
        let db = match Database::open(&db_path) {
            Ok(d) => d,
            Err(e) => {
                let _ = tx.send(BgEvent::DuplicateFailed(format!(
                    "Duplicate scan could not open the database: {}",
                    e
                )));
                return;
            }
        };

        let min_bytes = (min_kb * 1024) as i64;
        let candidates = match db.get_size_collision_candidates(min_bytes) {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(BgEvent::DuplicateFailed(format!(
                    "Duplicate query failed: {}",
                    e
                )));
                return;
            }
        };

        // Excluded files are dropped before any reading, and so are sizes left with one file.
        let mut candidates = candidates;
        candidates.retain(|c| !is_excluded(&c.1, &excluded));
        let mut per_size: HashMap<i64, usize> = HashMap::new();
        for c in &candidates {
            *per_size.entry(c.2).or_default() += 1;
        }
        candidates.retain(|c| per_size[&c.2] > 1);

        let total = candidates.len();
        let _ = tx.send(BgEvent::DuplicateProgress {
            stage: "Stage 1/2: Fast edge check".to_string(),
            done: 0,
            total,
        });

        // Stage 2: Partial hash (first 64 KB + last 64 KB)
        let mut by_size_and_partial: HashMap<(i64, String), Vec<(i64, String, Option<String>)>> =
            HashMap::new();

        let mut stopped = false;
        for (idx, (id, path, size_bytes, existing_partial, existing_full)) in
            candidates.into_iter().enumerate()
        {
            if wait_if_paused(&pause, &cancel) {
                stopped = true;
                break;
            }
            let partial = if let Some(p) = existing_partial {
                Some(p)
            } else {
                match compute_partial_hash(Path::new(&path), size_bytes as u64) {
                    Ok(h) => {
                        let _ = db.save_partial_hash(id, &h);
                        Some(h)
                    }
                    Err(_) => None, // File may be offline (e.g. unplugged B:\) or unreadable
                }
            };

            if let Some(p_hash) = partial {
                by_size_and_partial
                    .entry((size_bytes, p_hash))
                    .or_default()
                    .push((id, path, existing_full));
            }

            if idx % 25 == 0 {
                let _ = tx.send(BgEvent::DuplicateProgress {
                    stage: "Stage 1/2: Fast edge check".to_string(),
                    done: idx + 1,
                    total,
                });
            }
        }

        // Stage 3: Full BLAKE3 hash only for groups that collide on BOTH size & partial hash
        // (skipped when stopped: no new full hashes, only what earlier work already confirmed)
        if stopped {
            by_size_and_partial.clear();
        }
        let full_targets: Vec<(i64, String)> = by_size_and_partial
            .into_values()
            .filter(|group| group.len() > 1)
            .flatten()
            .filter_map(|(id, path, existing_full)| {
                if existing_full.is_none() {
                    Some((id, path))
                } else {
                    None
                }
            })
            .collect();

        let full_total = full_targets.len();
        for (idx, (id, path)) in full_targets.into_iter().enumerate() {
            if wait_if_paused(&pause, &cancel) {
                stopped = true;
                break;
            }
            let _ = tx.send(BgEvent::DuplicateProgress {
                stage: "Stage 2/2: Confirming exact matches".to_string(),
                done: idx + 1,
                total: full_total,
            });

            // A hash interrupted by Stop returns Err and is never saved, so no half-done hash lands in the DB.
            if let Ok(full_hash) = compute_full_hash(Path::new(&path), &pause, &cancel) {
                let _ = db.save_full_hash(id, &full_hash);
            }
        }

        // Load confirmed duplicate groups from SQLite
        match load_duplicate_groups(&db, min_bytes, &excluded) {
            Ok(groups) => {
                let _ = tx.send(BgEvent::DuplicateFinished { groups, stopped });
            }
            Err(e) => {
                // Keep the groups already on screen rather than silently showing an empty list.
                let _ = tx.send(BgEvent::DuplicateFailed(format!(
                    "Duplicate scan could not load results: {}",
                    e
                )));
            }
        }
    });
}

/// Blocks while the scan is paused. Returns true when the user pressed Stop.
fn wait_if_paused(pause: &AtomicBool, cancel: &AtomicBool) -> bool {
    while pause.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(150));
    }
    cancel.load(Ordering::Relaxed)
}

/// True when `path` is one of the excluded folders or inside one (ignoring letter case).
pub fn is_excluded(path: &str, excluded: &[String]) -> bool {
    let path = path.to_lowercase();
    excluded.iter().any(|folder| {
        let folder = folder.trim_end_matches(['\\', '/']).to_lowercase();
        !folder.is_empty()
            && path
                .strip_prefix(&folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
    })
}

pub fn load_duplicate_groups(
    db: &Database,
    min_bytes: i64,
    excluded: &[String],
) -> Result<Vec<DuplicateGroup>, String> {
    let rows = db.load_confirmed_duplicates(min_bytes)?;
    let mut groups: Vec<DuplicateGroup> = Vec::new();
    let mut index_by_hash: HashMap<String, usize> = HashMap::new();

    for (hash, rec) in rows {
        if is_excluded(&rec.path, excluded) {
            continue;
        }
        if let Some(&idx) = index_by_hash.get(&hash) {
            groups[idx].files.push(rec);
        } else {
            let size_bytes = rec.size_bytes;
            let idx = groups.len();
            index_by_hash.insert(hash.clone(), idx);
            groups.push(DuplicateGroup {
                hash,
                size_bytes,
                files: vec![rec],
            });
        }
    }

    groups.retain(|g| g.files.len() > 1);
    groups.sort_by(|a, b| b.wasted_bytes().cmp(&a.wasted_bytes()));
    Ok(groups)
}

fn compute_partial_hash(path: &Path, size: u64) -> Result<String, std::io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; PARTIAL_CHUNK];

    let n = file.read(&mut buf)?;
    hasher.update(&buf[..n]);

    if size > PARTIAL_CHUNK as u64 {
        let seek_pos = size.saturating_sub(PARTIAL_CHUNK as u64);
        file.seek(SeekFrom::Start(seek_pos))?;
        let n2 = file.read(&mut buf)?;
        hasher.update(&buf[..n2]);
    }

    Ok(hasher.finalize().to_hex().to_string())
}

fn compute_full_hash(
    path: &Path,
    pause: &AtomicBool,
    cancel: &AtomicBool,
) -> Result<String, std::io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024]; // 1 MB streaming buffer (very low RAM)

    loop {
        // Pause/Stop also work inside one big file, not only between files.
        if wait_if_paused(pause, cancel) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "Duplicate scan stopped",
            ));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excluded_folders_cover_their_contents_only() {
        let ex = vec![r"E:\Keep".to_string(), r"B:\".to_string()];
        assert!(is_excluded(r"e:\keep\a\b.mp4", &ex));
        assert!(is_excluded(r"E:\Keep", &ex));
        assert!(is_excluded(r"B:\anything.bin", &ex));
        assert!(!is_excluded(r"E:\Keeper\a.mp4", &ex));
        assert!(!is_excluded(r"E:\a.mp4", &ex));
        assert!(!is_excluded(r"E:\a.mp4", &[String::new()]));
    }
}
