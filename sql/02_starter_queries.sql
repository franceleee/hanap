-- ============================================================================
-- Hanap Starter SQL Queries (Read-Only Reference)
-- ============================================================================
-- Try copying any of these into the "SQL Playground" tab inside Hanap!
-- ============================================================================

-- 1. Top 25 Longest Videos
SELECT
    f.name,
    f.drive,
    ROUND(v.duration_sec / 60.0, 1) AS minutes,
    v.width || 'x' || v.height AS resolution,
    ROUND(f.size_bytes / 1048576.0, 1) AS size_mb,
    f.parent_dir
FROM files f
JOIN videos v ON v.file_id = f.id
WHERE v.duration_sec IS NOT NULL
ORDER BY v.duration_sec DESC
LIMIT 25;

-- 2. Storage Used Per Drive
SELECT
    drive,
    COUNT(*) AS total_files,
    ROUND(SUM(size_bytes) / 1073741824.0, 2) AS total_gb
FROM files
WHERE is_dir = 0
GROUP BY drive
ORDER BY total_gb DESC;

-- 3. Breakdown by File Category (Videos, Images, Audio, etc.)
SELECT
    category,
    COUNT(*) AS file_count,
    ROUND(SUM(size_bytes) / 1073741824.0, 2) AS total_gb
FROM files
WHERE is_dir = 0
GROUP BY category
ORDER BY total_gb DESC;

-- 4. Largest 30 Files on A: and E:
SELECT
    name,
    drive,
    category,
    ROUND(size_bytes / 1073741824.0, 2) AS size_gb,
    parent_dir
FROM files
WHERE is_dir = 0 AND drive IN ('A:', 'E:')
ORDER BY size_bytes DESC
LIMIT 30;

-- 5. Potential Duplicate File Sizes (Step 1 of Duplicate Search)
SELECT
    size_bytes,
    ROUND(size_bytes / 1048576.0, 2) AS size_mb,
    COUNT(*) AS copies
FROM files
WHERE is_dir = 0 AND size_bytes > 1048576
GROUP BY size_bytes
HAVING COUNT(*) > 1
ORDER BY size_bytes * COUNT(*) DESC
LIMIT 30;

-- 6. Confirmed Exact Duplicates (after running a Duplicate Scan)
SELECT
    full_hash,
    COUNT(*) AS copies,
    ROUND(MAX(size_bytes) / 1048576.0, 2) AS each_mb,
    ROUND((COUNT(*) - 1) * MAX(size_bytes) / 1048576.0, 2) AS wasted_mb,
    GROUP_CONCAT(drive || '\' || name, ' | ') AS files
FROM files
WHERE full_hash IS NOT NULL
GROUP BY full_hash
HAVING COUNT(*) > 1
ORDER BY wasted_mb DESC
LIMIT 30;
