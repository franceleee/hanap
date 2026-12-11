use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread;

use crossbeam_channel::Sender;
use egui::ColorImage;

use crate::db::Database;
use crate::models::BgEvent;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Set once NVIDIA hardware decoding has failed where plain CPU decoding worked (no CUDA in this
/// ffmpeg build, no NVIDIA GPU, or an unsupported codec), so later videos skip the GPU attempt.
static GPU_DECODE_FAILED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const IDLE_PRIORITY_CLASS: u32 = 0x0000_0040;
#[cfg(windows)]
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// Preview scan speeds (same values as config::PreviewScanSpeed::as_u8).
pub const SPEED_GENTLE: u8 = 0;
pub const SPEED_NORMAL: u8 = 1;
pub const SPEED_FULL: u8 = 2;

/// Rest after each video so the batch never runs flat out.
fn rest_after_video_ms(speed: u8) -> u64 {
    match speed {
        SPEED_GENTLE => 1500,
        SPEED_NORMAL => 300,
        _ => 0,
    }
}

pub struct VideoProbeResult {
    pub duration_sec: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub codec: Option<String>,
    pub fps: Option<f64>,
    pub bitrate_kbps: Option<i64>,
    pub thumb_path: Option<String>,
    pub ok: bool,
}

fn resolve_tool(ffmpeg_dir: &str, tool_name: &str) -> PathBuf {
    let exe_name = if cfg!(windows) {
        format!("{}.exe", tool_name)
    } else {
        tool_name.to_string()
    };

    if !ffmpeg_dir.trim().is_empty() {
        let candidate = Path::new(ffmpeg_dir.trim()).join(&exe_name);
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from(exe_name)
}

pub fn check_ffmpeg_available(ffmpeg_dir: &str) -> (bool, bool) {
    let ffmpeg = resolve_tool(ffmpeg_dir, "ffmpeg");
    let ffprobe = resolve_tool(ffmpeg_dir, "ffprobe");

    let has_ffmpeg = make_quiet_command(&ffmpeg, SPEED_FULL)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let has_ffprobe = make_quiet_command(&ffprobe, SPEED_FULL)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    (has_ffmpeg, has_ffprobe)
}

/// ffmpeg/ffprobe with no console window. Slower speeds run them at a lower Windows priority,
/// so anything you are doing gets the CPU first.
fn make_quiet_command(program: &Path, speed: u8) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        let priority = match speed {
            SPEED_GENTLE => IDLE_PRIORITY_CLASS,
            SPEED_NORMAL => BELOW_NORMAL_PRIORITY_CLASS,
            _ => 0,
        };
        cmd.creation_flags(CREATE_NO_WINDOW | priority);
    }
    #[cfg(not(windows))]
    let _ = speed;
    cmd
}

/// Decoder thread cap for slower speeds (empty = ffmpeg decides).
fn thread_args(speed: u8) -> Vec<&'static str> {
    match speed {
        SPEED_GENTLE => vec!["-threads", "1"],
        SPEED_NORMAL => vec!["-threads", "2"],
        _ => Vec::new(),
    }
}

