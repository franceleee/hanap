use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::UNIX_EPOCH;

use crossbeam_channel::Sender;

use crate::db::Database;
use crate::models::{BgEvent, FileRecord};
use crate::scanner::build_index_tuple;
use crate::util::{classify_extension, extract_drive_label};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    RamDisk,
    Unknown,
}

impl DriveKind {
    pub fn default_label(&self) -> &'static str {
        match self {
            DriveKind::Fixed => "Local Disk",
            DriveKind::Removable => "Removable Disk",
            DriveKind::Network => "Network Drive",
            DriveKind::Optical => "DVD/CD Drive",
            DriveKind::RamDisk => "RAM Disk",
            DriveKind::Unknown => "Drive",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            DriveKind::Fixed => "💾",
            DriveKind::Removable => "🔌",
            DriveKind::Network => "🌐",
            DriveKind::Optical => "💿",
            DriveKind::RamDisk => "⚡",
            DriveKind::Unknown => "🖴",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DriveInfo {
    pub root_path: String,
    pub letter: String,
    pub volume_name: String,
    pub kind: DriveKind,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub is_ready: bool,
}

impl DriveInfo {
    pub fn display_name(&self) -> String {
        let name = if self.volume_name.trim().is_empty() {
            self.kind.default_label()
        } else {
            self.volume_name.trim()
        };
        if self.letter.is_empty() {
            name.to_string()
        } else {
            format!("{} ({})", name, self.letter)
        }
    }

    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.free_bytes)
    }
}

#[derive(Debug, Clone)]
pub struct KnownFolder {
    pub name: String,
    pub icon: &'static str,
    pub path: String,
}

pub fn get_known_folders() -> Vec<KnownFolder> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    if home.trim().is_empty() {
        return Vec::new();
    }
    let base = Path::new(home.trim());
    let specs = [
        ("Desktop", "🖥", "Desktop"),
        ("Downloads", "⬇", "Downloads"),
        ("Documents", "📄", "Documents"),
        ("Pictures", "🖼", "Pictures"),
        ("Videos", "🎬", "Videos"),
        ("Music", "🎵", "Music"),
    ];
    let mut out = Vec::new();
    for (label, icon, sub) in specs {
        let p = base.join(sub);
        if p.exists() && p.is_dir() {
            out.push(KnownFolder {
                name: label.to_string(),
                icon,
                path: normalize_windows_path(&p.to_string_lossy()),
            });
        }
    }
    out
}

