//! Windows' drop targets are asked for real, with throwaway files; nothing is on screen.

use super::*;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::SystemServices::MK_CONTROL;

const LEFT: u32 = 1;

struct Drops {
    app: DragDrop,
    target: IDropTarget,
    base: std::path::PathBuf,
}

impl Drops {
    fn new(tag: &str) -> Self {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("drop-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("here").join("sub")).unwrap();
        std::fs::write(base.join("here").join("one.txt"), "1").unwrap();
        std::fs::write(base.join("here").join("two.txt"), "2").unwrap();
        let app = DragDrop::default();
        let window = unsafe {
            let _ = OleInitialize(None);
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 400, 400, None, None, None, None)
        }
        .unwrap();
        app.0.borrow_mut().window = window.0 as isize;
        let target = Target::new(app.clone()).into();
        Self { app, target, base }
    }

    fn p(&self, rel: &str) -> String {
        normalize_windows_path(&self.base.join(rel).to_string_lossy())
    }

    /// The effect Windows shows for these files over this place.
    fn hover(&self, files: &[String], place: Place, keys: u32) -> DROPEFFECT {
        let all = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 300.0));
        let here = Spot { rect: all, place: Place::Here(self.p("here")), on_top: false };
        let small = egui::Rect::from_min_size(egui::pos2(50.0, 50.0), egui::vec2(50.0, 50.0));
        self.app.set_spots(vec![here, Spot { rect: small, place, on_top: false }]);
        let data = self.data(files);
        let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        unsafe {
            self.target.DragEnter(&data, MODIFIERKEYS_FLAGS(keys), POINTL { x: 60, y: 60 }, &mut effect).unwrap();
            effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            self.target.DragOver(MODIFIERKEYS_FLAGS(keys), POINTL { x: 60, y: 60 }, &mut effect).unwrap();
        }
        effect
    }

    fn data(&self, files: &[String]) -> IDataObject {
        crate::drag_out::data_object_for(files).unwrap()
    }

    fn drop(&self, files: &[String], place: Place, keys: u32) -> (DROPEFFECT, Vec<Task>) {
        self.hover(files, place, keys);
        let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        let up = MODIFIERKEYS_FLAGS(keys & !LEFT);
        unsafe { self.target.Drop(&self.data(files), up, POINTL { x: 60, y: 60 }, &mut effect).unwrap() };
        (effect, self.app.take_tasks().into_iter().map(|t| t.0).collect())
    }
}

