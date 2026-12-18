//! [Claude] 1.0.20: which programs open a file type. Windows' own list (the one behind
//! Explorer's "Open with"), each program's name and icon, and opening a file with one of them.
//! Everything runs on one worker thread with COM; the app asks by extension and caches.

use std::collections::HashSet;
use std::thread;

use crossbeam_channel::{Receiver, Sender};
use egui::ColorImage;

/// A program that can open the file type.
#[derive(Clone)]
pub struct Handler {
    /// Name to show ("Photos", "Paint").
    pub name: String,
    /// Windows' id for it (the program's path for desktop programs).
    pub id: String,
    /// Windows opens the file type with this one on a double click.
    pub is_default: bool,
    pub icon: Option<ColorImage>,
}

/// Extensions whose files are programs or shortcuts themselves: nothing "opens" them.
pub fn has_opener(ext: &str) -> bool {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    !e.is_empty() && !["exe", "com", "scr", "lnk", "msi", "bat", "cmd", "pif", "appref-ms"].contains(&e.as_str())
}

enum Job {
    List(String),
    Open { path: String, ext: String, id: String },
}

pub enum Reply {
    List(String, Vec<Handler>),
    Opened(Result<String, String>),
}

pub struct OpenWithWorker {
    tx: Sender<Job>,
    rx: Receiver<Reply>,
    asked: HashSet<String>,
    /// Program lists asked for and not yet answered.
    outstanding: usize,
}

impl OpenWithWorker {
    pub fn new() -> Self {
        let (tx, job_rx) = crossbeam_channel::unbounded::<Job>();
        let (reply_tx, rx) = crossbeam_channel::unbounded::<Reply>();
        thread::spawn(move || {
            sys::init();
            while let Ok(job) = job_rx.recv() {
                let reply = match job {
                    Job::List(ext) => {
                        let list = sys::handlers(&ext);
                        Reply::List(ext, list)
                    }
                    Job::Open { path, ext, id } => {
                        // Its own thread: a program that hangs while starting must not hold up
                        // the lists (and the badges) behind it.
                        let tx = reply_tx.clone();
                        thread::spawn(move || {
                            sys::init();
                            let _ = tx.send(Reply::Opened(sys::open(&path, &ext, &id)));
                        });
                        continue;
                    }
                };
                if reply_tx.send(reply).is_err() {
                    break;
                }
            }
        });
        Self { tx, rx, asked: HashSet::new(), outstanding: 0 }
    }

    /// Asks once per extension (lower case, no dot).
    pub fn request(&mut self, ext: &str) {
        let e = ext.trim_start_matches('.').to_ascii_lowercase();
        if self.asked.insert(e.clone()) && self.tx.send(Job::List(e)).is_ok() {
            self.outstanding += 1;
        }
    }

    /// Forgets every answer (programs installed or removed since).
    pub fn forget(&mut self) {
        self.asked.clear();
    }

    pub fn open(&mut self, path: &str, ext: &str, id: &str) {
        let _ = self.tx.send(Job::Open {
            path: path.to_string(),
            ext: ext.trim_start_matches('.').to_ascii_lowercase(),
            id: id.to_string(),
        });
    }

    pub fn try_recv(&mut self) -> Option<Reply> {
        let r = self.rx.try_recv().ok();
        if matches!(r, Some(Reply::List(..))) {
            self.outstanding = self.outstanding.saturating_sub(1);
        }
        r
    }

    /// True while an answer is still to come (the app keeps redrawing to show it).
    pub fn waiting(&self) -> bool {
        self.outstanding > 0
    }
}