pub fn list_system_drives() -> Vec<DriveInfo> {
    #[cfg(windows)]
    {
        list_system_drives_windows()
    }
    #[cfg(not(windows))]
    {
        vec![DriveInfo {
            root_path: "/".to_string(),
            letter: "/".to_string(),
            volume_name: "Root".to_string(),
            kind: DriveKind::Fixed,
            total_bytes: 0,
            free_bytes: 0,
            is_ready: true,
        }]
    }
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn wide_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(windows)]
fn list_system_drives_windows() -> Vec<DriveInfo> {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetErrorMode(uMode: u32) -> u32;
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
        fn GetVolumeInformationW(
            lpRootPathName: *const u16,
            lpVolumeNameBuffer: *mut u16,
            nVolumeNameSize: u32,
            lpVolumeSerialNumber: *mut u32,
            lpMaximumComponentLength: *mut u32,
            lpFileSystemFlags: *mut u32,
            lpFileSystemNameBuffer: *mut u16,
            nFileSystemNameSize: u32,
        ) -> i32;
        fn GetDiskFreeSpaceExW(
            lpDirectoryName: *const u16,
            lpFreeBytesAvailableToCaller: *mut u64,
            lpTotalNumberOfBytes: *mut u64,
            lpTotalNumberOfFreeBytes: *mut u64,
        ) -> i32;
    }

    const SEM_FAILCRITICALERRORS: u32 = 0x0001;
    let mut drives = Vec::new();

    unsafe {
        let prev_mode = SetErrorMode(SEM_FAILCRITICALERRORS);
        let mask = GetLogicalDrives();

        for i in 0..26u32 {
            if (mask & (1 << i)) == 0 {
                continue;
            }
            let ch = (b'A' + i as u8) as char;
            let letter = format!("{}:", ch);
            let root_path = format!(r"{}:\", ch);
            let root_w = to_wide_null(&root_path);

            let dtype = GetDriveTypeW(root_w.as_ptr());
            let kind = match dtype {
                2 => DriveKind::Removable,
                3 => DriveKind::Fixed,
                4 => DriveKind::Network,
                5 => DriveKind::Optical,
                6 => DriveKind::RamDisk,
                _ => DriveKind::Unknown,
            };

            let mut vol_buf = [0u16; 260];
            let mut fs_buf = [0u16; 64];
            let mut serial = 0u32;
            let mut max_comp = 0u32;
            let mut flags = 0u32;

            let vol_ok = GetVolumeInformationW(
                root_w.as_ptr(),
                vol_buf.as_mut_ptr(),
                vol_buf.len() as u32,
                &mut serial,
                &mut max_comp,
                &mut flags,
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            ) != 0;

            let volume_name = if vol_ok {
                wide_buf_to_string(&vol_buf)
            } else {
                String::new()
            };

            let mut avail = 0u64;
            let mut total = 0u64;
            let mut free = 0u64;
            let space_ok =
                GetDiskFreeSpaceExW(root_w.as_ptr(), &mut avail, &mut total, &mut free) != 0;

            drives.push(DriveInfo {
                root_path,
                letter,
                volume_name,
                kind,
                total_bytes: if space_ok { total } else { 0 },
                free_bytes: if space_ok { avail } else { 0 },
                is_ready: vol_ok || space_ok,
            });
        }

        SetErrorMode(prev_mode);
    }

    drives
}

pub fn normalize_windows_path(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').trim().to_string();
    if s.is_empty() {
        return s;
    }

    // Expand common Windows environment variables if typed in address bar
    for var in ["USERPROFILE", "TEMP", "TMP", "APPDATA", "LOCALAPPDATA"] {
        let token = format!("%{}%", var);
        if let Some(pos) = s.to_ascii_uppercase().find(&token) {
            if let Ok(val) = std::env::var(var) {
                let mut replaced = String::new();
                replaced.push_str(&s[..pos]);
                replaced.push_str(&val);
                replaced.push_str(&s[pos + token.len()..]);
                s = replaced;
            }
        }
    }

    if cfg!(windows) {
        s = s.replace('/', "\\");
        let bytes = s.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return format!(r"{}:\", (bytes[0] as char).to_ascii_uppercase());
        }
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
            let upper_drive = (bytes[0] as char).to_ascii_uppercase();
            let trimmed_tail = s[3..].trim_end_matches('\\');
            if trimmed_tail.is_empty() {
                return format!(r"{}:\", upper_drive);
            }
            return format!(r"{}:\{}", upper_drive, trimmed_tail);
        }
        if s.len() > 1 {
            s = s.trim_end_matches('\\').to_string();
        }
        s
    } else {
        if s.len() > 1 {
            s = s.trim_end_matches('/').to_string();
        }
        s
    }
}

pub fn parent_of_path(path: &str) -> Option<String> {
    let norm = normalize_windows_path(path);
    if norm.is_empty() {
        return None;
    }
    if cfg!(windows) {
        let b = norm.as_bytes();
        if b.len() == 3 && b[1] == b':' && b[2] == b'\\' {
            // Up from drive root (e.g., E:\) goes to This PC
            return None;
        }
    } else if norm == "/" {
        return None;
    }
    Path::new(&norm)
        .parent()
        .map(|p| normalize_windows_path(&p.to_string_lossy()))
        .filter(|s| !s.is_empty())
}

