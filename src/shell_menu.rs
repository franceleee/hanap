//! The Windows right-click menu, the one Windows 10 shows, with everything installed programs add
//! to it. It is Hanap's only menu for files, folders, drives and empty space ([Claude] 1.0.25);
//! Hanap puts a few lines of its own in it. It runs on its own thread with a hidden window, so a
//! slow add-on does not freeze Hanap's window. The thread also runs drive commands (Eject,
//! Format, Rename) and hears when drives come and go.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use windows::core::{w, Interface, PCSTR, PCWSTR, PSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, ILFree, SHBindToParent,
    SHChangeNotifyEntry, SHChangeNotifyRegister, SHGetDesktopFolder, SHParseDisplayName,
    CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, SHCNRF_SOURCE,
    SHGDNF, SHGDN_FOREDITING, SHGDN_INFOLDER,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::models::BgEvent;

const FIRST_ID: u32 = 1;
const LAST_ID: u32 = 0x6FFF;
/// Hanap's own lines are numbered from here.
const OWN_ID: u32 = 0x7000;
const WM_REQUEST: u32 = WM_APP + 1;
const WM_SHELL_CHANGE: u32 = WM_APP + 2;
const CMF_EXPLORE: u32 = 0x4;
const CMF_CANRENAME: u32 = 0x10;
const CMF_EXTENDEDVERBS: u32 = 0x100;
const GCS_VERBW: u32 = 4;
const MASK_UNICODE: u32 = 0x4000;
const MASK_PTINVOKE: u32 = 0x2000_0000;
/// An add-on that has not answered for this long is left behind and a new thread started.
const STUCK: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Files, folders or a drive that share one parent folder.
    Items(Vec<String>),
    /// Empty space inside a folder.
    Background(String),
}

/// A line Hanap puts in the Windows menu. `pick` comes back when it is chosen.
#[derive(Debug, Clone, PartialEq)]
pub enum Extra {
    Item { text: String, pick: u32, enabled: bool, checked: bool },
    Sub { text: String, items: Vec<Extra> },
    Line,
}

/// A right-click menu to show.
#[derive(Debug, Clone, Default)]
pub struct Popup {
    /// None: only Hanap's own lines (empty space in This PC).
    pub target: Option<Target>,
    /// Screen position; the pointer when None.
    pub at: Option<(i32, i32)>,
    /// Shift was held: also the items Windows normally hides.
    pub extended: bool,
    pub can_rename: bool,
    /// Pinned to Hanap's Quick Access already.
    pub pinned: bool,
    /// Above everything else (View, Sort by, ... on empty space).
    pub top: Vec<Extra>,
    /// Empty space: Paste, which Explorer adds itself.
    pub paste: Option<Extra>,
    /// Right under Open.
    pub after_open: Vec<Extra>,
    /// The Hanap submenu.
    pub hanap: Vec<Extra>,
    /// Shown instead when Windows cannot reach the item (drive not plugged in).
    pub offline: Vec<Extra>,
}

/// What was chosen, when Hanap does it itself. Everything else Windows has already run.
#[derive(Debug, Clone, PartialEq)]
pub enum Picked {
    Own(u32),
    /// Windows' name for the command, lower case: cut, copy, paste, delete, rename...
    Verb(String),
    /// New > something made this file.
    Made(String),
}

/// What Windows can do to a whole drive.
#[derive(Debug, Clone)]
pub enum DriveAction {
    Eject,
    /// Cuts off programs that still have files open on it.
    EjectAnyway,
    /// Windows' own Eject, for what Hanap's cannot do.
    EjectWithWindows,
    Rename(String),
    Format,
}

enum Request {
    Show { id: u64, popup: Popup },
    Drive { root: String, action: DriveAction },
}

struct Shared {
    worker: Option<(Sender<Request>, isize)>,
    next_id: u64,
    /// Since when Windows is putting a menu together. None: nothing going on, or it is on screen.
    building: Option<Instant>,
    /// Headless tests: menus are kept here instead of being shown.
    #[cfg(test)]
    asked: Vec<Popup>,
}

/// Handle to the menu thread. Clones are the same menu; Hanap's window keeps one in egui's
/// memory so any menu can reach it.
#[derive(Clone)]
pub struct ShellMenu {
    shared: Arc<Mutex<Shared>>,
    events: Sender<BgEvent>,
    ctx: egui::Context,
}

