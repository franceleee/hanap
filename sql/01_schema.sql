-- ============================================================================
-- Hanap SQLite Schema
-- ============================================================================
-- This file defines the database tables Hanap uses to index your files,
-- store video details (length, resolution, preview frame), and track drives.
--
-- TIP FOR LEARNING SQL:
--   - Each TABLE is like a spreadsheet tab.
--   - Each COLUMN is a field (like name, size_bytes, duration_sec).
--   - An INDEX makes searching and sorting by a column near-instant.
-- ============================================================================

PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

-- 1. DRIVES: Tracks every drive or root folder you index (e.g., A:\, E:\, B:\)
CREATE TABLE IF NOT EXISTS drives (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    root_path       TEXT NOT NULL UNIQUE,   -- Example: "E:\" or "A:\" or "B:\"
    label           TEXT NOT NULL,          -- Friendly name, e.g. "Main Videos (E:)"
    is_archive      INTEGER NOT NULL DEFAULT 0, -- 1 = Archive drive (like B:\), only scans on demand
    watch_enabled   INTEGER NOT NULL DEFAULT 1, -- 1 = Watch for live changes automatically
    last_scan_ts    INTEGER,                -- Unix timestamp of the last full scan
    file_count      INTEGER NOT NULL DEFAULT 0
);

-- 2. FILES: Every indexed file and folder across all your drives
CREATE TABLE IF NOT EXISTS files (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    path            TEXT NOT NULL UNIQUE,   -- Full path, e.g. "E:\Videos\trip.mp4"
    name            TEXT NOT NULL,          -- File name only, e.g. "trip.mp4"
    parent_dir      TEXT NOT NULL,          -- Folder containing the file, e.g. "E:\Videos"
    drive           TEXT NOT NULL,          -- Drive letter or root, e.g. "E:"
    ext             TEXT NOT NULL,          -- Lowercase extension without dot, e.g. "mp4"
    category        TEXT NOT NULL,          -- video, image, audio, document, archive, folder, other
    is_dir          INTEGER NOT NULL DEFAULT 0,
    size_bytes      INTEGER NOT NULL DEFAULT 0,
    modified_ts     INTEGER NOT NULL DEFAULT 0, -- Unix timestamp (seconds)
    created_ts      INTEGER NOT NULL DEFAULT 0, -- Unix timestamp (seconds)
    partial_hash    TEXT,                   -- Fast 64KB start+end fingerprint (used for duplicate check)
    full_hash       TEXT,                   -- Exact BLAKE3 file fingerprint (confirms true duplicates)
    indexed_ts      INTEGER NOT NULL DEFAULT 0  -- When Hanap last saw this file during a scan
);

-- 3. VIDEOS: Extra details for video files (1-to-1 link to files.id)
CREATE TABLE IF NOT EXISTS videos (
    file_id         INTEGER PRIMARY KEY,
    duration_sec    REAL,                   -- Video length in seconds (great for sorting!)
    width           INTEGER,                -- Video width in pixels (e.g. 1920)
    height          INTEGER,                -- Video height in pixels (e.g. 1080)
    codec           TEXT,                   -- Video codec (e.g. h264, hevc)
    fps             REAL,                   -- Video frame rate (e.g. 29.97, 60.0)
    bitrate_kbps    INTEGER,                -- Video bitrate in kbps
    thumb_path      TEXT,                   -- Path to cached single-frame JPEG preview on E:\ or A:\
    probe_status    TEXT NOT NULL DEFAULT 'pending', -- pending, ok, failed
    FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE
);

-- ============================================================================
-- INDEXES (Make searching, filtering, sorting, and duplicate finding fast)
-- ============================================================================
CREATE INDEX IF NOT EXISTS idx_files_name_nocase ON files(name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_files_parent_dir  ON files(parent_dir COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_files_drive       ON files(drive);
CREATE INDEX IF NOT EXISTS idx_files_category    ON files(category);
CREATE INDEX IF NOT EXISTS idx_files_size        ON files(size_bytes);
CREATE INDEX IF NOT EXISTS idx_files_modified    ON files(modified_ts);
CREATE INDEX IF NOT EXISTS idx_files_full_hash   ON files(full_hash);
CREATE INDEX IF NOT EXISTS idx_videos_duration   ON videos(duration_sec);
CREATE INDEX IF NOT EXISTS idx_videos_status     ON videos(probe_status);
