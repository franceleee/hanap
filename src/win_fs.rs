use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use crossbeam_channel::Sender;
use notify::{EventKind, RecursiveMode, Watcher};
use walkdir::WalkDir;

use crate::db::Database;
use crate::drive_release::HeldWatcher;
use crate::models::{BgEvent, ConflictResolution, FileRecord, FileTransferProgress};
use crate::scanner::build_index_tuple;
use crate::util::{classify_extension, extract_drive_label};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    /// USB sticks and disks, memory cards, discs and mounted disk images.
    pub can_eject: bool,
    /// The drive is there but empty: ejected and still plugged in, or a slot without a card.
    pub no_media: bool,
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

    /// Shown instead of the free space when there is nothing to read.
    pub fn empty_text(&self) -> &'static str {
        match (self.no_media, self.kind) {
            (true, DriveKind::Optical) => "No disc inside",
            (true, _) => "Empty or ejected. Safe to unplug.",
            _ => "Drive not ready",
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

/// The letter of a path such as `d:\folder`, in upper case. None for network paths.
pub fn drive_letter(path: &str) -> Option<char> {
    let mut chars = path.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    (letter.is_ascii_uppercase() && chars.next() == Some(':')).then_some(letter)
}

/// True for a whole drive (`D:\`), not a folder on it.
pub fn is_drive_root(path: &str) -> bool {
    drive_letter(path).is_some() && matches!(&path[2..], "" | "\\" | "/")
}

/// True for the drive Windows runs from.
pub fn is_windows_drive(root: &str) -> bool {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    drive_letter(root) == drive_letter(&windows)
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
            can_eject: false,
            no_media: false,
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
pub fn is_optical(letter: char) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_CDROM: u32 = 5;
    unsafe { GetDriveTypeW(to_wide_null(&format!(r"{}:\", letter)).as_ptr()) == DRIVE_CDROM }
}

/// USB, FireWire, memory card or a mounted disk image can be ejected, a disk inside the PC cannot.
#[cfg(windows)]
fn is_external_disk(letter: char) -> bool {
    const EXTERNAL: [u32; 5] = [4, 7, 12, 13, 15];
    disk_bus(letter).is_some_and(|bus| EXTERNAL.contains(&bus))
}

/// Asks how a disk is connected (Windows' STORAGE_BUS_TYPE numbers). Needs no admin rights.
#[cfg(windows)]
pub fn disk_bus(letter: char) -> Option<u32> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16, access: u32, share: u32, security: *const c_void, create: u32,
            flags: u32, template: *mut c_void,
        ) -> *mut c_void;
        fn DeviceIoControl(
            device: *mut c_void, code: u32, input: *const c_void, in_size: u32,
            output: *mut c_void, out_size: u32, returned: *mut u32, overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }
    const SHARE_READ_WRITE: u32 = 0x3;
    const OPEN_EXISTING: u32 = 3;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    // STORAGE_DEVICE_DESCRIPTOR: the kind of connection is the 8th 32-bit number.
    const BUS_TYPE: usize = 7;
    let path = to_wide_null(&format!(r"\\.\{}:", letter));
    unsafe {
        let device = CreateFileW(
            path.as_ptr(), 0, SHARE_READ_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut(),
        );
        if device as isize == -1 {
            return None;
        }
        let query = [0u32; 3];
        let mut answer = [0u32; 256];
        let mut got = 0u32;
        let ok = DeviceIoControl(
            device,
            IOCTL_STORAGE_QUERY_PROPERTY,
            query.as_ptr() as *const c_void,
            std::mem::size_of_val(&query) as u32,
            answer.as_mut_ptr() as *mut c_void,
            std::mem::size_of_val(&answer) as u32,
            &mut got,
            std::ptr::null_mut(),
        );
        CloseHandle(device);
        (ok != 0 && got as usize > BUS_TYPE * 4).then_some(answer[BUS_TYPE])
    }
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

            let is_ready = vol_ok || space_ok;
            drives.push(DriveInfo {
                root_path,
                letter,
                volume_name,
                kind,
                total_bytes: if space_ok { total } else { 0 },
                free_bytes: if space_ok { avail } else { 0 },
                is_ready,
                can_eject: matches!(kind, DriveKind::Removable | DriveKind::Optical)
                    || (kind == DriveKind::Fixed && is_external_disk(ch)),
                no_media: !is_ready
                    && matches!(kind, DriveKind::Removable | DriveKind::Optical)
                    && crate::eject::has_no_media(ch),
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

pub fn detect_transfer_conflicts(
    sources: &[String],
    dest_dir: &Path,
    is_cut: bool,
) -> Vec<String> {
    let mut conflicts = Vec::new();
    let dest_norm = normalize_windows_path(&dest_dir.to_string_lossy());
    for src_str in sources {
        let src = Path::new(src_str);
        if !src.exists() {
            continue;
        }
        let Some(name_os) = src.file_name() else {
            continue;
        };
        if src.is_dir() && is_same_or_descendant(src, dest_dir) {
            continue;
        }
        if is_cut {
            if let Some(src_parent) = src.parent() {
                if normalize_windows_path(&src_parent.to_string_lossy())
                    .eq_ignore_ascii_case(&dest_norm)
                {
                    continue;
                }
            }
        }
        let target = dest_dir.join(name_os);
        // Pasting onto itself is not a conflict: it becomes "name - Copy", as in Explorer.
        if target.exists() && !is_same_or_descendant(&target, src) {
            conflicts.push(src_str.clone());
        }
    }
    conflicts
}

fn calc_total_transfer_bytes(sources: &[String]) -> u64 {
    let mut total = 0u64;
    for s in sources {
        let p = Path::new(s);
        if !p.exists() {
            continue;
        }
        if p.is_file() {
            if let Ok(m) = fs::metadata(p) {
                total = total.saturating_add(m.len());
            }
        } else if p.is_dir() {
            for entry in WalkDir::new(p).into_iter().flatten() {
                if entry.file_type().is_file() {
                    if let Ok(m) = entry.metadata() {
                        total = total.saturating_add(m.len());
                    }
                }
            }
        }
    }
    total
}

struct TransferCtx<'a> {
    op_label: &'a str,
    items_done: usize,
    items_total: usize,
    bytes_done: u64,
    bytes_total: u64,
    started: Instant,
    last_emit: Instant,
    cancel: &'a AtomicBool,
    tx: &'a Sender<BgEvent>,
}

impl<'a> TransferCtx<'a> {
    fn maybe_emit(&mut self, current_name: &str, force: bool) {
        if force || self.last_emit.elapsed() >= Duration::from_millis(90) {
            let elapsed = self.started.elapsed().as_secs_f64().max(0.001);
            let bps = self.bytes_done as f64 / elapsed;
            let _ = self.tx.send(BgEvent::FileTransferTick(FileTransferProgress {
                op_label: self.op_label.to_string(),
                current_name: current_name.to_string(),
                items_done: self.items_done,
                items_total: self.items_total,
                bytes_done: self.bytes_done,
                bytes_total: self.bytes_total,
                bytes_per_sec: bps,
            }));
            self.last_emit = Instant::now();
        }
    }
}

fn stream_copy_file(src: &Path, dst: &Path, tctx: &mut TransferCtx<'_>) -> Result<(), String> {
    let mut reader =
        fs::File::open(src).map_err(|e| format!("Open failed ({}): {}", src.display(), e))?;
    let mut writer =
        fs::File::create(dst).map_err(|e| format!("Create failed ({}): {}", dst.display(), e))?;
    let name = src
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut buf = vec![0u8; 256 * 1024];

    loop {
        if tctx.cancel.load(AtomicOrdering::Relaxed) {
            let _ = fs::remove_file(dst);
            return Err("Transfer cancelled by user.".to_string());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Read failed ({}): {}", name, e))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("Write failed ({}): {}", name, e))?;
        tctx.bytes_done = tctx.bytes_done.saturating_add(n as u64);
        tctx.maybe_emit(&name, false);
    }
    Ok(())
}

fn stream_copy_dir_recursive(
    src: &Path,
    dst: &Path,
    tctx: &mut TransferCtx<'_>,
) -> Result<(), String> {
    fs::create_dir_all(dst)
        .map_err(|e| format!("Create dir failed ({}): {}", dst.display(), e))?;
    let entries = fs::read_dir(src)
        .map_err(|e| format!("Read dir failed ({}): {}", src.display(), e))?;
    for entry_res in entries {
        if tctx.cancel.load(AtomicOrdering::Relaxed) {
            return Err("Transfer cancelled by user.".to_string());
        }
        let entry = entry_res.map_err(|e| e.to_string())?;
        let s_path = entry.path();
        let d_path = dst.join(entry.file_name());
        if s_path.is_dir() {
            stream_copy_dir_recursive(&s_path, &d_path, tctx)?;
        } else {
            stream_copy_file(&s_path, &d_path, tctx)?;
        }
    }
    Ok(())
}

pub fn run_file_transfer_in_background(
    sources: Vec<String>,
    dest_dir: PathBuf,
    is_cut: bool,
    resolutions: HashMap<String, ConflictResolution>,
    cancel: Arc<AtomicBool>,
    db_path: PathBuf,
    tx: Sender<BgEvent>,
) {
    thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Low);
        let dest_norm = normalize_windows_path(&dest_dir.to_string_lossy());
        if !dest_dir.exists() || !dest_dir.is_dir() {
            let _ = tx.send(BgEvent::FileTransferFinished {
                message: format!("Destination folder not found: {}", dest_dir.display()),
                dest_dir: dest_norm,
                moved_pairs: Vec::new(),
            });
            return;
        }

        let mut db_mut = Database::open(&db_path).ok();
        let op_label = if is_cut { "Moving" } else { "Copying" };
        let total_items = sources.len();
        let bytes_total = calc_total_transfer_bytes(&sources);
        let mut tctx = TransferCtx {
            op_label,
            items_done: 0,
            items_total: total_items,
            bytes_done: 0,
            bytes_total,
            started: Instant::now(),
            last_emit: Instant::now() - Duration::from_secs(1),
            cancel: &cancel,
            tx: &tx,
        };

        let mut ok_count = 0usize;
        let mut moved_pairs: Vec<(String, String)> = Vec::new();
        let mut last_err: Option<String> = None;
        let now = chrono::Utc::now().timestamp();

        for (idx, src_str) in sources.iter().enumerate() {
            if cancel.load(AtomicOrdering::Relaxed) {
                last_err = Some("Transfer cancelled by user.".to_string());
                break;
            }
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
                last_err = Some(format!(
                    "Cannot {} '{}' into itself.",
                    op_label.to_lowercase(),
                    name
                ));
                continue;
            }

            if is_cut {
                if let Some(src_parent) = src.parent() {
                    if normalize_windows_path(&src_parent.to_string_lossy())
                        .eq_ignore_ascii_case(&dest_norm)
                    {
                        continue;
                    }
                }
            }

            tctx.items_done = idx;
            tctx.maybe_emit(&name, true);

            let direct_target = dest_dir.join(&name);
            let target = if direct_target.exists() {
                // Replacing would first delete the target. Never when the source is it or inside it.
                let resolution = if is_same_or_descendant(&direct_target, &src) {
                    ConflictResolution::KeepBoth
                } else {
                    resolutions
                        .get(src_str)
                        .copied()
                        .unwrap_or(ConflictResolution::KeepBoth)
                };
                match resolution {
                    ConflictResolution::Skip => {
                        tctx.items_done = idx + 1;
                        continue;
                    }
                    ConflictResolution::Replace => {
                        if let Err(e) = permanent_delete(&direct_target) {
                            last_err = Some(e);
                            continue;
                        }
                        if let Some(ref d) = db_mut {
                            let _ = d.delete_by_path(&normalize_windows_path(
                                &direct_target.to_string_lossy(),
                            ));
                        }
                        direct_target
                    }
                    ConflictResolution::KeepBoth => unique_dest_path(&dest_dir, &name),
                }
            } else {
                direct_target
            };

            let op_res: Result<(), String> = if is_cut {
                match fs::rename(&src, &target) {
                    Ok(()) => {
                        if src.is_file() {
                            if let Ok(m) = fs::metadata(&target) {
                                tctx.bytes_done = tctx.bytes_done.saturating_add(m.len());
                            }
                        }
                        Ok(())
                    }
                    Err(_) => {
                        if src.is_dir() {
                            stream_copy_dir_recursive(&src, &target, &mut tctx)
                                .and_then(|_| fs::remove_dir_all(&src).map_err(|e| e.to_string()))
                        } else {
                            stream_copy_file(&src, &target, &mut tctx)
                                .and_then(|_| fs::remove_file(&src).map_err(|e| e.to_string()))
                        }
                    }
                }
            } else if src.is_dir() {
                stream_copy_dir_recursive(&src, &target, &mut tctx)
            } else {
                stream_copy_file(&src, &target, &mut tctx)
            };

            match op_res {
                Ok(()) => {
                    ok_count += 1;
                    let target_norm = normalize_windows_path(&target.to_string_lossy());
                    if is_cut {
                        moved_pairs.push((
                            normalize_windows_path(src_str),
                            target_norm.clone(),
                        ));
                    }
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
                    if cancel.load(AtomicOrdering::Relaxed) {
                        break;
                    }
                }
            }
            tctx.items_done = idx + 1;
            tctx.maybe_emit(&name, true);
        }

        let msg = if let Some(err) = last_err {
            if ok_count > 0 {
                format!(
                    "{} {} item(s) completed with notice: {}",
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

        let _ = tx.send(BgEvent::FileTransferFinished {
            message: msg,
            dest_dir: dest_norm,
            moved_pairs,
        });
    });
}

pub fn open_with_dialog(path: &str) -> Result<(), String> {
    if cfg!(windows) {
        std::process::Command::new("rundll32.exe")
            .args(["shell32.dll,OpenAs_RunDLL", path])
            .spawn()
            .map_err(|e| format!("Could not open 'Open with': {}", e))?;
        Ok(())
    } else {
        Err("'Open with' dialog is only available on Windows.".to_string())
    }
}

fn make_quiet_ps(script: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn compress_to_zip_in_background(
    sources: Vec<String>,
    dest_dir: PathBuf,
    tx: Sender<BgEvent>,
) {
    thread::spawn(move || {
        if sources.is_empty() {
            return;
        }
        let base_name = if sources.len() == 1 {
            Path::new(&sources[0])
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Archive")
                .to_string()
        } else {
            dest_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Archive")
                .to_string()
        };
        let zip_path = unique_dest_path(&dest_dir, &format!("{}.zip", base_name));
        let _ = tx.send(BgEvent::FileOpProgress(format!(
            "Compressing {} item(s) to {}...",
            sources.len(),
            zip_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        )));

        let quoted_srcs: Vec<String> = sources
            .iter()
            .map(|s| format!("'{}'", s.replace('\'', "''")))
            .collect();
        let zip_escaped = zip_path.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "Compress-Archive -LiteralPath @({}) -DestinationPath '{}' -Force",
            quoted_srcs.join(", "),
            zip_escaped
        );

        let msg = match make_quiet_ps(&ps).output() {
            Ok(out) if out.status.success() => format!(
                "Created archive {}",
                zip_path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            ),
            Ok(out) => format!(
                "Compress failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Err(e) => format!("Compress failed: {}", e),
        };

        let _ = tx.send(BgEvent::FileOpFinished {
            message: msg,
            dest_dir: normalize_windows_path(&dest_dir.to_string_lossy()),
        });
    });
}

pub fn extract_zip_in_background(zip_path: String, tx: Sender<BgEvent>) {
    thread::spawn(move || {
        let p = Path::new(&zip_path);
        let parent = p.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Extracted");
        let out_dir = unique_dest_path(&parent, stem);

        let _ = tx.send(BgEvent::FileOpProgress(format!(
            "Extracting {}...",
            p.file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        )));

        let zip_esc = zip_path.replace('\'', "''");
        let out_esc = out_dir.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            zip_esc, out_esc
        );

        let msg = match make_quiet_ps(&ps).output() {
            Ok(out) if out.status.success() => {
                format!("Extracted to {}", out_dir.display())
            }
            Ok(out) => format!(
                "Extract failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Err(e) => format!("Extract failed: {}", e),
        };

        let _ = tx.send(BgEvent::FileOpFinished {
            message: msg,
            dest_dir: normalize_windows_path(&parent.to_string_lossy()),
        });
    });
}

pub fn create_shortcut_in_dir(target_path: &str, dest_dir: &Path) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err("Shortcuts (.lnk) are only supported on Windows.".to_string());
    }
    let tp = Path::new(target_path);
    let stem = tp
        .file_stem()
        .or_else(|| tp.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("Item");
    let mut candidate = dest_dir.join(format!("{} - Shortcut.lnk", stem));
    let mut n = 2usize;
    while candidate.exists() {
        candidate = dest_dir.join(format!("{} - Shortcut ({}).lnk", stem, n));
        n += 1;
    }

    let lnk_esc = candidate.to_string_lossy().replace('\'', "''");
    let tgt_esc = target_path.replace('\'', "''");
    let work_esc = tp
        .parent()
        .map(|p| p.to_string_lossy().replace('\'', "''"))
        .unwrap_or_default();
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{}'); $s.TargetPath = '{}'; if ('{}') {{ $s.WorkingDirectory = '{}' }}; $s.Save()",
        lnk_esc, tgt_esc, work_esc, work_esc
    );

    let out = make_quiet_ps(&ps)
        .output()
        .map_err(|e| format!("Create shortcut failed: {}", e))?;
    if out.status.success() && candidate.exists() {
        Ok(candidate)
    } else {
        Err(format!(
            "Create shortcut failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn autocomplete_folder_paths(raw: &str, show_hidden: bool) -> Vec<String> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let norm = if cfg!(windows) {
        trimmed.replace('/', "\\")
    } else {
        trimmed.to_string()
    };

    let (parent_dir, prefix) = if norm.ends_with('\\') || norm.ends_with('/') {
        (PathBuf::from(&norm), String::new())
    } else {
        let p = Path::new(&norm);
        let par = p.parent().map(|x| x.to_path_buf()).unwrap_or_default();
        let pref = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        (par, pref)
    };

    if parent_dir.as_os_str().is_empty() || !parent_dir.is_dir() {
        return Vec::new();
    }

    let mut matches = Vec::new();
    for (name, full_path) in list_subdirectories(&parent_dir, show_hidden) {
        if prefix.is_empty() || name.to_ascii_lowercase().starts_with(&prefix) {
            matches.push(full_path);
            if matches.len() >= 12 {
                break;
            }
        }
    }
    matches
}

pub fn is_text_previewable(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "log"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "csv"
            | "ini"
            | "cfg"
            | "conf"
            | "rs"
            | "py"
            | "js"
            | "ts"
            | "jsx"
            | "tsx"
            | "html"
            | "css"
            | "sql"
            | "ps1"
            | "bat"
            | "cmd"
            | "sh"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "java"
            | "go"
            | "gitignore"
            | "gitattributes"
            | "env"
    )
}

pub fn read_text_preview(path: &Path, max_bytes: usize) -> Option<(String, bool)> {
    let mut f = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; max_bytes + 1];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    if buf.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    Some((text, truncated))
}

pub fn watch_single_folder(dir: &Path, tx: Sender<BgEvent>) -> Option<HeldWatcher> {
    if crate::drive_release::is_paused(&dir.to_string_lossy()) || !dir.exists() || !dir.is_dir() {
        return None;
    }
    let (raw_tx, raw_rx) = crossbeam_channel::unbounded::<notify::Event>();
    let mut watcher =
        notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
            if let Ok(ev) = res {
                let _ = raw_tx.send(ev);
            }
        })
        .ok()?;

    if watcher.watch(dir, RecursiveMode::NonRecursive).is_err() {
        return None;
    }

    thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Low);
        // [Claude] 1.0.14: a file being written (a download, a build) changes many times a
        // second; reload the folder at most once a second.
        const MIN_GAP: Duration = Duration::from_millis(1000);
        let mut last_sent: Option<std::time::Instant> = None;
        while let Ok(ev) = raw_rx.recv() {
            let relevant = matches!(
                ev.kind,
                EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_)
            );
            if !relevant {
                continue;
            }
            // Coalesce rapid bursts over ~250ms
            thread::sleep(Duration::from_millis(250));
            if let Some(t) = last_sent {
                let since = t.elapsed();
                if since < MIN_GAP {
                    thread::sleep(MIN_GAP - since);
                }
            }
            while raw_rx.try_recv().is_ok() {}
            last_sent = Some(std::time::Instant::now());
            if tx.send(BgEvent::ActiveDirChanged).is_err() {
                break;
            }
        }
    });

    Some(crate::drive_release::hold(watcher, vec![dir.to_path_buf()]))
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

