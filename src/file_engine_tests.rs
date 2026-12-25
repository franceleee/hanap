//! Only throwaway files made here. Windows' own windows stay off (silent).

use super::*;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        // In target, not TEMP: on this drive the Recycle Bin is surely the normal one.
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("engine-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        Self(base)
    }
    fn p(&self, rel: &str) -> String {
        normalize_windows_path(&self.0.join(rel).to_string_lossy())
    }
    fn file(&self, rel: &str, text: &str) -> String {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        self.p(rel)
    }
    fn dir(&self, rel: &str) -> String {
        fs::create_dir_all(self.0.join(rel)).unwrap();
        self.p(rel)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Takes what a test left in the Recycle Bin out again: only items that came from a path with
/// `tag` in it.
pub(crate) fn clear_bin(tag: &str) {
    let tag: Vec<u8> = tag.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    for drive in ["C", "E"] {
        let Ok(users) = fs::read_dir(format!(r"{drive}:\$Recycle.Bin")) else { continue };
        for note in users.flatten().filter_map(|u| fs::read_dir(u.path()).ok()).flatten().flatten() {
            let name = note.file_name().to_string_lossy().to_string();
            let Some(rest) = name.strip_prefix("$I") else { continue };
            if fs::read(note.path()).is_ok_and(|b| b.windows(tag.len()).any(|w| w == tag)) {
                let item = note.path().with_file_name(format!("$R{rest}"));
                let _ = if item.is_dir() { fs::remove_dir_all(&item) } else { fs::remove_file(&item) };
                let _ = fs::remove_file(note.path());
            }
        }
    }
}

fn read(p: &str) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| format!("<{e}>"))
}

fn go(job: FileJob) -> FileReport {
    let r = std::thread::spawn(move || run(&job, 0, true, None)).join().unwrap();
    assert!(!r.stopped && r.error.is_none(), "{r:?}");
    r
}

fn old_date(path: &str) -> SystemTime {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_300_000_000);
    fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
    t
}

#[test]
fn a_copy_keeps_its_date_and_goes_next_to_the_original() {
    let d = Dir::new("copy");
    let (a, dest) = (d.file("one.txt", "keep me"), d.dir("dest"));
    let date = old_date(&a);
    let r = go(FileJob::Copy { sources: vec![a.clone()], dest: dest.clone() });
    assert_eq!(r.done, 1);
    assert_eq!(r.pairs, vec![(a.clone(), d.p(r"dest\one.txt"))]);
    assert_eq!(fs::metadata(&r.pairs[0].1).unwrap().modified().unwrap(), date);

    // Into its own folder.
    let r = go(FileJob::Copy { sources: vec![a.clone()], dest: d.p("") });
    assert_eq!(r.pairs, vec![(a.clone(), d.p("one - Copy.txt"))]);
    assert_eq!(read(&a), "keep me");
    assert_eq!(read(&r.pairs[0].1), "keep me");
}

#[test]
fn folders_are_merged_and_undo_never_takes_what_was_there() {
    let d = Dir::new("merge");
    d.file(r"src\pics\new.txt", "new");
    d.file(r"src\pics\same.txt", "newer");
    d.file(r"src\pics\deep\x.txt", "x");
    d.file(r"dest\pics\old.txt", "old");
    d.file(r"dest\pics\same.txt", "older");
    let r = go(FileJob::Copy { sources: vec![d.p(r"src\pics")], dest: d.p("dest") });
    // Merged, not wiped.
    assert_eq!(read(&d.p(r"dest\pics\old.txt")), "old");
    assert_eq!(read(&d.p(r"dest\pics\same.txt")), "newer");
    let mut new: Vec<String> = r.pairs.iter().map(|p| p.1.clone()).collect();
    new.sort();
    assert_eq!(new, vec![d.p(r"dest\pics\deep"), d.p(r"dest\pics\new.txt")]);
    assert_eq!(r.done, 1);
}

#[test]
fn a_new_folder_is_one_entry() {
    let d = Dir::new("folder");
    for i in 0..30 {
        d.file(&format!(r"src\a\b{}\f{}.txt", i % 3, i), "x");
    }
    let dest = d.dir("dest");
    let r = go(FileJob::Copy { sources: vec![d.p(r"src\a")], dest: dest.clone() });
    assert_eq!(r.pairs, vec![(d.p(r"src\a"), d.p(r"dest\a"))]);
    assert!(exists(&d.p(r"dest\a\b2\f29.txt")));
}