impl std::ops::Drop for Drops {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

#[test]
fn the_keys_choose_as_in_explorer() {
    let d = Drops::new("keys");
    let files = vec![d.p(r"here\one.txt"), d.p(r"here\two.txt")];
    let sub = Place::Folder(d.p(r"here\sub"));
    // Same drive: move. Ctrl copies, Shift moves, Alt or Ctrl+Shift makes a shortcut.
    assert_eq!(d.hover(&files, sub.clone(), LEFT), DROPEFFECT_MOVE);
    assert_eq!(d.hover(&files, sub.clone(), LEFT | MK_CONTROL.0), DROPEFFECT_COPY);
    assert_eq!(d.hover(&files, sub.clone(), LEFT | MK_SHIFT.0), DROPEFFECT_MOVE);
    assert_eq!(d.hover(&files, sub.clone(), LEFT | MK_ALT), DROPEFFECT_LINK);
    assert_eq!(d.hover(&files, sub.clone(), LEFT | MK_CONTROL.0 | MK_SHIFT.0), DROPEFFECT_LINK);
    // Another drive: copy.
    let other = normalize_windows_path(&std::env::temp_dir().to_string_lossy());
    if crate::win_fs::drive_letter(&other) != crate::win_fs::drive_letter(&files[0]) {
        assert_eq!(d.hover(&files, Place::Folder(other.clone()), LEFT), DROPEFFECT_COPY);
        assert_eq!(d.hover(&files, Place::Folder(other), LEFT | MK_SHIFT.0), DROPEFFECT_MOVE);
    }
}

#[test]
fn drops_become_file_work() {
    let d = Drops::new("work");
    let files = vec![d.p(r"here\one.txt")];
    let to = d.p(r"here\sub");
    let sub = Place::Folder(to.clone());
    // The source must not delete what Hanap moves, so it hears nothing of a move.
    let (effect, tasks) = d.drop(&files, sub.clone(), LEFT);
    assert_eq!((effect, tasks), (DROPEFFECT_NONE, vec![Task::Move { files: files.clone(), to: to.clone() }]));
    let (effect, tasks) = d.drop(&files, sub, LEFT | MK_CONTROL.0);
    assert_eq!((effect, tasks), (DROPEFFECT_COPY, vec![Task::Copy { files: files.clone(), to }]));

    // A text file takes no drops: the open folder behind it does. It is there already.
    let (_, tasks) = d.drop(&files, Place::File(d.p(r"here\two.txt")), LEFT);
    assert!(tasks.is_empty(), "{tasks:?}");
    let (_, tasks) = d.drop(&files, Place::File(d.p(r"here\two.txt")), LEFT | MK_CONTROL.0);
    assert_eq!(tasks, vec![Task::Copy { files: files.clone(), to: d.p("here") }]);

    let (_, tasks) = d.drop(&files, Place::RecycleBin, LEFT);
    assert_eq!(tasks, vec![Task::Recycle(files.clone())]);
    let (_, tasks) = d.drop(&files, Place::QuickAccess, LEFT);
    assert!(tasks.is_empty());
    let folder = vec![d.p(r"here\sub")];
    let (_, tasks) = d.drop(&folder, Place::QuickAccess, LEFT);
    assert_eq!(tasks, vec![Task::Pin(folder)]);
}

#[test]
fn alt_makes_a_shortcut() {
    let d = Drops::new("link");
    let (_, tasks) = d.drop(&[d.p(r"here\one.txt")], Place::Folder(d.p(r"here\sub")), LEFT | MK_ALT);
    assert!(tasks.is_empty());
    let made: Vec<String> = std::fs::read_dir(d.p(r"here\sub"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(made.len() == 1 && made[0].ends_with(".lnk"), "{made:?}");
}

#[test]
fn dragged_items_are_no_target_themselves() {
    let d = Drops::new("self");
    let sub = d.p(r"here\sub");
    d.app.0.borrow_mut().own = vec![sub.clone()];
    d.hover(&[sub.clone()], Place::Folder(sub), LEFT);
    assert_eq!(d.app.0.borrow().hot, Some(Place::Here(d.p("here"))));
}

/// Hanap in a real window: a drop from a program that waits for its files, and drawing while
/// Windows runs a drag. Called from app/drag_probe.rs.
pub fn live_test() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use winit::platform::windows::EventLoopBuilderExtWindows;
    static FRAMES: AtomicUsize = AtomicUsize::new(0);

    #[implement(IDropSource)]
    struct Source(Instant);
    impl windows::Win32::System::Ole::IDropSource_Impl for Source_Impl {
        fn QueryContinueDrag(&self, _: BOOL, _: MODIFIERKEYS_FLAGS) -> HRESULT {
            if self.0.elapsed() > Duration::from_millis(1500) {
                windows::Win32::Foundation::DRAGDROP_S_CANCEL
            } else {
                HRESULT(0)
            }
        }
        fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
            windows::Win32::Foundation::DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    fn pump(ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        let mut msg = MSG::default();
        while Instant::now() < until {
            if unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    const GO: u32 = WM_APP + 0x2A2;
    unsafe extern "system" fn on_go(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if m == GO {
            go(h);
            return LRESULT(0);
        }
        DefSubclassProc(h, m, w, l)
    }

    unsafe fn go(hwnd: HWND) {
        let app = WINDOW.with(|w| w.borrow().clone()).unwrap();
        let base = std::env::temp_dir().join(format!("hanap_live_{}", std::process::id()));
        let from = normalize_windows_path(&base.join("from").join("given.txt").to_string_lossy());
        let target: IDropTarget = Target::new(app.clone()).into();
        let data = crate::drag_out::data_object_for(&[from.clone()]).unwrap();
        let mut r = windows::Win32::Foundation::RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        // Low in the middle: empty space of the list.
        let pt = POINTL { x: (r.left + r.right) / 2, y: r.bottom - 120 };
        let ctrl = MODIFIERKEYS_FLAGS(LEFT | MK_CONTROL.0);
        let mut e = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        target.DragEnter(&data, ctrl, pt, &mut e).unwrap();
        pump(400);
        e = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        target.DragOver(ctrl, pt, &mut e).unwrap();
        println!("over: {e:?} at {:?} hot {:?}", app.at(), app.0.borrow().hot);
        e = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        target.Drop(&data, MK_CONTROL, pt, &mut e).unwrap();
        // Back from the drop: the file must be there already.
        println!("copied when the drop returned: {}", base.join("to").join("given.txt").exists());

        // With the right button: read the menu, then press C (Copy here).
        let right = MODIFIERKEYS_FLAGS(MK_RBUTTON.0);
        e = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        target.DragEnter(&data, right, pt, &mut e).unwrap();
        pump(300);
        e = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        target.DragOver(right, pt, &mut e).unwrap();
        println!("right over: {e:?}");
        let owner = hwnd.0 as isize;
        let reader = std::thread::spawn(move || {
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(50));
                let Ok(m) = FindWindowW(w!("#32768"), PCWSTR::null()) else { continue };
                let menu = HMENU(SendMessageW(m, 0x01E1, WPARAM(0), LPARAM(0)).0 as *mut _);
                let mut lines = Vec::new();
                for i in 0..GetMenuItemCount(menu) {
                    let mut text = [0u16; 200];
                    let n = GetMenuStringW(menu, i as u32, Some(&mut text), MF_BYPOSITION) as usize;
                    let bold = GetMenuState(menu, i as u32, MF_BYPOSITION) & MFS_DEFAULT.0 != 0;
                    lines.push(format!("{}{}", String::from_utf16_lossy(&text[..n]), if bold { " (bold)" } else { "" }));
                }
                let _ = PostMessageW(HWND(owner as *mut _), WM_KEYDOWN, WPARAM(0x43), LPARAM(1));
                return lines;
            }
            Vec::new()
        });
        e = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        target.Drop(&data, MODIFIERKEYS_FLAGS(0), pt, &mut e).unwrap();
        println!("right-drag menu {:?} gave {e:?}", reader.join().unwrap());

        let before = FRAMES.load(Ordering::SeqCst);
        let source: IDropSource = Source(Instant::now()).into();
        SetTimer(hwnd, TIMER, 40, None);
        let ui = windows::Win32::System::Threading::GetCurrentThreadId();
        std::thread::spawn(move || {
            // No mouse on a hidden desktop: these stand in for it.
            for i in 0..60 {
                std::thread::sleep(Duration::from_millis(40));
                let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
                let _ = GetGUIThreadInfo(ui, &mut info);
                let to = if info.hwndCapture.is_invalid() { HWND(owner as *mut _) } else { info.hwndCapture };
                let _ = PostMessageW(to, WM_MOUSEMOVE, WPARAM(1), LPARAM(0x0050_0050 + i % 2));
            }
        });
        let t = Instant::now();
        let result = drag(hwnd, &[from], Some(&source));
        let _ = KillTimer(hwnd, TIMER);
        println!("drag {result:?} took {:?}, frames meanwhile {}", t.elapsed(), FRAMES.load(Ordering::SeqCst) - before);
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }

    struct Wrap(Box<dyn eframe::App>, bool);
    impl eframe::App for Wrap {
        fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
            self.0.update(ctx, frame);
            if FRAMES.fetch_add(1, Ordering::SeqCst) > 20 && !self.1 {
                self.1 = true;
                let hwnd = WINDOW.with(|w| w.borrow().clone()).unwrap().hwnd();
                unsafe {
                    let _ = SetWindowSubclass(hwnd, Some(on_go), 5, 0);
                    let _ = PostMessageW(hwnd, GO, WPARAM(0), LPARAM(0));
                }
            }
            if !self.1 {
                ctx.request_repaint();
            }
        }
    }

    let base = std::env::temp_dir().join(format!("hanap_live_{}", std::process::id()));
    std::fs::create_dir_all(base.join("from")).unwrap();
    std::fs::create_dir_all(base.join("to")).unwrap();
    std::fs::write(base.join("from").join("given.txt"), "x").unwrap();
    let to = base.join("to").to_string_lossy().to_string();
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(|b| {
            b.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Hanap test",
        options,
        Box::new(move |cc| Ok(Box::new(Wrap(Box::new(crate::app::HanapApp::new(cc, Some(to), None, None)), false)))),
    )
    .unwrap();
    let there = base.join("to").join("given.txt").exists();
    let _ = std::fs::remove_dir_all(&base);
    assert!(there);
}
