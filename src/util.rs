use std::path::Path;
use std::process::Command;

use chrono::{DateTime, Local, TimeZone};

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

pub fn open_file(path: &str) -> Result<(), String> {
    open::that(path).map_err(|e| format!("Could not open file: {}", e))
}

pub fn reveal_in_folder(path: &str) -> Result<(), String> {
    if cfg!(windows) {
        let arg = format!("/select,{}", path);
        Command::new("explorer")
            .arg(arg)
            .spawn()
            .map_err(|e| format!("Could not open Explorer: {}", e))?;
        Ok(())
    } else {
        let parent = Path::new(path)
            .parent()
            .unwrap_or_else(|| Path::new(path));
        open::that(parent).map_err(|e| format!("Could not open folder: {}", e))
    }
}

pub fn move_to_recycle_bin(path: &str) -> Result<(), String> {
    trash::delete(path).map_err(|e| format!("Could not move to Recycle Bin: {}", e))
}