pub fn path_breadcrumbs(path: &str) -> Vec<(String, String)> {
    let norm = normalize_windows_path(path);
    if norm.is_empty() {
        return Vec::new();
    }

    let mut crumbs = Vec::new();
    if cfg!(windows) {
        let bytes = norm.as_bytes();
        if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'\\' {
            let root = norm[..3].to_string();
            crumbs.push((root.clone(), root.clone()));
            let rest = &norm[3..];
            if !rest.is_empty() {
                let mut acc = root.trim_end_matches('\\').to_string();
                for seg in rest.split('\\').filter(|s| !s.is_empty()) {
                    acc.push('\\');
                    acc.push_str(seg);
                    crumbs.push((seg.to_string(), acc.clone()));
                }
            }
            return crumbs;
        }
    }

    if norm == "/" {
        crumbs.push(("/".to_string(), "/".to_string()));
        return crumbs;
    }

    let mut acc = if norm.starts_with('/') {
        crumbs.push(("/".to_string(), "/".to_string()));
        String::new()
    } else {
        String::new()
    };

    for seg in norm.split(['\\', '/']).filter(|s| !s.is_empty()) {
        if acc.is_empty() && norm.starts_with('/') {
            acc = format!("/{}", seg);
        } else if acc.is_empty() {
            acc = seg.to_string();
        } else {
            acc.push(std::path::MAIN_SEPARATOR);
            acc.push_str(seg);
        }
        crumbs.push((seg.to_string(), acc.clone()));
    }
    crumbs
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let start_i = i;
            let start_j = j;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let num_a = &ab[start_i..i];
            let num_b = &bb[start_j..j];
            let trim_a = strip_leading_zeros(num_a);
            let trim_b = strip_leading_zeros(num_b);
            match trim_a.len().cmp(&trim_b.len()) {
                Ordering::Equal => match trim_a.cmp(trim_b) {
                    Ordering::Equal => {
                        // Shorter leading-zero count comes first as tie-breaker
                        let ord = num_a.len().cmp(&num_b.len());
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    other => return other,
                },
                other => return other,
            }
        } else {
            let ca = ab[i].to_ascii_lowercase();
            let cb = bb[j].to_ascii_lowercase();
            match ca.cmp(&cb) {
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                other => return other,
            }
        }
    }

    ab.len().cmp(&bb.len())
}

fn strip_leading_zeros(bytes: &[u8]) -> &[u8] {
    let mut idx = 0;
    while idx < bytes.len() && bytes[idx] == b'0' {
        idx += 1;
    }
    &bytes[idx..]
}

pub fn friendly_type_label(rec: &FileRecord) -> String {
    if rec.is_dir {
        return "File folder".to_string();
    }
    if rec.ext.is_empty() {
        return "File".to_string();
    }
    let upper = rec.ext.to_ascii_uppercase();
    match rec.category.as_str() {
        "video" => format!("{} Video", upper),
        "image" => format!("{} Image", upper),
        "audio" => format!("{} Audio", upper),
        "document" => format!("{} Document", upper),
        "archive" => format!("{} Archive", upper),
        _ => format!("{} File", upper),
    }
}

pub fn is_hidden_or_system(path: &Path) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetFileAttributesW(lpFileName: *const u16) -> u32;
        }
        const INVALID_FILE_ATTRIBUTES: u32 = 0xFFFF_FFFF;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;

        let wide = to_wide_null(&path.to_string_lossy());
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            return false;
        }
        (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0
    }
    #[cfg(not(windows))]
    {
        path.file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.starts_with('.'))
            .unwrap_or(false)
    }
}

fn synthetic_id_for_path(path: &str) -> i64 {
    let mut h = DefaultHasher::new();
    path.to_ascii_lowercase().hash(&mut h);
    let raw = (h.finish() & 0x7FFF_FFFF_FFFF_FFFF) as i64;
    if raw == 0 {
        -1
    } else {
        -raw
    }
}