impl ShellMenu {
    pub fn new(events: Sender<BgEvent>, ctx: egui::Context) -> Self {
        let shared = Shared {
            worker: None,
            next_id: 1,
            building: None,
            #[cfg(test)]
            asked: Vec::new(),
        };
        Self { shared: Arc::new(Mutex::new(shared)), events, ctx }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the thread now, so drives that come and go are noticed from the beginning.
    pub fn start(&self) -> Result<(), String> {
        let mut shared = self.lock();
        self.ensure_worker(&mut shared)
    }

    fn ensure_worker(&self, shared: &mut Shared) -> Result<(), String> {
        if shared.worker.is_none() {
            shared.worker = Some(start(self.clone())?);
        }
        Ok(())
    }

    fn send(&self, shared: &mut Shared, request: Request) -> Result<(), String> {
        self.ensure_worker(shared)?;
        let Some((tx, hwnd)) = &shared.worker else {
            return Err("Windows menu is not available.".to_string());
        };
        let sent = tx.send(request).is_ok()
            && unsafe {
                PostMessageW(HWND(*hwnd as *mut c_void), WM_REQUEST, WPARAM(0), LPARAM(0)).is_ok()
            };
        if sent {
            Ok(())
        } else {
            shared.worker = None;
            Err("The Windows menu stopped working. Try again.".to_string())
        }
    }

    /// Shows a menu. The answer comes as BgEvent::MenuPicked with the number returned here.
    pub fn popup(&self, mut popup: Popup) -> Result<u64, String> {
        let mut shared = self.lock();
        let id = shared.next_id;
        shared.next_id += 1;
        if cfg!(test) {
            #[cfg(test)]
            shared.asked.push(popup);
            return Ok(id);
        }
        // Where the pointer is now, not where it is once the menu is ready.
        if popup.at.is_none() {
            let mut point = POINT::default();
            if unsafe { GetCursorPos(&mut point) }.is_ok() {
                popup.at = Some((point.x, point.y));
            }
        }
        if shared.building.is_some_and(|t| t.elapsed() > STUCK) {
            shared.worker = None;
        }
        shared.building = Some(Instant::now());
        self.send(&mut shared, Request::Show { id, popup })?;
        Ok(id)
    }

    pub fn ctx(&self) -> egui::Context {
        self.ctx.clone()
    }

    #[cfg(test)]
    pub fn asked_count(&self) -> usize {
        self.lock().asked.len()
    }

    #[cfg(test)]
    fn show_for_test(&self, popup: Popup) {
        let mut shared = self.lock();
        self.send(&mut shared, Request::Show { id: 1, popup }).unwrap();
    }

    #[cfg(test)]
    pub fn forget_asked(&self) {
        self.lock().asked.clear();
    }

    /// The menu asked for last (headless tests).
    #[cfg(test)]
    pub fn last_asked(&self) -> Option<Popup> {
        self.lock().asked.last().cloned()
    }

    pub fn drive(&self, root: &str, action: DriveAction) -> Result<(), String> {
        self.send(&mut self.lock(), Request::Drive { root: root.to_string(), action })
    }

}

fn start(menu: ShellMenu) -> Result<(Sender<Request>, isize), String> {
    let (tx, rx) = crossbeam_channel::unbounded::<Request>();
    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<isize, String>>(1);
    std::thread::spawn(move || unsafe {
        match create_owner_window() {
            Ok(hwnd) => {
                EVENTS.with(|e| *e.borrow_mut() = Some(menu.events.clone()));
                listen_for_drives(hwnd);
                let _ = ready_tx.send(Ok(hwnd.0 as isize));
                message_loop(hwnd, &rx, &menu);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        }
    });
    match ready_rx.recv() {
        Ok(Ok(hwnd)) => Ok((tx, hwnd)),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("Could not start the Windows menu.".to_string()),
    }
}

thread_local! {
    /// The open menu, so submenus such as "Send to" can fill themselves in.
    static OPEN_MENU: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
    /// Where window_proc reports drive changes.
    static EVENTS: RefCell<Option<Sender<BgEvent>>> = const { RefCell::new(None) };
}

fn drives_changed() {
    EVENTS.with(|e| {
        if let Some(tx) = e.borrow().as_ref() {
            let _ = tx.send(BgEvent::DrivesChanged);
        }
    });
}

/// Asks the shell to report drives and discs added, removed or renamed. Windows also tells every
/// window about drive letters by itself (WM_DEVICECHANGE).
unsafe fn listen_for_drives(hwnd: HWND) {
    const SHELL_LEVEL: SHCNRF_SOURCE = SHCNRF_SOURCE(0x0002);
    // Media inserted/removed, drive removed/added, folder (drive) renamed.
    const WANTED: i32 = 0x20 | 0x40 | 0x80 | 0x100 | 0x2_0000;
    if let Ok(this_pc) = Pidl::parse("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}") {
        let entry = SHChangeNotifyEntry { pidl: this_pc.0, fRecursive: false.into() };
        SHChangeNotifyRegister(hwnd, SHELL_LEVEL, WANTED, WM_SHELL_CHANGE, 1, &entry);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        let menu = OPEN_MENU.with(|m| m.borrow().clone());
        if let Some(menu) = menu {
            if let Ok(m3) = menu.cast::<IContextMenu3>() {
                let mut result = LRESULT(0);
                if m3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut result)).is_ok() {
                    return result;
                }
            } else if let Ok(m2) = menu.cast::<IContextMenu2>() {
                if m2.HandleMenuMsg(msg, wparam, lparam).is_ok() {
                    return LRESULT(0);
                }
            }
        }
    }
    const DRIVE_ARRIVED: usize = 0x8000;
    const DRIVE_GONE: usize = 0x8004;
    if msg == WM_SHELL_CHANGE || (msg == WM_DEVICECHANGE && matches!(wparam.0, DRIVE_ARRIVED | DRIVE_GONE)) {
        drives_changed();
        return LRESULT(1);
    }
    // Another Hanap window (or this one) is about to eject or format a drive: let go of it.
    if msg == crate::drive_release::message() {
        let events = EVENTS.with(|e| e.borrow().clone());
        crate::drive_release::on_message(wparam.0, lparam.0, events);
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn create_owner_window() -> Result<HWND, String> {
    let fail = |e: windows::core::Error| format!("Could not start the Windows menu: {}", e);
    OleInitialize(None).map_err(fail)?;
    let instance = GetModuleHandleW(None).map_err(fail)?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: w!("HanapShellMenu"),
        ..Default::default()
    };
    // Returns 0 if the class is already registered, which is fine.
    RegisterClassW(&class);
    CreateWindowExW(
        WS_EX_TOOLWINDOW,
        w!("HanapShellMenu"),
        w!("Hanap menu"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        instance,
        None,
    )
    .map_err(fail)
}

unsafe fn message_loop(hwnd: HWND, rx: &Receiver<Request>, shell: &ShellMenu) {
    let mut msg = MSG::default();
    // Keeps pumping afterwards too: windows opened by a menu item may rely on this thread.
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        if msg.hwnd == hwnd && msg.message == WM_REQUEST {
            // Again until empty: requests sent while a Windows menu was open are still here.
            loop {
                let batch: Vec<Request> = rx.try_iter().collect();
                if batch.is_empty() {
                    break;
                }
                let newest = batch.iter().rposition(|r| matches!(r, Request::Show { .. }));
                for (i, request) in batch.into_iter().enumerate() {
                    if matches!(request, Request::Show { .. }) && Some(i) != newest {
                        continue;
                    }
                    let done = match request {
                        Request::Show { id, popup } => show_menu(hwnd, id, &popup, shell),
                        Request::Drive { root, action } => drive_action(hwnd, &root, action, &shell.events),
                    };
                    if let Err(e) = done {
                        let _ = shell.events.send(BgEvent::StatusMessage(e));
                    }
                    shell.ctx.request_repaint();
                }
            }
            continue;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

/// Name of a menu item without the underline mark and shortcut text.
fn clean_text(raw: &str) -> String {
    let raw = raw.split('\t').next().unwrap_or("");
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
            continue;
        }
        out.push(c);
    }
    out.trim().to_string()
}

unsafe fn verb_of(menu: &IContextMenu, id: u32) -> String {
    if !(FIRST_ID..=LAST_ID).contains(&id) {
        return String::new();
    }
    let mut buf = [0u16; 260];
    let ok = menu
        .GetCommandString((id - FIRST_ID) as usize, GCS_VERBW, None, PSTR(buf.as_mut_ptr() as *mut u8), 259)
        .is_ok();
    if !ok {
        return String::new();
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..end])
}

/// Runs an item by number and reports a changed clipboard. Eject and Format first make every
/// Hanap window let go of the drive.
unsafe fn run_item(
    hwnd: HWND,
    menu: &IContextMenu,
    id: u32,
    target: &Target,
    point: POINT,
    events: &Sender<BgEvent>,
) -> Result<(), String> {
    if let Target::Items(paths) = target {
        if let [root] = paths.as_slice() {
            if crate::win_fs::is_drive_root(root) {
                match verb_of(menu, id).to_ascii_lowercase().as_str() {
                    "format" => return start_format(root, events),
                    "eject" if crate::eject::handles(root) => {
                        start_eject(root, false, events);
                        return Ok(());
                    }
                    "eject" => crate::drive_release::ask_all_windows(root, EJECT_HOLD),
                    _ => {}
                }
            }
        }
    }
    run_verb(hwnd, menu, id, target, point, events)
}

unsafe fn run_verb(
    hwnd: HWND,
    menu: &IContextMenu,
    id: u32,
    target: &Target,
    point: POINT,
    events: &Sender<BgEvent>,
) -> Result<(), String> {
    let before = GetClipboardSequenceNumber();
    // A command number is passed in place of the verb text.
    let verb = PCSTR((id - FIRST_ID) as usize as *const u8);
    let result = invoke(menu, hwnd, verb, &working_dir(target), point)
        .map_err(|e| format!("That Windows menu item failed: {}", e));
    if GetClipboardSequenceNumber() != before {
        let _ = events.send(BgEvent::ShellClipboardChanged);
    }
    result
}

/// How long Hanap windows stay off a drive that is being ejected or formatted. Formatting ends
/// it early, when Windows' Format window closes.
const EJECT_HOLD: Duration = Duration::from_secs(20);
const FORMAT_HOLD: Duration = Duration::from_secs(6 * 3600);

unsafe fn drive_action(hwnd: HWND, root: &str, action: DriveAction, events: &Sender<BgEvent>) -> Result<(), String> {
    if matches!(action, DriveAction::Eject | DriveAction::EjectAnyway) && crate::eject::handles(root) {
        start_eject(root, matches!(action, DriveAction::EjectAnyway), events);
        return Ok(());
    }
    let _ = SetForegroundWindow(hwnd);
    let verb = match action {
        DriveAction::Format => return start_format(root, events),
        DriveAction::Rename(name) => {
            rename_drive(hwnd, root, &name)?;
            let _ = events.send(BgEvent::DrivesChanged);
            return Ok(());
        }
        DriveAction::Eject | DriveAction::EjectAnyway | DriveAction::EjectWithWindows => "eject",
    };
    let target = Target::Items(vec![root.to_string()]);
    let menu = context_menu_for(hwnd, &target)?;
    let popup = CreatePopupMenu().map_err(|e| format!("Windows menu failed: {}", e))?;
    let filled = menu.QueryContextMenu(popup, 0, FIRST_ID, LAST_ID, CMF_EXPLORE);
    let id = (0..GetMenuItemCount(popup)).map(|pos| GetMenuItemID(popup, pos)).find(|id| {
        *id != u32::MAX && verb_of(&menu, *id).eq_ignore_ascii_case(verb)
    });
    let result = match (filled, id) {
        (Err(e), _) => Err(format!("Windows menu failed: {}", e)),
        (_, None) => Err(format!("Windows does not offer {} for {}", verb, root)),
        (_, Some(id)) => {
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            if verb == "eject" {
                crate::drive_release::ask_all_windows(root, EJECT_HOLD);
            }
            run_verb(hwnd, &menu, id, &target, point, events)
        }
    };
    let _ = DestroyMenu(popup);
    result
}

/// Renames the drive the way Explorer does; Windows asks for permission itself when needed.
unsafe fn rename_drive(hwnd: HWND, root: &str, name: &str) -> Result<(), String> {
    let fail = |e: windows::core::Error| format!("Could not rename {}: {}", root, e.message());
    let pidl = Pidl::parse(root)?;
    let mut child = std::ptr::null_mut();
    let folder: IShellFolder = SHBindToParent(pidl.0, Some(&mut child)).map_err(fail)?;
    let name_w = wide(name);
    // In its folder, the text a person edits.
    let kind = SHGDNF(SHGDN_INFOLDER.0 | SHGDN_FOREDITING.0);
    folder.SetNameOf(hwnd, child, PCWSTR(name_w.as_ptr()), kind, None).map_err(fail)
}

/// Hanap's own Eject (eject.rs), on its own thread because it can keep trying for some seconds.
fn start_eject(root: &str, force: bool, events: &Sender<BgEvent>) {
    static UNDER_WAY: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let under_way = || UNDER_WAY.lock().unwrap_or_else(|e| e.into_inner());
    if under_way().iter().any(|r| r == root) {
        return;
    }
    under_way().push(root.to_string());
    let (root, events) = (root.to_string(), events.clone());
    std::thread::spawn(move || {
        crate::drive_release::ask_all_windows(&root, EJECT_HOLD);
        let result = crate::eject::eject(&root, force);
        UNDER_WAY.lock().unwrap_or_else(|e| e.into_inner()).retain(|r| *r != root);
        let event = match result {
            Ok(()) => BgEvent::EjectDone { root: root.clone(), in_use: None },
            Err(crate::eject::EjectError::Busy(programs)) => {
                crate::drive_release::ask_all_windows(&root, Duration::ZERO);
                BgEvent::EjectDone { root: root.clone(), in_use: Some(programs) }
            }
            Err(crate::eject::EjectError::UseWindows) => BgEvent::EjectWithWindows(root.clone()),
        };
        let _ = events.send(event);
        let _ = events.send(BgEvent::DrivesChanged);
    });
}

/// Opens Windows' Format window on its own thread, so it does not block other menus. Nothing is
/// erased until Start is pressed there.
fn start_format(root: &str, events: &Sender<BgEvent>) -> Result<(), String> {
    #[link(name = "shell32")]
    extern "system" {
        fn SHFormatDrive(hwnd: *mut c_void, drive: u32, fmt_id: u32, options: u32) -> u32;
    }
    const SHFMT_ID_DEFAULT: u32 = 0xFFFF;
    let letter = crate::win_fs::drive_letter(root).ok_or_else(|| format!("{} is not a drive.", root))?;
    let (root, events) = (root.to_string(), events.clone());
    std::thread::spawn(move || unsafe {
        let hwnd = match create_owner_window() {
            Ok(h) => h,
            Err(e) => {
                let _ = events.send(BgEvent::StatusMessage(e));
                return;
            }
        };
        crate::drive_release::ask_all_windows(&root, FORMAT_HOLD);
        let _ = SetForegroundWindow(hwnd);
        SHFormatDrive(hwnd.0, letter as u32 - 'A' as u32, SHFMT_ID_DEFAULT, 0);
        crate::drive_release::ask_all_windows(&root, Duration::ZERO);
        let _ = DestroyWindow(hwnd);
        let _ = events.send(BgEvent::DrivesChanged);
    });
    Ok(())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A shell item ID list that frees itself.
struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    unsafe fn parse(path: &str) -> Result<Self, String> {
        let w = wide(path);
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None)
            .map_err(|e| format!("Windows cannot open {}: {}", path, e))?;
        Ok(Self(pidl))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { ILFree(Some(self.0 as *const _)) }
    }
}

