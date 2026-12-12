//! [Claude] 1.0.16: folder covers. A folder shows one picture from inside it on its front, so
//! you can tell what it holds without opening it. Which picture:
//!   1. the one Franz picked with "Use as Folder Cover" (config.folder_cover_choices),
//!   2. else the first picture or video frame (by name) directly in the folder,
//!   3. else the first one in its subfolders, one level down and no deeper.
//! Found on a worker thread: the index first (it already knows the video frames the preview
//! scan saved), then the disk for folders the index does not cover, except on Archive drives,
//! which are never woken for this. The picture itself is loaded by the normal thumbnail loader,
//! so a picture already shown in a view or the Preview is not decoded again.

use std::path::{Path, PathBuf};

use crossbeam_channel::{Receiver, Sender};

use crate::db::Database;

/// Pictures the thumbnail loader can decode (image crate features: jpeg, png, webp, bmp).
pub const PICTURE_EXTS: &[&str] = &["jpg", "jpeg", "jfif", "png", "webp", "bmp"];

/// Subfolders looked at per folder (sorted by name), so a folder with thousands stays quick.
const MAX_SUBFOLDERS: usize = 64;
/// Entries read per folder on disk.
const MAX_ENTRIES: usize = 5000;

pub fn is_picture_ext(ext: &str) -> bool {
    let e = ext.trim_start_matches('.');
    PICTURE_EXTS.iter().any(|p| p.eq_ignore_ascii_case(e))
}

fn ext_of(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// True when a file can be a folder's cover: a picture Hanap can show, or a video.
pub fn can_be_cover(category: &str, ext: &str) -> bool {
    category == "video" || (category == "image" && is_picture_ext(ext))
}

/// The key a folder is stored under (lower case, no trailing slash, except a drive root).
pub fn cover_key(folder: &str) -> String {
    let t = folder.trim().trim_end_matches(['\\', '/']);
    if t.ends_with(':') {
        format!("{}\\", t).to_lowercase()
    } else {
        t.to_lowercase()
    }
}

pub struct CoverJob {
    pub folder: String,
    pub gen: u64,
    /// The picture or video Franz picked for this folder, if any.
    pub custom: Option<String>,
    /// On an Archive drive: the index only, never the disk.
    pub archive: bool,
    pub db_path: PathBuf,
}

/// Where the cover picture is: an image file, or the saved frame of a video. None: no cover.
pub type CoverResult = (String, u64, Option<String>);

pub fn find_cover(job: &CoverJob, db: Option<&Database>) -> Option<String> {
    if let Some(c) = &job.custom {
        if let Some(p) = picture_for(c, job.archive, db) {
            return Some(p);
        }
    }
    if let Some(d) = db {
        if let Some(p) = d.cover_in_folder(&job.folder) {
            return Some(p);
        }
    }
    let on_disk = !job.archive && Path::new(&job.folder).is_dir();
    if on_disk {
        if let Some(p) = first_picture_on_disk(Path::new(&job.folder)) {
            return Some(p);
        }
    }
    // One level down: subfolders by name, the first that has a picture.
    let subs: Vec<String> = if on_disk {
        subfolders_on_disk(Path::new(&job.folder))
    } else {
        db.map(|d| d.subfolders_in_index(&job.folder, MAX_SUBFOLDERS))
            .unwrap_or_default()
    };
    for sub in subs {
        if let Some(p) = db.and_then(|d| d.cover_in_folder(&sub)) {
            return Some(p);
        }
        if on_disk {
            if let Some(p) = first_picture_on_disk(Path::new(&sub)) {
                return Some(p);
            }
        }
    }
    None
}

/// The picture to show for a chosen cover file: the file itself, or a video's saved frame.
fn picture_for(file: &str, archive: bool, db: Option<&Database>) -> Option<String> {
    let ext = ext_of(file);
    if is_picture_ext(&ext) {
        return (archive || Path::new(file).is_file()).then(|| file.to_string());
    }
    let thumb = db?.video_frame_for(file)?;
    Path::new(&thumb).is_file().then_some(thumb)
}

fn first_picture_on_disk(dir: &Path) -> Option<String> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(String, PathBuf)> = None;
    for entry in rd.take(MAX_ENTRIES).flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !is_picture_ext(&ext_of(&name)) {
            continue;
        }
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        if crate::win_fs::is_hidden_or_system(&entry.path()) {
            continue;
        }
        let key = name.to_lowercase();
        if best.as_ref().map_or(true, |(b, _)| key < *b) {
            best = Some((key, entry.path()));
        }
    }
    best.map(|(_, p)| crate::win_fs::normalize_windows_path(&p.to_string_lossy()))
}

fn subfolders_on_disk(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut subs: Vec<(String, PathBuf)> = rd
        .take(MAX_ENTRIES)
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter(|e| !crate::win_fs::is_hidden_or_system(&e.path()))
        .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
        .collect();
    subs.sort();
    subs.truncate(MAX_SUBFOLDERS);
    subs.into_iter()
        .map(|(_, p)| crate::win_fs::normalize_windows_path(&p.to_string_lossy()))
        .collect()
}

/// One low-priority worker that finds covers; answers arrive through try_recv.
pub struct CoverFinder {
    tx: Sender<CoverJob>,
    rx: Receiver<CoverResult>,
}

