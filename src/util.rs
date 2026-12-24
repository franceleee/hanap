use std::path::Path;
use std::process::Command;

use chrono::{DateTime, Local, TimeZone};

use crate::models::{FileRecord, GroupBy};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn classify_extension(ext: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "folder";
    }
    match ext {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg" | "ts"
        | "m2ts" | "3gp" | "ogv" | "vob" => "video",

        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tiff" | "tif" | "ico" | "svg"
        | "heic" | "avif" => "image",

        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" | "aiff" => "audio",

        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "csv"
        | "json" | "xml" | "yaml" | "yml" | "sql" | "rs" | "py" | "js" | "ts_src" | "html"
        | "css" | "ini" | "toml" | "log" => "document",

        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" => "archive",

        _ => "other",
    }
}

pub fn extract_drive_label(path: &Path) -> String {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return format!("{}:", (bytes[0] as char).to_ascii_uppercase());
    }
    if s.starts_with('/') {
        return "/".to_string();
    }
    "LOCAL".to_string()
}

pub fn format_bytes(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;

    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

pub fn format_duration(seconds: Option<f64>) -> String {
    let Some(secs) = seconds else {
        return "—".to_string();
    };
    if secs < 0.0 || !secs.is_finite() {
        return "—".to_string();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

pub fn format_resolution(width: Option<i64>, height: Option<i64>) -> String {
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            let tag = if h >= 2160 {
                " 4K"
            } else if h >= 1440 {
                " 2K"
            } else if h >= 1080 {
                " HD"
            } else {
                ""
            };
            format!("{}x{}{}", w, h, tag)
        }
        _ => "—".to_string(),
    }
}

pub fn format_timestamp(ts: i64) -> String {
    if ts <= 0 {
        return "—".to_string();
    }
    let dt: Option<DateTime<Local>> = Local.timestamp_opt(ts, 0).single();
    match dt {
        Some(d) => d.format("%Y-%m-%d %H:%M").to_string(),
        None => "—".to_string(),
    }
}

pub fn group_label_for(rec: &FileRecord, group_by: GroupBy, now_ts: i64) -> String {
    match group_by {
        GroupBy::None => "All Items".to_string(),
        GroupBy::Drive => format!("Drive {}", rec.drive),
        GroupBy::Category => match rec.category.as_str() {
            "video" => "Videos".to_string(),
            "image" => "Images".to_string(),
            "audio" => "Audio".to_string(),
            "document" => "Documents".to_string(),
            "archive" => "Archives".to_string(),
            "folder" => "Folders".to_string(),
            _ => "Other".to_string(),
        },
        GroupBy::Duration => match rec.duration_sec {
            Some(d) if d >= 3600.0 => "Over 1 hour".to_string(),
            Some(d) if d >= 1200.0 => "20 – 60 min".to_string(),
            Some(d) if d >= 300.0 => "5 – 20 min".to_string(),
            Some(d) if d >= 60.0 => "1 – 5 min".to_string(),
            Some(_) => "Under 1 min".to_string(),
            None => "No video length".to_string(),
        },
        GroupBy::Size => {
            if rec.is_dir {
                "Folders".to_string()
            } else if rec.size_bytes >= 1_073_741_824 {
                "Huge (> 1 GB)".to_string()
            } else if rec.size_bytes >= 104_857_600 {
                "Large (100 MB – 1 GB)".to_string()
            } else if rec.size_bytes >= 10_485_760 {
                "Medium (10 – 100 MB)".to_string()
            } else if rec.size_bytes >= 1_048_576 {
                "Small (1 – 10 MB)".to_string()
            } else {
                "Tiny (< 1 MB)".to_string()
            }
        }
        GroupBy::Modified => {
            let age = (now_ts - rec.modified_ts).max(0);
            if age < 86_400 {
                "Today".to_string()
            } else if age < 7 * 86_400 {
                "This Week".to_string()
            } else if age < 30 * 86_400 {
                "This Month".to_string()
            } else if age < 365 * 86_400 {
                "This Year".to_string()
            } else {
                "Older".to_string()
            }
        }
    }
}

pub fn open_file(path: &str) -> Result<(), String> {
    open::that(path).map_err(|e| format!("Could not open file: {}", e))
}

/// Opens a folder or drive in Windows Explorer itself. Asking Windows to "open" it is not enough:
/// when Hanap is the default file manager that opens another Hanap window ([Claude] 1.0.23).
pub fn open_in_explorer(path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let win_path = path.trim().trim_matches('"').replace('/', "\\");
        if !Path::new(&win_path).is_dir() {
            return Err(format!("Not found (drive offline, or the folder was moved or deleted): {}", win_path));
        }
        Command::new("explorer.exe")
            .raw_arg(format!("\"{}\"", win_path))
            .spawn()
            .map_err(|e| format!("Could not open Explorer: {}", e))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        open::that(path).map_err(|e| format!("Could not open folder: {}", e))
    }
}