/// Asks the shell for the context menu object of the target.
unsafe fn context_menu_for(hwnd: HWND, target: &Target) -> Result<IContextMenu, String> {
    let fail = |e: windows::core::Error| format!("Windows menu unavailable here: {}", e);
    match target {
        Target::Items(paths) => {
            let full = paths
                .iter()
                .map(|p| Pidl::parse(p))
                .collect::<Result<Vec<_>, _>>()?;
            let mut parent: Option<IShellFolder> = None;
            let mut children: Vec<*const ITEMIDLIST> = Vec::new();
            for pidl in &full {
                let mut child = std::ptr::null_mut();
                let folder: IShellFolder = SHBindToParent(pidl.0, Some(&mut child)).map_err(fail)?;
                parent.get_or_insert(folder);
                // Points into `full`, which stays alive until the menu object exists.
                children.push(child as *const _);
            }
            let parent = parent.ok_or_else(|| "Nothing selected.".to_string())?;
            parent.GetUIObjectOf(hwnd, &children, None).map_err(fail)
        }
        Target::Background(dir) => {
            let pidl = Pidl::parse(dir)?;
            let desktop = SHGetDesktopFolder().map_err(fail)?;
            let folder: IShellFolder = desktop.BindToObject(pidl.0, None).map_err(fail)?;
            folder.CreateViewObject(hwnd).map_err(fail)
        }
    }
}

