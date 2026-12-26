//! Seeker top chrome: tabs, navigation/address/search bar, compact active filter pills, and single-line icon toolbar.

use super::*;
use crate::ui_icons::{self, Icon};

/// How many of the first names do not fit in `room`. The last one always stays.
fn hidden_crumbs(widths: &[f32], room: f32) -> usize {
    let mut used: f32 = widths.iter().sum();
    let mut hidden = 0;
    while hidden + 1 < widths.len() && used + if hidden > 0 { 20.0 } else { 0.0 } > room {
        used -= widths[hidden];
        hidden += 1;
    }
    hidden
}

#[test]
fn long_paths_keep_their_end() {
    assert_eq!(hidden_crumbs(&[50.0, 50.0, 50.0], 150.0), 0);
    assert_eq!(hidden_crumbs(&[50.0, 50.0, 50.0], 149.0), 1);
    assert_eq!(hidden_crumbs(&[50.0, 50.0, 50.0], 100.0), 2);
    assert_eq!(hidden_crumbs(&[50.0, 50.0, 900.0], 100.0), 2);
    assert_eq!(hidden_crumbs(&[900.0], 100.0), 0);
}

fn set_text_cursor(ctx: &egui::Context, id: egui::Id, from: usize, to: usize) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
        egui::text::CCursor::new(from),
        egui::text::CCursor::new(to),
    )));
    state.store(ctx, id);
}

