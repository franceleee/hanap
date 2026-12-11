//! [Claude] 1.0.7: Live disk search (folders not in the index). Moved out of app.rs unchanged.

use super::*;

pub(super) fn launch_live_disk_search(
    tab_id: usize,
    generation: u64,
    root_dir: String,
    query: SearchQuery,
    show_hidden: bool,
    ignored_names: Vec<String>,
    tx: Sender<BgEvent>,
) {
    std::thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Low);
        let ignored_lower: HashSet<String> = ignored_names
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        let tokens = tokenize_search_text(&query.text);
        let now_ts = chrono::Utc::now().timestamp();
        let cat_filter = query.category.as_db_str();
        let mut results = Vec::new();

        let walker = WalkDir::new(&root_dir).into_iter().filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_type().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if ignored_lower.contains(&name.to_ascii_lowercase()) {
                        return false;
                    }
                }
            }
            if !show_hidden && is_hidden_or_system(entry.path()) {
                return false;
            }
            true
        });

        for entry_res in walker {
            let Ok(entry) = entry_res else {
                continue;
            };
            if entry.depth() == 0 {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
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

            let full_path = normalize_windows_path(&path.to_string_lossy());
            let name = entry.file_name().to_string_lossy().to_string();
            let parent_dir = path
                .parent()
                .map(|p| normalize_windows_path(&p.to_string_lossy()))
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

            if let Some(cf) = cat_filter {
                if category != cf {
                    continue;
                }
            }

            if !matches_live_tokens(
                &name,
                &parent_dir,
                &ext,
                &category,
                is_dir,
                size_bytes,
                modified_ts,
                &tokens,
                now_ts,
            ) {
                continue;
            }

            results.push(FileRecord {
                id: -((results.len() as i64) + 1),
                path: full_path,
                name,
                parent_dir,
                drive,
                ext,
                category,
                is_dir,
                size_bytes,
                modified_ts,
                created_ts,
                duration_sec: None,
                width: None,
                height: None,
                codec: None,
                fps: None,
                bitrate_kbps: None,
                thumb_path: None,
                probe_status: None,
            });

            if results.len() >= query.limit {
                break;
            }
        }

        let _ = tx.send(BgEvent::LiveSearchResults {
            tab_id,
            generation,
            records: results,
        });
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn matches_live_tokens(
    name: &str,
    parent_dir: &str,
    ext: &str,
    category: &str,
    is_dir: bool,
    size_bytes: i64,
    modified_ts: i64,
    tokens: &[String],
    now_ts: i64,
) -> bool {
    let name_l = name.to_ascii_lowercase();
    let parent_l = parent_dir.to_ascii_lowercase();

    for token in tokens {
        let lower = token.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("ext:").or_else(|| lower.strip_prefix("*.")) {
            let wanted = rest.trim_start_matches('.');
            if !wanted.is_empty() && !ext.eq_ignore_ascii_case(wanted) {
                return false;
            }
            continue;
        }
        if let Some(rest) = lower.strip_prefix("kind:") {
            if let Some(cat) = map_kind_filter(rest) {
                if category != cat {
                    return false;
                }
                continue;
            }
        }
        if let Some(rest) = lower.strip_prefix("size:") {
            if let Some((op, low, high)) = parse_size_condition(rest) {
                if is_dir {
                    return false;
                }
                let ok = match (op, high) {
                    ("range", Some(hi)) => size_bytes >= low && size_bytes <= hi,
                    (">=", _) => size_bytes >= low,
                    ("<=", _) => size_bytes <= low,
                    (">", _) => size_bytes > low,
                    ("<", _) => size_bytes < low,
                    ("=", _) => size_bytes == low,
                    _ => true,
                };
                if !ok {
                    return false;
                }
                continue;
            }
        }
        if let Some(rest) = lower.strip_prefix("date:") {
            if let Some((start_ts, end_opt)) = parse_date_range(rest, now_ts) {
                if modified_ts < start_ts {
                    return false;
                }
                if let Some(end_ts) = end_opt {
                    if modified_ts >= end_ts {
                        return false;
                    }
                }
                continue;
            }
        }
        if let Some(neg) = lower.strip_prefix('-') {
            if !neg.is_empty() && (name_l.contains(neg) || parent_l.contains(neg)) {
                return false;
            }
            continue;
        }
        if !name_l.contains(&lower) && !parent_l.contains(&lower) {
            return false;
        }
    }
    true
}