pub fn probe_and_thumbnail(
    video_path: &Path,
    thumbs_dir: &Path,
    ffmpeg_dir: &str,
    speed: u8,
) -> VideoProbeResult {
    if !video_path.exists() {
        return VideoProbeResult {
            duration_sec: None,
            width: None,
            height: None,
            codec: None,
            fps: None,
            bitrate_kbps: None,
            thumb_path: None,
            ok: false,
        };
    }

    let ffprobe_bin = resolve_tool(ffmpeg_dir, "ffprobe");
    let ffmpeg_bin = resolve_tool(ffmpeg_dir, "ffmpeg");

    let mut duration_sec: Option<f64> = None;
    let mut width: Option<i64> = None;
    let mut height: Option<i64> = None;
    let mut codec: Option<String> = None;
    let mut fps: Option<f64> = None;
    let mut bitrate_kbps: Option<i64> = None;

    // 1. Read duration, bitrate, resolution, codec, and FPS via ffprobe
    if let Ok(output) = make_quiet_command(&ffprobe_bin, speed)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "format=duration,bit_rate:stream=width,height,codec_name,avg_frame_rate",
            "-of",
            "json",
        ])
        .arg(video_path)
        .output()
    {
        if output.status.success() {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                if let Some(dur_str) = val
                    .get("format")
                    .and_then(|f| f.get("duration"))
                    .and_then(|d| d.as_str())
                {
                    if let Ok(d) = dur_str.parse::<f64>() {
                        if d.is_finite() && d >= 0.0 {
                            duration_sec = Some(d);
                        }
                    }
                }
                if let Some(br_str) = val
                    .get("format")
                    .and_then(|f| f.get("bit_rate"))
                    .and_then(|b| b.as_str())
                {
                    if let Ok(bps) = br_str.parse::<i64>() {
                        if bps > 0 {
                            bitrate_kbps = Some(bps / 1000);
                        }
                    }
                }
                if let Some(stream) = val
                    .get("streams")
                    .and_then(|s| s.as_array())
                    .and_then(|arr| arr.first())
                {
                    width = stream.get("width").and_then(|w| w.as_i64());
                    height = stream.get("height").and_then(|h| h.as_i64());
                    codec = stream
                        .get("codec_name")
                        .and_then(|c| c.as_str())
                        .map(|s| s.to_string());
                    if let Some(fps_str) = stream.get("avg_frame_rate").and_then(|f| f.as_str()) {
                        fps = parse_fraction_fps(fps_str);
                    }
                }
            }
        }
    }

    // 2. Extract a single clean JPEG frame (~10% into the video so we skip black intros)
    let _ = std::fs::create_dir_all(thumbs_dir);
    let path_hash = blake3::hash(video_path.to_string_lossy().as_bytes())
        .to_hex()
        .to_string();
    let thumb_file = thumbs_dir.join(format!("{}.jpg", &path_hash[..24]));

    let seek_secs = match duration_sec {
        Some(d) if d > 10.0 => (d * 0.10).clamp(1.0, 60.0),
        Some(d) if d > 2.0 => d * 0.25,
        _ => 0.5,
    };

    let mut thumb_ok = thumb_file.exists();
    if !thumb_ok {
        // Try the GPU (NVDEC) first so the CPU stays free; fall back to the CPU if it cannot.
        if !GPU_DECODE_FAILED.load(Ordering::Relaxed) {
            thumb_ok = extract_frame(&ffmpeg_bin, video_path, &thumb_file, seek_secs, speed, true);
        }
        if !thumb_ok {
            thumb_ok = extract_frame(&ffmpeg_bin, video_path, &thumb_file, seek_secs, speed, false);
            if thumb_ok {
                GPU_DECODE_FAILED.store(true, Ordering::Relaxed);
            }
        }
        if !thumb_ok {
            // Fallback to first frame if seeking fails on a short/weird clip
            thumb_ok = extract_frame(&ffmpeg_bin, video_path, &thumb_file, 0.0, speed, false);
        }
    }

    let thumb_path = if thumb_ok && thumb_file.exists() {
        Some(thumb_file.to_string_lossy().to_string())
    } else {
        None
    };

    let ok = duration_sec.is_some() || thumb_path.is_some();

    VideoProbeResult {
        duration_sec,
        width,
        height,
        codec,
        fps,
        bitrate_kbps,
        thumb_path,
        ok,
    }
}

fn parse_fraction_fps(raw: &str) -> Option<f64> {
    let parts: Vec<&str> = raw.split('/').collect();
    if parts.len() == 2 {
        let num = parts[0].parse::<f64>().ok()?;
        let den = parts[1].parse::<f64>().ok()?;
        if den > 0.0 && num > 0.0 {
            let val = num / den;
            if val.is_finite() && val < 500.0 {
                return Some(val);
            }
        }
    } else if let Ok(v) = raw.parse::<f64>() {
        if v.is_finite() && v > 0.0 && v < 500.0 {
            return Some(v);
        }
    }
    None
}

fn extract_frame(
    ffmpeg_bin: &Path,
    video_path: &Path,
    out_jpg: &Path,
    seek_secs: f64,
    speed: u8,
    gpu: bool,
) -> bool {
    let seek_arg = format!("{:.2}", seek_secs);
    let mut cmd = make_quiet_command(ffmpeg_bin, speed);
    cmd.args(["-y", "-loglevel", "error"]).args(thread_args(speed));
    if gpu {
        // Decode on the NVIDIA GPU; frames come back to system memory for the scale/JPEG step.
        cmd.args(["-hwaccel", "cuda"]);
    }
    cmd.args(["-ss", &seek_arg, "-i"])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=480:-2",
            "-q:v",
            "4",
        ])
        .arg(out_jpg)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Immediately probes one selected video in the background so its preview appears right away.