/// Windows' own "has the clipboard changed" counter.
pub fn clipboard_sequence() -> u32 {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn GetClipboardSequenceNumber() -> u32;
        }
        unsafe { GetClipboardSequenceNumber() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// True when the clipboard holds files. Asks Windows without opening the clipboard, so it never
/// waits on another program that has it open ([Claude] 1.0.14: the Paste button used to open
/// the clipboard on every frame).
pub fn clipboard_has_files() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn IsClipboardFormatAvailable(format: u32) -> i32;
        }
        const CF_HDROP: u32 = 15;
        unsafe { IsClipboardFormatAvailable(CF_HDROP) != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// True when the files on the clipboard were Cut (here or in Explorer), so Paste should move them.
pub fn clipboard_prefers_move() -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[link(name = "user32")]
        extern "system" {
            fn OpenClipboard(hWndNewOwner: *mut c_void) -> i32;
            fn CloseClipboard() -> i32;
            fn GetClipboardData(uFormat: u32) -> *mut c_void;
            fn RegisterClipboardFormatW(name: *const u16) -> u32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
            fn GlobalUnlock(hMem: *mut c_void) -> i32;
        }

        let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
        unsafe {
            let format = RegisterClipboardFormatW(name.as_ptr());
            if format == 0 || OpenClipboard(std::ptr::null_mut()) == 0 {
                return false;
            }
            let mut effect = 0u32;
            let handle = GetClipboardData(format);
            if !handle.is_null() {
                let ptr = GlobalLock(handle) as *const u32;
                if !ptr.is_null() {
                    effect = ptr.read_unaligned();
                    GlobalUnlock(handle);
                }
            }
            CloseClipboard();
            effect & 2 != 0 // DROPEFFECT_MOVE
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Empties the clipboard (after cut files have been moved, as Explorer does).
pub fn clear_clipboard() {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[link(name = "user32")]
        extern "system" {
            fn OpenClipboard(hWndNewOwner: *mut c_void) -> i32;
            fn CloseClipboard() -> i32;
            fn EmptyClipboard() -> i32;
        }
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                EmptyClipboard();
                CloseClipboard();
            }
        }
    }
}