impl CoverFinder {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, job_rx) = crossbeam_channel::unbounded::<CoverJob>();
        let (res_tx, rx) = crossbeam_channel::unbounded::<CoverResult>();
        std::thread::spawn(move || {
            crate::util::lower_this_thread(crate::util::WorkPriority::Low);
            let mut db: Option<(PathBuf, Database)> = None;
            while let Ok(job) = job_rx.recv() {
                let stale = db.as_ref().map_or(true, |(p, _)| *p != job.db_path);
                if stale {
                    db = Database::open(&job.db_path).ok().map(|d| (job.db_path.clone(), d));
                }
                let found = find_cover(&job, db.as_ref().map(|(_, d)| d));
                if res_tx.send((job.folder, job.gen, found)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { tx, rx }
    }

    pub fn request(&self, job: CoverJob) {
        let _ = self.tx.send(job);
    }

    pub fn try_recv(&self) -> Option<CoverResult> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hanap_cover_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn job(dir: &Path, custom: Option<String>, archive: bool) -> CoverJob {
        CoverJob {
            folder: crate::win_fs::normalize_windows_path(&dir.to_string_lossy()),
            gen: 0,
            custom,
            archive,
            db_path: dir.join("unused.db"),
        }
    }

    fn name_of(p: &Option<String>) -> String {
        p.as_deref()
            .and_then(|s| Path::new(s).file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    #[test]
    fn own_pictures_first_then_one_level_down_never_two() {
        let dir = temp_dir("levels");
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.join("a_sub/deeper")).unwrap();
        std::fs::write(dir.join("a_sub/deeper/far.png"), "x").unwrap();
        // Two levels down only: no cover.
        assert_eq!(find_cover(&job(&dir, None, false), None), None);
        // One level down: found.
        std::fs::create_dir_all(dir.join("b_sub")).unwrap();
        std::fs::write(dir.join("b_sub/near.jpg"), "x").unwrap();
        assert_eq!(name_of(&find_cover(&job(&dir, None, false), None)), "near.jpg");
        // A picture of its own wins over subfolders; the first by name is used.
        std::fs::write(dir.join("z_own.webp"), "x").unwrap();
        std::fs::write(dir.join("B_own.PNG"), "x").unwrap();
        assert_eq!(name_of(&find_cover(&job(&dir, None, false), None)), "B_own.PNG");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chosen_cover_wins_and_archive_drives_are_not_read() {
        let dir = temp_dir("choice");
        std::fs::write(dir.join("a.png"), "x").unwrap();
        std::fs::write(dir.join("chosen.jpg"), "x").unwrap();
        let chosen = crate::win_fs::normalize_windows_path(&dir.join("chosen.jpg").to_string_lossy());
        assert_eq!(name_of(&find_cover(&job(&dir, Some(chosen.clone()), false), None)), "chosen.jpg");
        // A chosen file that is gone falls back to the automatic cover.
        let gone = crate::win_fs::normalize_windows_path(&dir.join("gone.jpg").to_string_lossy());
        assert_eq!(name_of(&find_cover(&job(&dir, Some(gone), false), None)), "a.png");
        // Archive drive without an index: nothing is read from the disk.
        assert_eq!(find_cover(&job(&dir, None, true), None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_supplies_video_frames_and_archive_folders() {
        let dir = temp_dir("index");
        let mut db = Database::open(&dir.join("test.db")).unwrap();
        let folder = "Q:\\Trips".to_string();
        let row = |path: &str, name: &str, parent: &str, ext: &str, cat: &str, is_dir: bool| {
            (path.to_string(), name.to_string(), parent.to_string(), "Q:".to_string(), ext.to_string(), cat.to_string(), is_dir, 0i64, 0i64, 0i64, 0i64)
        };
        db.upsert_file_batch(&[
            row("Q:\\Trips", "Trips", "Q:\\", "", "folder", true),
            row("Q:\\Trips\\readme.txt", "readme.txt", "Q:\\Trips", "txt", "document", false),
            row("Q:\\Trips\\Beach", "Beach", "Q:\\Trips", "", "folder", true),
            row("Q:\\Trips\\Beach\\sea.mp4", "sea.mp4", "Q:\\Trips\\Beach", "mp4", "video", false),
        ])
        .unwrap();
        // The video has no saved frame yet: no cover.
        let j = CoverJob { folder: folder.clone(), gen: 0, custom: None, archive: true, db_path: dir.join("test.db") };
        assert_eq!(find_cover(&j, Some(&db)), None);
        let id: i64 = db.id_for_test("Q:\\Trips\\Beach\\sea.mp4");
        db.update_video_meta(id, Some(1.0), None, None, None, None, None, Some("T:\\frames\\sea.jpg"), "done").unwrap();
        assert_eq!(find_cover(&j, Some(&db)).as_deref(), Some("T:\\frames\\sea.jpg"));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cover_keys_ignore_case_and_trailing_slash() {
        assert_eq!(cover_key("E:\\Photos\\"), cover_key("e:\\photos"));
        assert_eq!(cover_key("E:"), "e:\\");
        assert!(can_be_cover("image", "JPG"));
        assert!(!can_be_cover("image", "heic"));
        assert!(can_be_cover("video", "mkv"));
    }
}
