//! [Claude] 1.0.23: headless checks of the drive menu and the Windows items column. The drives
//! here are made up, and nothing chosen reaches Windows.

use super::rename_probe::{find_texts, Sim};
use super::windows_items::share_shell_menu;
use super::*;
use crate::shell_menu::{MenuItem, Target};
use crate::win_fs::DriveKind;

fn drive(letter: char, name: &str, kind: DriveKind) -> DriveInfo {
    DriveInfo {
        root_path: format!("{letter}:\\"),
        letter: format!("{letter}:"),
        volume_name: name.to_string(),
        kind,
        total_bytes: 1000,
        free_bytes: 400,
        is_ready: true,
        can_eject: kind == DriveKind::Removable,
        no_media: false,
    }
}

fn item(text: &str, children: Vec<MenuItem>) -> MenuItem {
    MenuItem { text: text.into(), icon: None, enabled: true, checked: false, separator: false, id: 1, children }
}

/// Texts whose whole line is really on screen, not scrolled or cut away.
fn visible(out: &egui::FullOutput) -> Vec<String> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                (c.clip_rect.top() <= r.top() + 2.0 && c.clip_rect.bottom() >= r.bottom() - 2.0)
                    .then(|| t.galley.text().trim().to_string())
            }
            _ => None,
        })
        .collect()
}

fn names(out: &egui::FullOutput) -> Vec<String> {
    find_texts(out).into_iter().map(|(t, _)| t).collect()
}

fn settle(sim: &mut Sim) -> egui::FullOutput {
    for _ in 0..4 {
        sim.step(vec![]);
    }
    sim.step(vec![])
}

fn made_up_drives() -> Vec<DriveInfo> {
    vec![drive('C', "System", DriveKind::Fixed), drive('Q', "Stick", DriveKind::Removable)]
}

/// Right-clicks every place on screen that names the drive; each must open the full drive menu.
fn check_all(sim: &mut Sim, label: &str, wanted: &str, at_least: usize) {
    let out = settle(sim);
    let places: Vec<egui::Rect> =
        find_texts(&out).into_iter().filter(|(t, _)| t.contains(wanted)).map(|(_, r)| r).collect();
    assert!(places.len() >= at_least, "[{label}] {wanted} shown {} times", places.len());
    for place in places {
        let at = place.left_center() + egui::vec2(6.0, 0.0);
        sim.right_click(at);
        let shown = visible(&settle(sim));
        for need in ["⏏ Eject", "💽 Format…", "✏ Rename… (F2)", "ℹ Properties (Alt+Enter)", "📋 Copy"] {
            assert!(shown.iter().any(|t| t == need), "[{label}] no {need} at {place:?}: {shown:?}");
        }
        sim.press_key(egui::Key::Escape);
        sim.left_click(egui::pos2(690.0, 855.0));
        settle(sim);
    }
}

#[test]
fn drive_menu_opens_wherever_a_drive_is_shown() {
    let mut sim = Sim::new("drives");
    sim.app.system_drives = made_up_drives();
    sim.app.config.pinned_folders = vec!["Q:\\".to_string()];
    sim.app.config.drives = vec![DriveConfig {
        root_path: "Q:\\".into(),
        label: "Stick label".into(),
        is_archive: false,
        watch_enabled: false,
    }];
    sim.app.navigate_active_tab(TabLocation::ThisPc, true);
    sim.app.selected_drive_root = Some("Q:\\".to_string());
    // The card, the tree and the Preview heading.
    check_all(&mut sim, "This PC", "Stick (Q:)", 2);
    // Pinned in Quick Access.
    check_all(&mut sim, "Quick Access", "Q:\\", 1);
    sim.app.active_tab = ActiveTab::DrivesAndSettings;
    check_all(&mut sim, "Settings", "Stick label", 1);
}