fn working_dir(target: &Target) -> String {
    match target {
        Target::Items(paths) => paths
            .first()
            .and_then(|p| Path::new(p).parent())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
        Target::Background(dir) => dir.clone(),
    }
}

/// Runs one menu command. `verb` is either a command number or a verb name.
unsafe fn invoke(
    menu: &IContextMenu,
    hwnd: HWND,
    verb: PCSTR,
    dir: &str,
    point: POINT,
) -> windows::core::Result<()> {
    let dir_w = wide(dir);
    let named = verb.0 as usize > 0xFFFF;
    let name_w = if named { wide(&verb.to_string().unwrap_or_default()) } else { Vec::new() };
    let info = CMINVOKECOMMANDINFOEX {
        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: MASK_UNICODE | MASK_PTINVOKE,
        hwnd,
        lpVerb: verb,
        lpVerbW: if named { PCWSTR(name_w.as_ptr()) } else { PCWSTR(verb.0 as usize as *const u16) },
        // A drive has no folder around it.
        lpDirectoryW: if dir.is_empty() { PCWSTR::null() } else { PCWSTR(dir_w.as_ptr()) },
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: point,
        ..Default::default()
    };
    menu.InvokeCommand(&info as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO)
}

/// A menu that is ready to be shown.
struct Built {
    menu: Option<IContextMenu>,
    popup: HMENU,
}

