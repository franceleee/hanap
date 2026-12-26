//! Headless regression tests for right-click context menus in inline rename (all 8 views)
//! and every other TextEdit in Hanap. Uses isolated temp folders and a per-context test
//! clipboard override so personal files and the Windows clipboard are never touched.

use super::*;

pub(super) struct Sim {
    pub(super) ctx: egui::Context,
    pub(super) app: HanapApp,
    time: f64,
    root: std::path::PathBuf,
    folder: std::path::PathBuf,
    pub(super) size: egui::Vec2,
    pub(super) modifiers: egui::Modifiers,
}

impl Sim {
    pub(super) fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("hanap_rprobe_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("alpha_file.txt"), "hello").unwrap();
        std::fs::write(folder.join("beta_video.mp4"), "world").unwrap();
        let mut cfg = AppConfig::load_from(&root.join("hanap_config.json"), true);
        cfg.data_dir = root.join("data").to_string_lossy().to_string();
        cfg.drives = Vec::new();
        cfg.reopen_last_tabs = false;
        let _ = cfg.ensure_data_dirs();
        let ctx = egui::Context::default();
        let f = normalize_windows_path(&folder.to_string_lossy());
        let app = HanapApp::with_config(&ctx, cfg, Some(f), None, None);
        let mut s = Self { ctx, app, time: 0.0, root, folder, size: egui::vec2(1380.0, 860.0), modifiers: egui::Modifiers::NONE };
        for _ in 0..8 {
            s.step(vec![]);
            std::thread::sleep(Duration::from_millis(20));
        }
        s
    }