pub fn read_directory_entries(dir: &Path, show_hidden: bool) -> Result<Vec<FileRecord>, String> {
    let read_dir = fs::read_dir(dir).map_err(|e| format!("Cannot open {}: {}", dir.display(), e))?;
    let parent_dir = normalize_windows_path(&dir.to_string_lossy());
    let drive = extract_drive_label(dir);
    let mut out = Vec::new();

    for entry_res in read_dir {
        let entry = match entry_res {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if !show_hidden && is_hidden_or_system(&path) {
            continue;
        }

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => match fs::metadata(&path) {
                Ok(m) => m,
                Err(_) => continue,
            },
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
        let ext = if is_dir {
            String::new()
        } else {
            path.extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default()
        };
        let category = classify_extension(&ext, is_dir).to_string();

        out.push(FileRecord {
            id: synthetic_id_for_path(&full_path),
            path: full_path,
            name,
            parent_dir: parent_dir.clone(),
            drive: drive.clone(),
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
    }

    Ok(out)
}

pub fn list_subdirectories(dir: &Path, show_hidden: bool) -> Vec<(String, String)> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for entry_res in read_dir {
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let path = entry.path();
        if !show_hidden && is_hidden_or_system(&path) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let full = normalize_windows_path(&path.to_string_lossy());
        dirs.push((name, full));
    }
    dirs.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    dirs
}

pub fn create_new_folder(parent: &Path) -> Result<PathBuf, String> {
    if !parent.exists() || !parent.is_dir() {
        return Err(format!("Parent folder does not exist: {}", parent.display()));
    }
    let mut candidate = parent.join("New folder");
    let mut n = 2usize;
    while candidate.exists() {
        candidate = parent.join(format!("New folder ({})", n));
        n += 1;
    }
    fs::create_dir(&candidate).map_err(|e| format!("Could not create folder: {}", e))?;
    Ok(candidate)
}

pub fn create_new_text_file(parent: &Path) -> Result<PathBuf, String> {
    if !parent.exists() || !parent.is_dir() {
        return Err(format!("Parent folder does not exist: {}", parent.display()));
    }
    let mut candidate = parent.join("New Text Document.txt");
    let mut n = 2usize;
    while candidate.exists() {
        candidate = parent.join(format!("New Text Document ({}).txt", n));
        n += 1;
    }
    fs::write(&candidate, b"").map_err(|e| format!("Could not create text file: {}", e))?;
    Ok(candidate)
}

pub fn rename_entry(old_path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("Invalid name.".to_string());
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err(r#"File names cannot contain \ / : * ? " < > |"#.to_string());
    }
    let parent = old_path
        .parent()
        .ok_or_else(|| "Cannot rename a root drive.".to_string())?;
    let new_path = parent.join(trimmed);
    let same_case_change = old_path
        .to_string_lossy()
        .eq_ignore_ascii_case(&new_path.to_string_lossy());
    if new_path.exists() && !same_case_change {
        return Err(format!("An item named '{}' already exists.", trimmed));
    }
    fs::rename(old_path, &new_path).map_err(|e| format!("Rename failed: {}", e))?;
    Ok(new_path)
}

pub fn permanent_delete(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("Delete failed: {}", e))
    } else {
        fs::remove_file(path).map_err(|e| format!("Delete failed: {}", e))
    }
}