pub fn probe_single_video_in_background(
    db_path: PathBuf,
    thumbs_dir: PathBuf,
    ffmpeg_dir: String,
    file_id: i64,
    video_path: String,
    tx: Sender<BgEvent>,
) {
    thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Low);
        let res = probe_and_thumbnail(Path::new(&video_path), &thumbs_dir, &ffmpeg_dir, SPEED_FULL);
        if let Ok(db) = Database::open(&db_path) {
            let status = if res.ok { "ok" } else { "failed" };
            let _ = db.update_video_meta(
                file_id,
                res.duration_sec,
                res.width,
                res.height,
                res.codec.as_deref(),
                res.fps,
                res.bitrate_kbps,
                res.thumb_path.as_deref(),
                status,
            );
        }
        let _ = tx.send(BgEvent::VideoProbed {
            file_id,
            thumb_path: res.thumb_path,
        });
    });
}

/// Quietly processes pending videos one at a time in the background so sorting by
/// Video Length works across the whole library without slowing down the PC.
pub fn probe_pending_videos_in_background(
    db_path: PathBuf,
    thumbs_dir: PathBuf,
    ffmpeg_dir: String,
    cancel_flag: Arc<AtomicBool>,
    pause_flag: Arc<AtomicBool>,
    speed: Arc<AtomicU8>,
    run_id: u64,
    tx: Sender<BgEvent>,
) {
    thread::spawn(move || {
        crate::util::lower_this_thread(crate::util::WorkPriority::Background);
        let db = match Database::open(&db_path) {
            Ok(d) => d,
            Err(e) => {
                let _ = tx.send(BgEvent::StatusMessage(e));
                let _ = tx.send(BgEvent::VideoBatchEnded {
                    run_id,
                    processed: 0,
                    remaining: 0,
                    stopped: true,
                });
                return;
            }
        };

        let mut processed = 0usize;
        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                break;
            }

            let pending = match db.get_pending_videos(50) {
                Ok(list) => list,
                Err(_) => break,
            };

            if pending.is_empty() {
                break;
            }

            for (file_id, path) in pending {
                // Pause holds between videos (each preview is one short ffmpeg run).
                while pause_flag.load(Ordering::Relaxed) && !cancel_flag.load(Ordering::Relaxed) {
                    thread::sleep(std::time::Duration::from_millis(150));
                }
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }

                // Speed is read per video, so changing it in Hanap applies right away.
                let spd = speed.load(Ordering::Relaxed);
                let res = probe_and_thumbnail(Path::new(&path), &thumbs_dir, &ffmpeg_dir, spd);
                let status = if res.ok { "ok" } else { "failed" };
                let _ = db.update_video_meta(
                    file_id,
                    res.duration_sec,
                    res.width,
                    res.height,
                    res.codec.as_deref(),
                    res.fps,
                    res.bitrate_kbps,
                    res.thumb_path.as_deref(),
                    status,
                );

                processed += 1;
                if processed % 5 == 0 {
                    let (_, _, remaining) = db.total_counts();
                    let _ = tx.send(BgEvent::VideoBatchProgress {
                        processed,
                        remaining: remaining.max(0) as usize,
                    });
                }

                // Rest in short steps so Stop still reacts quickly.
                let mut rest = rest_after_video_ms(speed.load(Ordering::Relaxed));
                while rest > 0 && !cancel_flag.load(Ordering::Relaxed) {
                    let step = rest.min(100);
                    thread::sleep(std::time::Duration::from_millis(step));
                    rest -= step;
                }
            }
        }

        let (_, _, remaining) = db.total_counts();
        let _ = tx.send(BgEvent::VideoBatchEnded {
            run_id,
            processed,
            remaining: remaining.max(0) as usize,
            stopped: cancel_flag.load(Ordering::Relaxed),
        });
    });
}

/// Decodes a cached thumbnail or image file into an egui::ColorImage (capped to 640px wide).
pub fn load_preview_color_image(path: &Path) -> Option<ColorImage> {
    let img = image::open(path).ok()?;
    let resized = if img.width() > 640 || img.height() > 640 {
        img.thumbnail(640, 640)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}