impl HanapApp {
    /// Goes to a path typed or pasted in the address bar. A file opens its folder with the file
    /// selected. When there is no such path the bar stays open with the text and says so.
    fn submit_typed_address(&mut self, raw: String) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.search_tabs[self.active_search_tab].close_address();
            return;
        }
        if trimmed.eq_ignore_ascii_case("this pc") || trimmed.eq_ignore_ascii_case("my computer") {
            self.navigate_active_tab(TabLocation::ThisPc, true);
            return;
        }
        if trimmed.eq_ignore_ascii_case("all indexed") {
            self.navigate_active_tab(TabLocation::AllIndexed, true);
            return;
        }
        let norm = normalize_windows_path(trimmed);
        if Path::new(&norm).is_file() {
            self.reveal_in_hanap(&norm);
            return;
        }
        let exists = Path::new(&norm).exists()
            || self
                .db
                .as_ref()
                .map(|d| d.has_indexed_files_in_folder(&norm))
                .unwrap_or(false);
        if exists {
            self.navigate_active_tab(TabLocation::Folder(norm), true);
            return;
        }
        let why = format!("Path not found: {}", norm);
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.address_error = Some((raw.clone(), why.clone()));
        tab.address_input = raw;
        tab.address_editing = true;
        self.focus_address_once = true;
        self.status_line = why;
    }

    pub(super) fn ui_explorer_top_chrome(&mut self, ui: &mut egui::Ui) {
        // 1. Explorer Tabs Strip (clean, sharp, vector icons)
        let mut switch_to: Option<usize> = None;
        let mut close_idx: Option<usize> = None;
        let mut add_new_tab = false;
        let mut tab_rects: Vec<egui::Rect> = Vec::new();

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (idx, tab) in self.search_tabs.iter().enumerate() {
                let selected = idx == self.active_search_tab;
                let (fill, stroke) = if selected {
                    (theme::bg_selected(), egui::Stroke::new(1.0_f32, theme::border_active()))
                } else {
                    (theme::bg_panel(), egui::Stroke::new(1.0_f32, theme::border_hairline()))
                };
                let shown = egui::Frame::none()
                    .fill(fill)
                    .stroke(stroke)
                    .rounding(0.0)
                    .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let icon_col = if selected { theme::accent_soft() } else { theme::text_secondary() };
                            let (icon_rect, icon_resp) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::click());
                            if ui.is_rect_visible(icon_rect) {
                                ui_icons::paint(ui, tab.tab_icon(), icon_rect.center(), icon_col);
                            }
                            let lbl_col = if selected { theme::text_strong() } else { theme::text_secondary() };
                            let lbl_resp = ui.add(
                                egui::Label::new(RichText::new(tab.title()).color(lbl_col))
                                    .sense(egui::Sense::click()),
                            );
                            if icon_resp.clicked() || lbl_resp.clicked() {
                                switch_to = Some(idx);
                            }
                            if self.search_tabs.len() > 1
                                && ui_icons::mini_button(ui, Icon::Close, "Close tab (Ctrl+W)", true).clicked()
                            {
                                close_idx = Some(idx);
                            }
                        });
                    });
                tab_rects.push(shown.response.rect);
                if let Some(folder) = tab.current_folder() {
                    self.drop_spots.push(folder_spot(ui, shown.response.rect, folder));
                }
            }

            if ui_icons::mini_button(ui, Icon::Plus, "New Seeker Tab (Ctrl+T)", true).clicked() {
                add_new_tab = true;
            }
        });

        // Resting on a tab during a drag brings it to the front.
        if let Some(i) = self.rested_on_tab(&tab_rects) {
            switch_to = Some(i);
        }

        if let Some(i) = switch_to {
            self.active_search_tab = i;
            self.selected_drive_root = None;
            self.inline_rename = None;
            if self.search_tabs[i].dirty {
                self.refresh_active_tab();
            }
            self.sync_active_folder_watcher();
        }
        if let Some(i) = close_idx {
            self.close_explorer_tab(i);
        }
        if add_new_tab {
            let loc = self.search_tabs[self.active_search_tab].location.clone();
            self.open_new_explorer_tab(loc);
        }

        ui.add_space(3.0);

        // 2. Navigation Buttons + Breadcrumb Address Bar + Right Search Box + Filter Menu
        let mut do_back = false;
        let mut do_fwd = false;
        let mut do_up = false;
        let mut do_refresh = false;
        let mut nav_crumb: Option<TabLocation> = None;
        let mut new_tab_crumb: Option<TabLocation> = None;
        let mut typed_path_submit: Option<String> = None;
        let mut spots: Vec<Spot> = Vec::new();

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let tab = &self.search_tabs[self.active_search_tab];
            let can_back = !tab.back_stack.is_empty();
            let can_fwd = !tab.forward_stack.is_empty();
            let can_up = tab.location != TabLocation::ThisPc;

            // Fixed order, always in the same place: Up, Back, Forward, Refresh.
            if ui_icons::button(ui, Icon::Up, "Up one level (Alt+Up)", can_up).clicked() {
                do_up = true;
            }
            if ui_icons::button(ui, Icon::Back, "Back (Alt+Left / Backspace)", can_back).clicked() {
                do_back = true;
            }
            if ui_icons::button(ui, Icon::Forward, "Forward (Alt+Right)", can_fwd).clicked() {
                do_fwd = true;
            }
            if ui_icons::button(ui, Icon::Refresh, "Refresh (F5)", true).clicked() {
                do_refresh = true;
            }

            // The row always fits: the address and search boxes share what is left after the
            // Clear and Filter buttons.
            let total_rem = ui.available_width() - 84.0;
            let search_w = (total_rem * 0.30).clamp(90.0, 310.0);
            let addr_w = (total_rem - search_w).max(80.0);

            // Address Bar (Editable TextEdit with Autocomplete OR Clickable Breadcrumbs + Dropdowns)
            let show_hidden = self.config.show_hidden_files;
            let sys_drives_snap = self.system_drives.clone();
            // A tab that went to the back while its bar was open keeps what was typed.
            for (i, tab) in self.search_tabs.iter_mut().enumerate() {
                if i != self.active_search_tab {
                    tab.leave_address();
                }
            }
            let tab_editing = self.search_tabs[self.active_search_tab].address_editing;

            if tab_editing {
                let addr_input_now = self.search_tabs[self.active_search_tab].address_input.clone();
                if self.address_suggestions_for != addr_input_now {
                    self.address_suggestions_for = addr_input_now.clone();
                    self.address_suggestions = autocomplete_folder_paths(&addr_input_now, show_hidden);
                }

                let tab = &mut self.search_tabs[self.active_search_tab];
                let resp = {
                    let mut __r = ui.add(
                        egui::TextEdit::singleline(&mut tab.address_input)
                            .desired_width(addr_w)
                            // Tab completes the path here, it must not jump to the search box.
                            .lock_focus(true)
                            .hint_text(r"Type path (e.g. E:\Videos or This PC) — Tab to autocomplete"),
                    );
                    if ui_icons::text_menu(&__r, &mut tab.address_input) {
                        __r.mark_changed();
                    }
                    __r
                };
                // A path copied with its line break is still one path.
                if resp.changed() && tab.address_input.contains(['\r', '\n']) {
                    tab.address_input =
                        tab.address_input.trim_matches(['\r', '\n']).replace("\r\n", " ").replace(['\r', '\n'], " ");
                }
                // Keys count only while typing here (Enter and Esc have just taken the focus away).
                let typing = resp.has_focus() || resp.lost_focus();
                if self.focus_address_once {
                    resp.request_focus();
                    self.focus_address_once = false;
                }
                if std::mem::take(&mut self.select_address_once) {
                    set_text_cursor(ui.ctx(), resp.id, 0, tab.address_input.chars().count());
                }
                if typing && ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                    if let Some(first) = self.address_suggestions.first() {
                        tab.address_input = first.clone();
                        let end = tab.address_input.chars().count();
                        set_text_cursor(ui.ctx(), resp.id, end, end);
                    }
                }
                let enter = typing && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let esc = typing && ui.input(|i| i.key_pressed(egui::Key::Escape));

                let error = tab
                    .address_error
                    .as_ref()
                    .filter(|(text, _)| *text == tab.address_input)
                    .map(|(_, why)| why.clone());
                let mut over_list = false;
                if !self.address_suggestions.is_empty() || error.is_some() {
                    let area_pos = egui::pos2(resp.rect.left(), resp.rect.bottom() + 2.0);
                    let mut picked_sug: Option<String> = None;
                    let list = egui::Area::new(egui::Id::new("addr_autocomplete_popup"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(area_pos)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style())
                                .fill(theme::bg_surface())
                                .show(ui, |ui| {
                                    ui.set_min_width(addr_w.max(240.0));
                                    if let Some(why) = &error {
                                        ui.colored_label(theme::warning(), why);
                                    }
                                    for sug in &self.address_suggestions {
                                        if ui.selectable_label(false, sug).clicked() {
                                            picked_sug = Some(sug.clone());
                                        }
                                    }
                                });
                        });
                    over_list = ui
                        .input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| list.response.rect.contains(p));
                    if let Some(s) = picked_sug {
                        typed_path_submit = Some(s);
                        tab.address_editing = false;
                    }
                }

                let menu_keeps = ui_icons::text_menu_keeps_focus(ui.ctx(), resp.id);
                if enter && !menu_keeps {
                    typed_path_submit = Some(tab.address_input.clone());
                    tab.address_editing = false;
                } else if esc && !menu_keeps {
                    tab.close_address();
                } else if !menu_keeps && resp.lost_focus() && !over_list {
                    tab.leave_address();
                }
            } else {
                let loc_snapshot = self.search_tabs[self.active_search_tab].location.clone();
                let mut activate_edit = false;

                let segs = match &loc_snapshot {
                    TabLocation::Folder(p) => path_breadcrumbs(p),
                    _ => Vec::new(),
                };
                // Like Windows: when the path is too long the first folders go behind «.
                let widths: Vec<f32> = std::iter::once("This PC")
                    .chain(segs.iter().map(|(name, _)| name.as_str()))
                    .map(|name| {
                        let font = egui::TextStyle::Button.resolve(ui.style());
                        ui.painter().layout_no_wrap(name.to_string(), font, Color32::WHITE).size().x + 14.0
                    })
                    .collect();
                let hidden = hidden_crumbs(&widths, addr_w - 24.0);

                let bar_h = ui.spacing().interact_size.y + 6.0;
                let (bar, _) = ui.allocate_exact_size(Vec2::new(addr_w + 12.0, bar_h), egui::Sense::hover());
                let stroke = egui::Stroke::new(1.0_f32, theme::border_subtle());
                ui.painter().rect(bar, 0.0, theme::bg_base(), stroke);
                let inner = bar.shrink2(Vec2::new(6.0, 3.0));
                let mut bar_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                bar_ui.set_clip_rect(bar.intersect(ui.clip_rect()));
                {
                    let ui = &mut bar_ui;
                    {
                        {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if hidden > 0 {
                                ui.scope(|ui| {
                                    ui.visuals_mut().button_frame = false;
                                    ui.menu_button("«", |ui| {
                                        theme::menu_look(ui);
                                        for (name, path) in segs[..hidden - 1].iter().rev() {
                                            if ui.button(name).clicked() {
                                                nav_crumb = Some(TabLocation::Folder(path.clone()));
                                                ui.close_menu();
                                            }
                                        }
                                        if ui.button("This PC").clicked() {
                                            nav_crumb = Some(TabLocation::ThisPc);
                                            ui.close_menu();
                                        }
                                    });
                                });
                            } else if ui.add(egui::Button::new("This PC").frame(false)).clicked() {
                                nav_crumb = Some(TabLocation::ThisPc);
                            }

                            // Chevron dropdown right after This PC showing all drives
                            if hidden == 0 {
                            ui_icons::crumb_arrow(ui, |ui| {
                                for drv in &sys_drives_snap {
                                    let row = ui.button(drv.display_name());
                                    folder_menu(&row, &drv.root_path, &self.drive_cmds);
                                    if row.clicked() {
                                        nav_crumb = Some(TabLocation::Folder(drv.root_path.clone()));
                                        ui.close_menu();
                                    }
                                }
                            });
                            }

                            match &loc_snapshot {
                                TabLocation::ThisPc => {}
                                TabLocation::AllIndexed => {
                                    ui.label(
                                        RichText::new("All Indexed Files")
                                            .color(theme::accent_soft()),
                                    );
                                }
                                TabLocation::Folder(_) => {
                                    for (seg_name, seg_path) in segs.iter().skip(hidden.saturating_sub(1)).cloned() {
                                        let btn_resp = ui
                                            .add(egui::Button::new(seg_name).frame(false))
                                            .on_hover_text(&seg_path);
                                        spots.push(folder_spot(ui, btn_resp.rect, &seg_path));
                                        folder_menu(&btn_resp, &seg_path, &self.drive_cmds);
                                        if btn_resp.clicked() {
                                            nav_crumb = Some(TabLocation::Folder(seg_path.clone()));
                                        }
                                        if btn_resp.middle_clicked() {
                                            new_tab_crumb =
                                                Some(TabLocation::Folder(seg_path.clone()));
                                        }

                                        let seg_id = ui.id().with(("crumb_dd", &seg_path));
                                        ui.push_id(seg_id, |ui| {
                                            ui_icons::crumb_arrow(ui, |ui| {
                                                let subs = self
                                                    .tree_children_cache
                                                    .entry(seg_path.clone())
                                                    .or_insert_with(|| {
                                                        list_subdirectories(
                                                            Path::new(&seg_path),
                                                            show_hidden,
                                                        )
                                                    });
                                                if subs.is_empty() {
                                                    ui.label(
                                                        RichText::new("(No subfolders)")
                                                            .small()
                                                            .color(theme::text_muted()),
                                                    );
                                                } else {
                                                    egui::ScrollArea::vertical()
                                                        .max_height(320.0)
                                                        .show(ui, |ui| {
                                                            for (sub_name, sub_path) in
                                                                subs.iter().take(120)
                                                            {
                                                                let sr = ui.button(sub_name);
                                                                if sr.clicked() {
                                                                    nav_crumb = Some(
                                                                        TabLocation::Folder(
                                                                            sub_path.clone(),
                                                                        ),
                                                                    );
                                                                    ui.close_menu();
                                                                }
                                                                if sr.middle_clicked() {
                                                                    new_tab_crumb = Some(
                                                                        TabLocation::Folder(
                                                                            sub_path.clone(),
                                                                        ),
                                                                    );
                                                                    ui.close_menu();
                                                                }
                                                            }
                                                        });
                                                }
                                            });
                                        });
                                    }
                                }
                            }

                            // Clicking blank space in the breadcrumb bar activates path editing
                            let rem = ui.available_width().max(24.0);
                            let (_, edit_resp) = ui.allocate_exact_size(
                                Vec2::new(rem, 18.0),
                                egui::Sense::click(),
                            );
                            if edit_resp
                                .on_hover_text("Click to type or paste a path (Ctrl+C copies this one)")
                                .clicked()
                            {
                                activate_edit = true;
                            }
                        }
                    }
                }

                if activate_edit {
                    // The clipboard stays as it is: it often holds the path to paste here.
                    self.search_tabs[self.active_search_tab].open_address();
                    self.focus_address_once = true;
                    self.select_address_once = true;
                }
            }

            // Right Search Box + Filter Menu
            let drive_codes: Vec<(String, bool)> = self
                .config
                .drives
                .iter()
                .map(|d| (extract_drive_label(Path::new(&d.root_path)), d.is_archive))
                .collect();

            let tab = &mut self.search_tabs[self.active_search_tab];
            let hint = match &tab.location {
                TabLocation::Folder(p) if !tab.search_all_drives => {
                    let name = Path::new(p)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(p.as_str());
                    format!("Search {}...", name)
                }
                _ => "Search indexed drives... (ext:mp4 size:>100mb)".to_string(),
            };
            let s_resp = ui.add(
                egui::TextEdit::singleline(&mut tab.query.text)
                    .hint_text(hint)
                    .desired_width(search_w),
            );
            if self.focus_search_once {
                s_resp.request_focus();
                self.focus_search_once = false;
            }
            if s_resp.changed() | ui_icons::text_menu(&s_resp, &mut tab.query.text) {
                tab.dirty = true;
            }
            let has_search_text = !tab.query.text.is_empty();
            if ui_icons::mini_button(ui, Icon::Close, "Clear search", has_search_text).clicked() {
                tab.query.text.clear();
                tab.dirty = true;
            }

            ui_icons::menu_icon_id(ui, "search_filter_menu", Icon::Filter, "Search filters", false, |ui| {
                ui.set_min_width(190.0);
                if matches!(tab.location, TabLocation::Folder(_)) {
                    ui.label(RichText::new("Scope").small().color(theme::text_muted()));
                    if ui.selectable_label(!tab.search_all_drives, "Current Folder").clicked() {
                        tab.search_all_drives = false;
                        tab.dirty = true;
                    }
                    if ui.selectable_label(tab.search_all_drives, "All Indexed Drives").clicked() {
                        tab.search_all_drives = true;
                        tab.dirty = true;
                    }
                    ui.separator();
                }

                ui.label(RichText::new("Category").small().color(theme::text_muted()));
                for cat in FileCategory::ALL_FILTERS {
                    if ui
                        .selectable_label(tab.query.category == cat, cat.label())
                        .clicked()
                    {
                        tab.query.category = cat;
                        tab.dirty = true;
                    }
                }

                if !matches!(tab.location, TabLocation::ThisPc)
                    && (!matches!(tab.location, TabLocation::Folder(_)) || tab.search_all_drives)
                {
                    ui.separator();
                    ui.label(RichText::new("Drive").small().color(theme::text_muted()));
                    if ui
                        .selectable_label(tab.query.drive_filter.is_none(), "All Drives")
                        .clicked()
                    {
                        tab.query.drive_filter = None;
                        tab.dirty = true;
                    }
                    for (code, is_archive) in &drive_codes {
                        let selected = tab.query.drive_filter.as_deref() == Some(code.as_str());
                        let label = if *is_archive {
                            format!("{} (Arch)", code)
                        } else {
                            code.clone()
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            tab.query.drive_filter = Some(code.clone());
                            tab.dirty = true;
                        }
                    }
                }

                ui.separator();
                ui.label(RichText::new("Quick tokens").small().color(theme::text_muted()));
                for (label, token) in [
                    ("MP4 files (ext:mp4)", "ext:mp4"),
                    ("Videos (kind:video)", "kind:video"),
                    ("Images (kind:image)", "kind:image"),
                    ("Large >100 MB (size:>100mb)", "size:>100mb"),
                    ("Modified Today (date:today)", "date:today"),
                    ("Modified This Week (date:week)", "date:week"),
                    ("Modified This Month (date:month)", "date:month"),
                ] {
                    if ui.button(label).clicked() {
                        if !tab.query.text.is_empty() && !tab.query.text.ends_with(' ') {
                            tab.query.text.push(' ');
                        }
                        tab.query.text.push_str(token);
                        tab.dirty = true;
                        ui.memory_mut(|m| m.close_popup());
                    }
                }
            });
        });

        self.drop_spots.append(&mut spots);
        if do_back {
            self.go_back();
        }
        if do_fwd {
            self.go_forward();
        }
        if do_up {
            self.go_up();
        }
        if do_refresh {
            self.request_drives();
            self.tree_children_cache.clear();
            self.folder_sizes.invalidate();
            self.invalidate_covers();
            self.refresh_active_tab();
        }
        if let Some(loc) = nav_crumb {
            self.navigate_active_tab(loc, true);
        }
        if let Some(loc) = new_tab_crumb {
            self.open_new_explorer_tab(loc);
        }
        if let Some(raw_path) = typed_path_submit {
            self.submit_typed_address(raw_path);
        }

        // 3. Compact Active Filter Pills (only shown when actively filtering or searching in a folder)
        {
            let tab = &mut self.search_tabs[self.active_search_tab];
            let has_cat = tab.query.category != FileCategory::All;
            let has_drv = tab.query.drive_filter.is_some();
            let in_folder_searching = tab.is_searching() && matches!(tab.location, TabLocation::Folder(_));
            if has_cat || has_drv || in_folder_searching {
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if in_folder_searching {
                        let scope_label = if tab.search_all_drives {
                            "Scope: All Indexed Drives"
                        } else {
                            "Scope: Current Folder"
                        };
                        if ui
                            .selectable_label(tab.search_all_drives, scope_label)
                            .on_hover_text("Click to toggle between current folder and all indexed drives")
                            .clicked()
                        {
                            tab.search_all_drives = !tab.search_all_drives;
                            tab.dirty = true;
                        }
                    }
                    if has_cat {
                        let pill = format!("{} ×", tab.query.category.label());
                        if ui
                            .selectable_label(true, pill)
                            .on_hover_text("Clear category filter")
                            .clicked()
                        {
                            tab.query.category = FileCategory::All;
                            tab.dirty = true;
                        }
                    }
                    if let Some(ref drv) = tab.query.drive_filter.clone() {
                        let pill = format!("Drive {} ×", drv);
                        if ui
                            .selectable_label(true, pill)
                            .on_hover_text("Clear drive filter")
                            .clicked()
                        {
                            tab.query.drive_filter = None;
                            tab.dirty = true;
                        }
                    }
                });
            }
        }

        ui.add_space(3.0);

        // 4. Sleek Single-Line Icon Command & View Toolbar
        let mut config_changed = false;
        let mut pending_actions: Vec<ItemAction> = Vec::new();
        let mut create_folder_clicked = false;

        let in_folder = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string());
        let selected_list = self.selected_paths_ordered();
        let primary_rec = self.search_tabs[self.active_search_tab]
            .primary_selected
            .as_ref()
            .and_then(|p| {
                self.search_tabs[self.active_search_tab]
                    .results
                    .iter()
                    .find(|r| &r.path == p)
                    .cloned()
            });
        let has_selection = !selected_list.is_empty();
        let can_paste = in_folder.is_some() && self.clipboard_holds_files();

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            // Core file actions (fixed positions; disabled buttons dim, never move or disappear)
            if ui_icons::button(ui, Icon::NewFolder, "Create new folder (Ctrl+Shift+N)", in_folder.is_some()).clicked() {
                create_folder_clicked = true;
            }
            if ui_icons::button(ui, Icon::Cut, "Cut (Ctrl+X)", has_selection).clicked() {
                pending_actions.push(ItemAction::CutFiles(selected_list.clone()));
            }
            if ui_icons::button(ui, Icon::Copy, "Copy (Ctrl+C)", has_selection).clicked() {
                pending_actions.push(ItemAction::CopyFiles(selected_list.clone()));
            }
            if ui_icons::button(ui, Icon::Paste, "Paste (Ctrl+V)", can_paste).clicked() {
                if let Some(ref dir) = in_folder {
                    pending_actions.push(ItemAction::PasteInto(dir.clone()));
                }
            }
            if ui_icons::button(ui, Icon::Rename, "Rename (F2)", primary_rec.is_some()).clicked() {
                if let Some(rec) = primary_rec.clone() {
                    pending_actions.push(ItemAction::BeginRename(rec));
                }
            }
            if ui_icons::button(ui, Icon::Delete, "Move to Recycle Bin (Del)", has_selection).clicked() {
                pending_actions.push(ItemAction::Trash(selected_list.clone()));
            }

            let prop_target = primary_rec
                .as_ref()
                .map(|r| r.path.clone())
                .or_else(|| self.selected_drive_root.clone())
                .or_else(|| in_folder.clone());
            if ui_icons::button(ui, Icon::Info, "Windows Properties (Alt+Enter)", prop_target.is_some()).clicked() {
                if let Some(p) = prop_target {
                    pending_actions.push(ItemAction::OpenProperties(p));
                }
            }

            ui.add_space(6.0);

            // Sort & Group consolidated icon menu
            let sort_tip = {
                let tab = &self.search_tabs[self.active_search_tab];
                if self.config.group_by == GroupBy::None {
                    format!(
                        "Sort & Group ({} {})",
                        tab.query.sort_field.label(),
                        tab.query.sort_order.arrow()
                    )
                } else {
                    format!(
                        "Sort & Group ({} {}, Group: {})",
                        tab.query.sort_field.label(),
                        tab.query.sort_order.arrow(),
                        self.config.group_by.label()
                    )
                }
            };
            ui_icons::menu_icon_id(ui, "toolbar_sort_group", Icon::Sort, &sort_tip, false, |ui| {
                ui.set_min_width(175.0);
                let tab = &mut self.search_tabs[self.active_search_tab];
                ui.label(RichText::new("Sort by").small().color(theme::text_muted()));
                for sf in ColumnId::ALL {
                    if ui
                        .selectable_value(&mut tab.query.sort_field, sf, sf.label())
                        .changed()
                    {
                        tab.dirty = true;
                    }
                }
                ui.separator();
                ui.label(RichText::new("Order").small().color(theme::text_muted()));
                if ui
                    .selectable_label(tab.query.sort_order == SortOrder::Asc, "Ascending ↑")
                    .clicked()
                {
                    tab.query.sort_order = SortOrder::Asc;
                    tab.dirty = true;
                }
                if ui
                    .selectable_label(tab.query.sort_order == SortOrder::Desc, "Descending ↓")
                    .clicked()
                {
                    tab.query.sort_order = SortOrder::Desc;
                    tab.dirty = true;
                }
                if ui
                    .checkbox(&mut self.config.folders_on_top, "Folders on top")
                    .on_hover_text("Keep folders above files whatever the sort or group")
                    .changed()
                {
                    config_changed = true;
                }
                if ui
                    .checkbox(&mut self.config.gather_folders, "Folders in one entry")
                    .on_hover_text("Put the subfolders behind one Folders row above the files. Nothing changes on the disk")
                    .changed()
                {
                    config_changed = true;
                }
                ui.separator();
                ui.label(RichText::new("Group by").small().color(theme::text_muted()));
                let prev_group = self.config.group_by;
                for gb in GroupBy::ALL {
                    ui.selectable_value(&mut self.config.group_by, gb, gb.label());
                }
                if self.config.group_by != prev_group {
                    config_changed = true;
                }
            });

            // View, Zoom, Columns, Hidden/Ext/Checkboxes consolidated icon menu
            let view_tip = format!("View & Display ({})", self.config.view_mode.label());
            let mut autofit_all_toolbar = false;
            ui_icons::menu_icon_id(ui, "toolbar_view_menu", Icon::View, &view_tip, false, |ui| {
                ui.set_min_width(210.0);
                ui.label(RichText::new("Layout").small().color(theme::text_muted()));
                let prev_view = self.config.view_mode;
                for vm in ViewMode::ALL {
                    ui.selectable_value(&mut self.config.view_mode, vm, vm.label());
                }
                if self.config.view_mode != prev_view {
                    config_changed = true;
                }

                if self.config.view_mode.is_icon_grid() {
                    ui.separator();
                    ui.label(RichText::new("Thumbnail zoom").small().color(theme::text_muted()));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.config.thumb_scale, 0.55..=2.2)
                                .show_value(false),
                        )
                        .changed()
                    {
                        config_changed = true;
                    }
                }

                if self.config.view_mode == ViewMode::Details {
                    ui.separator();
                    ui.menu_button("Columns", |ui| {
                        theme::menu_look(ui);
                        for col in &mut self.config.column_specs {
                            if col.id == ColumnId::Name {
                                continue;
                            }
                            if ui.checkbox(&mut col.visible, col.id.label()).changed() {
                                config_changed = true;
                            }
                        }
                        ui.separator();
                        if ui.button("Size All Columns to Fit").clicked() {
                            autofit_all_toolbar = true;
                            ui.close_menu();
                        }
                        if ui.button("More… (Choose Details)").clicked() {
                            self.show_choose_details = true;
                            ui.close_menu();
                        }
                        if ui.button("Reset Columns").clicked() {
                            self.config.column_specs = default_column_specs();
                            config_changed = true;
                            ui.close_menu();
                        }
                    });
                }

                ui.separator();
                ui.label(RichText::new("Show").small().color(theme::text_muted()));
                if ui
                    .checkbox(&mut self.config.show_hidden_files, "Hidden & system files")
                    .changed()
                {
                    config_changed = true;
                    self.tree_children_cache.clear();
                    self.search_tabs[self.active_search_tab].dirty = true;
                }
                if ui
                    .checkbox(&mut self.config.show_file_extensions, "File name extensions")
                    .changed()
                {
                    config_changed = true;
                }
                if ui
                    .checkbox(&mut self.config.show_item_checkboxes, "Item check boxes")
                    .changed()
                {
                    config_changed = true;
                }
                if ui
                    .checkbox(&mut self.config.single_click_open, "Open with one click")
                    .on_hover_text("On: one click opens files, folders and drives; Ctrl+click or Shift+click selects. Off: click selects, double-click opens.")
                    .changed()
                {
                    config_changed = true;
                }
            });
            if autofit_all_toolbar {
                let results = &self.search_tabs[self.active_search_tab].results;
                for col in &mut self.config.column_specs {
                    if col.visible {
                        col.width = autofit_column_width(ui, col.id, results);
                    }
                }
                config_changed = true;
            }

            // Per-folder own-view toggle
            let folder_now = self.search_tabs[self.active_search_tab]
                .current_folder()
                .map(|s| s.to_string());
            self.ui_own_view_button(ui, folder_now.as_deref());

            // Selection & quick actions overflow menu (keeps Select All / None / Invert 1 click away)
            ui_icons::menu_icon_id(ui, "toolbar_more_menu", Icon::More, "Selection & more", true, |ui| {
                ui.set_min_width(175.0);
                if ui.button("Select all  (Ctrl+A)").clicked() {
                    self.select_all_active();
                    ui.memory_mut(|m| m.close_popup());
                }
                if ui
                    .add_enabled(has_selection, egui::Button::new("Select none  (Esc)"))
                    .clicked()
                {
                    self.select_none_active();
                    ui.memory_mut(|m| m.close_popup());
                }
                if ui.button("Invert selection  (Ctrl+I)").clicked() {
                    self.invert_selection_active();
                    ui.memory_mut(|m| m.close_popup());
                }
                ui.separator();
                if ui.button("Quick Look  (Space)").clicked() {
                    self.show_quick_look = !self.show_quick_look;
                    ui.memory_mut(|m| m.close_popup());
                }
                if ui.button("Command Palette  (Ctrl+K)").clicked() {
                    self.open_command_palette();
                    ui.memory_mut(|m| m.close_popup());
                }
            });

            // Right-aligned right-panel section toggles (Nav + Preview)
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui_icons::toggle_button(
                    ui,
                    Icon::PreviewPane,
                    "Preview pane (Alt+P)",
                    true,
                    self.config.show_preview_pane,
                )
                .clicked()
                {
                    self.config.show_preview_pane = !self.config.show_preview_pane;
                    config_changed = true;
                }
                if ui_icons::toggle_button(
                    ui,
                    Icon::NavPane,
                    "Navigation pane (Quick Access & This PC)",
                    true,
                    self.config.show_nav_pane,
                )
                .clicked()
                {
                    self.config.show_nav_pane = !self.config.show_nav_pane;
                    config_changed = true;
                }
            });
        });

        if config_changed {
            let _ = self.config.save();
        }
        if create_folder_clicked {
            self.create_folder_in_active_dir();
        }
        if !pending_actions.is_empty() {
            self.handle_item_actions(ui.ctx(), pending_actions);
        }
    }
}