    pub(super) fn step_dt(&mut self, dt: f64, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += dt;
        let raw = egui::RawInput {
            time: Some(self.time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                self.size,
            )),
            events,
            modifiers: self.modifiers,
            ..Default::default()
        };
        self.ctx.run(raw, |c| self.app.update_frame(c))
    }

    pub(super) fn step(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.step_dt(0.016, events)
    }

    pub(super) fn right_click(&mut self, p: egui::Pos2) -> egui::FullOutput {
        self.step(vec![egui::Event::PointerMoved(p)]);
        self.step(vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.step(vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Secondary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.step(vec![])
    }

    pub(super) fn left_click(&mut self, p: egui::Pos2) -> egui::FullOutput {
        self.step(vec![egui::Event::PointerMoved(p)]);
        self.step(vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let out_up = self.step(vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.step(vec![]);
        out_up
    }

    pub(super) fn press_key(&mut self, key: egui::Key) -> egui::FullOutput {
        self.step(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }])
    }

    fn click_menu_item(&mut self, out: &egui::FullOutput, label: &str) -> egui::FullOutput {
        let items = menu_items_in(out);
        let (_, rect) = items
            .iter()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("menu item '{label}' not found in {:?}", items));
        self.left_click(rect.center())
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(super) fn find_texts(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    let mut found = Vec::new();
    for clipped in &out.shapes {
        collect_shape_texts(&clipped.shape, &mut found);
    }
    found
}

fn collect_shape_texts(shape: &egui::epaint::Shape, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::epaint::Shape::Text(t) => {
            let txt = t.galley.text().to_string();
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            out.push((txt, rect));
        }
        egui::epaint::Shape::Vec(v) => {
            for s in v {
                collect_shape_texts(s, out);
            }
        }
        _ => {}
    }
}

fn menu_items_in(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    find_texts(out)
        .into_iter()
        .filter(|(s, _)| matches!(s.as_str(), "Cut" | "Copy" | "Paste" | "Select all" | "Clear"))
        .collect()
}

fn assert_all_five_items(out: &egui::FullOutput, label: &str) {
    let names: Vec<String> = menu_items_in(out).into_iter().map(|(s, _)| s).collect();
    for req in ["Cut", "Copy", "Paste", "Select all", "Clear"] {
        assert!(
            names.iter().any(|n| n == req),
            "[{label}] missing '{req}' in menu: {names:?}"
        );
    }
}

#[test]
fn inline_rename_right_click_works_in_all_8_views_and_stays_steady() {
    let mut sim = Sim::new("all8");
    crate::ui_icons::set_test_clipboard(&sim.ctx, Some("renamed_clip"));

    for mode in ViewMode::ALL {
        let label = format!("{mode:?}");
        sim.app.config.view_mode = mode;
        sim.app.inline_rename = None;
        for _ in 0..4 {
            sim.step(vec![]);
        }

        // For icon views, hover the card first so hover_grow reaches 1.0 before renaming.
        if mode.is_icon_grid() {
            let card_txt = find_texts(&sim.step(vec![]))
                .into_iter()
                .find(|(s, _)| s.contains("beta_video") || s.contains("alpha_file"))
                .expect("item visible");
            let hover_pos = egui::pos2(card_txt.1.center().x, card_txt.1.top() - 25.0);
            for _ in 0..20 {
                sim.step(vec![egui::Event::PointerMoved(hover_pos)]);
            }
        }

        let rec = sim.app.search_tabs[sim.app.active_search_tab].results[0].clone();
        sim.app
            .handle_item_actions(&sim.ctx, vec![ItemAction::BeginRename(rec.clone())]);
        sim.step(vec![]);
        sim.step(vec![]);

        let fid = sim.ctx.memory(|m| m.focused()).expect("rename box focused");
        let r0 = sim
            .ctx
            .viewport(|vp| vp.this_pass.widgets.get(fid).unwrap().interact_rect);
        // Hover near the bottom edge of the rename box (the exact spot hover_grow used to jiggle).
        let target = egui::pos2(r0.center().x, r0.bottom() - 3.0);
        for _ in 0..15 {
            sim.step(vec![egui::Event::PointerMoved(target)]);
            let r = sim
                .ctx
                .viewport(|vp| vp.this_pass.widgets.get(fid).unwrap().interact_rect);
            assert!(
                (r.top() - r0.top()).abs() < 0.5,
                "[{label}] rename box shifted vertically while hovering: {} -> {}",
                r0.top(),
                r.top()
            );
        }

        let out = sim.right_click(target);
        assert!(
            sim.app.inline_rename.is_some(),
            "[{label}] rename closed on right-click"
        );
        assert_all_five_items(&out, &label);

        // Paste should replace the selected stem ("beta_video" or "alpha_file"), keeping extension!
        sim.click_menu_item(&out, "Paste");
        let (_, buf) = sim
            .app
            .inline_rename
            .as_ref()
            .expect("rename still open after Paste");
        assert!(
            buf.starts_with("renamed_clip."),
            "[{label}] Paste did not replace selected stem: got '{buf}'"
        );
        assert_eq!(
            sim.ctx.memory(|m| m.focused()),
            Some(fid),
            "[{label}] focus lost after Paste"
        );
    }
}

#[test]
fn inline_rename_cut_copy_paste_select_all_clear_drift_and_escape() {
    let mut sim = Sim::new("actions");
    crate::ui_icons::set_test_clipboard(&sim.ctx, Some("fresh_name\r\n"));

    let rec = sim.app.search_tabs[sim.app.active_search_tab]
        .results
        .iter()
        .find(|r| r.name == "beta_video.mp4")
        .unwrap()
        .clone();
    sim.app
        .handle_item_actions(&sim.ctx, vec![ItemAction::BeginRename(rec.clone())]);
    sim.step(vec![]);
    sim.step(vec![]);

    let fid = sim.ctx.memory(|m| m.focused()).unwrap();
    let r = sim
        .ctx
        .viewport(|vp| vp.this_pass.widgets.get(fid).unwrap().interact_rect);

    // 1. Right-click with 15px drift and 1.2s hold: menu MUST still open and preserve stem selection!
    let p1 = egui::pos2(r.left() + 20.0, r.center().y);
    let p2 = egui::pos2(r.left() + 35.0, r.center().y);
    sim.step(vec![egui::Event::PointerMoved(p1)]);
    sim.step(vec![
        egui::Event::PointerMoved(p1),
        egui::Event::PointerButton {
            pos: p1,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    sim.step_dt(1.2, vec![egui::Event::PointerMoved(p2)]);
    sim.step(vec![
        egui::Event::PointerMoved(p2),
        egui::Event::PointerButton {
            pos: p2,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    let out = sim.step(vec![]);
    assert_all_five_items(&out, "drift+slow");

    // 2. Copy should copy ONLY the selected stem ("beta_video"), not ".mp4"!
    let copy_out = sim.click_menu_item(&out, "Copy");
    assert_eq!(copy_out.platform_output.copied_text, "beta_video");
    assert_eq!(
        sim.app.inline_rename.as_ref().map(|(_, b)| b.as_str()),
        Some("beta_video.mp4")
    );

    // 3. Cut should remove ONLY the selected stem ("beta_video"), leaving ".mp4"!
    let out = sim.right_click(r.center());
    let cut_out = sim.click_menu_item(&out, "Cut");
    assert_eq!(cut_out.platform_output.copied_text, "beta_video");
    assert_eq!(
        sim.app.inline_rename.as_ref().map(|(_, b)| b.as_str()),
        Some(".mp4")
    );

    // 4. Paste inserts at cursor 0 (trimming trailing \r\n), yielding "fresh_name.mp4"!
    let out = sim.right_click(r.center());
    sim.click_menu_item(&out, "Paste");
    assert_eq!(
        sim.app.inline_rename.as_ref().map(|(_, b)| b.as_str()),
        Some("fresh_name.mp4")
    );

    // 5. Select all + Copy copies the whole name including extension!
    let out = sim.right_click(r.center());
    sim.click_menu_item(&out, "Select all");
    let out = sim.right_click(r.center());
    let copy_all_out = sim.click_menu_item(&out, "Copy");
    assert_eq!(copy_all_out.platform_output.copied_text, "fresh_name.mp4");

    // 6. Escape while menu is open closes ONLY the menu (keeps inline rename open)!
    let out = sim.right_click(r.center());
    assert_all_five_items(&out, "before esc");
    sim.press_key(egui::Key::Escape);
    let after_esc = sim.step(vec![]);
    assert!(menu_items_in(&after_esc).is_empty(), "menu should close on Esc");
    assert!(
        sim.app.inline_rename.is_some(),
        "Esc while menu open must NOT cancel rename"
    );

    // 7. Clear empties the text box and keeps rename open.
    let out = sim.right_click(r.center());
    sim.click_menu_item(&out, "Clear");
    assert_eq!(
        sim.app.inline_rename.as_ref().map(|(_, b)| b.as_str()),
        Some("")
    );

    // 8. Paste again and click outside menu + box -> commits rename on disk!
    let out = sim.right_click(r.center());
    sim.click_menu_item(&out, "Paste");
    assert_eq!(
        sim.app.inline_rename.as_ref().map(|(_, b)| b.as_str()),
        Some("fresh_name")
    );
    let out = sim.right_click(r.center());
    assert_all_five_items(&out, "before outside click");
    sim.left_click(egui::pos2(700.0, 600.0));
    assert!(
        sim.app.inline_rename.is_none(),
        "clicking outside menu and rename box should commit"
    );
    assert!(
        sim.folder.join("fresh_name").exists(),
        "committed rename should exist on disk"
    );
}

#[test]
fn other_text_edits_right_click_menu_works() {
    let mut sim = Sim::new("others");
    crate::ui_icons::set_test_clipboard(&sim.ctx, Some("pasted_val"));

    // 1. Address bar: Paste + Esc only closes menu.
    sim.app.search_tabs[sim.app.active_search_tab].address_editing = true;
    sim.app.search_tabs[sim.app.active_search_tab].address_input = "C:\\old".to_string();
    sim.app.focus_address_once = true;
    sim.app.select_address_once = true;
    sim.step(vec![]);
    sim.step(vec![]);
    let addr_id = sim.ctx.memory(|m| m.focused()).unwrap();
    let addr_rect = sim
        .ctx
        .viewport(|vp| vp.this_pass.widgets.get(addr_id).unwrap().interact_rect);
    let out = sim.right_click(addr_rect.center());
    assert_all_five_items(&out, "address bar");
    sim.press_key(egui::Key::Escape);
    sim.step(vec![]);
    assert!(
        sim.app.search_tabs[sim.app.active_search_tab].address_editing,
        "Esc while address menu open must keep address editing active"
    );
    let out = sim.right_click(addr_rect.center());
    sim.click_menu_item(&out, "Paste");
    assert_eq!(
        sim.app.search_tabs[sim.app.active_search_tab].address_input,
        "pasted_val"
    );
    sim.app.search_tabs[sim.app.active_search_tab].address_editing = false;

    // 2. Command Palette: Paste + Esc only closes menu.
    sim.app.open_command_palette();
    sim.step(vec![]);
    sim.step(vec![]);
    let cp_id = sim.ctx.memory(|m| m.focused()).unwrap();
    let cp_rect = sim
        .ctx
        .viewport(|vp| vp.this_pass.widgets.get(cp_id).unwrap().interact_rect);
    let out = sim.right_click(cp_rect.center());
    assert_all_five_items(&out, "command palette");
    sim.press_key(egui::Key::Escape);
    sim.step(vec![]);
    assert!(
        sim.app.show_command_palette,
        "Esc while command palette menu open must keep palette open"
    );
    let out = sim.right_click(cp_rect.center());
    sim.click_menu_item(&out, "Paste");
    assert_eq!(sim.app.command_palette_query, "pasted_val");
    sim.app.show_command_palette = false;

    // 3. Appearance custom hex_box: partial typed text survives menu click + Paste applies color!
    crate::ui_icons::set_test_clipboard(&sim.ctx, Some("#112233"));
    sim.app.active_tab = ActiveTab::DrivesAndSettings;
    sim.app.config.appearance.make_custom();
    sim.app.config.remember_section("settings:edit_colours", true);
    for _ in 0..5 {
        sim.step(vec![]);
    }
    let hex_out = sim.step(vec![]);
    let (_, hex_rect) = find_texts(&hex_out)
        .into_iter()
        .find(|(s, _)| s.starts_with('#') && s.len() == 7)
        .expect("hex_box visible");
    sim.left_click(hex_rect.center());
    let out = sim.right_click(hex_rect.center());
    assert_all_five_items(&out, "hex_box");
    sim.click_menu_item(&out, "Select all");
    let out = sim.right_click(hex_rect.center());
    sim.click_menu_item(&out, "Paste");
    let after_hex = find_texts(&sim.step(vec![]))
        .into_iter()
        .any(|(s, _)| s.eq_ignore_ascii_case("#112233"));
    assert!(after_hex, "hex_box should show pasted #112233");

    // 4. SQL Playground multiline: Paste keeps newlines!
    crate::ui_icons::set_test_clipboard(&sim.ctx, Some("SELECT 1\r\nFROM files"));
    sim.app.active_tab = ActiveTab::SqlPlayground;
    sim.app.sql_input = "old_query".to_string();
    for _ in 0..3 {
        sim.step(vec![]);
    }
    let (_, sql_rect) = find_texts(&sim.step(vec![]))
        .into_iter()
        .find(|(s, _)| s == "old_query")
        .expect("SQL editor text visible");
    let out = sim.right_click(sql_rect.center());
    assert_all_five_items(&out, "sql editor");
    sim.click_menu_item(&out, "Select all");
    let out = sim.right_click(sql_rect.center());
    sim.click_menu_item(&out, "Paste");
    assert_eq!(sim.app.sql_input, "SELECT 1\nFROM files");

    // 5. Search bar in Seeker: right-click -> Paste updates query and marks tab dirty!
    crate::ui_icons::set_test_clipboard(&sim.ctx, Some("vacation"));
    sim.app.active_tab = ActiveTab::Explorer;
    sim.app.search_tabs[sim.app.active_search_tab].query.text.clear();
    sim.app.focus_search_once = true;
    sim.step(vec![]);
    sim.step(vec![]);
    let search_id = sim.ctx.memory(|m| m.focused()).unwrap();
    let search_rect = sim
        .ctx
        .viewport(|vp| vp.this_pass.widgets.get(search_id).unwrap().interact_rect);
    let out = sim.right_click(search_rect.center());
    assert_all_five_items(&out, "search bar");
    sim.click_menu_item(&out, "Paste");
    assert_eq!(
        sim.app.search_tabs[sim.app.active_search_tab].query.text,
        "vacation"
    );

    // 6. Guide search box: right-click -> Paste updates query!
    crate::ui_icons::set_test_clipboard(&sim.ctx, Some("rename"));
    sim.app.active_tab = ActiveTab::Guide;
    for _ in 0..3 {
        sim.step(vec![]);
    }
    let (_, guide_rect) = find_texts(&sim.step(vec![]))
        .into_iter()
        .find(|(s, _)| s.contains("Search the guide"))
        .expect("Guide search box visible");
    let out = sim.right_click(guide_rect.center());
    assert_all_five_items(&out, "guide search");
    sim.click_menu_item(&out, "Paste");
    let after_guide = find_texts(&sim.step(vec![]))
        .into_iter()
        .any(|(s, _)| s == "rename");
    assert!(after_guide, "Guide search box should show pasted 'rename'");
}