/// Opens Windows Explorer with the file selected.
/// The path is passed raw as `/select,"C:\path"`: Rust's normal argument quoting wraps the
/// whole `/select,...` in quotes when the path has spaces, which Explorer cannot read, so it
/// silently fell back to Documents. A missing file opens its folder (or reports an error)
/// instead of silently landing in Documents.
pub fn reveal_in_folder(path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let win_path = path.trim().trim_matches('"').replace('/', "\\");
        let p = Path::new(&win_path);
        if p.exists() {
            Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{}\"", win_path))
                .spawn()
                .map_err(|e| format!("Could not open Explorer: {}", e))?;
            return Ok(());
        }
        if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty() && d.exists()) {
            Command::new("explorer.exe")
                .arg(parent)
                .spawn()
                .map_err(|e| format!("Could not open Explorer: {}", e))?;
            return Err(format!(
                "File not found, opened its folder instead: {}",
                win_path
            ));
        }
        Err(format!(
            "Not found (drive offline, or the file was moved or deleted): {}",
            win_path
        ))
    }
    #[cfg(not(windows))]
    {
        let parent = Path::new(path)
            .parent()
            .unwrap_or_else(|| Path::new(path));
        open::that(parent).map_err(|e| format!("Could not open folder: {}", e))
    }
}

pub fn move_to_recycle_bin(path: &str) -> Result<(), String> {
    trash::delete(path).map_err(|e| format!("Could not move to Recycle Bin: {}", e))
}

/// Like run_reg, but a failed reg.exe call is an error (no silent "done").
fn reg_must(args: &[&str]) -> Result<(), String> {
    if run_reg(args)? {
        Ok(())
    } else {
        Err(format!("Windows registry change failed: reg {}", args.join(" ")))
    }
}

fn run_reg(args: &[&str]) -> Result<bool, String> {
    let mut cmd = Command::new("reg");
    cmd.args(args);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| format!("reg.exe failed: {}", e))?;
    Ok(out.status.success())
}

/// Registers "Open in Hanap" in Windows 10 Explorer right-click menus for folders,
/// folder backgrounds, and drives (user-only HKCU, no admin prompt required).
pub fn install_windows_context_menu() -> Result<String, String> {
    if !cfg!(windows) {
        return Err("Windows Explorer right-click menu is only available on Windows.".to_string());
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("Could not find hanap.exe path: {}", e))?
        .to_string_lossy()
        .to_string();

    let targets = [
        (r"HKCU\Software\Classes\Directory\shell\OpenInHanap", "%1"),
        (
            r"HKCU\Software\Classes\Directory\Background\shell\OpenInHanap",
            "%V",
        ),
        (r"HKCU\Software\Classes\Drive\shell\OpenInHanap", "%1"),
    ];

    let icon_val = format!("\"{}\",0", exe);
    for (key, arg_placeholder) in targets {
        let cmd_key = format!(r"{}\command", key);
        let cmd_val = format!("\"{}\" \"{}\"", exe, arg_placeholder);
        reg_must(&["add", key, "/ve", "/d", "Open in Hanap", "/f"])?;
        reg_must(&["add", key, "/v", "Icon", "/d", &icon_val, "/f"])?;
        reg_must(&["add", &cmd_key, "/ve", "/d", &cmd_val, "/f"])?;
    }

    Ok("Added 'Open in Hanap' to Windows Explorer right-click menus!".to_string())
}

pub fn remove_windows_context_menu() -> Result<String, String> {
    if !cfg!(windows) {
        return Err("Windows Explorer right-click menu is only available on Windows.".to_string());
    }
    let keys = [
        r"HKCU\Software\Classes\Directory\shell\OpenInHanap",
        r"HKCU\Software\Classes\Directory\Background\shell\OpenInHanap",
        r"HKCU\Software\Classes\Drive\shell\OpenInHanap",
    ];
    for key in keys {
        let _ = run_reg(&["delete", key, "/f"]);
    }
    Ok("Removed 'Open in Hanap' from Windows Explorer right-click menus.".to_string())
}

pub fn is_windows_context_menu_installed() -> bool {
    if !cfg!(windows) {
        return false;
    }
    run_reg(&[
        "query",
        r"HKCU\Software\Classes\Directory\shell\OpenInHanap",
    ])
    .unwrap_or(false)
}

pub fn open_recycle_bin() -> Result<(), String> {
    if cfg!(windows) {
        Command::new("explorer.exe")
            .arg("shell:RecycleBinFolder")
            .spawn()
            .map_err(|e| format!("Could not open Recycle Bin: {}", e))?;
        Ok(())
    } else {
        Err("Recycle Bin is only available on Windows.".to_string())
    }
}

/// Per-user key Windows uses for Win+E ("This PC" / Quick access window).
const WIN_E_CLSID_KEY: &str = r"HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";

