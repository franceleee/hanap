//! The real Windows right-click menu, including items added by other programs (Google Drive,
//! 7-Zip, your own registry entries and so on). It runs on its own thread with a hidden window,
//! so a slow add-on does not freeze Hanap's window.
//! [Claude] 1.0.23: besides showing Windows' own menu ("More Windows options"), the thread reads
//! the menu's items so Hanap can show them in its own menus (app/windows_items.rs), runs drive
//! commands (Eject, Format, Rename) and hears when drives come and go.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use windows::core::{w, Interface, PCSTR, PCWSTR, PSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteDC, CreateCompatibleDC, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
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
const LAST_ID: u32 = 0x7FFF;
const WM_REQUEST: u32 = WM_APP + 1;
const WM_SHELL_CHANGE: u32 = WM_APP + 2;
const CMF_EXPLORE: u32 = 0x4;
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

/// Which Hanap menu the Windows items are shown in; decides which ones it already has itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Have {
    /// The full file and folder menu.
    ItemMenu,
    /// A short menu with little more than Open (folder tree, Quick Access).
    ShortMenu,
    DriveMenu,
    /// The menu on empty space.
    Background,
}

impl Have {
    /// True when Hanap's own menu already does this. `text` is the shown name, lower case.
    fn covers(self, verb: &str, text: &str) -> bool {
        let verb = verb.to_ascii_lowercase();
        // Opening again in Hanap or in Explorer, and pinning inside Explorer.
        const ALWAYS: [&str; 9] = [
            "open", "opennewwindow", "opennewtab", "opennewprocess", "explore", "find", "pintohome",
            "pintohomefile", "openinhanap",
        ];
        const ITEM: [&str; 10] = [
            "openas", "cut", "copy", "paste", "delete", "rename", "properties", "link", "copyaspath",
            "windows.copyaspath",
        ];
        if ALWAYS.contains(&verb.as_str()) || text == "open in hanap" {
            return true;
        }
        match self {
            Have::ShortMenu => false,
            Have::ItemMenu => ITEM.contains(&verb.as_str()) || matches!(text, "open with" | "copy as path"),
            Have::DriveMenu => {
                (ITEM.contains(&verb.as_str()) && verb != "cut")
                    || matches!(verb.as_str(), "format" | "eject" | "disconnect")
                    || matches!(text, "format..." | "eject" | "copy as path")
            }
            Have::Background => {
                matches!(verb.as_str(), "paste" | "undo" | "redo" | "refresh" | "copyaspath" | "windows.copyaspath")
                    || matches!(text, "view" | "sort by" | "group by" | "refresh" | "paste")
            }
        }
    }
}

/// One item of a Windows menu, ready to draw.
#[derive(Clone)]
pub struct MenuItem {
    pub text: String,
    pub icon: Option<egui::TextureHandle>,
    pub enabled: bool,
    pub checked: bool,
    pub separator: bool,
    /// Number to run it by.
    pub id: u32,
    pub children: Vec<MenuItem>,
}

#[derive(Clone)]
pub enum Items {
    Loading,
    Ready(Arc<Vec<MenuItem>>),
    Failed(String),
}

/// What Windows can do to a whole drive.
#[derive(Debug, Clone)]
pub enum DriveAction {
    Eject,
    /// Cuts off programs that still have files open on it.
    EjectAnyway,
    /// Windows' own Eject, for what Hanap's cannot do.
    EjectWithWindows,
    Disconnect,
    Copy,
    CreateShortcut,
    Rename(String),
    Format,
}

enum Request {
    /// Show Windows' own menu at the pointer.
    Show(Target),
    /// Read the items for one of Hanap's menus.
    List { id: u64, target: Target, have: Have, extended: bool },
    /// Run an item of the list with this id.
    Run { list: u64, item: u32 },
    Drive { root: String, action: DriveAction },
}

struct Listing {
    id: u64,
    target: Target,
    items: Items,
    asked: Instant,
    /// egui pass it was last drawn in: a gap means the menu was closed and opened again.
    drawn: u64,
}

struct Shared {
    worker: Option<(Sender<Request>, isize)>,
    listing: Option<Listing>,
    next_id: u64,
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
        let shared = Shared { worker: None, listing: None, next_id: 1 };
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

    pub fn show(&self, target: Target) -> Result<(), String> {
        self.send(&mut self.lock(), Request::Show(target))
    }