#[test]
fn drive_menu_actions_and_rename() {
    let mut sim = Sim::new("driveacts");
    sim.app.system_drives = made_up_drives();
    sim.app.navigate_active_tab(TabLocation::ThisPc, true);
    sim.app.selected_drive_root = Some("Q:\\".to_string());
    settle(&mut sim);
    sim.press_key(egui::Key::F2);
    let out = settle(&mut sim);
    assert!(names(&out).iter().any(|t| t == "Rename Drive"), "F2 opens the rename box");
    assert!(names(&out).iter().any(|t| t == "Stick"), "with the present name in it");
    sim.press_key(egui::Key::Escape);
    settle(&mut sim);
    assert!(sim.app.drive_rename.is_none());

    // The drive leaves: the front tab and one behind it go to This PC, others stay.
    let own = sim.app.search_tabs[0].location.clone();
    sim.app.search_tabs[0].location = TabLocation::Folder("Q:\\photos".into());
    let home = normalize_windows_path(&std::env::temp_dir().to_string_lossy());
    sim.app.open_new_explorer_tab(TabLocation::Folder(home.clone()));
    sim.app.apply_drives(vec![drive('C', "System", DriveKind::Fixed)]);
    assert_eq!(sim.app.search_tabs[0].location, TabLocation::ThisPc);
    assert_eq!(sim.app.search_tabs[1].location, TabLocation::Folder(home));
    drop(own);
}

