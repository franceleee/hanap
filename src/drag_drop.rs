//! [Claude] 1.0.30: drag and drop like Explorer. Windows runs every drag, also one that stays
//! inside Hanap, so Ctrl, Shift, Alt, the right button, Esc, the picture under the pointer and
//! "Move to ..." are Windows' own, and other Hanap and Explorer windows are the same as this one.
//!
//! Dropping: Hanap tells which things are on screen (Spot). For the thing under the pointer,
//! Windows' own drop target of that folder or file says what would happen. Copies and moves of
//! real files are then done by Hanap (file_engine.rs, so Undo works); everything else (a zip, a
//! program, a shortcut, a picture from a browser) is done by Windows' drop target.
//!
//! Dragging: the app calls begin(). The drag itself runs from the window procedure, outside
//! egui's frame, so Hanap keeps drawing while Windows waits for the button.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use windows::core::{implement, w, Interface, Result as WinResult, HRESULT, HSTRING, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, POINTL, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT, FORMATETC, STGMEDIUM,
    STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
use windows::Win32::System::Ole::{
    IDropSource, IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ,
    RRF_RT_REG_SZ,
};
use windows::Win32::System::SystemServices::{MK_RBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::{
    BHID_SFUIObject, CLSID_DragDropHelper, DefSubclassProc, DragQueryFileW, IContextMenu,
    IContextMenu2, IContextMenu3, IDataObjectAsyncCapability, IDragSourceHelper2,
    IDropTargetHelper, IShellExtInit, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop,
    SHGetIDListFromObject, SetWindowSubclass, CFSTR_DROPDESCRIPTION, CFSTR_SHELLIDLIST, CMINVOKECOMMANDINFO,
    DROPDESCRIPTION, DROPIMAGETYPE, DROPIMAGE_LINK, DROPIMAGE_NOIMAGE, DSH_ALLOWDROPDESCRIPTIONTEXT,
    HDROP, ILFree,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::file_engine::same;
use crate::win_fs::{normalize_windows_path, parent_of_path};

const WM_BEGIN: u32 = WM_APP + 0x2A1;
/// Keeps Hanap drawing during a drag, also when the pointer rests (scrolling, unfolding).
const TIMER: usize = 0x4A17;
const MK_ALT: u32 = 0x20;
const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
/// Winit's WM_MOUSELEAVE.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Something on screen that files can be dropped on.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    /// The empty space of the open folder.
    Here(String),
    Folder(String),
    /// Only programs, zips, shortcuts and the like take files; others count as empty space.
    File(String),
    RecycleBin,
    /// The Quick Access title: folders are pinned.
    QuickAccess,
}

#[derive(Debug, Clone)]
pub struct Spot {
    pub rect: egui::Rect,
    pub place: Place,
    /// Drawn over the rest (the Folders layer).
    pub on_top: bool,
}

/// What Hanap has to do after a drop.
#[derive(Debug, Clone, PartialEq)]
pub enum Task {
    Copy { files: Vec<String>, to: String },
    Move { files: Vec<String>, to: String },
    Recycle(Vec<String>),
    Delete(Vec<String>),
    Pin(Vec<String>),
}

/// Tells the program the files came from that they were taken over, once this is let go.
pub struct Receipt {
    waiting: Rc<Cell<bool>>,
    source: Option<IDataObjectAsyncCapability>,
    effect: DROPEFFECT,
}

impl Drop for Receipt {
    fn drop(&mut self) {
        if let Some(s) = &self.source {
            unsafe {
                let _ = s.EndOperation(HRESULT(0), None, self.effect.0);
            }
        }
        self.waiting.set(false);
    }
}

#[derive(Default)]
struct State {
    window: isize,
    ctx: egui::Context,
    spots: Vec<Spot>,
    /// Files over the window now: theirs, or ours.
    over: bool,
    at: Option<egui::Pos2>,
    hot: Option<Place>,
    begin: Option<(Vec<String>, bool)>,
    /// What this window itself is dragging.
    own: Vec<String>,
    tasks: Vec<(Task, Receipt)>,
    message: Option<String>,
}

/// Hanap's handle. Clones are the same.
#[derive(Clone, Default)]
pub struct DragDrop(Rc<RefCell<State>>);

thread_local! {
    static WINDOW: RefCell<Option<DragDrop>> = const { RefCell::new(None) };
    /// The add-ons of an open right-drag menu; their submenus are filled in through the window.
    static MENUS: RefCell<Vec<IContextMenu>> = const { RefCell::new(Vec::new()) };
}

impl DragDrop {
    /// Takes over the window's drops from the window library.
    pub fn attach(&self, window: isize, ctx: &egui::Context) -> Result<(), String> {
        {
            let mut s = self.0.borrow_mut();
            s.window = window;
            s.ctx = ctx.clone();
        }
        let hwnd = HWND(window as *mut _);
        WINDOW.with(|w| *w.borrow_mut() = Some(self.clone()));
        unsafe {
            let _ = RevokeDragDrop(hwnd);
            let target: IDropTarget = Target::new(self.clone()).into();
            RegisterDragDrop(hwnd, &target).map_err(|e| format!("Files cannot be dropped here: {}", e.message()))?;
            if !SetWindowSubclass(hwnd, Some(window_proc), TIMER, 0).as_bool() {
                return Err("Files cannot be dragged from here.".to_string());
            }
        }
        Ok(())
    }

    /// Starts a drag of these files. Call while the button is down.
    pub fn begin(&self, files: Vec<String>, right_button: bool) {
        let mut s = self.0.borrow_mut();
        s.begin = Some((files, right_button));
        if s.window != 0 {
            let _ = unsafe { PostMessageW(HWND(s.window as *mut _), WM_BEGIN, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Whether files hang over the window, so spots are wanted.
    pub fn over(&self) -> bool {
        self.0.borrow().over
    }

    /// Where the pointer is during a drag (egui does not hear it then).
    pub fn at(&self) -> Option<egui::Pos2> {
        self.0.borrow().at
    }

    /// The things on screen, once per frame.
    pub fn set_spots(&self, spots: Vec<Spot>) {
        self.0.borrow_mut().spots = spots;
    }

    /// Where to draw the frame around the thing the files would go into.
    pub fn hot_rect(&self) -> Option<egui::Rect> {
        let s = self.0.borrow();
        let (at, hot) = (s.at?, s.hot.as_ref()?);
        if matches!(hot, Place::Here(_)) {
            return None;
        }
        s.spots.iter().rev().find(|x| x.place == *hot && x.rect.contains(at)).map(|x| x.rect)
    }

    pub fn take_tasks(&self) -> Vec<(Task, Receipt)> {
        std::mem::take(&mut self.0.borrow_mut().tasks)
    }

    pub fn take_message(&self) -> Option<String> {
        self.0.borrow_mut().message.take()
    }

    #[cfg(test)]
    pub fn begun(&self) -> Option<(Vec<String>, bool)> {
        self.0.borrow_mut().begin.take()
    }

    #[cfg(test)]
    pub fn spots_for_test(&self) -> Vec<Spot> {
        self.0.borrow().spots.clone()
    }

    #[cfg(test)]
    pub fn pretend_over(&self, at: Option<egui::Pos2>) {
        let mut s = self.0.borrow_mut();
        s.over = at.is_some();
        s.at = at;
    }

    fn redraw(&self) {
        let ctx = self.0.borrow().ctx.clone();
        ctx.request_repaint();
    }

    fn hwnd(&self) -> HWND {
        HWND(self.0.borrow().window as *mut _)
    }

    /// Everything under the pointer, topmost first.
    fn places(&self) -> Vec<Place> {
        let s = self.0.borrow();
        let Some(at) = s.at else { return Vec::new() };
        let mut hit: Vec<&Spot> = s.spots.iter().rev().filter(|x| x.rect.contains(at)).collect();
        hit.sort_by_key(|x| !x.on_top);
        hit.into_iter()
            // The dragged items themselves are no target; what is behind them is.
            .filter(|x| match &x.place {
                Place::Folder(p) | Place::File(p) => !s.own.iter().any(|o| same(o, p)),
                _ => true,
            })
            .map(|x| x.place.clone())
            .collect()
    }

    fn set_at(&self, pt: &POINTL) {
        let mut p = POINT { x: pt.x, y: pt.y };
        let hwnd = self.hwnd();
        let _ = unsafe { ScreenToClient(hwnd, &mut p) };
        let mut s = self.0.borrow_mut();
        let scale = s.ctx.pixels_per_point();
        s.at = Some(egui::pos2(p.x as f32 / scale, p.y as f32 / scale));
    }

    fn enter(&self) {
        self.0.borrow_mut().over = true;
        let hwnd = self.hwnd();
        unsafe {
            SetTimer(hwnd, TIMER, 40, None);
            // Nothing stays lit where the pointer last was.
            SendMessageW(hwnd, WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        }
        self.redraw();
    }

    fn leave(&self) {
        {
            let mut s = self.0.borrow_mut();
            s.over = false;
            s.at = None;
            s.hot = None;
        }
        let _ = unsafe { KillTimer(self.hwnd(), TIMER) };
        self.redraw();
    }

    /// The drag itself. Returns when the button is let go.
    fn run(&self) {
        let Some((files, right)) = self.0.borrow_mut().begin.take() else { return };
        let hwnd = self.hwnd();
        unsafe {
            let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            let button = if right != swapped { VK_RBUTTON } else { VK_LBUTTON };
            if GetAsyncKeyState(button.0 as i32) >= 0 {
                return; // Let go already.
            }
            // Windows keeps the mouse from here on, so Hanap would think the button stays down.
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ScreenToClient(hwnd, &mut p);
            let lparam = LPARAM((((p.y as u16 as u32) << 16) | p.x as u16 as u32) as isize);
            SendMessageW(hwnd, if right { WM_RBUTTONUP } else { WM_LBUTTONUP }, WPARAM(0), lparam);
        }
        self.0.borrow_mut().own = files.clone();
        let result = drag(hwnd, &files, None);
        self.0.borrow_mut().own.clear();
        if let Err(e) = result {
            self.0.borrow_mut().message = Some(format!("Could not drag the files: {e}"));
        }
        self.redraw();
    }
}

/// `source` None: Windows' own, with the pictures and texts Explorer has.
fn drag(hwnd: HWND, files: &[String], source: Option<&IDropSource>) -> Result<DROPEFFECT, String> {
    let data = crate::drag_out::data_object_for(files)?;
    unsafe {
        // Another program may go on copying after the drop without holding Hanap up.
        if let Ok(a) = data.cast::<IDataObjectAsyncCapability>() {
            let _ = a.SetAsyncMode(true);
        }
        // The picture under the pointer. Without it the drag still works.
        if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper2>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) {
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let _ = helper.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32);
            let _ = helper.InitializeFromWindow(None, Some(&cursor), &data);
        }
        SHDoDragDrop(hwnd, &data, source, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)
            .map_err(|e| e.message().to_string())
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_BEGIN => {
            if let Some(d) = WINDOW.with(|w| w.borrow().clone()) {
                d.run();
            }
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER => {
            if let Some(d) = WINDOW.with(|w| w.borrow().clone()) {
                d.redraw();
            }
            return LRESULT(0);
        }
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
            for menu in MENUS.with(|m| m.borrow().clone()) {
                let mut result = LRESULT(0);
                if let Ok(m3) = menu.cast::<IContextMenu3>() {
                    if m3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut result)).is_ok() && result.0 != 0 {
                        return result;
                    }
                } else if let Ok(m2) = menu.cast::<IContextMenu2>() {
                    let _ = m2.HandleMenuMsg(msg, wparam, lparam);
                }
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

fn hdrop() -> FORMATETC {
    format(CF_HDROP.0)
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The files a drag carries. Empty for text, mail attachments and the like.
fn files_in(data: &IDataObject) -> Vec<String> {
    unsafe {
        let Ok(mut medium) = data.GetData(&hdrop()) else { return Vec::new() };
        let drop = HDROP(medium.u.hGlobal.0);
        let mut files = Vec::new();
        for i in 0..DragQueryFileW(drop, u32::MAX, None) {
            let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
            let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            files.push(normalize_windows_path(&String::from_utf16_lossy(&buf[..n])));
        }
        ReleaseStgMedium(&mut medium);
        files
    }
}

/// Files in a folder, dragged from Explorer or another Hanap: they stay when the drag ends.
/// (Windows' own data never says it can go on by itself, though it can.)
fn lasting(data: &IDataObject, files: &[String]) -> bool {
    let id = unsafe { RegisterClipboardFormatW(CFSTR_SHELLIDLIST) } as u16;
    let temp = normalize_windows_path(&std::env::temp_dir().to_string_lossy()).to_lowercase();
    unsafe { data.QueryGetData(&format(id)) }.is_ok()
        && !files.iter().any(|f| f.to_lowercase().starts_with(&temp))
}

/// The text beside the pointer ("%1" in `text` becomes `insert`).
fn describe(data: &IDataObject, image: DROPIMAGETYPE, text: &str, insert: &str) {
    let mut d = DROPDESCRIPTION { r#type: image, ..Default::default() };
    let put = |to: &mut [u16; 260], s: &str| {
        for (slot, c) in to.iter_mut().take(259).zip(s.encode_utf16()) {
            *slot = c;
        }
    };
    let (mut message, mut name) = ([0u16; 260], [0u16; 260]);
    put(&mut message, text);
    put(&mut name, insert);
    d.szMessage = message;
    d.szInsert = name;
    unsafe {
        let Ok(mem) = GlobalAlloc(GHND, std::mem::size_of::<DROPDESCRIPTION>()) else { return };
        let ptr = GlobalLock(mem) as *mut DROPDESCRIPTION;
        if ptr.is_null() {
            return;
        }
        std::ptr::write_unaligned(ptr, d);
        let _ = GlobalUnlock(mem);
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: mem },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        let id = RegisterClipboardFormatW(CFSTR_DROPDESCRIPTION) as u16;
        if data.SetData(&format(id), &medium, true).is_err() {
            let _ = windows::Win32::Foundation::GlobalFree(mem);
        }
    }
}

/// Windows' own drop target of a folder, drive or file.
fn shell_target(path: &str) -> Option<IDropTarget> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        item.BindToHandler(None, &BHID_SFUIObject).ok()
    }
}

/// The place under the pointer and Windows' drop target for it.
struct Inner {
    place: Place,
    target: Option<IDropTarget>,
}

#[implement(IDropTarget)]
struct Target {
    app: DragDrop,
    helper: Option<IDropTargetHelper>,
    data: RefCell<Option<IDataObject>>,
    files: RefCell<Vec<String>>,
    inner: RefCell<Option<Inner>>,
    /// Files that take no drops, so Windows is asked once.
    no_target: RefCell<HashSet<String>>,
    right: Cell<bool>,
    allowed: Cell<DROPEFFECT>,
}

impl Target {
    fn new(app: DragDrop) -> Self {
        Self {
            app,
            helper: unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok(),
            data: RefCell::default(),
            files: RefCell::default(),
            inner: RefCell::default(),
            no_target: RefCell::default(),
            right: Cell::new(false),
            allowed: Cell::new(DROPEFFECT_NONE),
        }
    }

    fn leave_inner(&self) {
        let old = self.inner.borrow_mut().take();
        if let Some(t) = old.and_then(|i| i.target) {
            let _ = unsafe { t.DragLeave() };
        }
    }

    /// Finds the place under the pointer and lets Windows say what a drop would do there.
    fn over(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        let Some(data) = self.data.borrow().clone() else { return DROPEFFECT_NONE };
        self.app.set_at(pt);
        self.allowed.set(allowed);
        self.right.set(keys.contains(MK_RBUTTON));
        let mut effect = DROPEFFECT_NONE;
        let mut found = None;
        for place in self.app.places() {
            if self.inner.borrow().as_ref().is_some_and(|i| i.place == place) {
                found = Some(place);
                break;
            }
            let target = match &place {
                Place::File(p) if self.no_target.borrow().contains(p) => continue,
                Place::File(p) | Place::Folder(p) | Place::Here(p) => shell_target(p),
                Place::RecycleBin => shell_target(RECYCLE_BIN),
                Place::QuickAccess => None,
            };
            if let (Place::File(p), None) = (&place, &target) {
                self.no_target.borrow_mut().insert(p.clone());
                continue;
            }
            self.leave_inner();
            if let Some(t) = &target {
                let mut e = allowed;
                let _ = unsafe { t.DragEnter(&data, keys, *pt, &mut e) };
            }
            *self.inner.borrow_mut() = Some(Inner { place: place.clone(), target });
            found = Some(place);
            break;
        }
        if found.is_none() {
            self.leave_inner();
            describe(&data, DROPIMAGETYPE(-1), "", "");
        }
        let target = self.inner.borrow().as_ref().and_then(|i| i.target.clone());
        if let Some(t) = target {
            effect = allowed;
            if unsafe { t.DragOver(keys, *pt, &mut effect) }.is_err() {
                effect = DROPEFFECT_NONE;
            }
        }
        match &found {
            Some(Place::QuickAccess) => {
                let files = self.files.borrow();
                if !files.is_empty() && files.iter().all(|f| Path::new(f).is_dir()) {
                    describe(&data, DROPIMAGE_LINK, "Pin to %1", "Quick Access");
                    effect = [DROPEFFECT_LINK, DROPEFFECT_COPY, DROPEFFECT_MOVE]
                        .into_iter()
                        .find(|e| allowed.contains(*e))
                        .unwrap_or(DROPEFFECT_NONE);
                }
            }
            // Where it already is: nothing would happen, so nothing is promised.
            Some(Place::Here(dir) | Place::Folder(dir)) if effect == DROPEFFECT_MOVE && !self.right.get() && self.all_in(dir) => {
                describe(&data, DROPIMAGE_NOIMAGE, "", "");
            }
            _ => {}
        }
        self.app.0.borrow_mut().hot = if effect == DROPEFFECT_NONE { None } else { found };
        self.app.redraw();
        effect
    }

    fn all_in(&self, dir: &str) -> bool {
        let files = self.files.borrow();
        !files.is_empty() && files.iter().all(|f| parent_of_path(f).is_some_and(|p| same(&p, dir)))
    }

    /// Gives Hanap the work. A program that made its files for this drag (7-Zip) may delete them
    /// right after, so it is held until they are copied.
    fn hand_over(&self, data: &IDataObject, task: Task, effect: DROPEFFECT) {
        let own = !self.app.0.borrow().own.is_empty() || lasting(data, &files_in(data));
        let source = data
            .cast::<IDataObjectAsyncCapability>()
            .ok()
            .filter(|a| unsafe { a.GetAsyncMode() }.is_ok_and(|b| b.as_bool()))
            .filter(|a| unsafe { a.StartOperation(None) }.is_ok());
        let wait = !own && source.is_none();
        let waiting = Rc::new(Cell::new(true));
        let receipt = Receipt { waiting: waiting.clone(), source, effect };
        self.app.0.borrow_mut().tasks.push((task, receipt));
        self.app.redraw();
        if !wait {
            return;
        }
        let mut msg = MSG::default();
        while waiting.get() {
            unsafe {
                if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    PostQuitMessage(msg.wParam.0 as i32);
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// Returns what the source is told. A move is "nothing left to do" for it: the files are
    /// already gone, so it must not delete anything itself.
    fn dropped(&self, data: &IDataObject, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: DROPEFFECT) -> DROPEFFECT {
        let Some(inner) = self.inner.borrow_mut().take() else { return DROPEFFECT_NONE };
        // Asked again: some programs only make the files at the drop.
        let files = files_in(data);
        let leave = |inner: &Inner| {
            if let Some(t) = &inner.target {
                let _ = unsafe { t.DragLeave() };
            }
        };
        match &inner.place {
            _ if effect == DROPEFFECT_NONE => {
                leave(&inner);
                return DROPEFFECT_NONE;
            }
            Place::QuickAccess => {
                self.hand_over(data, Task::Pin(files), DROPEFFECT_NONE);
                return DROPEFFECT_NONE;
            }
            Place::RecycleBin if !files.is_empty() => {
                leave(&inner);
                let task = if keys.contains(MK_SHIFT) { Task::Delete(files) } else { Task::Recycle(files) };
                self.hand_over(data, task, DROPEFFECT_NONE);
                return DROPEFFECT_NONE;
            }
            Place::Folder(to) | Place::Here(to) if !files.is_empty() && Path::new(to).is_dir() => {
                let choice = if self.right.get() {
                    self.ask(data, to, pt, effect)
                } else {
                    effect
                };
                if choice == DROPEFFECT_LINK {
                    leave(&inner);
                    return self.make_shortcuts(data, to, pt);
                }
                leave(&inner);
                let to = to.clone();
                if choice == DROPEFFECT_COPY {
                    self.hand_over(data, Task::Copy { files, to }, DROPEFFECT_COPY);
                    return DROPEFFECT_COPY;
                }
                if choice == DROPEFFECT_MOVE && !files.iter().all(|f| parent_of_path(f).is_some_and(|p| same(&p, &to))) {
                    self.hand_over(data, Task::Move { files, to }, DROPEFFECT_NONE);
                }
                return DROPEFFECT_NONE;
            }
            _ => {}
        }
        // A program, zip, shortcut, or something that is no file yet: Windows' own.
        let mut done = self.allowed.get();
        match &inner.target {
            Some(t) if unsafe { t.Drop(data, keys, *pt, &mut done) }.is_ok() => done,
            _ => DROPEFFECT_NONE,
        }
    }

    fn make_shortcuts(&self, data: &IDataObject, to: &str, pt: &POINTL) -> DROPEFFECT {
        let Some(t) = shell_target(to) else { return DROPEFFECT_NONE };
        let keys = MODIFIERKEYS_FLAGS(MK_ALT);
        let mut effect = DROPEFFECT_LINK;
        unsafe {
            let _ = t.DragEnter(data, MODIFIERKEYS_FLAGS(MK_ALT | 1), *pt, &mut effect);
            effect = DROPEFFECT_LINK;
            let _ = t.DragOver(MODIFIERKEYS_FLAGS(MK_ALT | 1), *pt, &mut effect);
            effect = DROPEFFECT_LINK;
            if t.Drop(data, keys, *pt, &mut effect).is_err() {
                return DROPEFFECT_NONE;
            }
        }
        DROPEFFECT_LINK
    }

    /// The menu after a drag with the right button: Windows' lines and those of installed
    /// programs (7-Zip and the like). The bold line is what the left button would have done.
    fn ask(&self, data: &IDataObject, to: &str, pt: &POINTL, usual: DROPEFFECT) -> DROPEFFECT {
        const COPY: u32 = 0x7001;
        const MOVE: u32 = 0x7002;
        const LINK: u32 = 0x7003;
        const CANCEL: u32 = 0x7004;
        let hwnd = self.app.hwnd();
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return DROPEFFECT_NONE };
            let mut addons: Vec<(IContextMenu, u32, u32)> = Vec::new();
            let mut next = 1u32;
            for addon in drop_menu_addons(data, to) {
                let before = GetMenuItemCount(menu).max(0) as u32;
                // The number of ids it used is lost in this binding, so each gets a range.
                if addon.QueryContextMenu(menu, before, next, next + 0x1FF, 0).is_ok()
                    && GetMenuItemCount(menu) as u32 > before
                {
                    addons.push((addon, next, next + 0x1FF));
                    next += 0x200;
                }
                if next > 0x6000 {
                    break;
                }
            }
            if !addons.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let allowed = self.allowed.get();
            for (id, text, effect) in [
                (COPY, w!("&Copy here"), DROPEFFECT_COPY),
                (MOVE, w!("&Move here"), DROPEFFECT_MOVE),
                (LINK, w!("Create &shortcuts here"), DROPEFFECT_LINK),
            ] {
                if allowed.contains(effect) {
                    let _ = AppendMenuW(menu, MF_STRING, id as usize, text);
                    if usual == effect {
                        let _ = SetMenuDefaultItem(menu, id, 0);
                    }
                }
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CANCEL as usize, w!("Cancel"));

            MENUS.with(|m| *m.borrow_mut() = addons.iter().map(|a| a.0.clone()).collect());
            let _ = SetForegroundWindow(hwnd);
            let id = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, hwnd, None).0 as u32;
            MENUS.with(|m| m.borrow_mut().clear());

            if let Some((addon, first, _)) = addons.iter().find(|(_, a, b)| (*a..=*b).contains(&id)) {
                let info = CMINVOKECOMMANDINFO {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                    hwnd,
                    lpVerb: PCSTR((id - first) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                if let Err(e) = addon.InvokeCommand(&info) {
                    self.app.0.borrow_mut().message = Some(format!("That menu item failed: {}", e.message()));
                }
            }
            let _ = DestroyMenu(menu);
            match id {
                COPY => DROPEFFECT_COPY,
                MOVE => DROPEFFECT_MOVE,
                LINK => DROPEFFECT_LINK,
                _ => DROPEFFECT_NONE,
            }
        }
    }
}

/// What programs add to the right-drag menu of a folder.
unsafe fn drop_menu_addons(data: &IDataObject, to: &str) -> Vec<IContextMenu> {
    let mut found: Vec<IContextMenu> = Vec::new();
    let mut seen: HashSet<u128> = HashSet::new();
    let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(to), None) else { return found };
    let Ok(pidl) = SHGetIDListFromObject(&item) else { return found };
    let classes = if crate::win_fs::is_drive_root(to) { ["Drive", "Folder"] } else { ["Directory", "Folder"] };
    for class in classes {
        let path = HSTRING::from(format!(r"{class}\shellex\DragDropHandlers"));
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CLASSES_ROOT, &path, 0, KEY_READ, &mut key).is_err() {
            continue;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            // The class id is the value of the key, or its name.
            let mut value = [0u16; 128];
            let mut size = std::mem::size_of_val(&value) as u32;
            let _ = RegGetValueW(key, PCWSTR(name.as_ptr()), PCWSTR::null(), RRF_RT_REG_SZ, None, Some(value.as_mut_ptr() as *mut _), Some(&mut size));
            let id = [&value[..], &name[..]].into_iter().find_map(|s| {
                windows::Win32::System::Com::CLSIDFromString(PCWSTR(s.as_ptr())).ok()
            });
            let Some(id) = id.filter(|id| seen.insert(id.to_u128())) else { continue };
            let Ok(init) = CoCreateInstance::<_, IShellExtInit>(&id, None, CLSCTX_INPROC_SERVER) else { continue };
            if init.Initialize(Some(pidl), data, HKEY::default()).is_ok() {
                if let Ok(menu) = init.cast() {
                    found.push(menu);
                }
            }
        }
        let _ = RegCloseKey(key);
    }
    ILFree(Some(pidl));
    found
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> WinResult<()> {
        let Some(data) = data else { return Ok(()) };
        *self.data.borrow_mut() = Some(data.clone());
        *self.files.borrow_mut() = files_in(data);
        self.no_target.borrow_mut().clear();
        self.app.enter();
        let now = unsafe { &mut *effect };
        *now = self.over(keys, pt, *now);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragEnter(self.app.hwnd(), data, &POINT { x: pt.x, y: pt.y }, *now) };
        }
        Ok(())
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> WinResult<()> {
        let now = unsafe { &mut *effect };
        *now = self.over(keys, pt, *now);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragOver(&POINT { x: pt.x, y: pt.y }, *now) };
        }
        Ok(())
    }

    fn DragLeave(&self) -> WinResult<()> {
        self.leave_inner();
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragLeave() };
        }
        self.data.borrow_mut().take();
        self.app.leave();
        Ok(())
    }

    fn Drop(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> WinResult<()> {
        let now = unsafe { &mut *effect };
        let Some(data) = data else { return Ok(()) };
        // The button is up already; the target must still know which one it was.
        let button = if self.right.get() { MK_RBUTTON } else { MODIFIERKEYS_FLAGS(1) };
        let would = self.over(keys | button, pt, *now);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.Drop(data, &POINT { x: pt.x, y: pt.y }, would) };
        }
        self.app.leave();
        *now = self.dropped(data, keys, pt, would);
        self.data.borrow_mut().take();
        Ok(())
    }
}

#[cfg(test)]
#[path = "drag_drop_tests.rs"]
mod tests;
#[cfg(test)]
pub use tests::live_test;
