//! [Claude] 1.0.25: the window opens where and as large as the last one was, like Explorer's.
//! Windows' own window placement is used, so a window from a screen that is gone comes back on
//! one that is there. Kept in hanap_windows\place.txt, next to the open windows' tabs.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, IsZoomed, SetWindowPlacement, SW_HIDE, SW_SHOWMINIMIZED, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

use crate::shared_file;

/// How far a second window is moved, so it does not hide the first one.
const STEP: i32 = 26;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    pub maximized: bool,
}

impl Place {
    fn sensible(&self) -> bool {
        self.right - self.left >= 200 && self.bottom - self.top >= 150
    }

    fn moved(mut self, by: i32) -> Self {
        self.left += by;
        self.right += by;
        self.top += by;
        self.bottom += by;
        self
    }
}

pub struct WindowPlace {
    hwnd: isize,
    file: PathBuf,
    saved: Option<Place>,
}

impl WindowPlace {
    /// Puts the new, still hidden window where the last one was. True when it was maximized.
    pub fn start(hwnd: isize, dir: &Path, others_open: bool) -> (Self, bool) {
        let file = dir.join("place.txt");
        let last = read(&file);
        let mut maximized = false;
        if let Some(place) = last {
            let place = if others_open { place.moved(STEP) } else { place };
            maximized = place.maximized;
            let wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                showCmd: SW_HIDE.0 as u32,
                rcNormalPosition: RECT { left: place.left, top: place.top, right: place.right, bottom: place.bottom },
                ..Default::default()
            };
            unsafe {
                let _ = SetWindowPlacement(HWND(hwnd as *mut _), &wp);
            }
        }
        (Self { hwnd, file, saved: last }, maximized)
    }

    /// Writes the place down when it changed.
    pub fn save(&mut self) {
        let Some(now) = self.now() else { return };
        if self.saved == Some(now) {
            return;
        }
        if let Ok(text) = serde_json::to_string(&now) {
            let _ = shared_file::write_atomic(&self.file, text.as_bytes());
        }
        self.saved = Some(now);
    }

    fn now(&self) -> Option<Place> {
        let hwnd = HWND(self.hwnd as *mut _);
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe {
            GetWindowPlacement(hwnd, &mut wp).ok()?;
            let minimized = wp.showCmd == SW_SHOWMINIMIZED.0 as u32;
            let r = wp.rcNormalPosition;
            let place = Place {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
                maximized: if minimized { wp.flags.contains(WPF_RESTORETOMAXIMIZED) } else { IsZoomed(hwnd).as_bool() },
            };
            place.sensible().then_some(place)
        }
    }
}

fn read(file: &Path) -> Option<Place> {
    let place: Place = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    place.sensible().then_some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_places_are_ignored() {
        let dir = std::env::temp_dir().join(format!("hanap_place_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("place.txt");
        assert_eq!(read(&file), None);
        fs::write(&file, "half a fi").unwrap();
        assert_eq!(read(&file), None);
        let good = Place { left: -900, top: 10, right: 100, bottom: 700, maximized: true };
        fs::write(&file, serde_json::to_string(&good).unwrap()).unwrap();
        assert_eq!(read(&file), Some(good));
        fs::write(&file, serde_json::to_string(&Place { right: -890, ..good }).unwrap()).unwrap();
        assert_eq!(read(&file), None, "too small to use");
        let _ = fs::remove_dir_all(&dir);
    }
}
