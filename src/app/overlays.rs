//! Floating overlays: Quick Look (Space) and Command Palette (Ctrl+K).

use super::*;
use crate::ui_icons::{self, Icon};

enum PaletteAction {
    Navigate(TabLocation),
    SwitchAppTab(ActiveTab),
    SetViewMode(ViewMode),
    ToggleHidden,
    ToggleExtensions,
    ToggleCheckboxes,
    ToggleNavPane,
    TogglePreviewPane,
    ToggleQuickLook,
    NewExplorerTab,
    RunStarterSql(usize),
}

struct PaletteEntry {
    group: &'static str,
    title: String,
    subtitle: String,
    action: PaletteAction,
}

impl HanapApp {
    pub(super) fn open_command_palette(&mut self) {
        self.show_command_palette = true;
        self.command_palette_query.clear();
        self.command_palette_focus = true;
        self.command_palette_selected = 0;
    }

    pub(super) fn ui_quick_look_overlay(&mut self, ctx: &Context) {
        let Some(rec) = self
            .search_tabs
            .get(self.active_search_tab)
            .and_then(|tab| {
                tab.primary_selected
                    .as_ref()
                    .and_then(|p| tab.results.iter().find(|r| &r.path == p))
                    .cloned()
            })
        else {
            self.show_quick_look = false;
            return;
        };

        // Space or Escape closes Quick Look.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Space)) {
            self.show_quick_look = false;
            return;
        }

