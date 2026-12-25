//! [Claude] 1.0.28: copy, move, delete, rename and new folder through Windows' own file engine
//! (IFileOperation), the one Explorer uses. Windows shows its own progress, Replace or Skip,
//! administrator and delete windows, merges folders, and keeps dates and attributes.
//!
//! Every job has its own thread, so several can run at once and the window never waits. What the
//! engine reports back (old place -> new place, also inside the Recycle Bin) is what Undo needs.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{implement, Error, Result as WinResult, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
    ILFree, IShellItem, IShellItemArray, SHCreateItemFromParsingName,
    SHCreateShellItemArrayFromIDLists, SHParseDisplayName, FILEOPERATION_FLAGS,
    FOFX_RECYCLEONDELETE, FOFX_SHOWELEVATIONPROMPT, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_RENAMEONCOLLISION, FOF_SILENT, FOF_WANTNUKEWARNING,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH,
};

use crate::db::Database;
use crate::scanner::build_index_tuple;
use crate::win_fs::{normalize_windows_path, parent_of_path};

/// (where it was, where it is now)
pub type Pair = (String, String);

#[derive(Debug, Clone, PartialEq)]
pub enum FileJob {
    Copy { sources: Vec<String>, dest: String },
    Move { sources: Vec<String>, dest: String },
    Recycle(Vec<String>),
    /// Past the Recycle Bin. Windows asks first.
    Delete(Vec<String>),
    /// To an exact place and name (undo and redo).
    CopyTo(Vec<Pair>),
    MoveTo(Vec<Pair>),
    Rename { path: String, name: String },
    NewFolder { dir: String, name: String },
}

#[derive(Debug, Clone, Default)]
pub struct FileReport {
    /// What can be undone: only what is really new, never a folder that was merged into.
    pub pairs: Vec<Pair>,
    /// How many of the asked items were done.
    pub done: usize,
    /// Cancelled or skipped by the user.
    pub stopped: bool,
    pub error: Option<String>,
}

static RUNNING: AtomicUsize = AtomicUsize::new(0);

struct Running;