impl Drop for Built {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.popup);
        }
    }
}

/// Text and command name of the line at `pos`. The text is None for a separator.
unsafe fn line_at(menu: Option<&IContextMenu>, popup: HMENU, pos: u32) -> (Option<String>, String) {
    let mut buf = [0u16; 400];
    let mut info = MENUITEMINFOW {
        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_ID | MIIM_STRING | MIIM_SUBMENU,
        dwTypeData: PWSTR(buf.as_mut_ptr()),
        cch: buf.len() as u32 - 1,
        ..Default::default()
    };
    if GetMenuItemInfoW(popup, pos, true, &mut info).is_err() || info.fType.0 & MFT_SEPARATOR.0 != 0 {
        return (None, String::new());
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(0);
    let text = clean_text(&String::from_utf16_lossy(&buf[..end]));
    let verb = match menu {
        Some(m) if info.hSubMenu.is_invalid() => verb_of(m, info.wID).to_ascii_lowercase(),
        _ => String::new(),
    };
    (Some(text), verb)
}

unsafe fn find_verb(menu: Option<&IContextMenu>, popup: HMENU, verb: &str) -> Option<u32> {
    (0..GetMenuItemCount(popup).max(0) as u32).find(|pos| line_at(menu, popup, *pos).1 == verb)
}

/// Puts Hanap's lines in at `pos`; returns the position after them.
unsafe fn insert(popup: HMENU, mut pos: u32, lines: &[Extra]) -> u32 {
    for line in lines {
        let at = MF_BYPOSITION;
        let done = match line {
            Extra::Line => InsertMenuW(popup, pos, at | MF_SEPARATOR, 0, None),
            Extra::Item { text, pick, enabled, checked } => {
                let mut flags = at | MF_STRING;
                if !enabled {
                    flags |= MF_GRAYED;
                }
                if *checked {
                    flags |= MF_CHECKED;
                }
                InsertMenuW(popup, pos, flags, (OWN_ID + pick) as usize, PCWSTR(wide(&text.replace('&', "&&")).as_ptr()))
            }
            Extra::Sub { text, items } => match CreatePopupMenu() {
                Ok(sub) => {
                    insert(sub, 0, items);
                    InsertMenuW(popup, pos, at | MF_POPUP, sub.0 as usize, PCWSTR(wide(text).as_ptr()))
                }
                Err(e) => Err(e),
            },
        };
        if done.is_ok() {
            pos += 1;
        }
    }
    pos
}

/// Fills in the Windows menu and tidies it to the Windows 10 one plus Hanap's few lines.
unsafe fn build(hwnd: HWND, want: &Popup) -> Result<Built, String> {
    let fail = |e: windows::core::Error| format!("Windows menu failed: {}", e);
    let mut built = Built { menu: None, popup: CreatePopupMenu().map_err(fail)? };
    let popup = built.popup;
    if let Some(target) = &want.target {
        let mut flags = CMF_EXPLORE;
        if want.can_rename {
            flags |= CMF_CANRENAME;
        }
        if want.extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        let filled = context_menu_for(hwnd, target).and_then(|menu| {
            menu.QueryContextMenu(popup, 0, FIRST_ID, LAST_ID, flags).map_err(fail)?;
            Ok(menu)
        });
        match filled {
            Ok(menu) => built.menu = Some(menu),
            Err(e) if want.offline.is_empty() => return Err(e),
            Err(_) => {
                insert(popup, 0, &want.offline);
                return Ok(built);
            }
        }
    }
    let menu = built.menu.as_ref();

    for pos in (0..GetMenuItemCount(popup).max(0) as u32).rev() {
        let (text, verb) = line_at(menu, popup, pos);
        let Some(text) = text else { continue };
        // As the default file manager Hanap is what Open does; its name there is for Explorer.
        if verb == "open" && text.eq_ignore_ascii_case("open in hanap") {
            let mut name = wide("Open");
            let info = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_STRING,
                dwTypeData: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            };
            let _ = SetMenuItemInfoW(popup, pos, true, &info);
            continue;
        }
        // Hanap's own entry for Explorer, what Hanap offers itself under Open, newer Windows
        // additions, and what Windows 10 only shows with Shift.
        let unwanted = matches!(
            verb.as_str(),
            "openinhanap" | "opennewwindow" | "opennewtab" | "opennewprocess" | "pintohomefile"
        ) || text.eq_ignore_ascii_case("open in hanap")
            || (!want.extended && matches!(verb.as_str(), "copyaspath" | "windows.copyaspath"));
        if unwanted {
            let _ = DeleteMenu(popup, pos, MF_BYPOSITION);
        } else if verb == "pintohome" && want.pinned {
            let id = GetMenuItemID(popup, pos as i32);
            let _ = ModifyMenuW(popup, pos, MF_BYPOSITION | MF_STRING, id as usize, w!("Unpin from Quick access"));
        }
    }

    // From the bottom up, so the positions found stay right.
    if !want.hanap.is_empty() {
        let lines = [Extra::Line, Extra::Sub { text: "Hanap".to_string(), items: want.hanap.clone() }, Extra::Line];
        let pos = find_verb(menu, popup, "cut")
            .or_else(|| find_verb(menu, popup, "copy"))
            .or_else(|| find_verb(menu, popup, "properties"))
            .unwrap_or(GetMenuItemCount(popup).max(0) as u32);
        insert(popup, pos, &lines);
    }
    if !want.after_open.is_empty() {
        let pos = find_verb(menu, popup, "open").map_or(0, |p| p + 1);
        insert(popup, pos, &want.after_open);
    }
    if !want.top.is_empty() {
        let pos = insert(popup, 0, &want.top);
        let pos = insert(popup, pos, &[Extra::Line]);
        if let Some(paste) = want.paste.clone().filter(|_| find_verb(menu, popup, "paste").is_none()) {
            insert(popup, pos, &[paste, Extra::Line]);
        }
    }

    // No separator at an end or next to another.
    let mut line_below = true;
    for pos in (0..GetMenuItemCount(popup).max(0) as u32).rev() {
        let is_line = line_at(menu, popup, pos).0.is_none();
        if is_line && (line_below || pos == 0) {
            let _ = DeleteMenu(popup, pos, MF_BYPOSITION);
        } else {
            line_below = is_line;
        }
    }
    Ok(built)
}

