use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use crossbeam_channel::{Receiver, Sender};
use egui::ColorImage;

pub struct ThumbLoader {
    req_tx: Sender<(String, u32)>,
    res_rx: Receiver<(String, Option<ColorImage>)>,
}

impl ThumbLoader {
    pub fn new() -> Self {
        let (req_tx, req_rx) = crossbeam_channel::unbounded::<(String, u32)>();
        let (res_tx, res_rx) = crossbeam_channel::unbounded::<(String, Option<ColorImage>)>();
        let shared_rx = Arc::new(Mutex::new(req_rx));

        for _ in 0..2 {
            let rx = Arc::clone(&shared_rx);
            let tx = res_tx.clone();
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
                    let img = decode_thumbnail(Path::new(&path_str), max_dim);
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
