# Hanap — Fast File & Video Search for Windows 10

**Hanap** is a lightweight, native Rust replacement for Windows 10 Search built around **SQLite**, with single-frame video previews, duration sorting, exact duplicate file detection, a read-only SQL learning playground, and a lightweight seasonal visual flourish (falling snow in winter, blossoms in spring, fireflies in summer, leaves in autumn).

## 1.0.5 (what is in it)
- **Seeker** (the file browser) with the folder name and path in the header, everything on one left panel, symbol buttons with tooltips, sharp-cornered look, brushed metal icon art, and light animations you can switch off.
- **Guide** inside the app (F1), also saved as [GUIDE.md](GUIDE.md).

## Key Features
- **Fast Search Across All Drives:** Indexes `A:\`, `E:\`, `B:\` (Archive), `C:\`, or any custom folder into a single SQLite database stored on `E:\dev\hanap_data` (or `A:\dev\hanap_data` — never `C:\`).
- **Archive-Friendly (`B:\`):** Mark `B:\` as an Archive drive so it stays searchable and sortable in SQLite without constantly re-scanning or waking up the drive.
- **Video Length & Single-Frame Previews:** Uses `ffprobe` and `ffmpeg` quietly in the background (no console window flicker) to read video duration/resolution and cache clean single-frame JPEG previews (~10% into each video so black intros are skipped).
- **Two Views:** Switch anytime between **List + Large Preview Panel** and **Thumbnail Grid**.
- **Exact Duplicate Finder:** 3-stage pipeline (SQLite same-size check → 64 KB start/end check → full streaming BLAKE3 match). Never deletes automatically; only moves files you choose to the Windows Recycle Bin.
- **SQL Playground (Read-Only Safe Mode):** Practice real SQL on your own files with clickable starter queries and a table cheat sheet.
- **Lightweight Seasonal Flourish:** Pure-math ~45-particle ambient effect (auto-matches the season, or switchable/off in the top-right corner).

## Building on Windows 10
Make sure Rust (`cargo`) is installed on `E:\dev` or `A:\dev`, then run in PowerShell:

```powershell
cd <path-to-hanap>
cargo build --release
```

Your compiled native executable will be at `target\release\hanap.exe`.

## Enabling Video Previews (FFmpeg)
1. Download a Windows build of FFmpeg (containing `ffmpeg.exe` and `ffprobe.exe`) into a folder on `E:\dev\Programs\ffmpeg\bin` (or `A:\dev\Programs\ffmpeg\bin`).
2. Either add that `bin` folder to your Windows `PATH`, **or** paste the folder path directly into **Hanap → Drives & Settings → FFmpeg / FFprobe folder** and click **Save Settings**.

## First-Run Checklist
1. Launch `hanap.exe`.
2. Open **Drives & Settings** and confirm your drives (`A:\`, `E:\` active; `B:\` checked as **Archive**).
3. Click **Scan All Active Drives** (and click **Scan Now** on `B:\` once to index your archive).
4. Click **Scan Video Lengths & Previews** to populate durations and thumbnails in the background.
5. Start searching! Press `Ctrl+F` anytime to jump straight to the search bar.