#[test]
fn moving_and_moving_back() {
    let d = Dir::new("move");
    let a = d.file(r"src\sub\one.txt", "1");
    let b = d.file(r"src\two.txt", "2");
    let dest = d.dir("dest");
    let r = go(FileJob::Move { sources: vec![d.p(r"src\sub"), b.clone(), a.clone()], dest: dest.clone() });
    assert!(!exists(&b) && !exists(&d.p(r"src\sub")));
    assert_eq!(r.pairs.len(), 2);
    let back = r.pairs.into_iter().map(|(was, now)| (now, was)).collect();
    go(FileJob::MoveTo(back));
    assert_eq!((read(&a), read(&b)), ("1".into(), "2".into()));
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    // To where it already is: nothing.
    let r = go(FileJob::Move { sources: vec![b.clone()], dest: d.p("src") });
    assert_eq!((r.done, exists(&b)), (0, true));
}

#[test]
fn moving_a_folder_into_an_equal_one_can_be_undone() {
    let d = Dir::new("movemerge");
    d.file(r"src\pics\new.txt", "new");
    d.file(r"dest\pics\old.txt", "old");
    let r = go(FileJob::Move { sources: vec![d.p(r"src\pics")], dest: d.p("dest") });
    assert_eq!(read(&d.p(r"dest\pics\new.txt")), "new");
    assert_eq!(r.pairs, vec![(d.p(r"src\pics\new.txt"), d.p(r"dest\pics\new.txt"))]);
    go(FileJob::MoveTo(vec![(r.pairs[0].1.clone(), r.pairs[0].0.clone())]));
    assert_eq!(read(&d.p(r"src\pics\new.txt")), "new");
    assert_eq!(read(&d.p(r"dest\pics\old.txt")), "old");
}

#[test]
fn a_move_to_another_drive_keeps_dates_and_goes_back() {
    let d = Dir::new("drives");
    let other = std::env::temp_dir().join(format!("hanap_engine_drives_{}", std::process::id()));
    let _ = fs::remove_dir_all(&other);
    fs::create_dir_all(&other).unwrap();
    let a = d.file(r"src\one.txt", "1");
    let date = old_date(&a);
    let dest = normalize_windows_path(&other.to_string_lossy());
    let r = go(FileJob::Move { sources: vec![d.p("src")], dest: dest.clone() });
    let there = format!(r"{dest}\src\one.txt");
    assert_eq!(r.pairs, vec![(d.p("src"), format!(r"{dest}\src"))]);
    assert_eq!(fs::metadata(&there).unwrap().modified().unwrap(), date);
    assert!(!exists(&a));
    go(FileJob::MoveTo(vec![(r.pairs[0].1.clone(), r.pairs[0].0.clone())]));
    assert_eq!(read(&a), "1");
    assert_eq!(fs::metadata(&a).unwrap().modified().unwrap(), date);
    let _ = fs::remove_dir_all(&other);
}

#[test]
fn the_recycle_bin_gives_files_back() {
    let d = Dir::new("bin");
    let a = d.file("one.txt", "1");
    let f = d.dir("folder");
    let inside = d.file(r"folder\two.txt", "2");
    let r = go(FileJob::Recycle(vec![a.clone(), f.clone(), inside.clone()]));
    assert!(!exists(&a) && !exists(&f));
    assert_eq!(r.pairs.len(), 2, "{r:?}");
    let notes: Vec<String> = r.pairs.iter().map(|p| p.1.replace(name_of(&p.1), &name_of(&p.1).replacen("$R", "$I", 1))).collect();
    assert!(notes.iter().all(|n| exists(n)), "{notes:?}");
    go(FileJob::MoveTo(r.pairs.into_iter().map(|(was, bin)| (bin, was)).collect()));
    assert_eq!((read(&a), read(&inside)), ("1".into(), "2".into()));
    assert!(!notes.iter().any(|n| exists(n)), "the bin still lists it");
}

#[test]
fn deleting_for_good_leaves_nothing_to_undo() {
    let d = Dir::new("delete");
    let a = d.file(r"folder\one.txt", "1");
    let r = go(FileJob::Delete(vec![d.p("folder")]));
    assert!(!exists(&a));
    assert_eq!((r.done, r.pairs.len()), (1, 0));
}

#[test]
fn rename_and_new_folder() {
    let d = Dir::new("name");
    let a = d.file("one.txt", "1");
    let r = go(FileJob::Rename { path: a.clone(), name: "two.txt".into() });
    assert_eq!(r.pairs, vec![(a, d.p("two.txt"))]);
    let r = go(FileJob::NewFolder { dir: d.p(""), name: "New folder".into() });
    assert_eq!(r.pairs[0].1, d.p("New folder"));
    assert!(Path::new(&r.pairs[0].1).is_dir());
}