/// What Eject says: done, still in use (with the program's name), and an ejected stick that is
/// still plugged in is not shown as a broken drive.
#[test]
fn eject_says_how_it_went() {
    let mut sim = Sim::new("ejectsays");
    sim.app.system_drives = made_up_drives();
    sim.app.navigate_active_tab(TabLocation::ThisPc, true);
    let root = "Q:\\".to_string();
    sim.app.ejecting.push(root.clone());
    let out = settle(&mut sim);
    assert!(names(&out).iter().any(|t| t == "Ejecting..."));

    sim.app.on_eject_done(root.clone(), Some(vec!["vlc".to_string()]));
    let shown = names(&settle(&mut sim));
    assert!(shown.iter().any(|t| t.contains("still in use by: vlc")), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Eject Anyway"));
    sim.press_key(egui::Key::Escape);
    let shown = names(&settle(&mut sim));
    assert!(sim.app.eject_busy.is_none() && !shown.iter().any(|t| t == "Ejecting..."));

    sim.app.on_eject_done(root, None);
    let mut left = made_up_drives();
    left[1] = DriveInfo { is_ready: false, no_media: true, total_bytes: 0, free_bytes: 0, volume_name: String::new(), ..left[1].clone() };
    sim.app.search_tabs[0].location = TabLocation::Folder("Q:\\photos".into());
    sim.app.apply_drives(left);
    assert_eq!(sim.app.search_tabs[0].location, TabLocation::ThisPc);
    assert_eq!(sim.app.status_line, "Q:\\ is ejected. Safe to unplug.");
    let shown = names(&settle(&mut sim));
    assert!(shown.iter().any(|t| t == "Empty or ejected. Safe to unplug."), "{shown:?}");
    assert!(!shown.iter().any(|t| t == "Drive not ready"));
}

/// The second column shows what Windows offers, beside Hanap's items, without moving them.
#[test]
fn windows_items_show_beside_hanaps() {
    let mut sim = Sim::new("winitems");
    let menu = sim.app.shell_menu.clone();
    share_shell_menu(&sim.ctx, &menu);
    let rec = sim.app.search_tabs[0].results.iter().find(|r| r.name.contains("beta_video")).unwrap().clone();
    let target = Target::Items(vec![rec.path.clone()]);
    let items = vec![item("Count frames", vec![]), item("MediaInfo", vec![]), item("Send to", vec![item("Desktop", vec![])])];
    menu.set_items_for_test(target, items);
    let out = settle(&mut sim);
    let place = find_texts(&out).into_iter().find(|(t, _)| t.contains("beta_video")).unwrap().1;
    sim.right_click(place.left_center() + egui::vec2(4.0, 0.0));
    let out = settle(&mut sim);
    let seen = visible(&out);
    for need in ["▶ Open", "✏ Rename (F2)", "⋯ More Windows options", "Count frames", "MediaInfo", "Send to"] {
        assert!(seen.iter().any(|t| t == need), "{need} is cut off: {seen:?}");
    }
    let shown: Vec<_> = find_texts(&out).into_iter().map(|(t, r)| (t.trim().to_string(), r)).collect();
    let at = |name: &str| shown.iter().find(|(t, _)| t == name).unwrap_or_else(|| panic!("no {name}: {shown:?}")).1;
    let (open, count) = (at("▶ Open"), at("Count frames"));
    assert!(count.left() > open.right(), "beside, not over: {open:?} {count:?}");
    at("MediaInfo");
    // Every item is inside the window.
    for (t, r) in &shown {
        if ["Send to", "⋯ More Windows options", "Count frames"].contains(&t.as_str()) {
            assert!(r.bottom() < 860.0 && r.right() < 1380.0, "{t} is cut off: {r:?}");
        }
    }
}

/// Pictures of the menus with this PC's real Windows items (target/test-tmp/menus).
/// Run: HANAP_MENU_FILE=<a sample file> cargo test menu_pictures -- --ignored
#[test]
#[ignore]
fn menu_pictures() {
    let file = std::env::var("HANAP_MENU_FILE").expect("set HANAP_MENU_FILE");
    let shots = std::env::var("HANAP_MENU_OUT").expect("set HANAP_MENU_OUT");
    let mut sim = Sim::new("menupics");
    // HANAP_MENU_SCHEME: a colour scheme by its name in the settings file, such as Light.
    if let Ok(name) = std::env::var("HANAP_MENU_SCHEME") {
        sim.app.config.appearance.scheme = serde_json::from_value(name.into()).unwrap();
        theme::apply_appearance(&sim.ctx, &sim.app.config.appearance, sim.app.config.ui_font_size);
    }
    let mut canvas = super::appearance_probe::Canvas::new();
    // The font picture was already handed out while Sim warmed up: ask for all of it again.
    sim.ctx.set_pixels_per_point(1.25);
    sim.ctx.set_pixels_per_point(1.0);
    share_shell_menu(&sim.ctx, &sim.app.shell_menu.clone());
    let folder = parent_of_path(&normalize_windows_path(&file)).unwrap();
    let name = Path::new(&file).file_name().unwrap().to_string_lossy().to_string();
    for (shot, loc, wanted) in [
        ("file", TabLocation::Folder(folder.clone()), name.as_str()),
        ("folder", TabLocation::Folder(folder), "sub"),
        ("drive", TabLocation::ThisPc, "(C:)"),
    ] {
        sim.app.navigate_active_tab(loc, true);
        for _ in 0..10 {
            let out = sim.step(vec![]);
            canvas.draw(&sim.ctx, out);
            std::thread::sleep(Duration::from_millis(30));
        }
        let out = sim.step(vec![]);
        let place = find_texts(&out).into_iter().find(|(t, r)| t.contains(wanted) && r.left() < 900.0).unwrap().1;
        canvas.draw(&sim.ctx, out);
        let at = place.left_center() + egui::vec2(4.0, 0.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for ev in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            let out = sim.step(ev);
            canvas.draw(&sim.ctx, out);
        }
        let started = Instant::now();
        let mut img = None;
        while started.elapsed() < Duration::from_secs(8) {
            let out = sim.step_dt(0.2, vec![]);
            let ready = !names(&out).iter().any(|t| t == "Loading…");
            img = Some(canvas.draw(&sim.ctx, out));
            if ready && started.elapsed() > Duration::from_millis(1500) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        println!("{shot}: {} ms", started.elapsed().as_millis());
        img.unwrap().save(Path::new(&shots).join(format!("{shot}.png"))).unwrap();
        sim.press_key(egui::Key::Escape);
        sim.left_click(egui::pos2(690.0, 855.0));
    }
}
