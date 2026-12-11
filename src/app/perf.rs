//! [Claude] 1.0.14: slow-frame log. A frame that takes longer than SLOW to build is written to
//! slow_frames.log in the data folder, with how long each part took, so the next slowdown
//! can be traced to its cause. The file is kept small (the previous one is kept as .old).

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SLOW: Duration = Duration::from_millis(50);
const MAX_LOG_BYTES: u64 = 512 * 1024;

pub struct FrameClock {
    start: Instant,
    last: Instant,
    marks: Vec<(&'static str, Duration)>,
    frames: u64,
}

impl FrameClock {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            start: now,
            last: now,
            marks: Vec::new(),
            frames: 0,
        }
    }

    pub fn begin(&mut self) {
        let now = Instant::now();
        self.start = now;
        self.last = now;
        self.marks.clear();
    }

    /// Ends the part of the frame called `name`.
    pub fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        self.marks.push((name, now - self.last));
        self.last = now;
    }

    /// Ends the frame; writes a line when it was slow. `place` says what was on screen.
    pub fn end(&mut self, data_dir: &str, place: &str) {
        self.mark("drawing");
        self.frames += 1;
        let total = self.start.elapsed();
        // The first frames load fonts and art; they are slow on purpose.
        if total < SLOW || self.frames <= 3 {
            return;
        }
        let parts: Vec<String> = self
            .marks
            .iter()
            .filter(|(_, d)| *d >= Duration::from_millis(5))
            .map(|(n, d)| format!("{} {} ms", n, d.as_millis()))
            .collect();
        let line = format!(
            "{}  {} ms  [{}]  {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            total.as_millis(),
            parts.join(", "),
            place
        );
        let dir = PathBuf::from(data_dir);
        // Written on its own thread: the disk may be the slow part.
        std::thread::spawn(move || append_line(&dir, &line));
    }
}

fn append_line(dir: &std::path::Path, line: &str) {
    let path = dir.join("slow_frames.log");
    if std::fs::metadata(&path).map(|m| m.len() > MAX_LOG_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("slow_frames.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_frame_is_logged_and_quick_one_is_not() {
        let dir = std::env::temp_dir().join(format!("hanap_perf_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().to_string();
        let mut clock = FrameClock::new();
        clock.frames = 10;
        clock.begin();
        clock.end(&d, "quick");
        clock.begin();
        std::thread::sleep(Duration::from_millis(60));
        clock.mark("folder refresh");
        clock.end(&d, "slow place");
        // The line is written on another thread.
        let path = dir.join("slow_frames.log");
        let mut text = String::new();
        for _ in 0..50 {
            text = std::fs::read_to_string(&path).unwrap_or_default();
            if !text.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(text.contains("slow place"), "{text}");
        assert!(text.contains("folder refresh"), "{text}");
        assert!(!text.contains("quick"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