#[cfg(windows)]
mod sys {
    use super::Handler;
    use egui::ColorImage;
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, IDataObject, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        AssocQueryStringW, ExtractIconExW, IAssocHandler, IShellItem, SHAssocEnumHandlers, SHCreateItemFromParsingName,
        SHLoadIndirectString, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NOTRUNCATE, ASSOCSTR, ASSOCSTR_EXECUTABLE,
        ASSOCSTR_FRIENDLYAPPNAME, ASSOC_FILTER_RECOMMENDED, BHID_DataObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    pub fn init() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
    }

    unsafe fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }

    fn assoc(ext: &str, what: ASSOCSTR) -> Option<String> {
        let dotted = HSTRING::from(format!(".{}", ext));
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        unsafe {
            AssocQueryStringW(
                ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE,
                what,
                &dotted,
                PCWSTR::null(),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .ok()
            .ok()?;
        }
        let s = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1).min(buf.len())]);
        let s = s.trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    fn enum_handlers(ext: &str) -> Vec<IAssocHandler> {
        let dotted = HSTRING::from(format!(".{}", ext));
        let mut out = Vec::new();
        unsafe {
            let Ok(list) = SHAssocEnumHandlers(&dotted, ASSOC_FILTER_RECOMMENDED) else { return out };
            loop {
                let mut one: [Option<IAssocHandler>; 1] = [None];
                let mut got = 0u32;
                if list.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                    break;
                }
                if let Some(h) = one[0].take() {
                    out.push(h);
                }
                if out.len() >= 40 {
                    break;
                }
            }
        }
        out
    }

    pub fn handlers(ext: &str) -> Vec<Handler> {
        let default_name = assoc(ext, ASSOCSTR_FRIENDLYAPPNAME);
        let default_exe = assoc(ext, ASSOCSTR_EXECUTABLE);
        let mut out: Vec<Handler> = Vec::new();
        for h in enum_handlers(ext) {
            unsafe {
                let name = h.GetUIName().map(|p| take(p)).unwrap_or_default();
                let id = h.GetName().map(|p| take(p)).unwrap_or_default();
                if name.is_empty() || out.iter().any(|o| o.id.eq_ignore_ascii_case(&id) && o.name == name) {
                    continue;
                }
                let mut icon_path = PWSTR::null();
                let mut icon_index = 0i32;
                let icon = if h.GetIconLocation(&mut icon_path, &mut icon_index).is_ok() {
                    let p = take(icon_path);
                    icon_from_location(&p, icon_index)
                } else {
                    None
                };
                let is_default = default_name.as_deref().map_or(false, |d| d.eq_ignore_ascii_case(&name))
                    || default_exe.as_deref().map_or(false, |d| d.eq_ignore_ascii_case(&id));
                out.push(Handler { name, id, is_default, icon });
            }
        }
        // Only one default; when Windows' list does not have it, add it by name.
        let mut seen_default = false;
        for h in out.iter_mut() {
            if h.is_default {
                if seen_default {
                    h.is_default = false;
                }
                seen_default = true;
            }
        }
        if !seen_default {
            if let Some(name) = default_name {
                let exe = default_exe.unwrap_or_default();
                let icon = if exe.is_empty() { None } else { icon_from_location(&exe, 0) };
                out.insert(0, Handler { name, id: exe, is_default: true, icon });
            }
        }
        out.sort_by_key(|h| !h.is_default);
        out
    }

    pub fn open(path: &str, ext: &str, id: &str) -> Result<String, String> {
        let handler = enum_handlers(ext).into_iter().find(|h| unsafe {
            h.GetName().map(|p| take(p)).unwrap_or_default().eq_ignore_ascii_case(id)
        });
        let name = handler
            .as_ref()
            .and_then(|h| unsafe { h.GetUIName().ok().map(|p| take(p)) })
            .unwrap_or_else(|| id.to_string());
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)
                .map_err(|e| format!("Could not open {}: {}", path, e.message()))?;
            let data: IDataObject = item
                .BindToHandler(None, &BHID_DataObject)
                .map_err(|e| format!("Could not open {}: {}", path, e.message()))?;
            match handler {
                Some(h) => h.Invoke(&data).map_err(|e| format!("{} could not open the file: {}", name, e.message()))?,
                None => {
                    // The default program when it is not in Windows' list: run it with the file.
                    if id.is_empty() {
                        return Err(format!("{} is no longer installed.", name));
                    }
                    std::process::Command::new(id)
                        .arg(path)
                        .spawn()
                        .map_err(|e| format!("Could not start {}: {}", name, e))?;
                }
            }
        }
        Ok(format!("Opened with {}.", name))
    }

    /// "C:\x.exe" + index, or a packaged app's "@{...}" resource.
    fn icon_from_location(loc: &str, index: i32) -> Option<ColorImage> {
        if loc.starts_with('@') {
            let mut buf = vec![0u16; 1024];
            unsafe {
                SHLoadIndirectString(&HSTRING::from(loc), &mut buf, None).ok()?;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let file = String::from_utf16_lossy(&buf[..end]);
            let img = image::open(&file).ok()?;
            let img = img.thumbnail(32, 32).to_rgba8();
            return Some(ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()));
        }
        let path = loc.trim_matches('"');
        let mut large = HICON::default();
        unsafe {
            let n = ExtractIconExW(&HSTRING::from(path), index, Some(&mut large), None, 1);
            if n == 0 || large.is_invalid() {
                return None;
            }
            let img = icon_to_image(large);
            let _ = DestroyIcon(large);
            img
        }
    }

    unsafe fn bitmap_pixels(bmp: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
        let mut bm = BITMAP::default();
        if GetObjectW(HGDIOBJ(bmp.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth.max(0) as u32, bm.bmHeight.unsigned_abs());
        if w == 0 || h == 0 {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, bmp, 0, h, Some(buf.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        (lines != 0).then_some((w, h, buf))
    }

    unsafe fn icon_to_image(icon: HICON) -> Option<ColorImage> {
        let mut ii = ICONINFO::default();
        GetIconInfo(icon, &mut ii).ok()?;
        let color = bitmap_pixels(ii.hbmColor);
        let mask = bitmap_pixels(ii.hbmMask);
        let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        let (w, h, mut px) = color?;
        let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            p.swap(0, 2);
            if !has_alpha {
                // Old icons: the mask says which pixels are see-through (white = see-through).
                let see_through = mask.as_ref().map_or(false, |(mw, _, m)| {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    m.get(((y * mw + x) * 4) as usize).map_or(false, |&v| v > 127)
                });
                p[3] = if see_through { 0 } else { 255 };
            }
        }
        Some(ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px))
    }
}

