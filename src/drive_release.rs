//! [Claude] 1.0.23: letting go of a drive so Windows can eject or format it.
//!
//! Hanap watches folders for changes, and every watched folder keeps its drive "in use". Explorer
//! steps aside when a drive is ejected; Hanap has many windows, each its own program. Before an
//! Eject or Format one window sends a message to all of them (shell_menu.rs's hidden windows),
//! and each stops watching that drive for a while. BgEvent::DriveWatchAgain starts it again.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use notify::{RecommendedWatcher, Watcher};

use crate::models::BgEvent;
use crate::win_fs::drive_letter;

struct Held {
    watcher: RecommendedWatcher,
    roots: Vec<PathBuf>,
}

/// A folder watcher that can be told to let go of one drive. Dropping it stops all of it.
pub struct HeldWatcher(#[allow(dead_code)] Arc<Mutex<Held>>);

#[derive(Default)]
struct Registry {
    watchers: Vec<Weak<Mutex<Held>>>,
    /// Drive letters to stay off, and until when.
    paused: Vec<(char, Instant)>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: Mutex<Registry> = Mutex::new(Registry { watchers: Vec::new(), paused: Vec::new() });
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

fn on_drive(path: &Path, letter: char) -> bool {
    drive_letter(&path.to_string_lossy()) == Some(letter)
}

/// True while an Eject or Format is under way on this path's drive.
pub fn is_paused(path: &str) -> bool {
    let Some(letter) = drive_letter(path) else { return false };
    let now = Instant::now();
    registry().paused.iter().any(|(l, until)| *l == letter && *until > now)
}

/// Keeps a started watcher so its drives can be released.
pub fn hold(watcher: RecommendedWatcher, roots: Vec<PathBuf>) -> HeldWatcher {
    let held = Arc::new(Mutex::new(Held { watcher, roots }));
    let mut reg = registry();
    reg.watchers.retain(|w| w.strong_count() > 0);
    reg.watchers.push(Arc::downgrade(&held));
    HeldWatcher(held)
}

/// Stops watching a drive and stays off it for `time`.
fn release(letter: char, time: Duration) {
    let watchers: Vec<_> = {
        let mut reg = registry();
        let now = Instant::now();
        reg.paused.retain(|(l, until)| *l != letter && *until > now);
        reg.paused.push((letter, now + time));
        reg.watchers.iter().filter_map(Weak::upgrade).collect()
    };
    for w in watchers {
        let mut held = w.lock().unwrap_or_else(|e| e.into_inner());
        let (gone, kept) = std::mem::take(&mut held.roots).into_iter().partition(|r| on_drive(r, letter));
        held.roots = kept;
        let gone: Vec<PathBuf> = gone;
        for root in gone {
            let _ = held.watcher.unwatch(&root);
        }
    }
    // A Hanap started from that drive also holds its starting folder.
    if std::env::current_dir().is_ok_and(|d| on_drive(&d, letter)) {
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
        let away = exe_dir.filter(|d| !on_drive(d, letter)).unwrap_or_else(std::env::temp_dir);
        let _ = std::env::set_current_dir(away);
    }
}

fn resume(letter: char) {
    registry().paused.retain(|(l, _)| *l != letter);
}

/// The message number all Hanap windows share for this.
#[cfg(windows)]
pub fn message() -> u32 {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("HanapDriveRelease")) })
}

/// A Hanap window asked for a drive: `letter` as a number, `seconds` to stay off it, 0 to go back.
pub fn on_message(letter: usize, seconds: isize, events: Option<Sender<BgEvent>>) {
    let Some(letter) = char::from_u32(letter as u32).filter(char::is_ascii_uppercase) else {
        return;
    };
    let again = move |tx: &Sender<BgEvent>| {
        let _ = tx.send(BgEvent::DriveWatchAgain);
    };
    if seconds <= 0 {
        resume(letter);
        if let Some(tx) = events {
            again(&tx);
        }
        return;
    }
    let time = Duration::from_secs(seconds as u64);
    release(letter, time);
    if let Some(tx) = events {
        std::thread::spawn(move || {
            std::thread::sleep(time + Duration::from_millis(200));
            if !is_paused(&format!("{letter}:\\")) {
                again(&tx);
            }
        });
    }
}

/// Tells every open Hanap window, this one too, to stay off a drive for `time` (zero: go back).
/// Returns once they have answered; a hung window is skipped after half a second.
#[cfg(windows)]
pub fn ask_all_windows(root: &str, time: Duration) {
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, SendMessageTimeoutW, SMTO_ABORTIFHUNG};
    let Some(letter) = drive_letter(root) else { return };
    let mut last = HWND::default();
    while let Ok(hwnd) = unsafe { FindWindowExW(None, last, w!("HanapShellMenu"), None) } {
        if hwnd.is_invalid() {
            break;
        }
        unsafe {
            SendMessageTimeoutW(
                hwnd,
                message(),
                WPARAM(letter as usize),
                LPARAM(time.as_secs() as isize),
                SMTO_ABORTIFHUNG,
                500,
                None,
            );
        }
        last = hwnd;
    }
    if !time.is_zero() {
        // The watchers close their folders on their own threads.
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_stops_only_that_drive_and_ends() {
        // Letters no test folder is on, so other tests running at the same time are not disturbed.
        assert!(!is_paused("Q:\\"));
        release('Q', Duration::from_secs(60));
        assert!(is_paused("q:\\folder"));
        assert!(!is_paused("R:\\"));
        resume('Q');
        assert!(!is_paused("Q:\\"));
        release('Q', Duration::from_millis(30));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!is_paused("Q:\\"));
    }
}
