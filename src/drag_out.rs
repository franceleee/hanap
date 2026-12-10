//! Dragging files out of Hanap into other programs (browsers, chat apps, editors, Explorer).
//!
//! Inside the window Hanap runs its own drag (move onto folders). When the pointer leaves the
//! window, the drag is handed to Windows with the same shell data Explorer uses, so any program
//! that accepts files from Explorer accepts them from Hanap. Windows runs the drag until the
//! button is released; the receiving program decides whether it copies or moves.

use windows::core::{implement, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    GlobalFree, BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, LPARAM,
    POINT, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT, FORMATETC, STGMEDIUM,
    STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    CF_HDROP, DROPEFFECT_MOVE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetCapture};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CLSID_DragDropHelper, IDragSourceHelper, ILClone, ILFindLastID, ILFree, ILRemoveLastID,
    SHCreateDataObject, SHParseDisplayName, DROPFILES,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, PostMessageW, WindowFromPoint, GA_ROOT, WM_LBUTTONUP,
};

/// How a drag out of the window ended.
pub enum DragOutResult {
    /// Dropped somewhere. `back_on_hanap` is true when it landed on Hanap's own window.
    Dropped { back_on_hanap: bool },
    Cancelled,
}

#[implement(IDropSource)]
struct DropSource;

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Shell item ids for the paths, freed when dropped.
struct Pidls(Vec<*mut ITEMIDLIST>);

impl Drop for Pidls {
    fn drop(&mut self) {
        for p in &self.0 {
            unsafe { ILFree(Some(*p as *const ITEMIDLIST)) };
        }
    }
}

/// The data Explorer would put on a drag of these files: file list (CF_HDROP), shell item list
/// and the rest. Items spread over several folders (search results) get the file list only,
/// which is what other programs read.
pub fn data_object_for(paths: &[String]) -> Result<IDataObject, String> {
    if paths.is_empty() {
        return Err("nothing to drag".to_string());
    }
    let parent = |p: &String| {
        std::path::Path::new(p)
            .parent()
            .map(|d| d.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let first_parent = parent(&paths[0]);
    if !first_parent.is_empty() && paths.iter().all(|p| parent(p) == first_parent) {
        if let Ok(data) = shell_data_object(paths) {
            return Ok(data);
        }
        // Windows could not describe the items as shell items; the plain file list below
        // still works for nearly every program.
    }
    file_list_data_object(paths)
}

/// Explorer's own drag data for items in one folder.
fn shell_data_object(paths: &[String]) -> Result<IDataObject, String> {
    let mut pidls = Pidls(Vec::with_capacity(paths.len() + 1));
    for path in paths {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None) }
            .map_err(|e| format!("{}: {}", path, e.message()))?;
        pidls.0.push(pidl);
    }
    unsafe {
        let children: Vec<*const ITEMIDLIST> = pidls
            .0
            .iter()
            .map(|p| ILFindLastID(*p as *const ITEMIDLIST) as *const ITEMIDLIST)
            .collect();
        let folder = ILClone(pidls.0[0] as *const ITEMIDLIST);
        if folder.is_null() {
            return Err("out of memory".to_string());
        }
        pidls.0.push(folder);
        let _ = ILRemoveLastID(Some(folder));
        SHCreateDataObject::<_, IDataObject>(Some(folder as *const ITEMIDLIST), Some(&children), None)
            .map_err(|e| format!("Windows could not package the files: {}", e.message()))
    }
}