/// Deletes a registry key only when it has no values and no subkeys.
fn delete_key_if_empty(key: &str) {
    let mut q = Command::new("reg");
    q.args(["query", key, "/s"]);
    #[cfg(windows)]
    {
        q.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(out) = q.output() else { return };
    if !out.status.success() {
        return;
    }
    let body = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = body.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    // An empty key lists only its own name.
    if lines.len() <= 1 {
        let _ = run_reg(&["delete", key, "/f"]);
    }
}

fn win_e_points_to_hanap() -> bool {
    let mut cmd = Command::new("reg");
    cmd.args(["query", &format!(r"{}\shell\opennewwindow\command", WIN_E_CLSID_KEY), "/ve"]);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            (!exe.is_empty() && text.contains(&exe)) || text.contains("hanap")
        }
        _ => false,
    }
}

/// Sets Hanap as the per-user default handler for folders and drives (no admin required).
/// Special CLSIDs (`::{...}` / `shell:`) are passed back to explorer.exe in `main.rs`.
pub fn install_default_file_manager() -> Result<String, String> {
    if !cfg!(windows) {
        return Err("Default File Manager integration is only available on Windows.".to_string());
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("Could not find hanap.exe path: {}", e))?
        .to_string_lossy()
        .to_string();

    let cmd_val = format!("\"{}\" \"%1\"", exe);
    for class in ["Directory", "Drive"] {
        let shell_key = format!(r"HKCU\Software\Classes\{}\shell", class);
        let open_key = format!(r"{}\open", shell_key);
        let cmd_key = format!(r"{}\command", open_key);

        reg_must(&["add", &shell_key, "/ve", "/d", "open", "/f"])?;
        reg_must(&["add", &open_key, "/ve", "/d", "Open in Hanap", "/f"])?;
        reg_must(&["add", &cmd_key, "/ve", "/d", &cmd_val, "/f"])?;
        reg_must(&["add", &cmd_key, "/v", "DelegateExecute", "/d", "", "/f"])?;
    }

    // Win+E (and the taskbar's This PC / Quick access launch) goes through this per-user key.
    let wine_cmd = format!(r"{}\shell\opennewwindow\command", WIN_E_CLSID_KEY);
    reg_must(&["add", &wine_cmd, "/ve", "/d", &format!("\"{}\"", exe), "/f"])?;
    reg_must(&["add", &wine_cmd, "/v", "DelegateExecute", "/d", "", "/f"])?;

    Ok("Hanap is now set as your default handler for folders, drives and Win+E.".to_string())
}

pub fn restore_windows_explorer_default() -> Result<String, String> {
    if !cfg!(windows) {
        return Err("Default File Manager integration is only available on Windows.".to_string());
    }
    for class in ["Directory", "Drive"] {
        let shell_key = format!(r"HKCU\Software\Classes\{}\shell", class);
        let open_key = format!(r"{}\open", shell_key);
        let _ = run_reg(&["delete", &shell_key, "/ve", "/f"]);
        let _ = run_reg(&["delete", &open_key, "/f"]);
    }
    // Only remove the Win+E key when it points at Hanap (never touch another tool's setting).
    let mut note = String::new();
    if win_e_points_to_hanap() {
        let _ = run_reg(&["delete", &format!(r"{}\shell\opennewwindow", WIN_E_CLSID_KEY), "/f"]);
        // Remove the now-empty parent keys too, but only if nothing else lives in them.
        delete_key_if_empty(&format!(r"{}\shell", WIN_E_CLSID_KEY));
        delete_key_if_empty(WIN_E_CLSID_KEY);
    } else if run_reg(&["query", &format!(r"{}\shell\opennewwindow\command", WIN_E_CLSID_KEY), "/ve"]).unwrap_or(false) {
        note = " Win+E points to another program, so it was left as is.".to_string();
    }
    Ok(format!("Restored Windows Explorer as default handler for folders and drives.{}", note))
}

pub fn is_default_file_manager_installed() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let mut cmd = Command::new("reg");
    cmd.args([
        "query",
        r"HKCU\Software\Classes\Directory\shell\open\command",
        "/ve",
    ]);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(out) = cmd.output() else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    text.contains("hanap")
}

/// How much a Hanap worker thread may compete with the window ([Claude] 1.0.14).
#[derive(Clone, Copy)]
pub enum WorkPriority {
    /// Long jobs nobody waits on (indexing, duplicate scan, folder sizes, video previews): the
    /// same priority as an ordinary program, below the window. (Windows background mode starved
    /// a scan almost completely while the CPU was full, so it is not used.)
    Background,
    /// Work the user sees but that should still give way to the window (thumbnails, copies).
    Low,
}

/// Lowers the calling thread. Hanap runs Above Normal, and every thread inherits that, so
/// without this the background work competed with the window for the CPU.
pub fn lower_this_thread(priority: WorkPriority) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
            THREAD_PRIORITY_LOWEST,
        };
        // Hanap's process is Above Normal: LOWEST lands at an ordinary program's level.
        let level = match priority {
            WorkPriority::Background => THREAD_PRIORITY_LOWEST,
            WorkPriority::Low => THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), level);
    }
    #[cfg(not(windows))]
    let _ = priority;
}

/// Raises the window's own thread above Hanap's other threads.
pub fn raise_ui_thread() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}