/// [Claude] 1.0.24: Windows leaves out a program's item when that program is slow to start (seen
/// with MediaInfo on a busy PC). By then it has started, so a slow answer is asked for once more.
unsafe fn build_patiently(hwnd: HWND, want: &Popup) -> Result<Built, String> {
    let started = Instant::now();
    let first = build(hwnd, want)?;
    if started.elapsed() < Duration::from_millis(700) {
        return Ok(first);
    }
    match build(hwnd, want) {
        Ok(again) if GetMenuItemCount(again.popup) >= GetMenuItemCount(first.popup) => Ok(again),
        _ => Ok(first),
    }
}

/// True when Hanap carries this command out itself, so its tabs, clipboard, undo and rename box
/// are used instead of an Explorer window.
fn hanap_does(target: &Target, verb: &str) -> bool {
    match target {
        Target::Background(_) => matches!(verb, "paste" | "newfolder" | "refresh" | "undo" | "redo"),
        Target::Items(paths) => {
            let first = paths.first().map(String::as_str).unwrap_or("");
            match verb {
                "open" | "explore" | "pintohome" | "paste" => Path::new(first).is_dir(),
                "rename" => true,
                "cut" | "copy" | "delete" => !crate::win_fs::is_drive_root(first),
                _ => false,
            }
        }
    }
}

/// Dark or light menus, to go with Hanap's colours. Windows has no documented way; Explorer uses
/// these two calls of uxtheme.dll. Without them the menu is simply light.
fn menu_colours(dark: bool) {
    unsafe {
        let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        let by_number = |n: usize| GetProcAddress(lib, PCSTR(n as *const u8));
        if let (Some(mode), Some(flush)) = (by_number(135), by_number(136)) {
            let mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            mode(if dark { 2 } else { 0 });
            flush();
        }
    }
}