fn unique_dest_path(dest_dir: &Path, file_name: &str) -> PathBuf {
    let candidate = dest_dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(file_name);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    let ext = p.extension().and_then(|s| s.to_str());

    let mut copy_path = match ext {
        Some(e) if !e.is_empty() => dest_dir.join(format!("{} - Copy.{}", stem, e)),
        _ => dest_dir.join(format!("{} - Copy", stem)),
    };
    let mut idx = 2usize;
    while copy_path.exists() {
        copy_path = match ext {
            Some(e) if !e.is_empty() => dest_dir.join(format!("{} - Copy ({}).{}", stem, idx, e)),
            _ => dest_dir.join(format!("{} - Copy ({})", stem, idx)),
        };
        idx += 1;
    }
    copy_path
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<usize, String> {
    fs::create_dir_all(dst).map_err(|e| format!("Create dir failed ({}): {}", dst.display(), e))?;
    let mut count = 1usize;
    let entries = fs::read_dir(src).map_err(|e| format!("Read dir failed ({}): {}", src.display(), e))?;
    for entry_res in entries {
        let entry = entry_res.map_err(|e| e.to_string())?;
        let s_path = entry.path();
        let d_path = dst.join(entry.file_name());
        if s_path.is_dir() {
            count += copy_dir_recursive(&s_path, &d_path)?;
        } else {
            fs::copy(&s_path, &d_path)
                .map_err(|e| format!("Copy failed ({}): {}", s_path.display(), e))?;
            count += 1;
        }
    }
    Ok(count)
}

fn is_same_or_descendant(src_dir: &Path, dest_dir: &Path) -> bool {
    let s = normalize_windows_path(&src_dir.to_string_lossy()).to_ascii_lowercase();
    let d = normalize_windows_path(&dest_dir.to_string_lossy()).to_ascii_lowercase();
    if d == s {
        return true;
    }
    let prefix = if s.ends_with('\\') || s.ends_with('/') {
        s
    } else {
        format!("{}{}", s, std::path::MAIN_SEPARATOR)
    };
    d.starts_with(&prefix)
}

pub fn copy_or_move_paths_in_background(
    sources: Vec<String>,
    dest_dir: PathBuf,
    is_cut: bool,
    db_path: PathBuf,
    tx: Sender<BgEvent>,
) {
    thread::spawn(move || {
        if !dest_dir.exists() || !dest_dir.is_dir() {
            let _ = tx.send(BgEvent::StatusMessage(format!(
                "Destination folder not found: {}",
                dest_dir.display()
            )));
            return;
        }

        let db = Database::open(&db_path).ok();
        let mut db_mut = db;
        let verb = if is_cut { "Moving" } else { "Copying" };
        let total = sources.len();
        let mut ok_count = 0usize;
        let mut last_err: Option<String> = None;
        let now = chrono::Utc::now().timestamp();

        for (idx, src_str) in sources.iter().enumerate() {
            let src = PathBuf::from(src_str);
            if !src.exists() {
                last_err = Some(format!("Source missing: {}", src_str));
                continue;
            }
            let Some(name_os) = src.file_name() else {
                continue;
            };
            let name = name_os.to_string_lossy().to_string();

            if src.is_dir() && is_same_or_descendant(&src, &dest_dir) {
                last_err = Some(format!("Cannot {} '{}' into itself.", verb.to_lowercase(), name));
                continue;
            }

            let _ = tx.send(BgEvent::FileOpProgress(format!(
                "{} '{}' ({}/{})...",
                verb,
                name,
                idx + 1,
                total
            )));

            // Moving into the exact same parent directory is a no-op
            if is_cut {
                if let Some(src_parent) = src.parent() {
                    if normalize_windows_path(&src_parent.to_string_lossy())
                        .eq_ignore_ascii_case(&normalize_windows_path(&dest_dir.to_string_lossy()))
                    {
                        continue;
                    }
                }
            }

            let target = unique_dest_path(&dest_dir, &name);
            let op_res: Result<(), String> = if is_cut {
                match fs::rename(&src, &target) {
                    Ok(()) => Ok(()),
                    Err(_) => {
                        // Cross-drive move fallback: copy then remove
                        if src.is_dir() {
                            copy_dir_recursive(&src, &target)
                                .and_then(|_| fs::remove_dir_all(&src).map_err(|e| e.to_string()))
                        } else {
                            fs::copy(&src, &target)
                                .map_err(|e| e.to_string())
                                .and_then(|_| fs::remove_file(&src).map_err(|e| e.to_string()))
                        }
                    }
                }
            } else if src.is_dir() {
                copy_dir_recursive(&src, &target).map(|_| ())
            } else {
                fs::copy(&src, &target)
                    .map(|_| ())
                    .map_err(|e| format!("Copy failed ({}): {}", name, e))
            };

            match op_res {
                Ok(()) => {
                    ok_count += 1;
                    if let Some(ref mut d) = db_mut {
                        if is_cut {
                            let _ = d.delete_by_path(src_str);
                        }
                        if let Some(row) = build_index_tuple(&target, now) {
                            let _ = d.upsert_file_batch(&[row]);
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        let msg = if let Some(err) = last_err {
            if ok_count > 0 {
                format!(
                    "{} {} item(s) completed with warning: {}",
                    if is_cut { "Moved" } else { "Copied" },
                    ok_count,
                    err
                )
            } else {
                err
            }
        } else {
            format!(
                "{} {} item(s) to {}",
                if is_cut { "Moved" } else { "Copied" },
                ok_count,
                dest_dir.display()
            )
        };

        let _ = tx.send(BgEvent::FileOpFinished {
            message: msg,
            dest_dir: normalize_windows_path(&dest_dir.to_string_lossy()),
        });
    });
}

pub fn open_properties_dialog(path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[repr(C)]
        struct SHELLEXECUTEINFOW {
            cb_size: u32,
            f_mask: u32,
            hwnd: *mut c_void,
            lp_verb: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show: i32,
            h_inst_app: *mut c_void,
            lp_id_list: *mut c_void,
            lp_class: *const u16,
            hkey_class: *mut c_void,
            dw_hot_key: u32,
            h_icon_or_monitor: *mut c_void,
            h_process: *mut c_void,
        }

        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteExW(pExecInfo: *mut SHELLEXECUTEINFOW) -> i32;
        }

        const SEE_MASK_INVOKEIDLIST: u32 = 0x0000_000C;
        const SW_SHOW: i32 = 5;

        let verb_w = to_wide_null("properties");
        let file_w = to_wide_null(path);

        let mut sei = SHELLEXECUTEINFOW {
            cb_size: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            f_mask: SEE_MASK_INVOKEIDLIST,
            hwnd: std::ptr::null_mut(),
            lp_verb: verb_w.as_ptr(),
            lp_file: file_w.as_ptr(),
            lp_parameters: std::ptr::null(),
            lp_directory: std::ptr::null(),
            n_show: SW_SHOW,
            h_inst_app: std::ptr::null_mut(),
            lp_id_list: std::ptr::null_mut(),
            lp_class: std::ptr::null(),
            hkey_class: std::ptr::null_mut(),
            dw_hot_key: 0,
            h_icon_or_monitor: std::ptr::null_mut(),
            h_process: std::ptr::null_mut(),
        };

        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok != 0 {
            Ok(())
        } else {
            Err(format!("Could not open Windows Properties for {}", path))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("Windows Properties dialog is only available on Windows.".to_string())
    }
}

pub fn open_terminal_here(dir: &str) -> Result<(), String> {
    if cfg!(windows) {
        let escaped = dir.replace('\'', "''");
        let cmd_str = format!("Set-Location -LiteralPath '{}'", escaped);
        std::process::Command::new("powershell.exe")
            .args(["-NoExit", "-Command", &cmd_str])
            .spawn()
            .map_err(|e| format!("Could not launch PowerShell: {}", e))?;
        Ok(())
    } else {
        std::process::Command::new("x-terminal-emulator")
            .current_dir(dir)
            .spawn()
            .map_err(|e| format!("Could not launch terminal: {}", e))?;
        Ok(())
    }
}

pub fn set_clipboard_files(paths: &[String]) {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[repr(C)]
        struct DROPFILES {
            p_files: u32,
            pt_x: i32,
            pt_y: i32,
            f_nc: i32,
            f_wide: i32,
        }

        #[link(name = "user32")]
        extern "system" {
            fn OpenClipboard(hWndNewOwner: *mut c_void) -> i32;
            fn CloseClipboard() -> i32;
            fn EmptyClipboard() -> i32;
            fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
            fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
            fn GlobalUnlock(hMem: *mut c_void) -> i32;
            fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
        }

        const CF_HDROP: u32 = 15;
        const GHND: u32 = 0x0042;

        if paths.is_empty() {
            return;
        }

        let mut wide_list: Vec<u16> = Vec::new();
        for p in paths {
            wide_list.extend(p.encode_utf16());
            wide_list.push(0);
        }
        wide_list.push(0);

        let header_size = std::mem::size_of::<DROPFILES>();
        let total_bytes = header_size + wide_list.len() * 2;

        unsafe {
            let hmem = GlobalAlloc(GHND, total_bytes);
            if hmem.is_null() {
                return;
            }
            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                GlobalFree(hmem);
                return;
            }

            let header = DROPFILES {
                p_files: header_size as u32,
                pt_x: 0,
                pt_y: 0,
                f_nc: 0,
                f_wide: 1,
            };
            std::ptr::copy_nonoverlapping(&header as *const DROPFILES as *const u8, ptr, header_size);
            std::ptr::copy_nonoverlapping(
                wide_list.as_ptr() as *const u8,
                ptr.add(header_size),
                wide_list.len() * 2,
            );
            GlobalUnlock(hmem);

            if OpenClipboard(std::ptr::null_mut()) != 0 {
                EmptyClipboard();
                if SetClipboardData(CF_HDROP, hmem).is_null() {
                    GlobalFree(hmem);
                }
                CloseClipboard();
            } else {
                GlobalFree(hmem);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = paths;
    }
}

pub fn get_clipboard_files() -> Vec<String> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[link(name = "user32")]
        extern "system" {
            fn OpenClipboard(hWndNewOwner: *mut c_void) -> i32;
            fn CloseClipboard() -> i32;
            fn GetClipboardData(uFormat: u32) -> *mut c_void;
        }

        #[link(name = "shell32")]
        extern "system" {
            fn DragQueryFileW(
                hDrop: *mut c_void,
                iFile: u32,
                lpszFile: *mut u16,
                cch: u32,
            ) -> u32;
        }

        const CF_HDROP: u32 = 15;
        let mut out = Vec::new();

        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return out;
            }
            let hdrop = GetClipboardData(CF_HDROP);
            if !hdrop.is_null() {
                let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
                for idx in 0..count {
                    let len = DragQueryFileW(hdrop, idx, std::ptr::null_mut(), 0);
                    if len > 0 {
                        let mut buf = vec![0u16; len as usize + 1];
                        let copied = DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), buf.len() as u32);
                        if copied > 0 {
                            out.push(String::from_utf16_lossy(&buf[..copied as usize]));
                        }
                    }
                }
            }
            CloseClipboard();
        }
        out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_cmp_orders_numbers_like_windows_explorer() {
        let mut items = vec!["clip10.mp4", "clip2.mp4", "Clip1.mp4", "clip02.mp4"];
        items.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            items,
            vec!["Clip1.mp4", "clip2.mp4", "clip02.mp4", "clip10.mp4"]
        );
    }

    #[test]
    fn path_normalization_and_parents_match_windows_rules() {
        if cfg!(windows) {
            assert_eq!(normalize_windows_path("e:"), r"E:\");
            assert_eq!(normalize_windows_path(r"E:\Videos\"), r"E:\Videos");
            assert_eq!(
                normalize_windows_path("e:/dev/hanap/"),
                r"E:\dev\hanap"
            );

            assert_eq!(
                parent_of_path(r"E:\dev\hanap"),
                Some(r"E:\dev".to_string())
            );
            assert_eq!(parent_of_path(r"E:\dev"), Some(r"E:\".to_string()));
            assert_eq!(parent_of_path(r"E:\"), None);

            assert_eq!(
                path_breadcrumbs(r"E:\dev\hanap"),
                vec![
                    (r"E:\".to_string(), r"E:\".to_string()),
                    ("dev".to_string(), r"E:\dev".to_string()),
                    ("hanap".to_string(), r"E:\dev\hanap".to_string()),
                ]
            );
        }
    }

    #[test]
    fn create_folder_and_rename_in_temp_dir() {
        let base = std::env::temp_dir().join(format!(
            "hanap_win_fs_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let f1 = create_new_folder(&base).unwrap();
        assert_eq!(f1.file_name().unwrap().to_str().unwrap(), "New folder");

        let f2 = create_new_folder(&base).unwrap();
        assert_eq!(f2.file_name().unwrap().to_str().unwrap(), "New folder (2)");

        let renamed = rename_entry(&f2, "Renamed Folder").unwrap();
        assert!(renamed.exists());
        assert_eq!(
            renamed.file_name().unwrap().to_str().unwrap(),
            "Renamed Folder"
        );
        assert!(rename_entry(&f1, "bad:name").is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
