//! [Claude] 1.0.18: headless click-accuracy probe. Builds Hanap on a plain egui context, then
//! moves a pretend pointer to points just inside and just outside every clickable widget and
//! records what egui would click there. No window, no real mouse.
//! Run: cargo test hit_probe -- --nocapture

use super::*;

fn raw(pos: Option<egui::Pos2>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0))),
        events: vec![match pos {
            Some(p) => egui::Event::PointerMoved(p),
            None => egui::Event::PointerGone,
        }],
        ..Default::default()
    }
}

/// What egui would click with the pointer at `p` (after one frame there).
fn click_at(ctx: &egui::Context, app: &mut HanapApp, p: egui::Pos2) -> Option<egui::WidgetRect> {
    let _ = ctx.run(raw(Some(p)), |c| app.update_frame(c));
    ctx.viewport(|vp| vp.hits.click)
}

pub(super) struct ProbeReport {
    pub checked: usize,
    pub inside_missed: Vec<String>,
    pub outside_hit: Vec<String>,
}

pub(super) fn probe(ctx: &egui::Context, app: &mut HanapApp, label: &str) -> ProbeReport {
    for _ in 0..6 {
        let _ = ctx.run(raw(None), |c| app.update_frame(c));
        std::thread::sleep(Duration::from_millis(30));
    }
    let widgets: Vec<egui::WidgetRect> = ctx.viewport(|vp| {
        vp.this_pass
            .widgets
            .layers()
            .flat_map(|(_, ws)| ws.iter().copied())
            .filter(|w| w.enabled && w.sense.click && w.interact_rect.width() >= 6.0 && w.interact_rect.height() >= 6.0)
            .filter(|w| w.interact_rect.width() < 600.0 || w.interact_rect.height() < 80.0)
            .collect()
    });
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0));
    let mut rep = ProbeReport { checked: 0, inside_missed: Vec::new(), outside_hit: Vec::new() };
    for w in widgets {
        let r = w.interact_rect;
        if !screen.contains_rect(r.shrink(1.0)) {
            continue;
        }
        // Skip widgets another widget in the same layer was drawn over completely (rows, cells).
        rep.checked += 1;
        let c = r.center();
        let inside = [
            ("center", c),
            ("left edge", egui::pos2(r.left() + 1.5, c.y)),
            ("right edge", egui::pos2(r.right() - 1.5, c.y)),
            ("top edge", egui::pos2(c.x, r.top() + 1.5)),
            ("bottom edge", egui::pos2(c.x, r.bottom() - 1.5)),
        ];
        for (name, p) in inside {
            let hit = click_at(ctx, app, p);
            if hit.map(|h| h.id) != Some(w.id) {
                // Fine when a smaller widget sits on top of this one (a button on a row).
                let covered = hit.is_some_and(|h| h.interact_rect.contains(p) && r.contains_rect(h.interact_rect));
                // The scroll bar lies over the last two pixels of a row, as wide as the list.
                let scroll_bar = hit.is_some_and(|h| {
                    let bar = h.interact_rect;
                    bar.contains(p) && bar.width() <= 2.5 && bar.height() > 100.0 && (bar.right() - r.right()).abs() < 0.5
                });
                if !covered && !scroll_bar {
                    rep.inside_missed.push(format!(
                        "[{label}] {name} of {:?} {:?} -> {}",
                        r,
                        w.layer_id.order,
                        match hit {
                            Some(h) => format!("{:?} {:?} {:?}", h.interact_rect, h.layer_id.order, h.sense),
                            None => "nothing".to_string(),
                        }
                    ));
                }
            }
        }
        let outside = [
            ("left", egui::pos2(r.left() - 3.0, c.y)),
            ("right", egui::pos2(r.right() + 3.0, c.y)),
            ("above", egui::pos2(c.x, r.top() - 3.0)),
            ("below", egui::pos2(c.x, r.bottom() + 3.0)),
        ];
        for (name, p) in outside {
            let hit = click_at(ctx, app, p);
            if hit.is_some_and(|h| h.id == w.id && !h.interact_rect.contains(p)) {
                rep.outside_hit.push(format!("[{label}] 3px {name} of {:?} still clicks it", r));
            }
        }
    }
    rep
}

pub(super) fn test_app(tag: &str) -> (egui::Context, HanapApp, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("hanap_hit_probe_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let folder = root.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    for i in 0..6 {
        std::fs::create_dir_all(folder.join(format!("sub {}", i))).unwrap();
    }
    for i in 0..40 {
        std::fs::write(folder.join(format!("file {}.txt", i)), "x").unwrap();
    }
    let mut cfg = AppConfig::load_from(&root.join("hanap_config.json"), true);
    cfg.data_dir = root.join("data").to_string_lossy().to_string();
    cfg.drives = Vec::new();
    cfg.reopen_last_tabs = false;
    let _ = cfg.ensure_data_dirs();
    let ctx = egui::Context::default();
    let f = normalize_windows_path(&folder.to_string_lossy());
    let app = HanapApp::with_config(&ctx, cfg, Some(f), None, None);
    (ctx, app, root)
}

#[test]
fn hit_probe() {
    let (ctx, mut app, root) = test_app("all");
    let mut all = Vec::new();
    for (label, mode) in [
        ("details", ViewMode::Details),
        ("large icons", ViewMode::LargeIcons),
        ("list", ViewMode::List),
        ("tiles", ViewMode::Tiles),
    ] {
        app.config.view_mode = mode;
        all.push(probe(&ctx, &mut app, label));
    }
    app.active_tab = ActiveTab::DrivesAndSettings;
    all.push(probe(&ctx, &mut app, "settings"));
    drop(app);
    let _ = std::fs::remove_dir_all(&root);
    let checked: usize = all.iter().map(|r| r.checked).sum();
    let missed: Vec<&String> = all.iter().flat_map(|r| &r.inside_missed).collect();
    let outside: Vec<&String> = all.iter().flat_map(|r| &r.outside_hit).collect();
    for m in &missed {
        println!("MISS {m}");
    }
    for o in &outside {
        println!("SNAP {o}");
    }
    println!("RESULT checked={} inside_missed={} outside_hit={}", checked, missed.len(), outside.len());
    assert!(checked > 100, "too few widgets found: {checked}");
    assert!(missed.is_empty() && outside.is_empty(), "clicks land off their widgets");
}