/// A drag holding only the list of file paths (CF_HDROP).
fn file_list_data_object(paths: &[String]) -> Result<IDataObject, String> {
    // DROPFILES header, then each path in UTF-16 ending in a zero, then one more zero.
    let header = std::mem::size_of::<DROPFILES>();
    let mut text: Vec<u16> = Vec::new();
    for p in paths {
        text.extend(p.replace('/', "\\").encode_utf16());
        text.push(0);
    }
    text.push(0);
    let bytes = header + text.len() * 2;
    unsafe {
        let data = SHCreateDataObject::<_, IDataObject>(None, None, None)
            .map_err(|e| format!("Windows could not package the files: {}", e.message()))?;
        let mem = GlobalAlloc(GHND, bytes)
            .map_err(|e| format!("Windows could not package the files: {}", e.message()))?;
        let ptr = GlobalLock(mem) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(mem);
            return Err("Windows could not package the files: memory lock failed".to_string());
        }
        let head = DROPFILES {
            pFiles: header as u32,
            pt: POINT::default(),
            fNC: BOOL(0),
            fWide: BOOL(1),
        };
        std::ptr::write_unaligned(ptr as *mut DROPFILES, head);
        std::ptr::copy_nonoverlapping(text.as_ptr() as *const u8, ptr.add(header), text.len() * 2);
        let _ = GlobalUnlock(mem);
        let fmt = hdrop_format();
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: mem },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        if let Err(e) = data.SetData(&fmt, &medium, true) {
            let _ = GlobalFree(mem);
            return Err(format!("Windows could not package the files: {}", e.message()));
        }
        Ok(data)
    }
}

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// Hands the drag to Windows and waits until it ends. Call on the UI thread while the left
/// button is still down.
pub fn drag_out(paths: &[String]) -> Result<DragOutResult, String> {
    let data = data_object_for(paths)?;
    unsafe {
        // The window that holds the mouse (Hanap's, captured when the button went down).
        let mut own = GetCapture();
        if own.0.is_null() {
            own = GetActiveWindow();
        }

        // File icons under the pointer, as in Explorer. Without it the drag still works.
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        if let Ok(helper) =
            CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)
        {
            let _ = helper.InitializeFromWindow(None, Some(&cursor), &data);
        }

        let source: IDropSource = DropSource.into();
        let mut effect = DROPEFFECT(0);
        let hr = DoDragDrop(
            &data,
            &source,
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            &mut effect,
        );

        // Windows took the mouse for the drag, so Hanap never saw the button come up.
        // Tell it, or it would think the button is still held.
        let mut end = POINT::default();
        let _ = GetCursorPos(&mut end);
        let back_on_hanap = !own.0.is_null() && {
            let under = WindowFromPoint(end);
            !under.0.is_null() && GetAncestor(under, GA_ROOT) == own
        };
        if !own.0.is_null() {
            let mut client = end;
            let _ = ScreenToClient(own, &mut client);
            let lparam = ((client.y as u16 as u32) << 16) | (client.x as u16 as u32);
            if let Err(e) = PostMessageW(own, WM_LBUTTONUP, WPARAM(0), LPARAM(lparam as isize)) {
                eprintln!("Hanap: could not release the mouse after a drag: {e}");
            }
        }

        if hr == DRAGDROP_S_DROP {
            Ok(DragOutResult::Dropped { back_on_hanap })
        } else if hr == DRAGDROP_S_CANCEL {
            Ok(DragOutResult::Cancelled)
        } else {
            Err(format!("Windows drag failed: {}", windows::core::Error::from(hr).message()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::{OleInitialize, ReleaseStgMedium};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    fn listed_files(paths: &[String]) -> Vec<String> {
        unsafe {
            let _ = OleInitialize(None);
            let data = data_object_for(paths).unwrap();
            let mut medium = data.GetData(&hdrop_format()).unwrap();
            let drop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(drop, u32::MAX, None);
            let mut got = Vec::new();
            for i in 0..count {
                let mut buf = vec![0u16; 1024];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                got.push(String::from_utf16_lossy(&buf[..n]));
            }
            ReleaseStgMedium(&mut medium);
            got
        }
    }

    /// The drag carries the real file paths, for one folder and for files in different folders.
    #[test]
    fn drag_data_lists_the_files() {
        let base = std::env::temp_dir().join(format!("hanap_dragout_{}", std::process::id()));
        let a = base.join("one");
        let b = base.join("two words");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let files = [a.join("first.txt"), a.join("second.txt"), b.join("third file.txt")];
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        let s: Vec<String> = files.iter().map(|f| f.to_string_lossy().to_string()).collect();

        let same_folder = listed_files(&s[..2]);
        let mixed = vec![s[0].clone(), s[2].clone(), b.to_string_lossy().to_string()];
        let mixed_got = listed_files(&mixed);
        let _ = std::fs::remove_dir_all(&base);

        for (got, want) in [(same_folder, s[..2].to_vec()), (mixed_got, mixed)] {
            assert_eq!(got.len(), want.len(), "{:?}", got);
            for (g, p) in got.iter().zip(&want) {
                assert!(g.eq_ignore_ascii_case(p), "{} != {}", g, p);
            }
        }
    }
}
