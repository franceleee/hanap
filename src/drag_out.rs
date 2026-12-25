//! What a drag of files carries: the same shell data Explorer uses, so any program that accepts
//! files from Explorer accepts them from Hanap. The drag itself is in drag_drop.rs.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GlobalFree, BOOL, POINT};
use windows::Win32::System::Com::{
    IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    ILClone, ILFindLastID, ILFree, ILRemoveLastID, SHCreateDataObject, SHParseDisplayName, DROPFILES,
};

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
