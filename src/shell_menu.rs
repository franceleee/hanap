//! "More Windows options": the real Windows right-click menu, including items added by other
//! programs (Google Drive, 7-Zip and so on). It runs on its own thread with a hidden window,
//! so a slow add-on does not freeze Hanap's window.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::Path;

use crossbeam_channel::{Receiver, Sender};
use windows::core::{w, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, ILFree, SHBindToParent,
    SHGetDesktopFolder, SHParseDisplayName, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::models::BgEvent;

const FIRST_ID: u32 = 1;
const LAST_ID: u32 = 0x7FFF;
const WM_REQUEST: u32 = WM_APP + 1;
const CMF_EXPLORE: u32 = 0x4;
const MASK_UNICODE: u32 = 0x4000;
const MASK_PTINVOKE: u32 = 0x2000_0000;

#[derive(Debug, Clone)]
pub enum Target {
    /// Files and folders that share one parent folder.
    Items(Vec<String>),
    /// Empty space inside a folder.
    Background(String),
}

/// Handle to the menu thread, started on first use.
#[derive(Default)]
pub struct ShellMenu {
    worker: Option<(Sender<Target>, isize)>,
}

impl ShellMenu {
    pub fn show(&mut self, target: Target, events: &Sender<BgEvent>) -> Result<(), String> {
        if self.worker.is_none() {
            self.worker = Some(start(events.clone())?);
        }
        let Some((tx, hwnd)) = &self.worker else {
            return Err("Windows menu is not available.".to_string());
        };
        let sent = tx.send(target).is_ok()
            && unsafe {
                PostMessageW(HWND(*hwnd as *mut c_void), WM_REQUEST, WPARAM(0), LPARAM(0)).is_ok()
            };
        if sent {
            Ok(())
        } else {
            self.worker = None;
            Err("The Windows menu stopped working. Try again.".to_string())
        }
    }
}

fn start(events: Sender<BgEvent>) -> Result<(Sender<Target>, isize), String> {
    let (tx, rx) = crossbeam_channel::unbounded::<Target>();
    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<isize, String>>(1);
    std::thread::spawn(move || unsafe {
        match create_owner_window() {
            Ok(hwnd) => {
                let _ = ready_tx.send(Ok(hwnd.0 as isize));
                message_loop(hwnd, &rx, &events);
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

unsafe fn message_loop(hwnd: HWND, rx: &Receiver<Target>, events: &Sender<BgEvent>) {
    let mut msg = MSG::default();
    // Keeps pumping afterwards too: windows opened by a menu item may rely on this thread.
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        if msg.hwnd == hwnd && msg.message == WM_REQUEST {
            if let Some(target) = rx.try_iter().last() {
                if let Err(e) = show_menu(hwnd, &target, events) {
                    let _ = events.send(BgEvent::StatusMessage(e));
                }
            }
            continue;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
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
        lpDirectoryW: PCWSTR(dir_w.as_ptr()),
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

    let mut result = Ok(());
    if chosen >= FIRST_ID {
        let before = GetClipboardSequenceNumber();
        // A command number is passed in place of the verb text.
        let verb = PCSTR((chosen - FIRST_ID) as usize as *const u8);
        result = invoke(&menu, hwnd, verb, &working_dir(target), point)
            .map_err(|e| format!("That Windows menu item failed: {}", e));
        if GetClipboardSequenceNumber() != before {
            let _ = events.send(BgEvent::ShellClipboardChanged);
        }
    }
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
}
