//! [Claude] 1.0.7: Seeker top bar: address bar, search box and buttons. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_explorer_top_chrome(&mut self, ui: &mut egui::Ui) {
        // 1. Explorer Tabs Strip
        let mut switch_to: Option<usize> = None;
        let mut close_idx: Option<usize> = None;
        let mut add_new_tab = false;

        ui.horizontal(|ui| {
            for (idx, tab) in self.search_tabs.iter().enumerate() {
                let selected = idx == self.active_search_tab;
                let (fill, stroke) = if selected {
                    (theme::BG_SELECTED, egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE))
                } else {
                    (theme::BG_SURFACE, egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                };
                egui::Frame::none()
                    .fill(fill)
                    .stroke(stroke)
                    .rounding(0.0)
                    .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if ui.selectable_label(selected, tab.title()).clicked() {
                                switch_to = Some(idx);
                            }
                            if self.search_tabs.len() > 1 {
                                if ui
                                    .small_button("×")
                                    .on_hover_text("Close tab (Ctrl+W)")
                                    .clicked()
                                {
                                    close_idx = Some(idx);
                                }
                            }
                        });
                    });
            }

            if ui
                .small_button("➕")
                .on_hover_text("New Seeker Tab (Ctrl+T)")
                .clicked()
            {
                add_new_tab = true;
            }
        });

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

        ui.add_space(4.0);

        // 2. Navigation Buttons + Breadcrumb Address Bar + Right Search Box
        let mut do_back = false;
        let mut do_fwd = false;
        let mut do_up = false;
        let mut do_refresh = false;
        let mut nav_crumb: Option<TabLocation> = None;
        let mut new_tab_crumb: Option<TabLocation> = None;
        let mut typed_path_submit: Option<String> = None;
        let is_dragging = self.dragging_paths.is_some();
        let mut drop_target: Option<String> = None;

        ui.horizontal(|ui| {
            let tab = &self.search_tabs[self.active_search_tab];
            let can_back = !tab.back_stack.is_empty();
            let can_fwd = !tab.forward_stack.is_empty();
            let can_up = tab.location != TabLocation::ThisPc;

            // Fixed order, always in the same place: Up, Back, Forward, Refresh.
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Up, "Up one level (Alt+Up)", can_up).clicked() {
                do_up = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Back, "Back (Alt+Left / Backspace)", can_back).clicked() {
                do_back = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Forward, "Forward (Alt+Right)", can_fwd).clicked() {
                do_fwd = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, "Refresh (F5)", true).clicked() {
                do_refresh = true;
            }

            let total_rem = ui.available_width().max(260.0);
            let search_w = (total_rem * 0.34).clamp(170.0, 340.0);
            let addr_w = (total_rem - search_w - 60.0).max(160.0);

            // Address Bar (Editable TextEdit with Autocomplete OR Clickable Breadcrumbs + ▸ Dropdowns)
            let show_hidden = self.config.show_hidden_files;
            let sys_drives_snap = self.system_drives.clone();
            let tab_editing = self.search_tabs[self.active_search_tab].address_editing;

            if tab_editing {
                let addr_input_now = self.search_tabs[self.active_search_tab].address_input.clone();
                if self.address_suggestions_for != addr_input_now {
                    self.address_suggestions_for = addr_input_now.clone();
                    self.address_suggestions = autocomplete_folder_paths(&addr_input_now, show_hidden);
                }

                let tab = &mut self.search_tabs[self.active_search_tab];
                let resp = { let mut __r = ui.add(egui::TextEdit::singleline(&mut tab.address_input)
                        .desired_width(addr_w)
                        .hint_text(r"Type path (e.g. E:\Videos or This PC) — Tab to autocomplete"),
                ); if crate::ui_icons::text_menu(&__r, &mut tab.address_input) { __r.mark_changed(); } __r };
                if self.focus_address_once {
                    resp.request_focus();
                    self.focus_address_once = false;
                }
                if std::mem::take(&mut self.select_address_once) {
                    let mut state = egui::TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
                    let end = egui::text::CCursor::new(tab.address_input.chars().count());
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        end,
                    )));
                    state.store(ui.ctx(), resp.id);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                    if let Some(first) = self.address_suggestions.first() {
                        tab.address_input = first.clone();
                        resp.request_focus();
                    }
                }
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));

                if !self.address_suggestions.is_empty() {
                    let area_pos = egui::pos2(resp.rect.left(), resp.rect.bottom() + 2.0);
                    let mut picked_sug: Option<String> = None;
                    egui::Area::new(egui::Id::new("addr_autocomplete_popup"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(area_pos)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style())
                                .fill(theme::BG_SURFACE)
                                .show(ui, |ui| {
                                    ui.set_min_width(addr_w.max(240.0));
                                    for sug in &self.address_suggestions {
                                        if ui.selectable_label(false, sug).clicked() {
                                            picked_sug = Some(sug.clone());
                                        }
                                    }
                                });
                        });
                    if let Some(s) = picked_sug {
                        typed_path_submit = Some(s);
                        tab.address_editing = false;
                    }
                }

                if enter {
                    typed_path_submit = Some(tab.address_input.clone());
                    tab.address_editing = false;
                } else if esc || (resp.lost_focus() && !ui.ctx().is_pointer_over_area()) {
                    tab.address_editing = false;
                }
            } else {
                let loc_snapshot = self.search_tabs[self.active_search_tab].location.clone();
                let mut activate_edit = false;

                egui::Frame::none()
                    .fill(theme::BG_BASE)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .rounding(0.0)
                    .inner_margin(egui::Margin::symmetric(6.0, 3.0))
                    .show(ui, |ui| {
                        ui.set_min_width(addr_w);
                        ui.set_max_width(addr_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if ui
                                .add(egui::Button::new("🖥 This PC").frame(false))
                                .clicked()
                            {
                                nav_crumb = Some(TabLocation::ThisPc);
                            }

                            // Chevron dropdown right after This PC showing all drives
                            crate::ui_icons::crumb_arrow(ui, |ui| {
                                for drv in &sys_drives_snap {
                                    if ui
                                        .button(format!("{} {}", drv.kind.icon(), drv.display_name()))
                                        .clicked()
                                    {
                                        nav_crumb = Some(TabLocation::Folder(drv.root_path.clone()));
                                        ui.close_menu();
                                    }
                                }
                            });

                            match &loc_snapshot {
                                TabLocation::ThisPc => {}
                                TabLocation::AllIndexed => {
                                    ui.label(
                                        RichText::new("All Indexed Files")
                                            .color(theme::ACCENT_SOFT),
                                    );
                                }
                                TabLocation::Folder(p) => {
                                    for (seg_name, seg_path) in path_breadcrumbs(p) {
                                        let btn_resp = ui
                                            .add(egui::Button::new(seg_name).frame(false))
                                            .on_hover_text(&seg_path);
                                        if is_dragging && btn_resp.hovered() {
                                            drop_target = Some(seg_path.clone());
                                            ui.painter().rect_stroke(
                                                btn_resp.rect,
                                                0.0,
                                                egui::Stroke::new(1.0_f32, theme::ACCENT),
                                            );
                                        }
                                        if btn_resp.clicked() {
                                            nav_crumb = Some(TabLocation::Folder(seg_path.clone()));
                                        }
                                        if btn_resp.middle_clicked() {
                                            new_tab_crumb =
                                                Some(TabLocation::Folder(seg_path.clone()));
                                        }

                                        let seg_id = ui.id().with(("crumb_dd", &seg_path));
                                        ui.push_id(seg_id, |ui| {
                                            crate::ui_icons::crumb_arrow(ui, |ui| {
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
                                                            .color(theme::TEXT_MUTED),
                                                    );
                                                } else {
                                                    egui::ScrollArea::vertical()
                                                        .max_height(320.0)
                                                        .show(ui, |ui| {
                                                            for (sub_name, sub_path) in
                                                                subs.iter().take(120)
                                                            {
                                                                let sr = ui.button(format!(
                                                                    "📁 {}",
                                                                    sub_name
                                                                ));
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
                                .on_hover_text("Click to copy the path (and type a new one)")
                                .clicked()
                            {
                                activate_edit = true;
                            }
                        });
                    });

                if activate_edit {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    tab.address_input = match &tab.location {
                        TabLocation::ThisPc => "This PC".to_string(),
                        TabLocation::AllIndexed => "All Indexed".to_string(),
                        TabLocation::Folder(p) => p.clone(),
                    };
                    tab.address_editing = true;
                    self.focus_address_once = true;
                    self.select_address_once = true;
                    if let TabLocation::Folder(p) = &tab.location {
                        ui.ctx().copy_text(p.clone());
                        self.status_line = "Address copied.".to_string();
                    }
                }
            }

            // Right Search Box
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
            if s_resp.changed() | crate::ui_icons::text_menu(&s_resp, &mut tab.query.text) {
                tab.dirty = true;
            }
            if !tab.query.text.is_empty() && ui.small_button("×").on_hover_text("Clear search").clicked()
            {
                tab.query.text.clear();
                tab.dirty = true;
            }
        });

        if let Some(dt) = drop_target {
            self.drop_target_folder = Some(dt);
        }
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
            self.system_drives = list_system_drives();
            self.tree_children_cache.clear();
            self.folder_sizes.invalidate();
            self.refresh_active_tab();
        }
        if let Some(loc) = nav_crumb {
            self.navigate_active_tab(loc, true);
        }
        if let Some(loc) = new_tab_crumb {
            self.open_new_explorer_tab(loc);
        }
        if let Some(raw_path) = typed_path_submit {
            let trimmed = raw_path.trim();
            if trimmed.eq_ignore_ascii_case("this pc") || trimmed.eq_ignore_ascii_case("my computer")
            {
                self.navigate_active_tab(TabLocation::ThisPc, true);
            } else if trimmed.eq_ignore_ascii_case("all indexed") {
                self.navigate_active_tab(TabLocation::AllIndexed, true);
            } else if !trimmed.is_empty() {
                let norm = normalize_windows_path(trimmed);
                let exists_disk = Path::new(&norm).exists();
                let exists_index = self
                    .db
                    .as_ref()
                    .map(|d| d.has_indexed_files_in_folder(&norm))
                    .unwrap_or(false);
                if exists_disk || exists_index {
                    self.navigate_active_tab(TabLocation::Folder(norm), true);
                } else {
                    self.status_line = format!("Path not found: {}", norm);
                }
            }
        }

        // 3. Search Filter Strip (visible when searching or in AllIndexed)
        if self.search_tabs[self.active_search_tab].is_searching() {
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                let drive_codes: Vec<(String, bool)> = self
                    .config
                    .drives
                    .iter()
                    .map(|d| (extract_drive_label(Path::new(&d.root_path)), d.is_archive))
                    .collect();

                let tab = &mut self.search_tabs[self.active_search_tab];

                if matches!(tab.location, TabLocation::Folder(_)) {
                    if ui
                        .selectable_label(!tab.search_all_drives, "📁 Current Folder")
                        .clicked()
                    {
                        tab.search_all_drives = false;
                        tab.dirty = true;
                    }
                    if ui
                        .selectable_label(tab.search_all_drives, "🖥 All Indexed Drives")
                        .clicked()
                    {
                        tab.search_all_drives = true;
                        tab.dirty = true;
                    }
                    ui.separator();
                }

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
                    if ui
                        .selectable_label(tab.query.drive_filter.is_none(), "All Drives")
                        .clicked()
                    {
                        tab.query.drive_filter = None;
                        tab.dirty = true;
                    }
                    for (code, is_archive) in drive_codes {
                        let selected = tab.query.drive_filter.as_deref() == Some(code.as_str());
                        let label = if is_archive {
                            format!("{} (Arch)", code)
                        } else {
                            code.clone()
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            tab.query.drive_filter = Some(code);
                            tab.dirty = true;
                        }
                    }
                }

                crate::ui_icons::menu_icon(ui, crate::ui_icons::Icon::Filter, "Filters", true, |ui| {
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
                            ui.close_menu();
                        }
                    }
                });
            });
        }

        ui.add_space(3.0);

        // 4. Explorer Command & View Toolbar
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
        let can_paste = in_folder.is_some()
            && !get_clipboard_files().is_empty();

        ui.horizontal_wrapped(|ui| {
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::NewFolder, "Create new folder (Ctrl+Shift+N)", in_folder.is_some()).clicked()
            {
                create_folder_clicked = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Cut, "Cut (Ctrl+X)", has_selection).clicked()
            {
                pending_actions.push(ItemAction::CutFiles(selected_list.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Copy, "Copy (Ctrl+C)", has_selection).clicked()
            {
                pending_actions.push(ItemAction::CopyFiles(selected_list.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Paste, "Paste (Ctrl+V)", can_paste).clicked()
            {
                if let Some(ref dir) = in_folder {
                    pending_actions.push(ItemAction::PasteInto(dir.clone()));
                }
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Rename, "Rename (F2)", primary_rec.is_some()).clicked()
            {
                if let Some(rec) = primary_rec.clone() {
                    pending_actions.push(ItemAction::BeginRename(rec));
                }
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Delete, "Move to Recycle Bin (Del)", has_selection).clicked()
            {
                pending_actions.push(ItemAction::Trash(selected_list.clone()));
            }

            let prop_target = primary_rec
                .as_ref()
                .map(|r| r.path.clone())
                .or_else(|| self.selected_drive_root.clone())
                .or_else(|| in_folder.clone());
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Info, "Windows Properties (Alt+Enter)", prop_target.is_some()).clicked()
            {
                if let Some(p) = prop_target {
                    pending_actions.push(ItemAction::OpenProperties(p));
                }
            }

            ui.separator();
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::SelectAll, "Select all (Ctrl+A)", true).clicked() {
                self.select_all_active();
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::SelectNone, "Select none (Esc)", has_selection).clicked() {
                self.select_none_active();
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::InvertSelection, "Invert selection (Ctrl+I)", true).clicked() {
                self.invert_selection_active();
            }
            ui.separator();

            let prev_view = self.config.view_mode;
            egui::ComboBox::from_label("View")
                .selected_text(self.config.view_mode.label())
                .show_ui(ui, |ui| {
                    for vm in ViewMode::ALL {
                        ui.selectable_value(&mut self.config.view_mode, vm, vm.label());
                    }
                });
            if self.config.view_mode != prev_view {
                config_changed = true;
            }

            if self.config.view_mode.is_icon_grid() {
                let resp = ui.add(
                    egui::Slider::new(&mut self.config.thumb_scale, 0.55..=2.2)
                        .show_value(false)
                        .text("Zoom"),
                );
                if resp.changed() {
                    config_changed = true;
                }
            }

            let mut autofit_all_toolbar = false;
            if self.config.view_mode == ViewMode::Details {
                crate::ui_icons::menu_icon(ui, crate::ui_icons::Icon::Columns, "Columns", false, |ui| {
                    for col in &mut self.config.column_specs {
                        if col.id == ColumnId::Name {
                            continue;
                        }
                        if ui.checkbox(&mut col.visible, col.id.label()).changed() {
                            config_changed = true;
                        }
                    }
                    ui.separator();
                    if ui.button("↔ Size All Columns to Fit").clicked() {
                        autofit_all_toolbar = true;
                        ui.memory_mut(|m| m.close_popup());
                    }
                    if ui.button("⚙ More… (Choose Details)").clicked() {
                        self.show_choose_details = true;
                        ui.memory_mut(|m| m.close_popup());
                    }
                    if ui.button("↺ Reset Columns").clicked() {
                        self.config.column_specs = default_column_specs();
                        config_changed = true;
                        ui.memory_mut(|m| m.close_popup());
                    }
                });
            }
            if autofit_all_toolbar {
                let results = &self.search_tabs[self.active_search_tab].results;
                for col in &mut self.config.column_specs {
                    if col.visible {
                        col.width = autofit_column_width(ui, col.id, results);
                    }
                }
                config_changed = true;
            }

            let prev_group = self.config.group_by;
            egui::ComboBox::from_label("Group")
                .selected_text(self.config.group_by.label())
                .show_ui(ui, |ui| {
                    for gb in GroupBy::ALL {
                        ui.selectable_value(&mut self.config.group_by, gb, gb.label());
                    }
                });
            if self.config.group_by != prev_group {
                config_changed = true;
            }

            let tab = &mut self.search_tabs[self.active_search_tab];
            let prev_sort = tab.query.sort_field;
            egui::ComboBox::from_label("Sort")
                .selected_text(tab.query.sort_field.label())
                .show_ui(ui, |ui| {
                    for sf in ColumnId::ALL {
                        ui.selectable_value(&mut tab.query.sort_field, sf, sf.label());
                    }
                });
            if tab.query.sort_field != prev_sort {
                tab.dirty = true;
            }
            if ui.button(tab.query.sort_order.arrow()).clicked() {
                tab.query.sort_order = tab.query.sort_order.toggle();
                tab.dirty = true;
            }
            let folder_now = tab.current_folder().map(|s| s.to_string());
            self.ui_own_view_button(ui, folder_now.as_deref());

            ui.separator();

            if ui
                .checkbox(&mut self.config.show_hidden_files, "Hidden")
                .on_hover_text("Show hidden & system files")
                .changed()
            {
                config_changed = true;
                self.tree_children_cache.clear();
                self.search_tabs[self.active_search_tab].dirty = true;
            }
            if ui
                .checkbox(&mut self.config.show_file_extensions, "Ext")
                .on_hover_text("Show file name extensions")
                .changed()
            {
                config_changed = true;
            }
            if ui
                .checkbox(&mut self.config.show_item_checkboxes, "Check")
                .on_hover_text("Item check boxes")
                .changed()
            {
                config_changed = true;
            }

            if ui
                .selectable_label(self.config.show_nav_pane, "◧ Nav")
                .on_hover_text("Toggle Navigation Pane")
                .clicked()
            {
                self.config.show_nav_pane = !self.config.show_nav_pane;
                config_changed = true;
            }
            if ui
                .selectable_label(self.config.show_preview_pane, "◫ Preview")
                .on_hover_text("Toggle Preview Pane (Alt+P)")
                .clicked()
            {
                self.config.show_preview_pane = !self.config.show_preview_pane;
                config_changed = true;
            }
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
