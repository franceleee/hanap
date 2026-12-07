# Learning SQL with Hanap

Hanap includes a **SQL Playground** tab that runs in **Read-Only Safe Mode** — you can experiment freely without ever breaking or deleting anything in your database.

## The 3 Tables in Hanap

| Table | What it stores | Key Columns |
|---|---|---|
| `files` | Every file & folder across all drives | `id`, `name`, `parent_dir`, `drive`, `ext`, `category`, `size_bytes`, `modified_ts`, `full_hash` |
| `videos` | Extra details for video files | `file_id`, `duration_sec`, `width`, `height`, `codec`, `thumb_path` |
| `drives` | Your configured drives (`A:`, `E:`, `B:`) | `root_path`, `label`, `is_archive`, `file_count` |

---

## 5 Core SQL Building Blocks (Using Your Own Files)

### 1. `SELECT` and `LIMIT` — Look at a few rows
```sql
SELECT name, drive, category
FROM files
LIMIT 15;
```

### 2. `WHERE` — Filter what you want
```sql
SELECT name, drive, ROUND(size_bytes / 1048576.0, 1) AS size_mb
FROM files
WHERE category = 'video' AND drive = 'E:'
LIMIT 25;
```
*Tip: Use `LIKE '%keyword%'` to search inside names (for example, `WHERE name LIKE '%trip%'`).*

### 3. `ORDER BY` — Sort results (`DESC` = biggest first, `ASC` = smallest first)
```sql
SELECT name, drive, ROUND(size_bytes / 1073741824.0, 2) AS size_gb
FROM files
WHERE is_dir = 0
ORDER BY size_bytes DESC
LIMIT 20;
```

### 4. `JOIN` — Connect `files` and `videos` together
Because `videos.file_id` matches `files.id`, you can combine file names with video lengths:
```sql
SELECT
    f.name,
    f.drive,
    ROUND(v.duration_sec / 60.0, 1) AS minutes,
    v.width || 'x' || v.height AS resolution
FROM files f
JOIN videos v ON v.file_id = f.id
WHERE v.duration_sec > 1800   -- longer than 30 minutes (1800 seconds)
ORDER BY v.duration_sec DESC
LIMIT 25;
```

### 5. `GROUP BY` and `HAVING` — Summarize & spot duplicates
```sql
SELECT
    drive,
    COUNT(*) AS video_count,
    ROUND(SUM(size_bytes) / 1073741824.0, 2) AS total_gb
FROM files
WHERE category = 'video'
GROUP BY drive
ORDER BY total_gb DESC;
```

Have fun exploring! Every starter button in the **SQL Playground** tab is also saved in `sql/02_starter_queries.sql`.
