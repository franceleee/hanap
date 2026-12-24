//! Headless checks of the right-click menu and the drive commands. The drives here are made up;
//! menus are asked for but not shown, and nothing chosen reaches Windows.

use super::rename_probe::{find_texts, Sim};
use super::*;
use crate::shell_menu::{Extra, Picked, Popup, Target};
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

/// Right-clicks every place on screen that names the drive; each must open the drive's menu.
fn check_all(sim: &mut Sim, label: &str, wanted: &str, at_least: usize) {
    let out = settle(sim);
    let places: Vec<egui::Rect> =
        find_texts(&out).into_iter().filter(|(t, _)| t.contains(wanted)).map(|(_, r)| r).collect();
    assert!(places.len() >= at_least, "[{label}] {wanted} shown {} times", places.len());
    for place in places {
        sim.app.shell_menu.forget_asked();
        sim.right_click(place.left_center() + egui::vec2(6.0, 0.0));
        settle(sim);
        let asked = sim.app.shell_menu.last_asked().unwrap_or_else(|| panic!("[{label}] no menu at {place:?}"));
        assert!(matches!(&asked.target, Some(Target::Items(p)) if p == &["Q:\\"]), "[{label}] {:?}", asked.target);
        assert!(asked.can_rename);
    }
}

fn pick_of(lines: &[Extra], name: &str) -> u32 {
    lines
        .iter()
        .find_map(|l| match l {
            Extra::Item { text, pick, .. } if text == name => Some(*pick),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {name}: {lines:?}"))
}

fn right_click_on(sim: &mut Sim, name: &str) -> Popup {
    let out = settle(sim);
    let place = find_texts(&out).into_iter().find(|(t, _)| t.contains(name)).unwrap().1;
    sim.app.shell_menu.forget_asked();
    sim.right_click(place.left_center() + egui::vec2(4.0, 0.0));
    settle(sim);
    sim.app.shell_menu.last_asked().expect("a menu")
}

/// Right-click selects what is under the pointer, keeps a selection it is part of, and what is
/// chosen in the menu is carried out.
#[test]
fn right_click_selects_and_runs() {
    let mut sim = Sim::new("rightclick");
    let path = sim.app.search_tabs[0].results.iter().find(|r| r.name.contains("beta_video")).unwrap().path.clone();
    let ctx = sim.ctx.clone();

    let asked = right_click_on(&mut sim, "beta_video");
    assert!(matches!(&asked.target, Some(Target::Items(p)) if *p == [path.clone()]));
    assert!(sim.app.search_tabs[0].selected_paths.contains(&path));
    pick_of(&asked.hanap, "Copy name");

    let all: Vec<String> = sim.app.search_tabs[0].results.iter().map(|r| r.path.clone()).collect();
    assert!(all.len() > 1);
    sim.app.search_tabs[0].selected_paths = all.iter().cloned().collect();
    let asked = right_click_on(&mut sim, "beta_video");
    assert!(matches!(&asked.target, Some(Target::Items(p)) if p.len() == all.len() && p[0] == path));

    let id = sim.app.open_menu.as_ref().unwrap().id();
    sim.app.on_menu_picked(&ctx, id + 100, Picked::Verb("rename".into()));
    assert!(sim.app.inline_rename.is_none(), "the answer of another menu");
    sim.app.on_menu_picked(&ctx, id, Picked::Verb("rename".into()));
    assert_eq!(sim.app.inline_rename.as_ref().map(|r| r.0.clone()), Some(path));
    sim.app.inline_rename = None;

    // Empty space: the views are Hanap's own.
    sim.app.show_background_menu();
    let asked = sim.app.shell_menu.last_asked().unwrap();
    assert!(matches!(asked.target, Some(Target::Background(_))));
    let Extra::Sub { text, items } = &asked.top[0] else { panic!("{:?}", asked.top) };
    assert_eq!(text, "View");
    let id = sim.app.open_menu.as_ref().unwrap().id();
    sim.app.on_menu_picked(&ctx, id, Picked::Own(pick_of(items, ViewMode::Details.label())));
    assert_eq!(sim.app.config.view_mode, ViewMode::Details);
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

/// Pictures of the window at several sizes, in HANAP_MENU_OUT.
#[test]
#[ignore]
fn layout_pictures() {
    let shots = std::env::var("HANAP_MENU_OUT").expect("set HANAP_MENU_OUT");
    let mut sim = Sim::new("layoutpics");
    sim.app.system_drives = made_up_drives();
    let mut canvas = super::appearance_probe::Canvas::new();
    sim.ctx.set_pixels_per_point(1.25);
    sim.ctx.set_pixels_per_point(1.0);
    for (w, h) in [(1120.0, 680.0), (760.0, 520.0), (420.0, 320.0)] {
        sim.size = egui::vec2(w, h);
        let mut img = None;
        for _ in 0..12 {
            let out = sim.step(vec![]);
            img = Some(canvas.draw(&sim.ctx, out));
            std::thread::sleep(Duration::from_millis(30));
        }
        img.unwrap().save(Path::new(&shots).join(format!("layout_{w}.png"))).unwrap();
    }
}
