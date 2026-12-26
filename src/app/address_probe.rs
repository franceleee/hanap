//! [Claude] 1.0.31: headless tests of the address bar: click, paste, type, Enter, Esc, Tab and
//! clicking away, as a person does it. No window, and the Windows clipboard is never touched
//! (what Hanap would copy is read from egui's output).

use super::rename_probe::{find_texts, Sim};
use super::*;

fn tab(sim: &Sim) -> &ExplorerTabState {
    &sim.app.search_tabs[sim.app.active_search_tab]
}

fn here(sim: &Sim) -> String {
    tab(sim).current_folder().unwrap().to_string()
}

/// A folder inside the test folder.
fn sub(sim: &Sim, name: &str) -> String {
    let p = Path::new(&here(sim)).join(name);
    std::fs::create_dir_all(&p).unwrap();
    normalize_windows_path(&p.to_string_lossy())
}

/// Clicks the empty part of the address bar, left of the search box. Returns what was copied.
fn click_bar(sim: &mut Sim) -> String {
    let out = sim.step(vec![]);
    let (_, hint) = find_texts(&out)
        .into_iter()
        .find(|(s, _)| s.starts_with("Search "))
        .expect("search box");
    let out = sim.left_click(egui::pos2(hint.left() - 28.0, hint.center().y));
    sim.step(vec![]);
    out.platform_output.copied_text
}

fn click_away(sim: &mut Sim) {
    sim.left_click(egui::pos2(700.0, 760.0));
}

fn paste(sim: &mut Sim, text: &str) {
    sim.step(vec![egui::Event::Paste(text.to_string())]);
    sim.step(vec![]);
}

fn type_text(sim: &mut Sim, text: &str) {
    sim.step(vec![egui::Event::Text(text.to_string())]);
    sim.step(vec![]);
}

fn enter(sim: &mut Sim) {
    sim.press_key(egui::Key::Enter);
    sim.step(vec![]);
    sim.step(vec![]);
}

#[test]
fn clicking_the_address_bar_leaves_the_clipboard_alone() {
    let mut sim = Sim::new("addr_clip");
    assert_eq!(click_bar(&mut sim), "", "the click must not copy anything");
    assert!(tab(&sim).address_editing);
    assert_eq!(tab(&sim).address_input, here(&sim));
}

#[test]
fn a_pasted_path_replaces_the_old_one_and_opens() {
    let mut sim = Sim::new("addr_paste");
    let target = sub(&sim, "pasted here");
    click_bar(&mut sim);
    paste(&mut sim, &format!("{target}\r\n"));
    assert_eq!(tab(&sim).address_input, target);
    enter(&mut sim);
    assert_eq!(here(&sim), target);
    assert!(!tab(&sim).address_editing);
}

#[test]
fn an_edited_path_survives_clicking_away() {
    let mut sim = Sim::new("addr_draft");
    let start = here(&sim);
    click_bar(&mut sim);
    sim.press_key(egui::Key::End);
    type_text(&mut sim, "\\not finis");
    click_away(&mut sim);
    assert!(!tab(&sim).address_editing);
    assert_eq!(here(&sim), start);

    click_bar(&mut sim);
    let edited = format!("{start}\\not finis");
    assert_eq!(tab(&sim).address_input, edited, "the edit must still be there");
    sim.press_key(egui::Key::End);
    type_text(&mut sim, "hed");
    assert_eq!(tab(&sim).address_input, format!("{edited}hed"));

    // Esc is the way to drop it.
    sim.press_key(egui::Key::Escape);
    sim.step(vec![]);
    assert!(!tab(&sim).address_editing);
    click_bar(&mut sim);
    assert_eq!(tab(&sim).address_input, start);
}

#[test]
fn a_path_that_is_not_there_can_be_corrected() {
    let mut sim = Sim::new("addr_missing");
    let start = here(&sim);
    let target = sub(&sim, "photos");
    let wrong = format!("{target}x");
    click_bar(&mut sim);
    paste(&mut sim, &wrong);
    enter(&mut sim);
    assert!(tab(&sim).address_editing, "the bar must stay open");
    assert_eq!(tab(&sim).address_input, wrong);
    assert_eq!(here(&sim), start);
    let out = sim.step(vec![]);
    // Once under the bar, once in the status line.
    let said = find_texts(&out).iter().filter(|(s, _)| s.starts_with("Path not found")).count();
    assert!(said >= 2, "the reason must be under the bar too, found {said}");

    // Typing goes on where it was.
    sim.press_key(egui::Key::Backspace);
    sim.step(vec![]);
    assert_eq!(tab(&sim).address_input, target);
    let out = sim.step(vec![]);
    let said = find_texts(&out).iter().filter(|(s, _)| s.starts_with("Path not found")).count();
    assert!(said <= 1, "the reason goes away once the text changes");
    enter(&mut sim);
    assert_eq!(here(&sim), target);
}