/// Puts files on the Windows clipboard so Hanap and Explorer can paste them.
pub fn set_clipboard_files(paths: &[String], cut: bool) -> Result<(), String> {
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
            fn RegisterClipboardFormatW(name: *const u16) -> u32;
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
            return Ok(());
        }
        let busy = || "Could not copy: the Windows clipboard is busy. Try again.".to_string();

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
                return Err(busy());
            }
            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                GlobalFree(hmem);
                return Err(busy());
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

            if OpenClipboard(std::ptr::null_mut()) == 0 {
                GlobalFree(hmem);
                return Err(busy());
            }
            EmptyClipboard();
            if SetClipboardData(CF_HDROP, hmem).is_null() {
                GlobalFree(hmem);
                CloseClipboard();
                return Err(busy());
            }
            // DROPEFFECT_MOVE for Cut, otherwise COPY | LINK, the same values Explorer writes.
            let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
            let format = RegisterClipboardFormatW(name.as_ptr());
            let mut flagged = false;
            let effect_mem = GlobalAlloc(GHND, 4);
            if format != 0 && !effect_mem.is_null() {
                let p = GlobalLock(effect_mem) as *mut u32;
                if !p.is_null() {
                    p.write_unaligned(if cut { 2 } else { 5 });
                    GlobalUnlock(effect_mem);
                    flagged = !SetClipboardData(format, effect_mem).is_null();
                }
            }
            if !flagged && !effect_mem.is_null() {
                GlobalFree(effect_mem);
            }
            CloseClipboard();
            if cut && !flagged {
                return Err("Cut could not be marked: pasting will copy instead of move.".to_string());
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (paths, cut);
        Ok(())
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

    fn transfer_and_wait(sources: Vec<String>, dest: &Path, base: &Path) {
        let mut res = HashMap::new();
        for s in &sources {
            res.insert(s.clone(), ConflictResolution::Replace);
        }
        let (tx, rx) = crossbeam_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        run_file_transfer_in_background(
            sources,
            dest.to_path_buf(),
            false,
            res,
            cancel,
            base.join("test.db"),
            tx,
        );
        loop {
            if let BgEvent::FileTransferFinished { .. } =
                rx.recv_timeout(Duration::from_secs(10)).unwrap()
            {
                break;
            }
        }
    }

    #[test]
    fn pasting_onto_itself_never_destroys_the_source() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("selfpaste-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("a").join("a")).unwrap();
        let file = base.join("one.txt");
        fs::write(&file, "keep me").unwrap();
        fs::write(base.join("a").join("a").join("deep.txt"), "deep").unwrap();

        // Copy and paste back into the same folder, even with Replace chosen.
        let same = vec![file.to_string_lossy().to_string()];
        assert!(detect_transfer_conflicts(&same, &base, false).is_empty());
        transfer_and_wait(same, &base, &base);
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep me");
        assert_eq!(fs::read_to_string(base.join("one - Copy.txt")).unwrap(), "keep me");

        // Copy a\a up one level: the folder it would replace contains the source.
        let inner = vec![base.join("a").join("a").to_string_lossy().to_string()];
        assert!(detect_transfer_conflicts(&inner, &base, false).is_empty());
        transfer_and_wait(inner, &base, &base);
        assert_eq!(fs::read_to_string(base.join("a").join("a").join("deep.txt")).unwrap(), "deep");
        assert!(base.join("a - Copy").join("deep.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    /// Overwrites the real clipboard, so it only runs when asked:
    /// cargo test clipboard_round_trip -- --ignored
    #[test]
    #[ignore]
    fn clipboard_round_trip() {
        let paths = vec![env!("CARGO_MANIFEST_DIR").to_string() + r"\Cargo.toml"];
        set_clipboard_files(&paths, true).unwrap();
        assert_eq!(get_clipboard_files(), paths);
        assert!(clipboard_prefers_move());
        set_clipboard_files(&paths, false).unwrap();
        assert!(!clipboard_prefers_move());
        clear_clipboard();
        assert!(get_clipboard_files().is_empty());
    }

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

    #[test]
    fn conflicts_autocomplete_text_preview_and_transfer_work() {
        let base = std::env::temp_dir().join(format!(
            "hanap_win_fs_ext_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let src_dir = base.join("src");
        let dst_dir = base.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        fs::create_dir_all(base.join("AlphaFolder")).unwrap();
        fs::create_dir_all(base.join("BetaFolder")).unwrap();

        let src_a = src_dir.join("hello.txt");
        let src_b = src_dir.join("second.txt");
        fs::write(&src_a, b"new content").unwrap();
        fs::write(&src_b, b"second content").unwrap();
        fs::write(dst_dir.join("hello.txt"), b"old content").unwrap();

        // Autocomplete
        let prefix = format!("{}\\al", normalize_windows_path(&base.to_string_lossy()));
        let sug = autocomplete_folder_paths(&prefix, false);
        assert_eq!(sug.len(), 1);
        assert!(sug[0].ends_with("AlphaFolder"));

        // Text preview
        assert!(is_text_previewable("rs"));
        assert!(!is_text_previewable("mp4"));
        let (preview, truncated) = read_text_preview(&src_a, 1024).unwrap();
        assert_eq!(preview, "new content");
        assert!(!truncated);

        // Conflict detection + streaming transfer
        let sources = vec![
            src_a.to_string_lossy().to_string(),
            src_b.to_string_lossy().to_string(),
        ];
        let conflicts = detect_transfer_conflicts(&sources, &dst_dir, false);
        assert_eq!(conflicts.len(), 1);

        let mut res = HashMap::new();
        res.insert(sources[0].clone(), ConflictResolution::Replace);
        let (tx, rx) = crossbeam_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        run_file_transfer_in_background(
            sources,
            dst_dir.clone(),
            false,
            res,
            cancel,
            base.join("test.db"),
            tx,
        );

        let mut finished = false;
        for _ in 0..50 {
            if let Ok(BgEvent::FileTransferFinished { .. }) =
                rx.recv_timeout(Duration::from_secs(2))
            {
                finished = true;
                break;
            }
        }
        assert!(finished);
        assert_eq!(
            fs::read_to_string(dst_dir.join("hello.txt")).unwrap(),
            "new content"
        );
        assert_eq!(
            fs::read_to_string(dst_dir.join("second.txt")).unwrap(),
            "second content"
        );

        let _ = fs::remove_dir_all(&base);
    }
}