    pub fn drive(&self, root: &str, action: DriveAction) -> Result<(), String> {
        self.send(&mut self.lock(), Request::Drive { root: root.to_string(), action })
    }

    /// The Windows items for an open Hanap menu, called every frame it is drawn. The first call
    /// after opening asks the thread; until it answers this says Loading.
    pub fn items(&self, target: &Target, have: Have, extended: bool, pass: u64) -> (u64, Items) {
        let mut shared = self.lock();
        if let Some(l) = shared.listing.as_mut() {
            if l.target == *target && pass.saturating_sub(l.drawn) <= 2 {
                l.drawn = pass;
                return (l.id, l.items.clone());
            }
            if matches!(l.items, Items::Loading) && l.asked.elapsed() > STUCK {
                shared.worker = None;
            }
        }
        let id = shared.next_id;
        shared.next_id += 1;
        let request = Request::List { id, target: target.clone(), have, extended };
        let items = match self.send(&mut shared, request) {
            Ok(()) => Items::Loading,
            Err(e) => Items::Failed(e),
        };
        shared.listing =
            Some(Listing { id, target: target.clone(), items: items.clone(), asked: Instant::now(), drawn: pass });
        (id, items)
    }

    pub fn run(&self, list: u64, item: u32) -> Result<(), String> {
        self.send(&mut self.lock(), Request::Run { list, item })
    }

    /// Shows an error in the status bar.
    pub fn report(&self, message: String) {
        let _ = self.events.send(BgEvent::StatusMessage(message));
    }

    fn answer(&self, id: u64, items: Items) {
        if let Some(l) = self.lock().listing.as_mut().filter(|l| l.id == id) {
            l.items = items;
        }
        self.ctx.request_repaint();
    }

    /// Fills the list for `target` without Windows (headless tests).
    #[cfg(test)]
    pub fn set_items_for_test(&self, target: Target, items: Vec<MenuItem>) {
        self.lock().listing = Some(Listing {
            id: 1,
            target,
            items: Items::Ready(Arc::new(items)),
            asked: Instant::now(),
            // Counts as open in whatever pass it is first drawn.
            drawn: u64::MAX,
        });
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

/// The list Hanap's menu is showing, kept so a click can still run its items.
struct Listed {
    id: u64,
    menu: IContextMenu,
    popup: HMENU,
    target: Target,
    have: Have,
    icons: Icons,
    /// Names shown now, to notice added ones.
    shown: String,
    looks_left: u32,
}

/// Pictures already read, by Windows' handle.
type Icons = HashMap<isize, Option<egui::TextureHandle>>;

/// Send to and Cast to Device add most of their items a moment after they open, so the list is
/// read again this often, this many times.
const LOOK_AGAIN_MS: u32 = 200;
const LOOKS: u32 = 15;
const LOOK_TIMER: usize = 1;

fn all_names(items: &[MenuItem]) -> String {
    items.iter().map(|i| format!("{}\n{}", i.text, all_names(&i.children))).collect()
}

/// Reads the open list again and hands it over if something was added.
unsafe fn look_again(hwnd: HWND, listed: &mut Option<Listed>, shell: &ShellMenu) {
    let Some(l) = listed.as_mut().filter(|l| l.looks_left > 0) else {
        let _ = KillTimer(hwnd, LOOK_TIMER);
        return;
    };
    l.looks_left -= 1;
    let mut reader = Reader { menu: &l.menu, ctx: Some(&shell.ctx), icons: &mut l.icons, open_submenus: false };
    let items = reader.read(l.popup, Some(l.have), 0);
    let names = all_names(&items);
    if names != l.shown {
        l.shown = names;
        shell.answer(l.id, Items::Ready(Arc::new(items)));
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.popup);
        }
    }
}