#[test]
fn ctrl_l_selects_the_whole_path() {
    let mut sim = Sim::new("addr_ctrl_l");
    let target = sub(&sim, "by key");
    sim.modifiers = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    let out = sim.press_key(egui::Key::L);
    assert_eq!(out.platform_output.copied_text, "");
    sim.modifiers = egui::Modifiers::NONE;
    sim.step(vec![]);
    sim.step(vec![]);
    paste(&mut sim, &target);
    assert_eq!(tab(&sim).address_input, target);
    enter(&mut sim);
    assert_eq!(here(&sim), target);
}

#[test]
fn a_pasted_file_opens_its_folder_with_the_file_selected() {
    let mut sim = Sim::new("addr_file");
    let folder = here(&sim);
    let file = format!("{folder}\\alpha_file.txt");
    let other = sub(&sim, "elsewhere");
    sim.app.navigate_active_tab(TabLocation::Folder(other), true);
    sim.step(vec![]);
    click_bar(&mut sim);
    paste(&mut sim, &format!("\"{file}\""));
    enter(&mut sim);
    assert_eq!(here(&sim), folder);
    let picked = tab(&sim).primary_selected.clone().unwrap_or_default();
    assert!(picked.eq_ignore_ascii_case(&file), "selected: {picked}");
}

#[test]
fn tab_completes_and_typing_goes_on_in_the_bar() {
    let mut sim = Sim::new("addr_tab");
    let start = here(&sim);
    let target = sub(&sim, "completed");
    click_bar(&mut sim);
    paste(&mut sim, &format!("{start}\\compl"));
    sim.press_key(egui::Key::Tab);
    sim.step(vec![]);
    assert_eq!(tab(&sim).address_input, target);
    type_text(&mut sim, "\\more");
    assert_eq!(tab(&sim).address_input, format!("{target}\\more"));
    assert_eq!(tab(&sim).query.text, "", "nothing may land in the search box");
}

#[test]
fn each_tab_keeps_its_own_unfinished_path() {
    let mut sim = Sim::new("addr_tabs");
    let start = here(&sim);
    click_bar(&mut sim);
    paste(&mut sim, "E:\\half a pa");
    sim.app.open_new_explorer_tab(TabLocation::Folder(start.clone()));
    sim.step(vec![]);
    sim.step(vec![]);
    click_bar(&mut sim);
    assert_eq!(tab(&sim).address_input, start);
    sim.press_key(egui::Key::Escape);
    sim.app.active_search_tab = 0;
    sim.step(vec![]);
    sim.step(vec![]);
    click_bar(&mut sim);
    assert_eq!(tab(&sim).address_input, "E:\\half a pa");
}

/// A picture to look at: HANAP_ADDRESS_PNG=address.png cargo test address_picture -- --ignored
#[test]
#[ignore]
fn address_picture() {
    let mut sim = Sim::new("addr_picture");
    sim.app.config.flourish_mode = crate::models::FlourishMode::Off;
    let start = here(&sim);
    sub(&sim, "photos 2025");
    sub(&sim, "photos 2026");
    let mut canvas = super::appearance_probe::Canvas::new();
    // A new scale makes egui send its whole letter sheet again, which the canvas needs.
    sim.ctx.set_zoom_factor(1.0001);
    click_bar(&mut sim);
    paste(&mut sim, &format!("{start}\\photos"));
    enter(&mut sim);
    sim.ctx.set_zoom_factor(1.0);
    for _ in 0..3 {
        let out = sim.step(vec![]);
        let img = canvas.draw(&sim.ctx, out);
        img.save(std::env::var("HANAP_ADDRESS_PNG").unwrap_or_else(|_| "address.png".into())).unwrap();
    }
}
