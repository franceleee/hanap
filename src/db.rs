use std::path::Path;
use std::time::Instant;

use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OpenFlags};

use crate::models::{
    DriveConfig, DriveStats, FileRecord, SearchQuery, SortField, SortOrder, SqlQueryResult,
};

const SCHEMA_SQL: &str = include_str!("../sql/01_schema.sql");

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(db_path).map_err(|e| format!("SQLite open error: {}", e))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        conn.execute_batch(SCHEMA_SQL)
            .map_err(|e| format!("SQLite schema error: {}", e))?;
        Ok(Self { conn })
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
        batch: &[(String, String, String, String, String, String, bool, i64, i64, i64)],
    ) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt_file = tx
                .prepare_cached(
                    "INSERT INTO files (
                        path, name, parent_dir, drive, ext, category,
                        is_dir, size_bytes, modified_ts, indexed_ts
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                     ON CONFLICT(path) DO UPDATE SET
                        name = excluded.name,
                        parent_dir = excluded.parent_dir,
                        drive = excluded.drive,
                        ext = excluded.ext,
                        category = excluded.category,
                        is_dir = excluded.is_dir,
                        size_bytes = excluded.size_bytes,
                        modified_ts = excluded.modified_ts,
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
                        item.9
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

    pub fn search(&self, q: &SearchQuery) -> Result<Vec<FileRecord>, String> {
        let mut sql = String::from(
            "SELECT f.id, f.path, f.name, f.parent_dir, f.drive, f.ext, f.category,
                    f.is_dir, f.size_bytes, f.modified_ts,
                    v.duration_sec, v.width, v.height, v.codec, v.thumb_path, v.probe_status
             FROM files f
             LEFT JOIN videos v ON v.file_id = f.id
             WHERE 1=1",
        );

        let mut bind_values: Vec<String> = Vec::new();

        // Multi-word search: every space-separated token must appear in either name or parent_dir.
        for token in q.text.split_whitespace() {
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

        let dir = match q.sort_order {
            SortOrder::Asc => "ASC",
            SortOrder::Desc => "DESC",
        };

        let order_clause = match q.sort_field {
            SortField::Name => format!("f.name COLLATE NOCASE {}", dir),
            SortField::Duration => {
                // Keep videos with known durations at the top regardless of ASC/DESC
                format!(
                    "CASE WHEN v.duration_sec IS NULL THEN 1 ELSE 0 END ASC, v.duration_sec {}, f.name COLLATE NOCASE ASC",
                    dir
                )
            }
            SortField::Size => format!("f.size_bytes {}", dir),
            SortField::Modified => format!("f.modified_ts {}", dir),
            SortField::Resolution => format!(
                "CASE WHEN v.height IS NULL THEN 1 ELSE 0 END ASC, (COALESCE(v.width,0) * COALESCE(v.height,0)) {}",
                dir
            ),
        };

        sql.push_str(&format!(" ORDER BY {} LIMIT {}", order_clause, q.limit));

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

    pub fn update_video_meta(
        &self,
        file_id: i64,
        duration_sec: Option<f64>,
        width: Option<i64>,
        height: Option<i64>,
        codec: Option<&str>,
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
                     thumb_path = ?5,
                     probe_status = ?6
                 WHERE file_id = ?7",
                params![duration_sec, width, height, codec, thumb_path, status, file_id],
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
                        f.is_dir, f.size_bytes, f.modified_ts,
                        v.duration_sec, v.width, v.height, v.codec, v.thumb_path, v.probe_status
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
                    duration_sec: row.get(11)?,
                    width: row.get(12)?,
                    height: row.get(13)?,
                    codec: row.get(14)?,
                    thumb_path: row.get(15)?,
                    probe_status: row.get(16)?,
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
        duration_sec: row.get(10)?,
        width: row.get(11)?,
        height: row.get(12)?,
        codec: row.get(13)?,
        thumb_path: row.get(14)?,
        probe_status: row.get(15)?,
    })
}
