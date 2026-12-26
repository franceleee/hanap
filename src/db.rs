use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use crate::foldersize::Totals;
use crate::models::{
    ColumnId, DriveConfig, DriveStats, FileRecord, SearchQuery, SortOrder, SqlQueryResult,
};

const SCHEMA_SQL: &str = include_str!("../sql/01_schema.sql");

/// Hard upper bound for SQLite's WAL file size after checkpoints (64 MB).
/// Without an explicit limit, SQLite defaults `journal_size_limit` to -1 (unlimited).
pub const WAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;

pub struct Database {
    conn: Connection,
}

/// One saved entry directly inside a folder.
pub struct SavedChild {
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: i64,
    pub modified_ts: i64,
}

fn parent_string(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(db_path).map_err(|e| format!("SQLite open error: {}", e))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        // [Claude] 1.0.14: write-ahead log, so the window can read the index while a scan or
        // the drive watcher writes to it (before, a reader waited for the writer to finish).
        // [Antigravity] 1.0.32: cap WAL size (64 MB) and auto-checkpoint interval so the WAL
        // cannot remain multi-GB on disk after write bursts.
        let _ = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0));
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        let _ = conn.pragma_update(None, "wal_autocheckpoint", 1000i64);
        let _ = conn.pragma_update(None, "journal_size_limit", WAL_SIZE_LIMIT_BYTES);
        conn.execute_batch(SCHEMA_SQL)
            .map_err(|e| format!("SQLite schema error: {}", e))?;
        // Auto-migrate existing databases safely (ignores error if column already exists)
        let _ = conn.execute(
            "ALTER TABLE files ADD COLUMN created_ts INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute("ALTER TABLE videos ADD COLUMN fps REAL", []);
        let _ = conn.execute("ALTER TABLE videos ADD COLUMN bitrate_kbps INTEGER", []);
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_files_parent_dir ON files(parent_dir COLLATE NOCASE)",
            [],
        );
        Ok(Self { conn })
    }

    /// Checkpoints WAL frames back into the main database file and truncates the `-wal` file
    /// when no reader holds older snapshots. Safe to call while other connections are open.
    pub fn checkpoint_truncate(&self) -> Result<(i64, i64, i64), String> {
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|e| format!("WAL checkpoint error: {}", e))
    }

    pub fn sync_drive_configs(&self, drives: &[DriveConfig]) -> Result<(), String> {
        for d in drives {
            self.conn
                .execute(
                    "INSERT INTO drives (root_path, label, is_archive, watch_enabled)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(root_path) DO UPDATE SET
                        label = excluded.label,
                        is_archive = excluded.is_archive,
                        watch_enabled = excluded.watch_enabled",
                    params![
                        d.root_path,
                        d.label,
                        if d.is_archive { 1 } else { 0 },
                        if d.watch_enabled { 1 } else { 0 }
                    ],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn get_drive_stats(&self) -> Result<Vec<DriveStats>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT d.root_path, d.label, d.is_archive, d.watch_enabled, d.last_scan_ts,
                        COUNT(f.id) AS cnt,
                        COALESCE(SUM(CASE WHEN f.is_dir = 0 THEN f.size_bytes ELSE 0 END), 0) AS total_bytes
                 FROM drives d
                 LEFT JOIN files f ON f.drive = UPPER(SUBSTR(d.root_path, 1, 2))
                                   OR (SUBSTR(d.root_path, 1, 1) = '/' AND f.drive = '/')
                 GROUP BY d.id
                 ORDER BY d.is_archive ASC, d.root_path ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map([], |row| {
                Ok(DriveStats {
                    root_path: row.get(0)?,
                    label: row.get(1)?,
                    is_archive: row.get::<_, i64>(2)? != 0,
                    watch_enabled: row.get::<_, i64>(3)? != 0,
                    last_scan_ts: row.get(4)?,
                    file_count: row.get(5)?,
                    total_bytes: row.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn total_counts(&self) -> (i64, i64, i64) {
        let total_files: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))
            .unwrap_or(0);
        let total_videos: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM files WHERE category = 'video'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let pending_videos: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM videos WHERE probe_status = 'pending'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        (total_files, total_videos, pending_videos)
    }

    pub fn upsert_file_batch(
        &mut self,
        batch: &[(String, String, String, String, String, String, bool, i64, i64, i64, i64)],
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt_file = tx
                .prepare_cached(
                    "INSERT INTO files (
                        path, name, parent_dir, drive, ext, category,
                        is_dir, size_bytes, modified_ts, created_ts, indexed_ts
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                     ON CONFLICT(path) DO UPDATE SET
                        name = excluded.name,
                        parent_dir = excluded.parent_dir,
                        drive = excluded.drive,
                        ext = excluded.ext,
                        category = excluded.category,
                        is_dir = excluded.is_dir,
                        size_bytes = excluded.size_bytes,
                        modified_ts = excluded.modified_ts,
                        created_ts = excluded.created_ts,
                        indexed_ts = excluded.indexed_ts,
                        partial_hash = CASE
                            WHEN files.size_bytes != excluded.size_bytes
                              OR files.modified_ts != excluded.modified_ts
                            THEN NULL ELSE files.partial_hash END,
                        full_hash = CASE
                            WHEN files.size_bytes != excluded.size_bytes
                              OR files.modified_ts != excluded.modified_ts
                            THEN NULL ELSE files.full_hash END",
                )
                .map_err(|e| e.to_string())?;

            let mut stmt_video = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO videos (file_id, probe_status)
                     SELECT id, 'pending' FROM files WHERE path = ?1",
                )
                .map_err(|e| e.to_string())?;

            for item in batch {
                stmt_file
                    .execute(params![
                        item.0,
                        item.1,
                        item.2,
                        item.3,
                        item.4,
                        item.5,
                        if item.6 { 1 } else { 0 },
                        item.7,
                        item.8,
                        item.9,
                        item.10
                    ])
                    .map_err(|e| e.to_string())?;

                if item.5 == "video" {
                    stmt_video.execute(params![item.0]).map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn prune_stale_for_drive(
        &self,
        drive_root: &str,
        drive_code: &str,
        scan_started_ts: i64,
    ) -> Result<usize, String> {
        let removed = self
            .conn
            .execute(
                "DELETE FROM files WHERE drive = ?1 AND indexed_ts < ?2",
                params![drive_code, scan_started_ts],
            )
            .map_err(|e| e.to_string())?;

        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM files WHERE drive = ?1",
                params![drive_code],
                |r| r.get(0),
            )
            .unwrap_or(0);

        let now = chrono::Utc::now().timestamp();
        let _ = self.conn.execute(
            "UPDATE drives SET last_scan_ts = ?1, file_count = ?2 WHERE root_path = ?3",
            params![now, count, drive_root],
        );

        Ok(removed)
    }

    pub fn delete_by_path(&self, path: &str) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM files WHERE path = ?1", params![path])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Adds up the saved list by walking folder -> children, so entries left behind under a
    /// removed folder are not counted. Also returns when the folder was last checked.
    pub fn saved_folder_totals(&self, folder: &str) -> Result<(Totals, i64), String> {
        let totals = self
            .conn
            .query_row(
                "WITH RECURSIVE t(path, is_dir, size_bytes) AS (
                     SELECT path, is_dir, size_bytes FROM files WHERE parent_dir = ?1 COLLATE NOCASE
                     UNION ALL
                     SELECT f.path, f.is_dir, f.size_bytes
                     FROM t CROSS JOIN files f ON f.parent_dir = t.path COLLATE NOCASE
                     WHERE t.is_dir = 1
                 )
                 SELECT COALESCE(SUM(CASE WHEN is_dir = 0 THEN size_bytes ELSE 0 END), 0),
                        COALESCE(SUM(is_dir = 0), 0),
                        COALESCE(SUM(is_dir = 1), 0)
                 FROM t",
                params![folder],
                |r| {
                    Ok(Totals {
                        bytes: r.get::<_, i64>(0)?.max(0) as u64,
                        files: r.get::<_, i64>(1)? as u64,
                        folders: r.get::<_, i64>(2)? as u64,
                        skipped: 0,
                    })
                },
            )
            .map_err(|e| e.to_string())?;
        let checked = self.folder_column(folder, "indexed_ts")?.unwrap_or(0);
        Ok((totals, checked))
    }

    /// `column` is always one of this file's own literals.
    fn folder_column(&self, folder: &str, column: &str) -> Result<Option<i64>, String> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {} FROM files
                     WHERE parent_dir = ?1 COLLATE NOCASE AND path = ?2 COLLATE NOCASE LIMIT 1",
                    column
                ),
                params![parent_string(folder), folder],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn has_folder_row(&self, folder: &str) -> Result<bool, String> {
        Ok(self.folder_column(folder, "id")?.is_some())
    }

    pub fn folder_mtime(&self, folder: &str) -> Result<Option<i64>, String> {
        self.folder_column(folder, "modified_ts")
    }

    pub fn set_folder_mtime(&self, folder: &str, modified_ts: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE files SET modified_ts = ?3
                 WHERE parent_dir = ?1 COLLATE NOCASE AND path = ?2 COLLATE NOCASE",
                params![parent_string(folder), folder, modified_ts],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn mark_folders_checked(&mut self, folders: &[String], ts: i64) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        for folder in folders {
            tx.execute(
                "UPDATE files SET indexed_ts = ?3
                 WHERE parent_dir = ?1 COLLATE NOCASE AND path = ?2 COLLATE NOCASE",
                params![parent_string(folder), folder, ts],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn saved_children(&self, folder: &str) -> Result<Vec<SavedChild>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT path, is_dir, size_bytes, modified_ts FROM files
                 WHERE parent_dir = ?1 COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![folder], |r| {
                Ok(SavedChild {
                    path: r.get(0)?,
                    is_dir: r.get::<_, i64>(1)? != 0,
                    size_bytes: r.get(2)?,
                    modified_ts: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// Removes an entry and everything under it from the saved list (never from disk).
    pub fn delete_saved_tree(&self, path: &str) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM files WHERE path = ?1 OR id IN (
                     WITH RECURSIVE t(id, path) AS (
                         SELECT id, path FROM files WHERE parent_dir = ?1 COLLATE NOCASE
                         UNION ALL
                         SELECT f.id, f.path
                         FROM t CROSS JOIN files f ON f.parent_dir = t.path COLLATE NOCASE
                     )
                     SELECT id FROM t
                 )",
                params![path],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_metadata_for_dir(&self, parent_dir: &str) -> Result<HashMap<String, FileRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT f.id, f.path, f.name, f.parent_dir, f.drive, f.ext, f.category,
                        f.is_dir, f.size_bytes, f.modified_ts, f.created_ts,
                        v.duration_sec, v.width, v.height, v.codec, v.fps, v.bitrate_kbps,
                        v.thumb_path, v.probe_status
                 FROM files f
                 LEFT JOIN videos v ON v.file_id = f.id
                 WHERE f.parent_dir = ?1 COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![parent_dir], map_file_row)
            .map_err(|e| e.to_string())?;

        let mut map = HashMap::new();
        for r in rows {
            let rec = r.map_err(|e| e.to_string())?;
            map.insert(rec.path.to_ascii_lowercase(), rec);
        }
        Ok(map)
    }

    pub fn list_children_from_index(&self, parent_dir: &str) -> Result<Vec<FileRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT f.id, f.path, f.name, f.parent_dir, f.drive, f.ext, f.category,
                        f.is_dir, f.size_bytes, f.modified_ts, f.created_ts,
                        v.duration_sec, v.width, v.height, v.codec, v.fps, v.bitrate_kbps,
                        v.thumb_path, v.probe_status
                 FROM files f
                 LEFT JOIN videos v ON v.file_id = f.id
                 WHERE f.parent_dir = ?1 COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![parent_dir], map_file_row)
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn has_indexed_files_in_folder(&self, folder: &str) -> bool {
        let clean = folder.trim().trim_end_matches(['\\', '/']);
        if clean.is_empty() {
            return false;
        }
        let sep = if clean.contains('\\') || clean.ends_with(':') {
            '\\'
        } else {
            '/'
        };
        let exact = if clean.ends_with(':') {
            format!("{}{}", clean, sep)
        } else {
            clean.to_string()
        };
        let prefix = format!("{}{}%", clean, sep);
        self.conn
            .query_row(
                "SELECT 1 FROM files WHERE parent_dir = ?1 COLLATE NOCASE OR parent_dir LIKE ?2 COLLATE NOCASE LIMIT 1",
                params![exact, prefix],
                |_| Ok(1i64),
            )
            .is_ok()
    }

    /// [Claude] 1.0.16: the first picture or saved video frame (by name) directly in a folder,
    /// for its cover. Pictures: the kinds the thumbnail loader decodes.
    pub fn cover_in_folder(&self, folder: &str) -> Option<String> {
        let exts = crate::folder_cover::PICTURE_EXTS
            .iter()
            .map(|e| format!("'{}'", e))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT CASE WHEN f.category = 'video' THEN v.thumb_path ELSE f.path END
             FROM files f
             LEFT JOIN videos v ON v.file_id = f.id
             WHERE f.parent_dir = ?1 COLLATE NOCASE AND f.is_dir = 0
               AND ((f.category = 'video' AND v.thumb_path IS NOT NULL AND v.thumb_path <> '')
                    OR (f.category = 'image' AND lower(f.ext) IN ({})))
             ORDER BY f.name COLLATE NOCASE
             LIMIT 1",
            exts
        );
        self.conn
            .query_row(&sql, params![folder], |r| r.get::<_, String>(0))
            .ok()
    }

    /// [Claude] 1.0.16: a folder's subfolders in the index, by name (for covers one level down).
    pub fn subfolders_in_index(&self, folder: &str, limit: usize) -> Vec<String> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT path FROM files WHERE parent_dir = ?1 COLLATE NOCASE AND is_dir = 1
             ORDER BY name COLLATE NOCASE LIMIT ?2",
        ) else {
            return Vec::new();
        };
        stmt.query_map(params![folder, limit as i64], |r| r.get::<_, String>(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// [Claude] 1.0.16: the saved preview frame of one video (looked up by its folder, which is indexed).
    pub fn video_frame_for(&self, path: &str) -> Option<String> {
        let parent = parent_string(path);
        self.conn
            .query_row(
                "SELECT v.thumb_path FROM files f JOIN videos v ON v.file_id = f.id
                 WHERE f.parent_dir = ?1 COLLATE NOCASE AND f.path = ?2 COLLATE NOCASE
                   AND v.thumb_path IS NOT NULL AND v.thumb_path <> ''",
                params![parent, path],
                |r| r.get::<_, String>(0),
            )
            .ok()
    }

    #[cfg(test)]
    pub fn id_for_test(&self, path: &str) -> i64 {
        self.conn
            .query_row("SELECT id FROM files WHERE path = ?1", params![path], |r| r.get(0))
            .unwrap()
    }

    pub fn rename_path(
        &mut self,
        old_path: &str,
        new_path: &str,
        new_name: &str,
        new_ext: &str,
        new_category: &str,
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE files SET path = ?1, name = ?2, ext = ?3, category = ?4 WHERE path = ?5 COLLATE NOCASE",
            params![new_path, new_name, new_ext, new_category, old_path],
        )
        .map_err(|e| e.to_string())?;

        let sep = if old_path.contains('\\') { '\\' } else { '/' };
        let old_prefix = format!("{}{}", old_path.trim_end_matches(['\\', '/']), sep);
        let new_prefix = format!("{}{}", new_path.trim_end_matches(['\\', '/']), sep);
        let like_pattern = format!("{}%", old_prefix);

        let mut updates: Vec<(i64, String, String)> = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT id, path, parent_dir FROM files
                     WHERE path LIKE ?1 COLLATE NOCASE OR parent_dir = ?2 COLLATE NOCASE OR parent_dir LIKE ?1 COLLATE NOCASE",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![like_pattern, old_path], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (id, p, pd) = row.map_err(|e| e.to_string())?;
                let updated_p = replace_ci_prefix(&p, &old_prefix, &new_prefix);
                let updated_pd = if pd.eq_ignore_ascii_case(old_path) {
                    new_path.to_string()
                } else {
                    replace_ci_prefix(&pd, &old_prefix, &new_prefix)
                };
                updates.push((id, updated_p, updated_pd));
            }
        }

        if !updates.is_empty() {
            let mut upd = tx
                .prepare("UPDATE files SET path = ?1, parent_dir = ?2 WHERE id = ?3")
                .map_err(|e| e.to_string())?;
            for (id, p, pd) in updates {
                upd.execute(params![p, pd, id]).map_err(|e| e.to_string())?;
            }
        }

        tx.commit().map_err(|e| e.to_string())
    }

    pub fn search(&self, q: &SearchQuery) -> Result<Vec<FileRecord>, String> {
        let mut sql = String::from(
            "SELECT f.id, f.path, f.name, f.parent_dir, f.drive, f.ext, f.category,
                    f.is_dir, f.size_bytes, f.modified_ts, f.created_ts,
                    v.duration_sec, v.width, v.height, v.codec, v.fps, v.bitrate_kbps,
                    v.thumb_path, v.probe_status
             FROM files f
             LEFT JOIN videos v ON v.file_id = f.id
             WHERE 1=1",
        );

        let mut bind_values: Vec<String> = Vec::new();

        // Windows Explorer-style search syntax:
        //   "quoted phrase", ext:mp4, *.mp4, kind:video, size:>100mb / size:large, -exclude
        for token in tokenize_search_text(&q.text) {
            let lower = token.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("ext:").or_else(|| lower.strip_prefix("*.")) {
                let ext = rest.trim_start_matches('.');
                if !ext.is_empty() {
                    let idx = bind_values.len() + 1;
                    sql.push_str(&format!(" AND f.ext = ?{} COLLATE NOCASE", idx));
                    bind_values.push(ext.to_string());
                    continue;
                }
            }
            if let Some(rest) = lower.strip_prefix("kind:") {
                if let Some(cat) = map_kind_filter(rest) {
                    let idx = bind_values.len() + 1;
                    sql.push_str(&format!(" AND f.category = ?{}", idx));
                    bind_values.push(cat.to_string());
                    continue;
                }
            }
            if let Some(rest) = lower.strip_prefix("size:") {
                if let Some(clause) = parse_size_clause(rest) {
                    sql.push_str(&clause);
                    continue;
                }
            }
            if let Some(rest) = lower.strip_prefix("date:") {
                if let Some(clause) = parse_date_clause(rest, chrono::Utc::now().timestamp()) {
                    sql.push_str(&clause);
                    continue;
                }
            }
            if let Some(neg) = token.strip_prefix('-') {
                if !neg.is_empty() {
                    let pattern = format!("%{}%", neg);
                    let idx = bind_values.len() + 1;
                    sql.push_str(&format!(
                        " AND NOT (f.name LIKE ?{0} COLLATE NOCASE OR f.parent_dir LIKE ?{0} COLLATE NOCASE)",
                        idx
                    ));
                    bind_values.push(pattern);
                    continue;
                }
            }

            let pattern = format!("%{}%", token);
            let idx = bind_values.len() + 1;
            sql.push_str(&format!(
                " AND (f.name LIKE ?{0} COLLATE NOCASE OR f.parent_dir LIKE ?{0} COLLATE NOCASE)",
                idx
            ));
            bind_values.push(pattern);
        }

        if let Some(cat) = q.category.as_db_str() {
            let idx = bind_values.len() + 1;
            sql.push_str(&format!(" AND f.category = ?{}", idx));
            bind_values.push(cat.to_string());
        }

        if let Some(ref drv) = q.drive_filter {
            let idx = bind_values.len() + 1;
            sql.push_str(&format!(" AND f.drive = ?{}", idx));
            bind_values.push(drv.clone());
        }

        if let Some(ref folder) = q.folder_filter {
            let clean = folder.trim().trim_end_matches(['\\', '/']);
            if !clean.is_empty() {
                let sep = if clean.contains('\\') || clean.ends_with(':') {
                    '\\'
                } else {
                    '/'
                };
                let exact = if clean.ends_with(':') {
                    format!("{}{}", clean, sep)
                } else {
                    clean.to_string()
                };
                let prefix = format!("{}{}%", clean, sep);
                let idx1 = bind_values.len() + 1;
                let idx2 = bind_values.len() + 2;
                sql.push_str(&format!(
                    " AND (f.parent_dir = ?{} COLLATE NOCASE OR f.parent_dir LIKE ?{} COLLATE NOCASE)",
                    idx1, idx2
                ));
                bind_values.push(exact);
                bind_values.push(prefix);
            }
        }

        let dir = match q.sort_order {
            SortOrder::Asc => "ASC",
            SortOrder::Desc => "DESC",
        };

        let order_clause = match q.sort_field {
            ColumnId::Name => format!("f.name COLLATE NOCASE {}", dir),
            ColumnId::Drive => format!("f.drive {}, f.name COLLATE NOCASE ASC", dir),
            ColumnId::Category => format!("f.category {}, f.name COLLATE NOCASE ASC", dir),
            ColumnId::Extension => format!("f.ext COLLATE NOCASE {}, f.name COLLATE NOCASE ASC", dir),
            ColumnId::Size => format!("f.size_bytes {}", dir),
            ColumnId::Duration => format!(
                "CASE WHEN v.duration_sec IS NULL THEN 1 ELSE 0 END ASC, v.duration_sec {}, f.name COLLATE NOCASE ASC",
                dir
            ),
            ColumnId::Resolution => format!(
                "CASE WHEN v.height IS NULL THEN 1 ELSE 0 END ASC, (COALESCE(v.width,0) * COALESCE(v.height,0)) {}",
                dir
            ),
            ColumnId::FrameWidth => format!(
                "CASE WHEN v.width IS NULL THEN 1 ELSE 0 END ASC, v.width {}",
                dir
            ),
            ColumnId::FrameHeight => format!(
                "CASE WHEN v.height IS NULL THEN 1 ELSE 0 END ASC, v.height {}",
                dir
            ),
            ColumnId::Codec => format!(
                "CASE WHEN v.codec IS NULL THEN 1 ELSE 0 END ASC, v.codec COLLATE NOCASE {}",
                dir
            ),
            ColumnId::Fps => format!(
                "CASE WHEN v.fps IS NULL THEN 1 ELSE 0 END ASC, v.fps {}",
                dir
            ),
            ColumnId::Bitrate => format!(
                "CASE WHEN v.bitrate_kbps IS NULL THEN 1 ELSE 0 END ASC, v.bitrate_kbps {}",
                dir
            ),
            ColumnId::Modified => format!("f.modified_ts {}", dir),
            ColumnId::Created => format!("f.created_ts {}", dir),
            ColumnId::FolderPath => format!("f.parent_dir COLLATE NOCASE {}", dir),
            ColumnId::FullPath => format!("f.path COLLATE NOCASE {}", dir),
        };

        let folders = if q.folders_first { "f.is_dir DESC, " } else { "" };
        sql.push_str(&format!(" ORDER BY {}{} LIMIT {}", folders, order_clause, q.limit));

        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let params_refs: Vec<&dyn rusqlite::ToSql> = bind_values
            .iter()
            .map(|s| s as &dyn rusqlite::ToSql)
            .collect();

        let rows = stmt
            .query_map(params_refs.as_slice(), map_file_row)
            .map_err(|e| e.to_string())?;

        let mut results = Vec::new();
        for r in rows {
            results.push(r.map_err(|e| e.to_string())?);
        }
        Ok(results)
    }

    pub fn get_pending_videos(&self, limit: usize) -> Result<Vec<(i64, String)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT f.id, f.path
                 FROM videos v
                 JOIN files f ON f.id = v.file_id
                 WHERE v.probe_status = 'pending'
                 ORDER BY f.modified_ts DESC
                 LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_video_meta(
        &self,
        file_id: i64,
        duration_sec: Option<f64>,
        width: Option<i64>,
        height: Option<i64>,
        codec: Option<&str>,
        fps: Option<f64>,
        bitrate_kbps: Option<i64>,
        thumb_path: Option<&str>,
        status: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE videos
                 SET duration_sec = ?1,
                     width = ?2,
                     height = ?3,
                     codec = ?4,
                     fps = ?5,
                     bitrate_kbps = ?6,
                     thumb_path = ?7,
                     probe_status = ?8
                 WHERE file_id = ?9",
                params![
                    duration_sec,
                    width,
                    height,
                    codec,
                    fps,
                    bitrate_kbps,
                    thumb_path,
                    status,
                    file_id
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_size_collision_candidates(&self, min_bytes: i64) -> Result<Vec<(i64, String, i64, Option<String>, Option<String>)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT f.id, f.path, f.size_bytes, f.partial_hash, f.full_hash
                 FROM files f
                 WHERE f.is_dir = 0
                   AND f.size_bytes >= ?1
                   AND f.size_bytes IN (
                       SELECT size_bytes
                       FROM files
                       WHERE is_dir = 0 AND size_bytes >= ?1
                       GROUP BY size_bytes
                       HAVING COUNT(*) > 1
                   )
                 ORDER BY f.size_bytes DESC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![min_bytes], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn save_partial_hash(&self, file_id: i64, hash: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE files SET partial_hash = ?1 WHERE id = ?2",
                params![hash, file_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_full_hash(&self, file_id: i64, hash: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE files SET full_hash = ?1 WHERE id = ?2",
                params![hash, file_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn load_confirmed_duplicates(&self, min_bytes: i64) -> Result<Vec<(String, FileRecord)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT f.full_hash,
                        f.id, f.path, f.name, f.parent_dir, f.drive, f.ext, f.category,
                        f.is_dir, f.size_bytes, f.modified_ts, f.created_ts,
                        v.duration_sec, v.width, v.height, v.codec, v.fps, v.bitrate_kbps,
                        v.thumb_path, v.probe_status
                 FROM files f
                 LEFT JOIN videos v ON v.file_id = f.id
                 WHERE f.full_hash IS NOT NULL
                   AND f.size_bytes >= ?1
                   AND f.full_hash IN (
                       SELECT full_hash
                       FROM files
                       WHERE full_hash IS NOT NULL AND size_bytes >= ?1
                       GROUP BY full_hash
                       HAVING COUNT(*) > 1
                   )
                 ORDER BY f.size_bytes DESC, f.full_hash ASC, f.drive ASC, f.path ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![min_bytes], |row| {
                let hash: String = row.get(0)?;
                let rec = FileRecord {
                    id: row.get(1)?,
                    path: row.get(2)?,
                    name: row.get(3)?,
                    parent_dir: row.get(4)?,
                    drive: row.get(5)?,
                    ext: row.get(6)?,
                    category: row.get(7)?,
                    is_dir: row.get::<_, i64>(8)? != 0,
                    size_bytes: row.get(9)?,
                    modified_ts: row.get(10)?,
                    created_ts: row.get(11)?,
                    duration_sec: row.get(12)?,
                    width: row.get(13)?,
                    height: row.get(14)?,
                    codec: row.get(15)?,
                    fps: row.get(16)?,
                    bitrate_kbps: row.get(17)?,
                    thumb_path: row.get(18)?,
                    probe_status: row.get(19)?,
                };
                Ok((hash, rec))
            })
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// Runs a user-entered SQL query in strict READ-ONLY mode for the SQL Learning Playground.
    pub fn run_readonly_sql(db_path: &Path, query: &str) -> Result<SqlQueryResult, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err("Type a SQL query first (for example: SELECT * FROM files LIMIT 10;)".to_string());
        }

        let start = Instant::now();
        let ro_conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("Could not open read-only connection: {}", e))?;

        let _ = ro_conn.execute_batch("PRAGMA query_only = ON;");

        let mut stmt = ro_conn
            .prepare(trimmed)
            .map_err(|e| format!("SQL error: {}", e))?;

        let col_count = stmt.column_count();
        let columns: Vec<String> = (0..col_count)
            .map(|i| stmt.column_name(i).unwrap_or("col").to_string())
            .collect();

        let mut rows_out: Vec<Vec<String>> = Vec::new();
        let mut rows = stmt.query([]).map_err(|e| format!("SQL error: {}", e))?;

        while let Some(row) = rows.next().map_err(|e| format!("SQL error: {}", e))? {
            if rows_out.len() >= 1000 {
                break; // Keep UI responsive even if user forgets LIMIT
            }
            let mut line = Vec::with_capacity(col_count);
            for i in 0..col_count {
                let text = match row.get_ref(i) {
                    Ok(ValueRef::Null) => "NULL".to_string(),
                    Ok(ValueRef::Integer(v)) => v.to_string(),
                    Ok(ValueRef::Real(v)) => format!("{:.2}", v),
                    Ok(ValueRef::Text(bytes)) => String::from_utf8_lossy(bytes).to_string(),
                    Ok(ValueRef::Blob(bytes)) => format!("<{} bytes>", bytes.len()),
                    Err(_) => "?".to_string(),
                };
                line.push(text);
            }
            rows_out.push(line);
        }

        Ok(SqlQueryResult {
            columns,
            rows: rows_out,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        })
    }
}

fn map_file_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRecord> {
    Ok(FileRecord {
        id: row.get(0)?,
        path: row.get(1)?,
        name: row.get(2)?,
        parent_dir: row.get(3)?,
        drive: row.get(4)?,
        ext: row.get(5)?,
        category: row.get(6)?,
        is_dir: row.get::<_, i64>(7)? != 0,
        size_bytes: row.get(8)?,
        modified_ts: row.get(9)?,
        created_ts: row.get(10)?,
        duration_sec: row.get(11)?,
        width: row.get(12)?,
        height: row.get(13)?,
        codec: row.get(14)?,
        fps: row.get(15)?,
        bitrate_kbps: row.get(16)?,
        thumb_path: row.get(17)?,
        probe_status: row.get(18)?,
    })
}

/// Splits search input on whitespace while keeping `"quoted phrases"` together.
pub fn tokenize_search_text(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;

    for ch in input.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch.is_whitespace() && !in_quotes {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn replace_ci_prefix(input: &str, old_prefix: &str, new_prefix: &str) -> String {
    if input.len() >= old_prefix.len()
        && input.is_char_boundary(old_prefix.len())
        && input[..old_prefix.len()].eq_ignore_ascii_case(old_prefix)
    {
        format!("{}{}", new_prefix, &input[old_prefix.len()..])
    } else {
        input.to_string()
    }
}

pub fn map_kind_filter(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "video" | "videos" => Some("video"),
        "image" | "images" | "photo" | "photos" | "pic" | "pics" => Some("image"),
        "audio" | "music" | "sound" | "sounds" => Some("audio"),
        "doc" | "docs" | "document" | "documents" => Some("document"),
        "archive" | "archives" | "zip" => Some("archive"),
        "folder" | "folders" | "dir" | "dirs" => Some("folder"),
        "other" => Some("other"),
        _ => None,
    }
}

pub fn parse_date_range(raw: &str, now_ts: i64) -> Option<(i64, Option<i64>)> {
    use chrono::{Local, TimeZone};
    let s = raw.trim().to_ascii_lowercase();
    let local_now = Local.timestamp_opt(now_ts, 0).single()?;
    let today_start = local_now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|dt| Local.from_local_datetime(&dt).single())
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|| now_ts - 86_400);

    match s.as_str() {
        "today" => Some((today_start, None)),
        "yesterday" => Some((today_start - 86_400, Some(today_start))),
        "week" | "thisweek" => Some((now_ts - 7 * 86_400, None)),
        "month" | "thismonth" => Some((now_ts - 30 * 86_400, None)),
        "year" | "thisyear" => Some((now_ts - 365 * 86_400, None)),
        _ => None,
    }
}

fn parse_date_clause(raw: &str, now_ts: i64) -> Option<String> {
    let (start_ts, end_opt) = parse_date_range(raw, now_ts)?;
    match end_opt {
        Some(end_ts) => Some(format!(
            " AND f.modified_ts >= {} AND f.modified_ts < {}",
            start_ts, end_ts
        )),
        None => Some(format!(" AND f.modified_ts >= {}", start_ts)),
    }
}

pub fn parse_size_condition(raw: &str) -> Option<(&'static str, i64, Option<i64>)> {
    let s = raw.trim();
    match s {
        "empty" => return Some(("=", 0, None)),
        "tiny" => return Some(("range", 1, Some(1_048_576))),
        "small" => return Some(("range", 1_048_577, Some(10_485_760))),
        "medium" => return Some(("range", 10_485_761, Some(104_857_600))),
        "large" => return Some(("range", 104_857_601, Some(1_073_741_824))),
        "huge" => return Some(("range", 1_073_741_825, Some(4_294_967_296))),
        "gigantic" => return Some((">", 4_294_967_296, None)),
        _ => {}
    }

    let (op, num_str) = if let Some(rest) = s.strip_prefix(">=") {
        (">=", rest)
    } else if let Some(rest) = s.strip_prefix("<=") {
        ("<=", rest)
    } else if let Some(rest) = s.strip_prefix('>') {
        (">", rest)
    } else if let Some(rest) = s.strip_prefix('<') {
        ("<", rest)
    } else if let Some(rest) = s.strip_prefix('=') {
        ("=", rest)
    } else {
        ("=", s)
    };

    let num_str = num_str.trim();
    let split_idx = num_str
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(num_str.len());
    let (digits, unit) = num_str.split_at(split_idx);
    let val: f64 = digits.parse().ok()?;
    if !val.is_finite() || val < 0.0 {
        return None;
    }

    let mult: f64 = match unit.trim() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1024.0 * 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };

    let bytes = (val * mult).round() as i64;
    Some((op, bytes, None))
}

fn parse_size_clause(raw: &str) -> Option<String> {
    let (op, low, high) = parse_size_condition(raw)?;
    if op == "range" {
        if let Some(hi) = high {
            return Some(format!(
                " AND f.is_dir = 0 AND f.size_bytes >= {} AND f.size_bytes <= {}",
                low, hi
            ));
        }
    }
    Some(format!(" AND f.is_dir = 0 AND f.size_bytes {} {}", op, low))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::FileCategory;

    #[test]
    fn index_file_uses_wal_and_sql_tab_can_still_read_it() {
        let dir = std::env::temp_dir().join(format!("hanap_wal_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("hanap.db");
        let db = Database::open(&path).unwrap();
        let mode: String = db
            .conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        let limit: i64 = db
            .conn
            .query_row("PRAGMA journal_size_limit", [], |r| r.get(0))
            .unwrap();
        assert_eq!(limit, WAL_SIZE_LIMIT_BYTES);
        // A second connection reads while the first is open (the loader thread does this).
        let other = Database::open(&path).unwrap();
        assert_eq!(other.total_counts().0, 0);
        let res = Database::run_readonly_sql(&path, "SELECT COUNT(*) FROM files;").unwrap();
        assert_eq!(res.rows.len(), 1);
        drop(other);
        // Write a batch and confirm checkpoint_truncate shrinks the WAL back to 0 bytes.
        let mut db = db;
        seed_sample_files(&mut db);
        let (busy, _, _) = db.checkpoint_truncate().unwrap();
        assert_eq!(busy, 0);
        let wal_path = dir.join("hanap.db-wal");
        if wal_path.exists() {
            assert_eq!(std::fs::metadata(&wal_path).unwrap().len(), 0);
        }
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn open_memory_db() -> Database {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_SQL).unwrap();
        Database { conn }
    }

    fn seed_sample_files(db: &mut Database) {
        let batch = vec![
            (
                r"E:\Videos\vacation clip.mp4".to_string(),
                "vacation clip.mp4".to_string(),
                r"E:\Videos".to_string(),
                "E:".to_string(),
                "mp4".to_string(),
                "video".to_string(),
                false,
                250 * 1024 * 1024,
                1000,
                900,
                1000,
            ),
            (
                r"E:\Videos\temp draft.mp4".to_string(),
                "temp draft.mp4".to_string(),
                r"E:\Videos".to_string(),
                "E:".to_string(),
                "mp4".to_string(),
                "video".to_string(),
                false,
                2 * 1024 * 1024,
                1001,
                901,
                1000,
            ),
            (
                r"E:\Photos\beach.jpg".to_string(),
                "beach.jpg".to_string(),
                r"E:\Photos".to_string(),
                "E:".to_string(),
                "jpg".to_string(),
                "image".to_string(),
                false,
                500 * 1024,
                1002,
                902,
                1000,
            ),
        ];
        db.upsert_file_batch(&batch).unwrap();
    }

    #[test]
    fn tokenize_preserves_quotes_and_filters() {
        let tokens = tokenize_search_text(r#"ext:mp4 "vacation clip" size:>100mb -temp"#);
        assert_eq!(
            tokens,
            vec!["ext:mp4", "vacation clip", "size:>100mb", "-temp"]
        );
    }

    #[test]
    fn search_supports_explorer_filters() {
        let mut db = open_memory_db();
        seed_sample_files(&mut db);

        let mut q = SearchQuery::default();
        q.category = FileCategory::All;

        q.text = "ext:mp4 size:>100mb -temp".to_string();
        let res = db.search(&q).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].name, "vacation clip.mp4");

        q.text = "*.jpg".to_string();
        let res = db.search(&q).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].name, "beach.jpg");

        q.text = "kind:video -temp".to_string();
        let res = db.search(&q).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].name, "vacation clip.mp4");

        q.text = r#""vacation clip""#.to_string();
        let res = db.search(&q).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].name, "vacation clip.mp4");
    }

    #[test]
    fn metadata_children_rename_and_date_search_work() {
        let mut db = open_memory_db();
        let now = chrono::Utc::now().timestamp();
        let batch = vec![
            (
                r"E:\Videos".to_string(),
                "Videos".to_string(),
                r"E:\".to_string(),
                "E:".to_string(),
                "".to_string(),
                "folder".to_string(),
                true,
                0,
                now - 10,
                now - 10,
                now,
            ),
            (
                r"E:\Videos\recent.mp4".to_string(),
                "recent.mp4".to_string(),
                r"E:\Videos".to_string(),
                "E:".to_string(),
                "mp4".to_string(),
                "video".to_string(),
                false,
                5_000_000,
                now - 10,
                now - 10,
                now,
            ),
            (
                r"E:\Videos\old.mp4".to_string(),
                "old.mp4".to_string(),
                r"E:\Videos".to_string(),
                "E:".to_string(),
                "mp4".to_string(),
                "video".to_string(),
                false,
                5_000_000,
                now - 400 * 86_400,
                now - 400 * 86_400,
                now,
            ),
        ];
        db.upsert_file_batch(&batch).unwrap();

        let meta = db.get_metadata_for_dir(r"E:\Videos").unwrap();
        assert_eq!(meta.len(), 2);
        assert!(meta.contains_key(r"e:\videos\recent.mp4"));

        let children = db.list_children_from_index(r"E:\Videos").unwrap();
        assert_eq!(children.len(), 2);
        assert!(db.has_indexed_files_in_folder(r"E:\Videos"));

        let mut q = SearchQuery::default();
        q.text = "date:week".to_string();
        let res = db.search(&q).unwrap();
        assert_eq!(res.len(), 2); // Videos folder + recent.mp4

        db.rename_path(
            r"E:\Videos",
            r"E:\Clips",
            "Clips",
            "",
            "folder",
        )
        .unwrap();
        let moved_children = db.list_children_from_index(r"E:\Clips").unwrap();
        assert_eq!(moved_children.len(), 2);
        assert!(moved_children.iter().any(|c| c.path == r"E:\Clips\recent.mp4"));
    }
}