unsafe fn show_menu(hwnd: HWND, id: u64, want: &Popup, shell: &ShellMenu) -> Result<(), String> {
    let hanap = GetForegroundWindow();
    let built = build_patiently(hwnd, want);
    shell.lock().building = None;
    let built = built?;
    menu_colours(!crate::theme::palette().is_light());

    let (x, y) = want.at.unwrap_or_default();
    let point = POINT { x, y };
    // Windows' own dialogs open in the middle of their owner: put that where Hanap is.
    let mut place = RECT::default();
    if GetWindowRect(hanap, &mut place).is_ok() {
        let (w, h) = (place.right - place.left, place.bottom - place.top);
        let _ = SetWindowPos(hwnd, None, place.left, place.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    OPEN_MENU.with(|m| *m.borrow_mut() = built.menu.clone());
    // Needed so the menu closes when you click somewhere else.
    let _ = SetForegroundWindow(hwnd);
    let chosen = TrackPopupMenuEx(built.popup, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, hwnd, None).0 as u32;
    // The keyboard goes back to Hanap, unless the menu closed because you went elsewhere.
    if GetForegroundWindow() == hwnd {
        let _ = SetForegroundWindow(hanap);
    }

    let answer = |pick: Picked| {
        let _ = shell.events.send(BgEvent::MenuPicked { id, pick });
        shell.ctx.request_repaint();
        Ok(())
    };
    let result = match (&built.menu, &want.target) {
        _ if chosen >= OWN_ID => answer(Picked::Own(chosen - OWN_ID)),
        (Some(menu), Some(target)) if chosen >= FIRST_ID => {
            let verb = verb_of(menu, chosen).to_ascii_lowercase();
            let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
            if hanap_does(target, &verb) {
                answer(Picked::Verb(if verb == "delete" && shift { "deleteforever".to_string() } else { verb }))
            } else if let (Target::Background(dir), true) = (target, verb.starts_with('.')) {
                // New > Text Document and the like: Windows makes the file, Hanap then lets you name it.
                let before = names_in(dir);
                run_item(hwnd, menu, chosen, target, point, &shell.events)?;
                let made = (0..20).find_map(|_| {
                    let new = names_in(dir).into_iter().find(|n| !before.contains(n));
                    if new.is_none() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    new
                });
                match made {
                    Some(name) => answer(Picked::Made(Path::new(dir).join(name).to_string_lossy().to_string())),
                    None => Ok(()),
                }
            } else {
                run_item(hwnd, menu, chosen, target, point, &shell.events)
            }
        }
        _ => Ok(()),
    };
    OPEN_MENU.with(|m| *m.borrow_mut() = None);
    result
}

fn names_in(dir: &str) -> HashSet<std::ffi::OsString> {
    std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds real menus (without showing them) and runs the harmless "create shortcut" command.
    #[test]
    fn windows_menu_builds_and_runs_a_command() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("shellmenu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample file.txt");
        std::fs::write(&file, "x").unwrap();
        let file_s = file.to_string_lossy().to_string();
        let dir_s = dir.to_string_lossy().to_string();

        unsafe {
            let hwnd = create_owner_window().unwrap();
            for target in [Target::Items(vec![file_s.clone()]), Target::Background(dir_s)] {
                let menu = context_menu_for(hwnd, &target).unwrap();
                let popup = CreatePopupMenu().unwrap();
                menu.QueryContextMenu(popup, 0, FIRST_ID, LAST_ID, CMF_EXPLORE).unwrap();
                assert!(GetMenuItemCount(popup) > 1, "{:?}", target);
                if matches!(target, Target::Items(_)) {
                    invoke(&menu, hwnd, PCSTR(b"link\0".as_ptr()), &working_dir(&target), POINT::default())
                        .unwrap();
                }
                DestroyMenu(popup).unwrap();
            }
        }
        let made = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "lnk"))
        });
        assert!(made, "no shortcut was created");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn item_names_are_cleaned() {
        assert_eq!(clean_text("Open Git Ba&sh here"), "Open Git Bash here");
        assert_eq!(clean_text("Save && close\tCtrl+S"), "Save & close");
    }

    fn texts(built: &Built) -> Vec<String> {
        unsafe {
            (0..GetMenuItemCount(built.popup) as u32)
                .map(|p| line_at(built.menu.as_ref(), built.popup, p).0.unwrap_or_else(|| "-".to_string()))
                .collect()
        }
    }

    fn own(text: &str) -> Extra {
        Extra::Item { text: text.into(), pick: 0, enabled: true, checked: false }
    }

    /// One list in Windows' order, with Hanap's lines where they belong and no stray separators.
    #[test]
    fn one_menu_with_hanaps_lines_in_it() {
        let dir = std::env::temp_dir().join(format!("hanap_menu_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let file = dir.join("sample file.txt");
        std::fs::write(&file, "x").unwrap();
        let at = |t: &[String], name: &str| {
            t.iter().position(|x| x.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("no {name}: {t:?}"))
        };
        unsafe {
            let hwnd = create_owner_window().unwrap();
            for path in [file.clone(), dir.join("sub")] {
                let folder = path.is_dir();
                let mut want = Popup {
                    target: Some(Target::Items(vec![path.to_string_lossy().to_string()])),
                    can_rename: true,
                    after_open: if folder { vec![own("Open in new tab")] } else { Vec::new() },
                    hanap: vec![own("Copy name")],
                    ..Default::default()
                };
                let t = texts(&build(hwnd, &want).unwrap());
                println!("{t:#?}");
                assert!(at(&t, "Hanap") < at(&t, "Cut"));
                for (a, b) in [("Cut", "Copy"), ("Copy", "Create shortcut"), ("Create shortcut", "Delete"), ("Delete", "Rename"), ("Rename", "Properties")] {
                    assert!(at(&t, a) < at(&t, b), "{a} before {b}: {t:?}");
                }
                if folder {
                    assert_eq!(at(&t, "Open in new tab"), at(&t, "Open") + 1);
                }
                assert!(!t.iter().any(|x| x.eq_ignore_ascii_case("copy as path")), "only with Shift");
                assert!(t[0] != "-" && t.last().unwrap() != "-" && !t.windows(2).any(|w| w[0] == "-" && w[1] == "-"), "{t:?}");
                want.extended = true;
                assert!(texts(&build(hwnd, &want).unwrap()).iter().any(|x| x.eq_ignore_ascii_case("copy as path")));
            }
            let want = Popup {
                target: Some(Target::Background(dir.to_string_lossy().to_string())),
                top: vec![own("View"), own("Refresh")],
                paste: Some(own("Paste")),
                ..Default::default()
            };
            let t = texts(&build(hwnd, &want).unwrap());
            println!("{t:#?}");
            assert_eq!(&t[..3], ["View", "Refresh", "-"]);
            assert_eq!(t.iter().filter(|x| *x == "Paste").count(), 1);
            at(&t, "New");
            at(&t, "Properties");
            // A drive that is not there still gets its short menu.
            let want = Popup {
                target: Some(Target::Items(vec!["Q:\\not there".into()])),
                offline: vec![own("Open")],
                ..Default::default()
            };
            assert_eq!(texts(&build(hwnd, &want).unwrap()), ["Open"]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Really opens the menu and picks from it with the keyboard. Shows on screen, so it is run on
    /// purpose only; over SSH nobody sees it. Set HANAP_MENU_OUT for a picture.
    #[test]
    #[ignore]
    fn menu_opens_and_answers() {
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
        let dir = std::env::temp_dir().join(format!("hanap_menu_live_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let shell = ShellMenu::new(tx, egui::Context::default());
        let want = Popup {
            target: Some(Target::Items(vec![dir.join("sub").to_string_lossy().to_string()])),
            at: Some((60, 40)),
            can_rename: true,
            after_open: vec![Extra::Item { text: "Open in new tab".into(), pick: 7, enabled: true, checked: false }],
            hanap: vec![own("Copy path")],
            ..Default::default()
        };
        shell.show_for_test(want);
        let started = Instant::now();
        let menu = loop {
            let found = unsafe { FindWindowW(w!("#32768"), None) }.ok().filter(|h| unsafe { IsWindowVisible(*h) }.as_bool());
            match found {
                Some(h) => break h,
                None if started.elapsed() > Duration::from_secs(20) => panic!("no menu on screen"),
                None => std::thread::sleep(Duration::from_millis(30)),
            }
        };
        println!("open after {} ms", started.elapsed().as_millis());
        std::thread::sleep(Duration::from_millis(400));
        if let Ok(out) = std::env::var("HANAP_MENU_OUT") {
            unsafe {
                let mut r = RECT::default();
                GetWindowRect(menu, &mut r).unwrap();
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let screen = GetDC(None);
                let dc = CreateCompatibleDC(screen);
                let bmp = CreateCompatibleBitmap(screen, w, h);
                SelectObject(dc, bmp);
                println!("picture {}", PrintWindow(menu, dc, PRINT_WINDOW_FLAGS(0)).as_bool());
                let mut info = BITMAPINFO::default();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                };
                let mut px = vec![0u8; (w * h * 4) as usize];
                GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
                for p in px.chunks_exact_mut(4) {
                    p.swap(0, 2);
                    p[3] = 255;
                }
                image::RgbaImage::from_raw(w as u32, h as u32, px).unwrap().save(out).unwrap();
            }
        }
        // The second line must be ours before it is picked: anything else would really run.
        let handle = HMENU(unsafe { SendMessageW(menu, 0x01E1, WPARAM(0), LPARAM(0)) }.0 as *mut _);
        assert_eq!(unsafe { line_at(None, handle, 0) }.0.as_deref(), Some("Open"));
        assert_eq!(unsafe { line_at(None, handle, 1) }.0.as_deref(), Some("Open in new tab"));
        for key in [0x28u32, 0x28, 0x0D] {
            unsafe {
                let _ = PostMessageW(menu, WM_KEYDOWN, WPARAM(key as usize), LPARAM(0));
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let picked = loop {
            match rx.recv_timeout(Duration::from_secs(5)).expect("an answer") {
                BgEvent::MenuPicked { pick, .. } => break pick,
                BgEvent::StatusMessage(m) => panic!("{m}"),
                _ => {}
            }
        };
        assert_eq!(picked, Picked::Own(7));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hanap_takes_over_only_what_it_should() {
        let folder = Target::Items(vec![std::env::temp_dir().to_string_lossy().to_string()]);
        let file = Target::Items(vec!["C:\\nothing here.txt".to_string()]);
        let drive = Target::Items(vec!["C:\\".to_string()]);
        assert!(hanap_does(&folder, "open") && !hanap_does(&file, "open"));
        assert!(hanap_does(&file, "delete") && !hanap_does(&drive, "copy"));
        assert!(!hanap_does(&file, "properties") && !hanap_does(&file, ""));
        assert!(hanap_does(&Target::Background("C:\\".into()), "paste"));
    }

    /// Rename, watch-then-eject on a throwaway drive: HANAP_TEST_DRIVE must be a virtual disk
    /// labelled HANAPTEST, so a real drive can never be used by mistake.
    #[test]
    #[ignore]
    fn throwaway_drive_renames_and_ejects() {
        let root = std::env::var("HANAP_TEST_DRIVE").expect("set HANAP_TEST_DRIVE");
        let find = || crate::win_fs::list_system_drives().into_iter().find(|d| d.root_path == root);
        let info = find().expect("drive is there");
        assert_eq!(info.volume_name, "HANAPTEST", "not the throwaway drive");
        assert!(info.can_eject, "a mounted disk image can be ejected");
        let (tx, rx) = crossbeam_channel::unbounded();
        let shell = ShellMenu::new(tx.clone(), egui::Context::default());
        shell.start().unwrap();
        let wait = |what: &str, ok: &dyn Fn() -> bool| {
            let started = Instant::now();
            while !ok() {
                let said: Vec<_> = rx.try_iter().filter_map(|e| match e { BgEvent::StatusMessage(m) => Some(m), _ => None }).collect();
                assert!(said.is_empty(), "{what}: {said:?}");
                assert!(started.elapsed() < Duration::from_secs(25), "{what}: nothing happened");
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        shell.drive(&root, DriveAction::Rename("HANAPNEW".to_string())).unwrap();
        wait("rename", &|| find().is_some_and(|d| d.volume_name == "HANAPNEW"));
        println!("renamed");
        // Windows' Format window opens for the right drive; closed again without starting.
        shell.drive(&root, DriveAction::Format).unwrap();
        let format_window = || unsafe {
            let mut last = HWND::default();
            while let Ok(h) = FindWindowExW(None, last, w!("#32770"), None) {
                let mut b = [0u16; 200];
                let n = GetWindowTextW(h, &mut b) as usize;
                let title = String::from_utf16_lossy(&b[..n]);
                if title.starts_with("Format") && title.contains("HANAPNEW") {
                    return Some(h);
                }
                last = h;
            }
            None
        };
        wait("format window", &|| format_window().is_some());
        assert!(crate::drive_release::is_paused(&root), "Hanap stays off the drive meanwhile");
        unsafe { PostMessageW(format_window().unwrap(), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
        wait("format closed", &|| !crate::drive_release::is_paused(&root));
        println!("format window opened and closed");
        // Watched like an open Hanap tab: Eject only works if Hanap lets go.
        let watcher = crate::win_fs::watch_single_folder(Path::new(&root), tx.clone());
        assert!(watcher.is_some());
        shell.drive(&root, DriveAction::Eject).unwrap();
        wait("eject", &|| find().is_none());
        println!("ejected");
        std::thread::sleep(Duration::from_millis(500));
        assert!(rx.try_iter().any(|e| matches!(e, BgEvent::DrivesChanged)), "Hanap was not told the drive left");
    }
}