impl Running {
    fn new() -> Self {
        RUNNING.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Closing the window does not break off a copy, as in Explorer: the program ends after it.
pub fn wait_until_done() {
    while RUNNING.load(Ordering::SeqCst) > 0 {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `window`: Hanap's window, which owns Windows' questions, as in Explorer (0: none).
/// The progress window stands on its own and stays when Hanap closes.
pub fn start(
    job: FileJob,
    window: isize,
    db_path: std::path::PathBuf,
    done: impl FnOnce(FileReport) + Send + 'static,
) {
    let running = Running::new();
    std::thread::spawn(move || {
        let _running = running;
        let report = run(&job, window, cfg!(test), Some(&db_path));
        done(report);
    });
}

fn run(job: &FileJob, window: isize, silent: bool, db_path: Option<&Path>) -> FileReport {
    let log = Arc::new(Mutex::new(Log::default()));
    let result = unsafe {
        match OleInitialize(None) {
            Ok(()) => {
                let r = perform(job, HWND(window as *mut _), silent, &log);
                OleUninitialize();
                r
            }
            Err(e) => Err(e),
        }
    };
    let log = std::mem::take(&mut *log.lock().unwrap_or_else(|e| e.into_inner()));
    let mut report = FileReport {
        pairs: log.undoable(job),
        done: log.count(job),
        ..Default::default()
    };
    match result {
        Ok(stopped) => report.stopped = stopped,
        Err(e) if is_cancel(e.code()) => report.stopped = true,
        Err(e) => report.error = Some(say(&e)),
    }
    if report.error.is_none() {
        if let Some(code) = log.failed {
            report.error = Some(say(&Error::from(code)));
        }
    }
    if let FileJob::MoveTo(pairs) = job {
        for (from, _) in pairs {
            forget_bin_note(from);
        }
    }
    if let Some(mut db) = db_path.and_then(|p| Database::open(p).ok()) {
        log.update_index(job, &mut db);
    }
    report
}

fn say(e: &Error) -> String {
    let text = e.message();
    let text = text.trim();
    if text.is_empty() {
        format!("Windows could not do this (0x{:08X}).", e.code().0)
    } else {
        text.to_string()
    }
}

fn is_cancel(code: HRESULT) -> bool {
    // COPYENGINE_E_USER_CANCELLED, E_ABORT, ERROR_CANCELLED
    matches!(code.0 as u32, 0x8027_0000 | 0x8000_4004 | 0x8007_04C7)
}

unsafe fn item(path: &str) -> WinResult<IShellItem> {
    SHCreateItemFromParsingName(&HSTRING::from(path), None)
}

struct Pidls(Vec<*const ITEMIDLIST>);

impl Drop for Pidls {
    fn drop(&mut self) {
        for p in &self.0 {
            unsafe { ILFree(Some(*p)) };
        }
    }
}

/// All items as one list, so Windows asks once ("these 12 items"), not once per item.
unsafe fn items(paths: &[String]) -> WinResult<IShellItemArray> {
    let mut list = Pidls(Vec::with_capacity(paths.len()));
    for p in paths.iter().filter(|p| exists(p)) {
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut pidl, 0, None)?;
        list.0.push(pidl);
    }
    if list.0.is_empty() {
        return Err(Error::from(HRESULT::from_win32(2))); // the file cannot be found
    }
    SHCreateShellItemArrayFromIDLists(&list.0)
}

unsafe fn operation(
    flags: FILEOPERATION_FLAGS,
    owner: HWND,
    silent: bool,
    log: &Arc<Mutex<Log>>,
) -> WinResult<IFileOperation> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    let mut flags = flags | FOFX_SHOWELEVATIONPROMPT;
    if silent {
        flags = flags | FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NOCONFIRMMKDIR;
    }
    op.SetOperationFlags(flags)?;
    if !owner.is_invalid() {
        op.SetOwnerWindow(owner)?;
    }
    let sink: IFileOperationProgressSink = Sink(log.clone()).into();
    op.Advise(&sink)?;
    Ok(op)
}

/// Runs it. Ok(true): the user cancelled or skipped something.
unsafe fn finish(op: &IFileOperation) -> WinResult<bool> {
    let result = op.PerformOperations();
    let stopped = op.GetAnyOperationsAborted().is_ok_and(|b| b.as_bool());
    match result {
        Err(_) if stopped => Ok(true),
        Err(e) => Err(e),
        Ok(()) => Ok(stopped),
    }
}

unsafe fn perform(job: &FileJob, owner: HWND, silent: bool, log: &Arc<Mutex<Log>>) -> WinResult<bool> {
    let undoable = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR;
    match job {
        FileJob::Copy { sources, dest } => {
            // Into its own folder: "name - Copy". Elsewhere Windows asks about equal names.
            let (own, other): (Vec<String>, Vec<String>) = sources
                .iter()
                .cloned()
                .partition(|s| parent_of_path(s).is_some_and(|p| same(&p, dest)));
            let mut stopped = false;
            for (list, flags) in [(own, undoable | FOF_RENAMEONCOLLISION), (other, undoable)] {
                if !list.is_empty() && !stopped {
                    let op = operation(flags, owner, silent, log)?;
                    op.CopyItems(&items(&list)?, &item(dest)?)?;
                    stopped = finish(&op)?;
                }
            }
            Ok(stopped)
        }
        FileJob::Move { sources, dest } => {
            // Moving to where it already is does nothing.
            let list: Vec<String> = top_only(sources)
                .into_iter()
                .filter(|s| !parent_of_path(s).is_some_and(|p| same(&p, dest)))
                .collect();
            if list.is_empty() {
                return Ok(false);
            }
            let op = operation(undoable, owner, silent, log)?;
            op.MoveItems(&items(&list)?, &item(dest)?)?;
            finish(&op)
        }
        FileJob::Recycle(paths) => {
            // Asks first when something is too big for the bin or its drive has none.
            let flags = undoable | FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING;
            let op = operation(flags, owner, silent, log)?;
            op.DeleteItems(&items(&top_only(paths))?)?;
            finish(&op)
        }
        FileJob::Delete(paths) => {
            let op = operation(FILEOPERATION_FLAGS(0), owner, silent, log)?;
            op.DeleteItems(&items(&top_only(paths))?)?;
            finish(&op)
        }
        FileJob::CopyTo(pairs) | FileJob::MoveTo(pairs) => {
            let op = operation(undoable, owner, silent, log)?;
            for (from, to) in pairs {
                if !exists(from) {
                    continue;
                }
                let Some(dir) = parent_of_path(to) else { continue };
                let _ = std::fs::create_dir_all(&dir);
                let name = HSTRING::from(name_of(to));
                if matches!(job, FileJob::CopyTo(_)) {
                    op.CopyItem(&item(from)?, &item(&dir)?, &name, None)?;
                } else {
                    op.MoveItem(&item(from)?, &item(&dir)?, &name, None)?;
                }
            }
            finish(&op)
        }
        FileJob::Rename { path, name } => {
            let op = operation(undoable, owner, silent, log)?;
            op.RenameItem(&item(path)?, &HSTRING::from(name.as_str()), None)?;
            finish(&op)
        }
        FileJob::NewFolder { dir, name } => {
            const FOLDER: u32 = 0x10; // FILE_ATTRIBUTE_DIRECTORY
            let op = operation(undoable | FOF_RENAMEONCOLLISION, owner, silent, log)?;
            op.NewItem(&item(dir)?, FOLDER, &HSTRING::from(name.as_str()), PCWSTR::null(), None)?;
            finish(&op)
        }
    }
}

/// The bin keeps a note ($I...) beside every deleted item ($R...). Once the item is back in its
/// folder the note must go too, or the bin shows an item that is not there.
fn forget_bin_note(bin_path: &str) {
    let name = name_of(bin_path);
    let in_bin = bin_path.to_ascii_lowercase().contains(r"\$recycle.bin\");
    if let (true, Some(rest), Some(dir)) = (in_bin, name.strip_prefix("$R"), Path::new(bin_path).parent()) {
        if !exists(bin_path) {
            let _ = std::fs::remove_file(dir.join(format!("$I{rest}")));
        }
    }
}

/// Also true for a link whose target is gone.
pub fn exists(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

pub fn same(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

fn key(path: &str) -> String {
    normalize_windows_path(path).trim_end_matches('\\').to_lowercase()
}

fn name_of(path: &str) -> &str {
    path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path)
}

/// Whether a folder above `path` is in `set` (of key()).
fn inside_any(path: &str, set: &HashSet<String>) -> bool {
    let k = key(path);
    k.match_indices('\\').any(|(i, _)| set.contains(&k[..i]))
}

/// Without items whose folder is also in the list: they go along with it.
fn top_only(paths: &[String]) -> Vec<String> {
    let all: HashSet<String> = paths.iter().map(|p| key(p)).collect();
    let mut seen = HashSet::new();
    paths
        .iter()
        .filter(|p| !inside_any(p, &all) && seen.insert(key(p)))
        .cloned()
        .collect()
}

#[derive(Debug, Clone)]
struct Entry {
    from: String,
    to: Option<String>,
    /// Something with that name was there already: replaced, or a folder merged into.
    existed: bool,
}

#[derive(Default)]
struct Log {
    entries: Vec<Entry>,
    /// Targets that existed when Windows began with the item.
    existed: HashSet<String>,
    /// New folders: what is inside them needs no line of its own.
    new_folders: HashSet<String>,
    failed: Option<HRESULT>,
}

impl Log {
    fn before(&mut self, from: Option<String>, dir: Option<String>, name: &PCWSTR) {
        let (Some(from), Some(dir)) = (from, dir) else { return };
        let given = if name.is_null() { String::new() } else { unsafe { name.to_string() }.unwrap_or_default() };
        let name = if given.is_empty() { name_of(&from).to_string() } else { given };
        let target = format!("{}\\{}", dir.trim_end_matches('\\'), name);
        if !inside_any(&target, &self.new_folders) && exists(&target) {
            self.existed.insert(key(&target));
        }
    }

    fn after(&mut self, from: Option<String>, code: HRESULT, new: Option<String>, removes: bool) {
        if code.is_err() {
            if !is_cancel(code) && self.failed.is_none() {
                self.failed = Some(code);
            }
            return;
        }
        // Reported as fine, but nothing was made: skipped.
        if new.is_none() && !removes {
            return;
        }
        let from = from.unwrap_or_default();
        let existed = new.as_ref().is_some_and(|n| self.existed.remove(&key(n)));
        if let Some(n) = &new {
            if inside_any(n, &self.new_folders) {
                return;
            }
            if !existed && Path::new(n).is_dir() {
                self.new_folders.insert(key(n));
            }
        }
        self.entries.push(Entry { from, to: new, existed });
    }

    /// The outermost items, leaving out folders that were only merged into.
    fn outermost(&self) -> Vec<&Entry> {
        let own: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| !(e.existed && e.to.as_deref().is_some_and(|t| Path::new(t).is_dir())))
            .collect();
        let by_to: HashSet<String> = own.iter().filter_map(|e| e.to.as_deref()).map(key).collect();
        let by_from: HashSet<String> = own.iter().map(|e| key(&e.from)).collect();
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut out: Vec<&Entry> = Vec::new();
        for e in own {
            match &e.to {
                Some(t) if inside_any(t, &by_to) => {}
                Some(t) => {
                    // The same place twice (two sources with one name): the first says if it is new.
                    if let std::collections::hash_map::Entry::Vacant(v) = seen.entry(key(t)) {
                        v.insert(out.len());
                        out.push(e);
                    }
                }
                None if inside_any(&e.from, &by_from) => {}
                None => out.push(e),
            }
        }
        out
    }

    fn undoable(&self, job: &FileJob) -> Vec<Pair> {
        let copies = matches!(job, FileJob::Copy { .. } | FileJob::CopyTo(_));
        let moves = matches!(job, FileJob::Move { .. } | FileJob::MoveTo(_));
        self.outermost()
            .into_iter()
            // Undoing a copy removes it, so never one that replaced something.
            .filter(|e| !(copies && e.existed))
            // Only half moved (cancelled): the original is still there.
            .filter(|e| !(moves && exists(&e.from)))
            .filter_map(|e| e.to.clone().map(|t| (e.from.clone(), t)))
            .collect()
    }

    fn count(&self, job: &FileJob) -> usize {
        let asked: HashSet<String> = match job {
            FileJob::Copy { sources, .. } | FileJob::Move { sources, .. } => sources.iter().map(|s| key(s)).collect(),
            FileJob::Recycle(p) | FileJob::Delete(p) => p.iter().map(|s| key(s)).collect(),
            FileJob::CopyTo(p) | FileJob::MoveTo(p) => p.iter().map(|(f, _)| key(f)).collect(),
            FileJob::Rename { .. } | FileJob::NewFolder { .. } => return self.entries.len().min(1),
        };
        self.entries
            .iter()
            .map(|e| key(&e.from))
            .collect::<HashSet<_>>()
            .intersection(&asked)
            .count()
    }

    /// Search follows at once, also on drives that are not watched.
    fn update_index(&self, job: &FileJob, db: &mut Database) {
        // The window does these itself (it keeps the video details of a renamed file).
        if matches!(job, FileJob::Rename { .. } | FileJob::NewFolder { .. }) {
            return;
        }
        let copies = matches!(job, FileJob::Copy { .. } | FileJob::CopyTo(_));
        let bins = matches!(job, FileJob::Recycle(_) | FileJob::Delete(_));
        let now = chrono::Utc::now().timestamp();
        for e in self.outermost() {
            if !copies && !exists(&e.from) {
                let _ = db.delete_saved_tree(&e.from);
            }
            if let (false, Some(to)) = (bins, &e.to) {
                if let Some(row) = build_index_tuple(Path::new(to), now) {
                    let _ = db.upsert_file_batch(&[row]);
                }
            }
        }
    }
}

fn path_of(item: Option<&IShellItem>) -> Option<String> {
    let item = item?;
    unsafe {
        let p = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .or_else(|_| item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING))
            .ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(|s| normalize_windows_path(&s))
    }
}

/// Windows calls this for every item it handles.
#[implement(IFileOperationProgressSink)]
struct Sink(Arc<Mutex<Log>>);

impl Sink {
    fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> WinResult<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> WinResult<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, item: Option<&IShellItem>, _: &PCWSTR, code: HRESULT, new: Option<&IShellItem>) -> WinResult<()> {
        self.log().after(path_of(item), code, path_of(new), false);
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, item: Option<&IShellItem>, dir: Option<&IShellItem>, name: &PCWSTR) -> WinResult<()> {
        self.log().before(path_of(item), path_of(dir), name);
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, item: Option<&IShellItem>, _: Option<&IShellItem>, _: &PCWSTR, code: HRESULT, new: Option<&IShellItem>) -> WinResult<()> {
        self.log().after(path_of(item), code, path_of(new), false);
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, item: Option<&IShellItem>, dir: Option<&IShellItem>, name: &PCWSTR) -> WinResult<()> {
        self.log().before(path_of(item), path_of(dir), name);
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, item: Option<&IShellItem>, _: Option<&IShellItem>, _: &PCWSTR, code: HRESULT, new: Option<&IShellItem>) -> WinResult<()> {
        self.log().after(path_of(item), code, path_of(new), false);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Option<&IShellItem>) -> WinResult<()> {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, item: Option<&IShellItem>, code: HRESULT, new: Option<&IShellItem>) -> WinResult<()> {
        self.log().after(path_of(item), code, path_of(new), true);
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, code: HRESULT, new: Option<&IShellItem>) -> WinResult<()> {
        self.log().after(None, code, path_of(new), false);
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> WinResult<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> WinResult<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "file_engine_tests.rs"]
pub(crate) mod tests;
