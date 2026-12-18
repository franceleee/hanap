use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use crossbeam_channel::{Receiver, Sender};
use egui::ColorImage;

/// [Claude] 1.0.20: 3D model files that get a picture of the model as their thumbnail.
/// glb/gltf/stl/obj are drawn by model3d.rs; the rest only when Windows has a thumbnail
/// maker for them (3D Viewer, Blender, a CAD program...).
const SHELL_MODEL_EXTS: [&str; 14] = [
    "3mf", "fbx", "ply", "dae", "3ds", "blend", "usdz", "usd", "wrl", "x3d", "step", "stp", "iges", "igs",
];

/// Size 3D thumbnails are drawn at (and cached at), whatever size asked for.
const MODEL_THUMB_SIZE: u32 = 384;

pub fn is_model(ext: &str) -> bool {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    crate::model3d::OWN_EXTS.contains(&e.as_str()) || SHELL_MODEL_EXTS.contains(&e.as_str())
}

pub struct ThumbLoader {
    req_tx: Sender<(String, u32)>,
    res_rx: Receiver<(String, Option<ColorImage>)>,
}

impl ThumbLoader {
    /// cache_dir: where drawn 3D thumbnails are kept between runs (None = not kept).
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        let (req_tx, req_rx) = crossbeam_channel::unbounded::<(String, u32)>();
        let (res_tx, res_rx) = crossbeam_channel::unbounded::<(String, Option<ColorImage>)>();
        let shared_rx = Arc::new(Mutex::new(req_rx));

        for _ in 0..2 {
            let rx = Arc::clone(&shared_rx);
            let tx = res_tx.clone();
            let cache_dir = cache_dir.clone();
            thread::spawn(move || {
                crate::util::lower_this_thread(crate::util::WorkPriority::Low);
                loop {
                    let job = {
                        let guard = match rx.lock() {
                            Ok(g) => g,
                            Err(_) => break,
                        };
                        guard.recv()
                    };
                    let Ok((path_str, max_dim)) = job else {
                        break;
                    };
                    let path = Path::new(&path_str);
                    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
                    // A file that trips a bug still gets an answer (no picture) and the thread lives on.
                    let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if is_model(&ext) {
                            model_thumbnail(path, cache_dir.as_deref())
                        } else {
                            decode_thumbnail(path, max_dim)
                        }
                    }))
                    .unwrap_or(None);
                    if tx.send((path_str, img)).is_err() {
                        break;
                    }
                }
            });
        }

        Self { req_tx, res_rx }
    }

    pub fn request(&self, path: String, max_dim: u32) {
        let _ = self.req_tx.send((path, max_dim));
    }

    pub fn try_recv(&self) -> Option<(String, Option<ColorImage>)> {
        self.res_rx.try_recv().ok()
    }
}

fn decode_thumbnail(path: &Path, max_dim: u32) -> Option<ColorImage> {
    let img = image::open(path).ok()?;
    let cap = max_dim.clamp(64, 640);
    let resized = if img.width() > cap || img.height() > cap {
        img.thumbnail(cap, cap)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

fn to_color_image(rgba: &image::RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
}

/// Cache file for a model: changes when the file's path, size or date changes.
fn cache_file(dir: &Path, path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = format!("{}|{}|{}|{}", path.to_string_lossy().to_lowercase(), meta.len(), modified, MODEL_THUMB_SIZE);
    let hash = blake3::hash(key.as_bytes()).to_hex();
    Some(dir.join("models").join(format!("{}.png", &hash[..32])))
}

fn model_thumbnail(path: &Path, cache_dir: Option<&Path>) -> Option<ColorImage> {
    let cached = cache_dir.and_then(|d| cache_file(d, path));
    if let Some(c) = &cached {
        if let Ok(img) = image::open(c) {
            return Some(to_color_image(&img.to_rgba8()));
        }
    }
    let drawn = crate::model3d::render_file(path, MODEL_THUMB_SIZE).or_else(|| shell_thumbnail(path, MODEL_THUMB_SIZE));
    let img = drawn?;
    if let Some(c) = &cached {
        if let Some(parent) = c.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = img.save(c);
    }
    Some(to_color_image(&img))
}

/// The picture Windows' own thumbnail maker for this file type draws, if one is installed.
#[cfg(windows)]
fn shell_thumbnail(path: &Path, size: u32) -> Option<image::RgbaImage> {
    use windows::core::{HSTRING, Interface};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY};

    thread_local! {
        static COM: () = unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); };
    }
    COM.with(|_| {});
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let hbmp = factory
            .GetImage(SIZE { cx: size as i32, cy: size as i32 }, SIIGBF_THUMBNAILONLY)
            .ok()?;
        let _ = factory.as_raw();
        let mut bm = BITMAP::default();
        let got = GetObjectW(HGDIOBJ(hbmp.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }
        let (w, h) = (bm.bmWidth as u32, bm.bmHeight as u32);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, hbmp, 0, h, Some(buf.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        if lines == 0 {
            return None;
        }
        // BGRA with premultiplied alpha; a picture with no alpha at all is fully opaque.
        let any_alpha = buf.chunks_exact(4).any(|p| p[3] != 0);
        for p in buf.chunks_exact_mut(4) {
            p.swap(0, 2);
            if !any_alpha {
                p[3] = 255;
            } else if p[3] > 0 && p[3] < 255 {
                for k in 0..3 {
                    p[k] = ((p[k] as u32 * 255 + p[3] as u32 / 2) / p[3] as u32).min(255) as u8;
                }
            }
        }
        image::RgbaImage::from_raw(w, h, buf)
    }
}

#[cfg(not(windows))]
fn shell_thumbnail(_path: &Path, _size: u32) -> Option<image::RgbaImage> {
    None
}