        // Up/Down arrows step through the folder while Quick Look stays open.
        let step_next = ctx.input(|i| i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::ArrowRight));
        let step_prev = ctx.input(|i| i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowLeft));
        if step_next || step_prev {
            let tab = &self.search_tabs[self.active_search_tab];
            if let Some(pos) = tab.results.iter().position(|r| r.path == rec.path) {
                let target = if step_next {
                    (pos + 1).min(tab.results.len().saturating_sub(1))
                } else {
                    pos.saturating_sub(1)
                };
                if target != pos {
                    let next_rec = tab.results[target].clone();
                    self.handle_item_actions(
                        ctx,
                        vec![ItemAction::Select {
                            idx: target,
                            rec: next_rec,
                            ctrl: false,
                            shift: false,
                        }],
                    );
                    self.search_tabs[self.active_search_tab].scroll_to_selected = true;
                }
            }
        }

        let screen = ctx.screen_rect();
        // Dim background scrim; clicking outside closes Quick Look.
        egui::Area::new(egui::Id::new("quick_look_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(150));
                if resp.clicked() {
                    self.show_quick_look = false;
                }
            });

        let mut close_now = false;
        let mut open_now = false;
        let max_w = (screen.width() * 0.78).clamp(420.0, 860.0);
        let max_h = (screen.height() * 0.78).clamp(320.0, 620.0);

        egui::Window::new("Quick Look")
            .id(egui::Id::new("quick_look_window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(max_w, max_h))
            .frame(
                egui::Frame::none()
                    .fill(theme::bg_panel())
                    .stroke(egui::Stroke::new(1.0_f32, theme::border_active()))
                    .rounding(0.0)
                    .inner_margin(egui::Margin::same(12.0)),
            )
            .show(ctx, |ui| {
                // Header row
                ui.horizontal(|ui| {
                    ui.label(
                        theme::semibold(truncate_str(&rec.name, 64), 16.0).color(theme::text_strong()),
                    );
                    ui.add_space(6.0);
                    let meta = if rec.is_dir {
                        "Folder".to_string()
                    } else if rec.category == "video" {
                        let dur = format_duration(rec.duration_sec);
                        let res = format_resolution(rec.width, rec.height);
                        format!(
                            "{}  {}  {}",
                            format_bytes(rec.size_bytes),
                            res,
                            dur
                        )
                    } else {
                        format!("{}  ·  {}", friendly_type_label(&rec), format_bytes(rec.size_bytes))
                    };
                    ui.label(RichText::new(meta).small().color(theme::text_secondary()));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui_icons::button(ui, Icon::Close, "Close Quick Look (Space / Esc)", true).clicked() {
                            close_now = true;
                        }
                        if ui_icons::button(ui, Icon::Open, "Open (Enter)", true).clicked() {
                            open_now = true;
                        }
                    });
                });

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(6.0);

                // Body content
                let body_avail = ui.available_size();
                let preview_path = if rec.category == "video" {
                    rec.thumb_path.clone()
                } else if rec.category == "image" || crate::thumbs::is_model(&rec.ext) {
                    Some(rec.path.clone())
                } else {
                    None
                };

                if let Some(p) = preview_path {
                    ui.vertical_centered(|ui| {
                        if let Some(tex) = self.get_or_load_thumb(&p, 1280) {
                            let sz = fit_aspect(
                                tex.size_vec2(),
                                Vec2::new((body_avail.x - 16.0).max(200.0), (body_avail.y - 28.0).max(180.0)),
                            );
                            ui.image(egui::load::SizedTexture::new(tex.id(), sz));
                        } else if self.pending_thumbs.contains(&p) {
                            ui.add_space(40.0);
                            ui.spinner();
                            ui.label("Loading preview...");
                        } else {
                            ui.add_space(40.0);
                            ui.label(RichText::new("Could not load preview image.").color(theme::text_muted()));
                        }
                    });
                } else if !rec.is_dir && is_text_previewable(&rec.ext) {
                    let cached = match &self.text_preview_cache {
                        Some((p, text, trunc)) if p.eq_ignore_ascii_case(&rec.path) => {
                            Some((text.clone(), *trunc))
                        }
                        _ => {
                            let loaded = read_text_preview(Path::new(&rec.path), 64 * 1024);
                            if let Some((ref t, trunc)) = loaded {
                                self.text_preview_cache = Some((rec.path.clone(), t.clone(), trunc));
                            }
                            loaded
                        }
                    };
                    if let Some((text, truncated)) = cached {
                        egui::Frame::none()
                            .fill(theme::bg_base())
                            .stroke(egui::Stroke::new(1.0_f32, theme::border_subtle()))
                            .inner_margin(egui::Margin::same(10.0))
                            .rounding(0.0)
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .id_salt(("quick_look_text", &rec.path))
                                    .max_height((body_avail.y - 44.0).max(160.0))
                                    .show(ui, |ui| {
                                        let lbl = ui.add(
                                            egui::Label::new(
                                                RichText::new(&text)
                                                    .monospace()
                                                    .size(12.5)
                                                    .color(theme::text_primary()),
                                            )
                                            .wrap(),
                                        );
                                        ui_icons::copy_menu(&lbl, &[("shown text", &text)]);
                                    });
                            });
                        if truncated {
                            ui.label(
                                RichText::new("(preview truncated at 64 KB)")
                                    .small()
                                    .color(theme::text_muted()),
                            );
                        }
                    }
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(48.0);
                        ui.label(
                            theme::semibold(friendly_type_label(&rec), 18.0)
                                .color(theme::accent_soft()),
                        );
                        ui.add_space(8.0);
                        let path_lbl = ui.label(
                            RichText::new(&rec.path)
                                .small()
                                .color(theme::text_secondary()),
                        );
                        ui_icons::copy_menu(&path_lbl, &[("full path", &rec.path)]);
                        if !rec.is_dir {
                            ui.add_space(6.0);
                            ui.label(format!("Size: {}", format_bytes(rec.size_bytes)));
                        }
                        if rec.modified_ts > 0 {
                            ui.label(format!("Modified: {}", format_timestamp(rec.modified_ts)));
                        }
                    });
                }
            });

        if close_now {
            self.show_quick_look = false;
        }
        if open_now {
            self.show_quick_look = false;
            self.handle_item_actions(ctx, vec![ItemAction::Open(rec)]);
        }
    }

    pub(super) fn ui_command_palette(&mut self, ctx: &Context) {
        let text_menu_open = crate::ui_icons::any_text_menu_open(ctx);
        if !text_menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_command_palette = false;
            return;
        }

        let entries = self.build_palette_entries();
        let needle = self.command_palette_query.trim().to_ascii_lowercase();
        let filtered: Vec<&PaletteEntry> = if needle.is_empty() {
            entries.iter().collect()
        } else {
            entries
                .iter()
                .filter(|e| {
                    e.title.to_ascii_lowercase().contains(&needle)
                        || e.subtitle.to_ascii_lowercase().contains(&needle)
                        || e.group.to_ascii_lowercase().contains(&needle)
                })
                .collect()
        };

        if filtered.is_empty() {
            self.command_palette_selected = 0;
        } else if self.command_palette_selected >= filtered.len() {
            self.command_palette_selected = filtered.len() - 1;
        }

        let move_down = !text_menu_open && ctx.input(|i| i.key_pressed(egui::Key::ArrowDown));
        let move_up = !text_menu_open && ctx.input(|i| i.key_pressed(egui::Key::ArrowUp));
        let press_enter = !text_menu_open && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if move_down && !filtered.is_empty() {
            self.command_palette_selected = (self.command_palette_selected + 1) % filtered.len();
        } else if move_up && !filtered.is_empty() {
            self.command_palette_selected = if self.command_palette_selected == 0 {
                filtered.len() - 1
            } else {
                self.command_palette_selected - 1
            };
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("cmd_palette_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(120));
                if resp.clicked() {
                    self.show_command_palette = false;
                }
            });

        let mut chosen_idx: Option<usize> = if press_enter && !filtered.is_empty() {
            Some(self.command_palette_selected)
        } else {
            None
        };

        let pal_w = (screen.width() * 0.55).clamp(400.0, 580.0);
        egui::Window::new("Command Palette")
            .id(egui::Id::new("cmd_palette_window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 72.0))
            .min_width(pal_w)
            .max_width(pal_w)
            .frame(
                egui::Frame::none()
                    .fill(theme::bg_panel())
                    .stroke(egui::Stroke::new(1.0_f32, theme::border_active()))
                    .rounding(0.0)
                    .inner_margin(egui::Margin::same(10.0)),
            )
            .show(ctx, |ui| {
                let resp = {
                    let mut r = ui.add(
                        egui::TextEdit::singleline(&mut self.command_palette_query)
                            .desired_width(f32::INFINITY)
                            .hint_text("Type a folder, drive, view, or command..."),
                    );
                    if ui_icons::text_menu(&r, &mut self.command_palette_query) {
                        r.mark_changed();
                    }
                    r
                };
                if self.command_palette_focus {
                    resp.request_focus();
                    self.command_palette_focus = false;
                }
                if resp.changed() {
                    self.command_palette_selected = 0;
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        if filtered.is_empty() {
                            ui.label(
                                RichText::new("No matching commands.")
                                    .small()
                                    .color(theme::text_muted()),
                            );
                        } else {
                            for (i, entry) in filtered.iter().enumerate() {
                                let selected = i == self.command_palette_selected;
                                let row_h = 28.0;
                                let (rect, r) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), row_h),
                                    egui::Sense::click(),
                                );
                                if ui.is_rect_visible(rect) {
                                    if selected {
                                        ui.painter().rect_filled(rect, 0.0, theme::bg_selected());
                                        ui.painter().rect_stroke(
                                            rect,
                                            0.0,
                                            egui::Stroke::new(1.0_f32, theme::border_active()),
                                        );
                                    } else if r.hovered() {
                                        ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
                                    }
                                    let grp_galley = ui.painter().layout_no_wrap(
                                        entry.group.to_string(),
                                        egui::TextStyle::Small.resolve(ui.style()),
                                        theme::accent_soft(),
                                    );
                                    let title_galley = ui.painter().layout_no_wrap(
                                        entry.title.clone(),
                                        egui::TextStyle::Body.resolve(ui.style()),
                                        if selected { theme::text_strong() } else { theme::text_primary() },
                                    );
                                    let sub_galley = ui.painter().layout_no_wrap(
                                        entry.subtitle.clone(),
                                        egui::TextStyle::Small.resolve(ui.style()),
                                        theme::text_muted(),
                                    );
                                    ui.painter().galley(
                                        egui::pos2(rect.left() + 8.0, rect.center().y - grp_galley.size().y * 0.5),
                                        grp_galley,
                                        theme::accent_soft(),
                                    );
                                    ui.painter().galley(
                                        egui::pos2(rect.left() + 82.0, rect.center().y - title_galley.size().y * 0.5),
                                        title_galley,
                                        theme::text_primary(),
                                    );
                                    let sub_x = (rect.right() - sub_galley.size().x - 8.0).max(rect.left() + 240.0);
                                    ui.painter().galley(
                                        egui::pos2(sub_x, rect.center().y - sub_galley.size().y * 0.5),
                                        sub_galley,
                                        theme::text_muted(),
                                    );
                                }
                                if let PaletteAction::Navigate(TabLocation::Folder(p)) = &entry.action {
                                    if crate::win_fs::is_drive_root(p) {
                                        self.drive_windows_menu_on_right_click(&r, p);
                                    }
                                }
                                if r.clicked() {
                                    chosen_idx = Some(i);
                                }
                            }
                        }
                    });
            });

        if let Some(idx) = chosen_idx {
            if let Some(entry) = filtered.get(idx) {
                self.show_command_palette = false;
                match &entry.action {
                    PaletteAction::Navigate(loc) => {
                        self.active_tab = ActiveTab::Explorer;
                        self.navigate_active_tab(loc.clone(), true);
                    }
                    PaletteAction::SwitchAppTab(t) => {
                        self.active_tab = *t;
                    }
                    PaletteAction::SetViewMode(vm) => {
                        self.active_tab = ActiveTab::Explorer;
                        self.config.view_mode = *vm;
                        let _ = self.config.save();
                    }
                    PaletteAction::ToggleHidden => {
                        self.config.show_hidden_files = !self.config.show_hidden_files;
                        self.tree_children_cache.clear();
                        self.search_tabs[self.active_search_tab].dirty = true;
                        let _ = self.config.save();
                    }
                    PaletteAction::ToggleExtensions => {
                        self.config.show_file_extensions = !self.config.show_file_extensions;
                        let _ = self.config.save();
                    }
                    PaletteAction::ToggleCheckboxes => {
                        self.config.show_item_checkboxes = !self.config.show_item_checkboxes;
                        let _ = self.config.save();
                    }
                    PaletteAction::ToggleNavPane => {
                        self.config.show_nav_pane = !self.config.show_nav_pane;
                        let _ = self.config.save();
                    }
                    PaletteAction::TogglePreviewPane => {
                        self.config.show_preview_pane = !self.config.show_preview_pane;
                        let _ = self.config.save();
                    }
                    PaletteAction::ToggleQuickLook => {
                        self.active_tab = ActiveTab::Explorer;
                        self.show_quick_look = !self.show_quick_look;
                    }
                    PaletteAction::NewExplorerTab => {
                        self.active_tab = ActiveTab::Explorer;
                        let loc = self.search_tabs[self.active_search_tab].location.clone();
                        self.open_new_explorer_tab(loc);
                    }
                    PaletteAction::RunStarterSql(qi) => {
                        if let Some(q) = STARTER_QUERIES.get(*qi) {
                            self.active_tab = ActiveTab::SqlPlayground;
                            self.sql_input = q.sql.to_string();
                            self.execute_playground_sql();
                        }
                    }
                }
            }
        }
    }

    fn build_palette_entries(&self) -> Vec<PaletteEntry> {
        let mut out = Vec::new();

        // Navigation targets
        out.push(PaletteEntry {
            group: "Go",
            title: "This PC".to_string(),
            subtitle: "Drives & folders".to_string(),
            action: PaletteAction::Navigate(TabLocation::ThisPc),
        });
        out.push(PaletteEntry {
            group: "Go",
            title: "All Indexed Files".to_string(),
            subtitle: "Global search".to_string(),
            action: PaletteAction::Navigate(TabLocation::AllIndexed),
        });
        for drv in &self.system_drives {
            out.push(PaletteEntry {
                group: "Drive",
                title: drv.display_name(),
                subtitle: drv.root_path.clone(),
                action: PaletteAction::Navigate(TabLocation::Folder(drv.root_path.clone())),
            });
        }
        for kf in &self.known_folders {
            out.push(PaletteEntry {
                group: "Folder",
                title: kf.name.clone(),
                subtitle: kf.path.clone(),
                action: PaletteAction::Navigate(TabLocation::Folder(kf.path.clone())),
            });
        }
        for pf in &self.config.pinned_folders {
            let short = Path::new(pf)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(pf.as_str());
            out.push(PaletteEntry {
                group: "Pinned",
                title: short.to_string(),
                subtitle: pf.clone(),
                action: PaletteAction::Navigate(TabLocation::Folder(pf.clone())),
            });
        }

        // View modes
        for vm in ViewMode::ALL {
            out.push(PaletteEntry {
                group: "View",
                title: format!("View: {}", vm.label()),
                subtitle: String::new(),
                action: PaletteAction::SetViewMode(vm),
            });
        }

        // Toggles & Actions
        out.push(PaletteEntry {
            group: "Action",
            title: "New Seeker Tab".to_string(),
            subtitle: "Ctrl+T".to_string(),
            action: PaletteAction::NewExplorerTab,
        });
        out.push(PaletteEntry {
            group: "Action",
            title: "Toggle Quick Look".to_string(),
            subtitle: "Space".to_string(),
            action: PaletteAction::ToggleQuickLook,
        });
        out.push(PaletteEntry {
            group: "Toggle",
            title: "Toggle Hidden & System Files".to_string(),
            subtitle: if self.config.show_hidden_files { "On" } else { "Off" }.to_string(),
            action: PaletteAction::ToggleHidden,
        });
        out.push(PaletteEntry {
            group: "Toggle",
            title: "Toggle File Name Extensions".to_string(),
            subtitle: if self.config.show_file_extensions { "On" } else { "Off" }.to_string(),
            action: PaletteAction::ToggleExtensions,
        });
        out.push(PaletteEntry {
            group: "Toggle",
            title: "Toggle Item Checkboxes".to_string(),
            subtitle: if self.config.show_item_checkboxes { "On" } else { "Off" }.to_string(),
            action: PaletteAction::ToggleCheckboxes,
        });
        out.push(PaletteEntry {
            group: "Toggle",
            title: "Toggle Navigation Sections".to_string(),
            subtitle: if self.config.show_nav_pane { "On" } else { "Off" }.to_string(),
            action: PaletteAction::ToggleNavPane,
        });
        out.push(PaletteEntry {
            group: "Toggle",
            title: "Toggle Preview Section".to_string(),
            subtitle: "Alt+P".to_string(),
            action: PaletteAction::TogglePreviewPane,
        });

        // App tabs
        for (title, tab) in [
            ("Seeker", ActiveTab::Explorer),
            ("Duplicates", ActiveTab::Duplicates),
            ("SQL Playground", ActiveTab::SqlPlayground),
            ("Drives & Settings", ActiveTab::DrivesAndSettings),
            ("Guide (F1)", ActiveTab::Guide),
        ] {
            out.push(PaletteEntry {
                group: "Mode",
                title: title.to_string(),
                subtitle: String::new(),
                action: PaletteAction::SwitchAppTab(tab),
            });
        }

        // SQL starter queries
        for (i, q) in STARTER_QUERIES.iter().enumerate() {
            out.push(PaletteEntry {
                group: "SQL",
                title: q.title.to_string(),
                subtitle: q.description.to_string(),
                action: PaletteAction::RunStarterSql(i),
            });
        }

        out
    }
}