#[cfg(not(windows))]
mod sys {
    use super::Handler;
    pub fn init() {}
    pub fn handlers(_ext: &str) -> Vec<Handler> {
        Vec::new()
    }
    pub fn open(_path: &str, _ext: &str, _id: &str) -> Result<String, String> {
        Err("Only on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_for_common_types() {
        // Every Windows 10 has a program for .txt (Notepad) and none of these lists is empty.
        let list = sys_list("txt");
        assert!(!list.is_empty(), "nothing opens .txt");
        assert_eq!(list.iter().filter(|h| h.is_default).count(), 1, "exactly one default");
        assert!(list[0].is_default, "default first");
        assert!(list.iter().any(|h| h.icon.is_some()), "icons read");
        assert!(sys_list("no-such-extension-xyz").iter().all(|h| !h.name.is_empty()));
        assert!(!has_opener("exe") && !has_opener(".LNK") && has_opener(".glb") && !has_opener(""));
    }

    /// Prints the programs for a few types and saves their icons (to look at by eye).
    #[test]
    #[ignore]
    fn show_programs() {
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/open_with");
        std::fs::create_dir_all(&out).unwrap();
        for ext in ["txt", "jpg", "glb", "mp4", "pdf"] {
            for (i, h) in sys_list(ext).iter().enumerate() {
                println!("{ext}: {}{} [{}] icon={}", h.name, if h.is_default { " (default)" } else { "" }, h.id, h.icon.is_some());
                if let Some(ic) = &h.icon {
                    let px: Vec<u8> = ic.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                    image::RgbaImage::from_raw(ic.size[0] as u32, ic.size[1] as u32, px)
                        .unwrap()
                        .save(out.join(format!("{ext}_{i}.png")))
                        .unwrap();
                }
            }
        }
    }

    fn sys_list(ext: &str) -> Vec<Handler> {
        let mut w = OpenWithWorker::new();
        w.request(ext);
        let t = std::time::Instant::now();
        while t.elapsed() < std::time::Duration::from_secs(20) {
            if let Some(Reply::List(e, list)) = w.try_recv() {
                assert_eq!(e, ext);
                return list;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("no answer for {ext}");
    }
}