unsafe fn message_loop(hwnd: HWND, rx: &Receiver<Request>, shell: &ShellMenu) {
    let mut msg = MSG::default();
    let mut listed: Option<Listed> = None;
    // Keeps pumping afterwards too: windows opened by a menu item may rely on this thread.
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        if msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam.0 == LOOK_TIMER {
            look_again(hwnd, &mut listed, shell);
            continue;
        }
        if msg.hwnd == hwnd && msg.message == WM_REQUEST {
            // Again until empty: requests sent while a Windows menu was open are still here.
            loop {
                let batch: Vec<Request> = rx.try_iter().collect();
                if batch.is_empty() {
                    break;
                }
                let newest_list = batch.iter().rposition(|r| matches!(r, Request::List { .. }));
                for (i, request) in batch.into_iter().enumerate() {
                    if matches!(request, Request::List { .. }) && Some(i) != newest_list {
                        continue;
                    }
                    if let Err(e) = handle(hwnd, request, &mut listed, shell) {
                        let _ = shell.events.send(BgEvent::StatusMessage(e));
                        shell.ctx.request_repaint();
                    }
                }
            }
            continue;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

unsafe fn handle(
    hwnd: HWND,
    request: Request,
    listed: &mut Option<Listed>,
    shell: &ShellMenu,
) -> Result<(), String> {
    match request {
        Request::Show(target) => show_menu(hwnd, &target, &shell.events),
        Request::List { id, target, have, extended } => {
            *listed = None;
            let mut icons = Icons::new();
            match list_all_items(hwnd, &target, have, extended, Some(&shell.ctx), &mut icons) {
                Ok((menu, popup, items)) => {
                    let shown = all_names(&items);
                    *listed = Some(Listed { id, menu, popup, target, have, icons, shown, looks_left: LOOKS });
                    SetTimer(hwnd, LOOK_TIMER, LOOK_AGAIN_MS, None);
                    shell.answer(id, Items::Ready(Arc::new(items)));
                }
                Err(e) => shell.answer(id, Items::Failed(e)),
            }
            Ok(())
        }
        Request::Run { list, item } => match listed.as_ref().filter(|l| l.id == list) {
            Some(l) => {
                let mut point = POINT::default();
                let _ = GetCursorPos(&mut point);
                let _ = SetForegroundWindow(hwnd);
                run_item(hwnd, &l.menu, item, &l.target, point, &shell.events)
            }
            None => Err("That menu is already closed. Right-click again.".to_string()),
        },
        Request::Drive { root, action } => drive_action(hwnd, &root, action, &shell.events),
    }
}

/// [Claude] 1.0.24: Windows leaves out a program's item when that program is slow to start (seen
/// with MediaInfo on a busy PC). By then it has started, so a slow answer is asked for again.
unsafe fn list_all_items(
    hwnd: HWND,
    target: &Target,
    have: Have,
    extended: bool,
    ctx: Option<&egui::Context>,
    icons: &mut Icons,
) -> Result<(IContextMenu, HMENU, Vec<MenuItem>), String> {
    const SLOW: Duration = Duration::from_millis(500);
    let started = Instant::now();
    let mut best = list_items(hwnd, target, have, extended, ctx, icons)?;
    let mut took = started.elapsed();
    while took > SLOW && started.elapsed() < STUCK / 3 {
        let asked = Instant::now();
        let Ok(next) = list_items(hwnd, target, have, extended, ctx, icons) else { break };
        took = asked.elapsed();
        let old = if next.2.len() >= best.2.len() { std::mem::replace(&mut best, next) } else { next };
        let _ = DestroyMenu(old.1);
    }
    Ok(best)
}

/// Builds the Windows menu without showing it and reads its items.
unsafe fn list_items(
    hwnd: HWND,
    target: &Target,
    have: Have,
    extended: bool,
    ctx: Option<&egui::Context>,
    icons: &mut Icons,
) -> Result<(IContextMenu, HMENU, Vec<MenuItem>), String> {
    let fail = |e: windows::core::Error| format!("Windows menu failed: {}", e);
    let menu = context_menu_for(hwnd, target)?;
    let popup = CreatePopupMenu().map_err(fail)?;
    let flags = CMF_EXPLORE | if extended { CMF_EXTENDEDVERBS } else { 0 };
    if let Err(e) = menu.QueryContextMenu(popup, 0, FIRST_ID, LAST_ID, flags) {
        let _ = DestroyMenu(popup);
        return Err(fail(e));
    }
    let items = Reader { menu: &menu, ctx, icons, open_submenus: true }.read(popup, Some(have), 0);
    Ok((menu, popup, items))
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

/// Reads a filled Windows menu into items Hanap can draw.
struct Reader<'a> {
    menu: &'a IContextMenu,
    ctx: Option<&'a egui::Context>,
    icons: &'a mut Icons,
    /// Tell submenus they are opening, so they fill themselves in (once per menu).
    open_submenus: bool,
}

impl Reader<'_> {
    /// `have`: leave out what that Hanap menu already does (only at the top level).
    unsafe fn read(&mut self, popup: HMENU, have: Option<Have>, depth: usize) -> Vec<MenuItem> {
        let mut out: Vec<MenuItem> = Vec::new();
        for pos in 0..GetMenuItemCount(popup).max(0) as u32 {
            let mut buf = [0u16; 400];
            let mut info = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_STRING | MIIM_SUBMENU | MIIM_BITMAP,
                dwTypeData: PWSTR(buf.as_mut_ptr()),
                cch: buf.len() as u32 - 1,
                ..Default::default()
            };
            if GetMenuItemInfoW(popup, pos, true, &mut info).is_err() {
                continue;
            }
            if info.fType.0 & MFT_SEPARATOR.0 != 0 {
                if out.last().is_some_and(|i| !i.separator) {
                    out.push(MenuItem {
                        text: String::new(),
                        icon: None,
                        enabled: false,
                        checked: false,
                        separator: true,
                        id: 0,
                        children: Vec::new(),
                    });
                }
                continue;
            }
            let end = buf.iter().position(|c| *c == 0).unwrap_or(0);
            let text = clean_text(&String::from_utf16_lossy(&buf[..end]));
            let sub = !info.hSubMenu.is_invalid();
            let verb = if sub { String::new() } else { verb_of(self.menu, info.wID) };
            if text.is_empty() || have.is_some_and(|h| h.covers(&verb, &text.to_lowercase())) {
                continue;
            }
            let mut children = Vec::new();
            if sub {
                if depth >= 3 {
                    continue;
                }
                // Submenus such as Send to fill themselves in when they are about to open.
                let (w, l) = (WPARAM(info.hSubMenu.0 as usize), LPARAM(pos as isize));
                if !self.open_submenus {
                    // Already done the first time.
                } else if let Ok(m3) = self.menu.cast::<IContextMenu3>() {
                    let _ = m3.HandleMenuMsg2(WM_INITMENUPOPUP, w, l, None);
                } else if let Ok(m2) = self.menu.cast::<IContextMenu2>() {
                    let _ = m2.HandleMenuMsg(WM_INITMENUPOPUP, w, l);
                }
                children = self.read(info.hSubMenu, None, depth + 1);
                if children.is_empty() {
                    continue;
                }
            }
            let icon = match self.ctx {
                Some(ctx) => {
                    let key = info.hbmpItem.0 as isize;
                    self.icons.entry(key).or_insert_with(|| icon_texture(ctx, info.hbmpItem, &text)).clone()
                }
                None => None,
            };
            out.push(MenuItem {
                icon,
                text,
                enabled: info.fState.0 & MFS_DISABLED.0 == 0,
                checked: info.fState.0 & MFS_CHECKED.0 != 0,
                separator: false,
                id: info.wID,
                children,
            });
        }
        if out.last().is_some_and(|i| i.separator) {
            out.pop();
        }
        out
    }
}

