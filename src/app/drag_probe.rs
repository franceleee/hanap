//! [Claude] 1.0.30: dragging in an unseen Hanap with throwaway files.

use super::rename_probe::Sim;
use super::*;

fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }
}

fn middle_of(s: &Sim, name: &str) -> egui::Pos2 {
    let (_, r) = s.app.last_item_rects.iter().find(|(p, _)| p.ends_with(name)).unwrap();
    egui::pos2(r.left() + 40.0, r.center().y)
}

/// Presses on the file, moves `by` and returns what was dragged. The button stays down.
fn pull(s: &mut Sim, name: &str, which: egui::PointerButton, by: f32) -> Option<(Vec<String>, bool)> {
    s.step(vec![]);
    let from = middle_of(s, name);
    s.step(vec![egui::Event::PointerMoved(from)]);
    s.step(vec![button(from, which, true)]);
    for i in 1..=4 {
        s.step(vec![egui::Event::PointerMoved(from + egui::vec2(by * i as f32 / 4.0, 0.0))]);
    }
    s.app.drag_drop.begun()
}

#[test]
fn both_buttons_drag_and_a_slip_still_opens_the_menu() {
    let mut s = Sim::new("dragstart");
    let (left, right) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
    let folder = s.app.search_tabs[0].current_folder().unwrap().to_string();
    let alpha = format!(r"{folder}\alpha_file.txt");
    let beta = format!(r"{folder}\beta_video.mp4");

    let at = middle_of(&s, "alpha_file.txt") + egui::vec2(30.0, 0.0);
    assert_eq!(pull(&mut s, "alpha_file.txt", left, 30.0), Some((vec![alpha.clone()], false)));
    s.step(vec![button(at, left, false)]);
    // It is selected now, and a drag of the selection takes all of it.
    assert_eq!(s.app.selected_paths_ordered(), vec![alpha.clone()]);
    s.app.search_tabs[0].selected_paths.insert(beta.clone());
    let (mut files, _) = pull(&mut s, "beta_video.mp4", left, 30.0).unwrap();
    files.sort();
    assert_eq!(files, vec![alpha.clone(), beta.clone()]);
    s.step(vec![button(at, left, false)]);

    s.app.search_tabs[0].selected_paths.clear();
    let menus = s.app.shell_menu.asked_count();
    let at = middle_of(&s, "alpha_file.txt") + egui::vec2(40.0, 0.0);
    assert_eq!(pull(&mut s, "alpha_file.txt", right, 40.0), Some((vec![alpha], true)));
    s.step(vec![button(at, right, false)]);
    s.step(vec![]);
    assert_eq!(s.app.shell_menu.asked_count(), menus, "a drag must not open the menu");

    let at = middle_of(&s, "beta_video.mp4") + egui::vec2(7.0, 0.0);
    assert_eq!(pull(&mut s, "beta_video.mp4", right, 7.0), None);
    s.step(vec![button(at, right, false)]);
    s.step(vec![]);
    assert_eq!(s.app.shell_menu.asked_count(), menus + 1, "a slip opens the menu");
}

#[test]
fn a_drag_finds_places_and_resting_opens_them() {
    let mut s = Sim::new("dragrest");
    let folder = s.app.search_tabs[0].current_folder().unwrap().to_string();
    std::fs::create_dir(format!(r"{folder}\inner")).unwrap();
    s.app.open_new_explorer_tab(TabLocation::Folder(format!(r"{folder}\inner")));
    s.step(vec![]);
    assert_eq!(s.app.active_search_tab, 1);
    let spots = |s: &mut Sim, at: egui::Pos2| {
        s.app.drag_drop.pretend_over(Some(at));
        s.step(vec![]);
        s.app.drag_drop.spots_for_test()
    };
    let list = spots(&mut s, egui::pos2(700.0, 500.0));
    // The open folder, both tabs, the bin.
    let has = |p: &Place| list.iter().any(|x| x.place == *p);
    assert!(has(&Place::Here(format!(r"{folder}\inner"))));
    assert!(has(&Place::RecycleBin) && has(&Place::QuickAccess));
    let first_tab = list
        .iter()
        .find(|x| x.place == Place::Folder(folder.clone()) && x.rect.top() < 80.0)
        .expect("the first tab")
        .rect;

    s.app.drag_drop.pretend_over(Some(first_tab.center()));
    s.step(vec![]);
    assert_eq!(s.app.active_search_tab, 1);
    std::thread::sleep(Duration::from_millis(850));
    s.step(vec![]);
    s.step(vec![]);
    assert_eq!(s.app.active_search_tab, 0, "resting on a tab brings it to the front");
    s.app.drag_drop.pretend_over(None);
    s.step(vec![]);
    s.step(vec![]);
    assert!(s.app.drag_drop.spots_for_test().is_empty());
}

/// A real window, so only when asked and on a hidden desktop:
/// cargo test a_real_window_takes_drops -- --ignored --nocapture
#[test]
#[ignore]
fn a_real_window_takes_drops() {
    crate::drag_drop::live_test();
}
