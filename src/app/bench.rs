//! [Claude] 1.0.14: headless folder-to-folder test under load. Builds Hanap on a plain egui
//! context (no window), indexes a test drive of 20 folders x 1,500 files, then opens folder
//! after folder while a helper process keeps every CPU core busy and writes files on the watched
//! drive. Reports how long the UI thread spends per frame and how long each folder takes to show.
//! Run: cargo test --release navigation_under_load -- --ignored --nocapture

use super::*;

use std::path::PathBuf;

const BURN_ENV: &str = "HANAP_BENCH_BURN";
const FOLDERS: usize = 20;
const FILES_PER_FOLDER: usize = 1500;

/// The load: started as a separate process (normal priority, like other programs).
#[test]
#[ignore]
fn burner_helper() {
    let Ok(spec) = std::env::var(BURN_ENV) else {
        return;
    };
    let parts: Vec<&str> = spec.split('|').collect();
    let threads: usize = parts[0].parse().unwrap();
    let churn = PathBuf::from(parts[1]);
    let stop = PathBuf::from(parts[2]);
    let stop_flag = Arc::new(AtomicBool::new(false));
    for _ in 0..threads {
        let f = stop_flag.clone();
        std::thread::spawn(move || {
            let mut x = 0f64;
            while !f.load(AtomicOrdering::Relaxed) {
                x = std::hint::black_box((x + 1.0).sqrt());
            }
        });
    }
    let mut n = 0u64;
    while !stop.exists() {
        let p = churn.join(format!("c{}.tmp", n % 400));
        let _ = std::fs::write(&p, [b'x'; 4096]);
        let _ = std::fs::remove_file(&p);
        n += 1;
        std::thread::sleep(Duration::from_millis(2));
    }
    stop_flag.store(true, AtomicOrdering::Relaxed);
}

fn input(k: usize) -> egui::RawInput {
    let pos = egui::pos2(300.0 + ((k * 37) % 600) as f32, 200.0 + ((k * 23) % 450) as f32);
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0))),
        events: vec![egui::Event::PointerMoved(pos)],
        ..Default::default()
    }
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() as f64 - 1.0) * p) as usize]
}

#[test]
#[ignore]
fn navigation_under_load() {
    let root = std::env::temp_dir().join(format!("hanap_nav_bench_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let watched = root.join("watched");
    let churn = watched.join("churn");
    std::fs::create_dir_all(&churn).unwrap();
    let mut folders = Vec::new();
    for f in 0..FOLDERS {
        let dir = watched.join(format!("f{:02}", f));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..FILES_PER_FOLDER {
            std::fs::write(dir.join(format!("file_{}.txt", i)), "x").unwrap();
        }
        folders.push(normalize_windows_path(&dir.to_string_lossy()));
    }
    let watched_s = normalize_windows_path(&watched.to_string_lossy());

    // The load runs in its own process at normal priority, started before this one is raised.
    let stop_file = root.join("stop");
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8);
    let mut burner = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "app::bench::burner_helper", "--ignored", "--nocapture"])
        .env(BURN_ENV, format!("{}|{}|{}", cores, churn.display(), stop_file.display()))
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();

    // Same standing as the real window: Above Normal process.
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS,
        };
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    crate::util::raise_ui_thread(); // NEW_ONLY

    let mut cfg = AppConfig::default();
    cfg.data_dir = root.join("data").to_string_lossy().to_string();
    cfg.drives = vec![DriveConfig {
        root_path: watched_s.clone(),
        label: "Bench".to_string(),
        is_archive: false,
        watch_enabled: true,
    }];
    cfg.reopen_last_tabs = false;
    let _ = cfg.ensure_data_dirs();

    let ctx = egui::Context::default();
    let mut app = HanapApp::with_config(&ctx, cfg, Some(watched_s.clone()), None, None);
    let mut k = 0usize;
    let mut frame = |app: &mut HanapApp, nav: Option<&str>| -> f64 {
        k += 1;
        let t = Instant::now();
        let _ = ctx.run(input(k), |c| {
            if let Some(dir) = nav {
                app.navigate_active_tab(TabLocation::Folder(dir.to_string()), true);
            }
            app.update_frame(c);
        });
        t.elapsed().as_secs_f64() * 1000.0
    };

    // Index the test drive first, like a real setup.
    app.trigger_scan_drive(watched_s.clone());
    let started = Instant::now();
    while !app.status_line.starts_with("Finished scanning") && started.elapsed() < Duration::from_secs(120) {
        frame(&mut app, None);
        std::thread::sleep(Duration::from_millis(16));
    }
    let scan_secs = started.elapsed().as_secs_f64();
    let scan_done = app.status_line.starts_with("Finished scanning");
    // Let the load settle in.
    let warm = Instant::now();
    while warm.elapsed() < Duration::from_secs(3) {
        frame(&mut app, None);
        std::thread::sleep(Duration::from_millis(16));
    }

    let mut frames: Vec<f64> = Vec::new();
    let mut to_content: Vec<f64> = Vec::new();
    let mut timeouts = 0;
    for i in 0..40 {
        let target = folders[(i * 7) % FOLDERS].clone();
        let lower = target.to_ascii_lowercase();
        let t0 = Instant::now();
        frames.push(frame(&mut app, Some(&target)));
        loop {
            let shown = {
                let tab = &app.search_tabs[app.active_search_tab];
                tab.results.len() >= FILES_PER_FOLDER
                    && tab.results[0].path.to_ascii_lowercase().starts_with(&lower)
            };
            if shown {
                to_content.push(t0.elapsed().as_secs_f64() * 1000.0);
                break;
            }
            if t0.elapsed() > Duration::from_secs(10) {
                timeouts += 1;
                break;
            }
            std::thread::sleep(Duration::from_millis(16));
            frames.push(frame(&mut app, None));
        }
        // Look at the folder for a moment (frames keep coming, as when the mouse moves).
        let look = Instant::now();
        while look.elapsed() < Duration::from_millis(250) {
            std::thread::sleep(Duration::from_millis(16));
            frames.push(frame(&mut app, None));
        }
    }

    std::fs::write(&stop_file, "stop").unwrap();
    let _ = burner.wait();
    drop(app);

    frames.sort_by(|a, b| a.partial_cmp(b).unwrap());
    to_content.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = frames.iter().sum::<f64>() / frames.len() as f64;
    let nav_avg = to_content.iter().sum::<f64>() / to_content.len().max(1) as f64;
    println!(
        "RESULT {} frames={} frame_avg={:.1}ms p95={:.1} p99={:.1} max={:.1} over50ms={} over100ms={} | folder shown avg={:.0}ms p95={:.0} max={:.0} timeouts={} | index scan {:.1}s finished={}",
        env!("CARGO_PKG_VERSION"),
        frames.len(),
        avg,
        pct(&frames, 0.95),
        pct(&frames, 0.99),
        frames.last().copied().unwrap_or(0.0),
        frames.iter().filter(|f| **f > 50.0).count(),
        frames.iter().filter(|f| **f > 100.0).count(),
        nav_avg,
        pct(&to_content, 0.95),
        to_content.last().copied().unwrap_or(0.0),
        timeouts,
        scan_secs,
        scan_done
    );
    let _ = std::fs::remove_dir_all(&root);
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let _ = std::fs::remove_file(dir.join("hanap_config.json"));
        }
    }
    assert_eq!(timeouts, 0, "a folder never appeared");
}