/// The small picture a program put next to its item.
unsafe fn icon_texture(ctx: &egui::Context, bitmap: HBITMAP, name: &str) -> Option<egui::TextureHandle> {
    // Small numbers are Windows' own stock marks, not pictures.
    if (-1..=16).contains(&(bitmap.0 as isize)) {
        return None;
    }
    let mut bm = BITMAP::default();
    let got = GetObjectW(bitmap, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if got == 0 || !(1..=128).contains(&w) || !(1..=128).contains(&h) {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let dc = CreateCompatibleDC(None);
    let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(bgra.as_mut_ptr() as *mut c_void), &mut info, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    if lines == 0 {
        return None;
    }
    let no_alpha = bgra.chunks_exact(4).all(|p| p[3] == 0);
    let pixels = bgra
        .chunks_exact(4)
        .map(|p| egui::Color32::from_rgba_premultiplied(p[2], p[1], p[0], if no_alpha { 255 } else { p[3] }))
        .collect();
    let image = egui::ColorImage { size: [w as usize, h as usize], pixels };
    Some(ctx.load_texture(format!("winmenu:{name}"), image, egui::TextureOptions::LINEAR))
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
        DriveAction::Disconnect => "disconnect",
        DriveAction::Copy => "copy",
        DriveAction::CreateShortcut => "link",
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

unsafe fn show_menu(hwnd: HWND, target: &Target, events: &Sender<BgEvent>) -> Result<(), String> {
    let fail = |e: windows::core::Error| format!("Windows menu failed: {}", e);
    let menu = context_menu_for(hwnd, target)?;
    let popup = CreatePopupMenu().map_err(fail)?;
    let filled = menu.QueryContextMenu(popup, 0, FIRST_ID, LAST_ID, CMF_EXPLORE);
    if let Err(e) = filled {
        let _ = DestroyMenu(popup);
        return Err(fail(e));
    }

    let mut point = POINT::default();
    let _ = GetCursorPos(&mut point);
    OPEN_MENU.with(|m| *m.borrow_mut() = Some(menu.clone()));
    // Needed so the menu closes when you click somewhere else.
    let _ = SetForegroundWindow(hwnd);
    let chosen = TrackPopupMenuEx(
        popup,
        (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
        point.x,
        point.y,
        hwnd,
        None,
    )
    .0 as u32;

    let result = if chosen >= FIRST_ID {
        run_item(hwnd, &menu, chosen, target, point, events)
    } else {
        Ok(())
    };
    OPEN_MENU.with(|m| *m.borrow_mut() = None);
    let _ = DestroyMenu(popup);
    result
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

    /// Hanap's menu leaves out what it does itself, and only that.
    #[test]
    fn list_leaves_out_what_hanap_has() {
        assert!(Have::ItemMenu.covers("cut", "cut"));
        assert!(!Have::ShortMenu.covers("cut", "cut"));
        assert!(Have::DriveMenu.covers("eject", "eject"));
        assert!(Have::DriveMenu.covers("", "open in hanap"));
        assert!(!Have::ItemMenu.covers("FrameCount", "count frames"));
        assert!(!Have::DriveMenu.covers("manage-bde", "manage bitlocker"));
        unsafe {
            let hwnd = create_owner_window().unwrap();
            let target = Target::Items(vec!["C:\\".to_string()]);
            let (_menu, popup, items) = list_items(hwnd, &target, Have::DriveMenu, false, None, &mut Icons::new()).unwrap();
            assert!(!items.is_empty());
            for item in &items {
                assert!(!["Eject", "Format...", "Open", "Properties"].contains(&item.text.as_str()), "{}", item.text);
            }
            DestroyMenu(popup).unwrap();
        }
    }

    /// The Windows items of a file, folder, empty space and drives on this PC.
    /// Run: HANAP_LIST="C:\\some file;C:\\" cargo test print_windows_items -- --ignored --nocapture
    #[test]
    #[ignore]
    fn print_windows_items() {
        fn show(items: &[MenuItem], depth: usize) {
            for i in items.iter().filter(|i| !i.separator) {
                println!("{}{}{}", "    ".repeat(depth + 1), i.text, if i.enabled { "" } else { "  (dimmed)" });
                show(&i.children, depth + 1);
            }
        }
        let list = std::env::var("HANAP_LIST").expect("set HANAP_LIST");
        unsafe {
            let hwnd = create_owner_window().unwrap();
            for path in list.split(';') {
                let drive = crate::win_fs::is_drive_root(path);
                let mut wanted = vec![(Target::Items(vec![path.to_string()]), if drive { Have::DriveMenu } else { Have::ItemMenu })];
                if !drive && Path::new(path).is_dir() {
                    wanted.push((Target::Background(path.to_string()), Have::Background));
                }
                for (target, have) in wanted {
                    let started = Instant::now();
                    let (_menu, popup, items) = list_all_items(hwnd, &target, have, false, None, &mut Icons::new()).unwrap();
                    println!("{:?} {:?}: {} ms", have, target, started.elapsed().as_millis());
                    show(&items, 0);
                    let _ = DestroyMenu(popup);
                }
            }
        }
    }

    /// The way Hanap's own menu does it: ask for the items, then run one by its number.
    #[test]
    fn an_item_of_the_list_runs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("shelllist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample file.txt");
        std::fs::write(&file, "x").unwrap();
        let (tx, _rx) = crossbeam_channel::unbounded();
        let shell = ShellMenu::new(tx, egui::Context::default());
        let target = Target::Items(vec![file.to_string_lossy().to_string()]);
        let started = Instant::now();
        let (list, items) = loop {
            // The same pass number: the menu stays open.
            match shell.items(&target, Have::ShortMenu, false, 1) {
                (id, Items::Ready(items)) => break (id, items),
                (_, Items::Failed(e)) => panic!("{e}"),
                _ => assert!(started.elapsed() < Duration::from_secs(30), "no answer"),
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let link = items.iter().find(|i| i.text == "Create shortcut").expect("Windows offers it");
        shell.run(list, link.id).unwrap();
        let made = (0..80).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.path().extension().is_some_and(|x| x == "lnk"))
        });
        assert!(made, "no shortcut was created");
        let _ = std::fs::remove_dir_all(&dir);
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