#[test]
fn a_missing_file_is_an_error() {
    let d = Dir::new("missing");
    let r = run(&FileJob::Copy { sources: vec![d.p("nothing.txt")], dest: d.p("") }, 0, true, None);
    assert!(r.error.is_some() && r.done == 0, "{r:?}");
}

/// Opens Windows' own windows and closes them again, so it only runs when asked:
/// cargo test windows_asks_over_hanap -- --ignored --nocapture
#[test]
#[ignore]
fn windows_asks_over_hanap() {
    use windows::core::w;
    use windows::Win32::Foundation::{BOOL, LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() && IsWindowVisible(h).as_bool() {
            (*(out.0 as *mut Vec<isize>)).push(h.0 as isize);
        }
        true.into()
    }
    let shown = || {
        let mut list: Vec<isize> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut list as *mut _ as isize));
        }
        list
    };
    let title = |h: HWND| {
        let mut text = [0u16; 200];
        let n = unsafe { GetWindowTextW(h, &mut text) } as usize;
        String::from_utf16_lossy(&text[..n])
    };
    // Stands in for Hanap's window.
    let hanap = unsafe {
        CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE, 100, 80, 900, 600, None, None, None, None)
    }
    .unwrap();
    // Runs a job, notes the window Windows opens, and closes it.
    let ask = |job: FileJob| -> (FileReport, Option<(String, isize)>) {
        // The last one may still be closing.
        while shown().iter().any(|h| !title(HWND(*h as *mut _)).is_empty()) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let window = hanap.0 as isize;
        let t = std::thread::spawn(move || run(&job, window, false, None));
        let mut seen = None;
        for _ in 0..300 {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            }
            if t.is_finished() {
                break;
            }
            for h in shown() {
                let h = HWND(h as *mut _);
                let text = title(h);
                // Not ours: Windows' input indicator.
                if text.is_empty() {
                    continue;
                }
                let mut class = [0u16; 100];
                let c = unsafe { GetClassNameW(h, &mut class) } as usize;
                let style = unsafe { GetWindowLongW(h, GWL_EXSTYLE) };
                let owner = unsafe { GetWindow(h, GW_OWNER) }.unwrap_or_default();
                println!(
                    "  window {:?} class {} owned {} taskbar {}",
                    &text,
                    String::from_utf16_lossy(&class[..c]),
                    !owner.is_invalid(),
                    owner.is_invalid() || style & WS_EX_APPWINDOW.0 as i32 != 0,
                );
                std::thread::sleep(Duration::from_millis(300));
                if seen.is_none() {
                    seen = Some((text.clone(), owner.0 as isize));
                }
                let _ = unsafe { PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(t.is_finished(), "still waiting: {seen:?}");
        (t.join().unwrap(), seen)
    };

    let d = Dir::new("ask");
    let a = d.file("one.txt", "new");
    d.file(r"dest\one.txt", "old");
    let b = d.file("two.txt", "2");

    let (r, w) = ask(FileJob::Copy { sources: vec![a.clone()], dest: d.p("dest") });
    println!("equal name: {w:?} {r:?}");
    assert!(w.is_some() && r.stopped && r.pairs.is_empty());
    assert_eq!(read(&d.p(r"dest\one.txt")), "old");

    let (r, w) = ask(FileJob::Delete(vec![a.clone(), b.clone()]));
    println!("delete for good: {w:?} {r:?}");
    // Windows puts this one in the middle of the screen, but it belongs to Hanap's window.
    assert_eq!(w.expect("Windows did not ask").1, hanap.0 as isize);
    assert!(r.stopped && exists(&a) && exists(&b));

    let (r, w) = ask(FileJob::Rename { path: a.clone(), name: "two.txt".into() });
    println!("name taken: {w:?} {r:?}");
    assert!(exists(&a) && read(&b) == "2");

    // A long copy shows its progress; closing that stops it.
    for i in 0..6000 {
        d.file(&format!(r"many\{}\f{i}.txt", i % 20), "x");
    }
    let (r, w) = ask(FileJob::Copy { sources: vec![d.p("many")], dest: d.p("dest") });
    println!("long copy: {w:?} done {} stopped {} error {:?}", r.done, r.stopped, r.error);
    assert!(w.is_some());

    // Del asks nothing, as in Windows 10.
    let (r, w) = ask(FileJob::Recycle(vec![a.clone()]));
    println!("recycle: {w:?} {r:?}");
    assert!(!exists(&a) && r.pairs.len() == 1);
    clear_bin("engine-ask-");
    unsafe {
        let _ = DestroyWindow(hanap);
    }
}
