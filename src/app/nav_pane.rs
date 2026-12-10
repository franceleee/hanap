//! [Claude] 1.0.7: Left panel: Quick Access, This PC and the folder tree. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_nav_pane(&mut self, ui: &mut egui::Ui) {
        let pane_ctx = ui.ctx().clone();
        let mut nav_target: Option<TabLocation> = None;
        let mut new_tab_target: Option<TabLocation> = None;
        let mut unpin_target: Option<String> = None;
        let mut open_recycle = false;
        let is_dragging = self.dragging_paths.is_some();
        let mut drop_target: Option<String> = None;

        let active_loc = self.search_tabs[self.active_search_tab].location.clone();
        let active_folder_lower = match &active_loc {
            TabLocation::Folder(p) => Some(p.to_ascii_lowercase()),
            _ => None,
        };

        ui.push_id("nav_pane_scroll", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    if self.config.show_preview_pane {
                        egui::CollapsingHeader::new(
                            RichText::new("Preview").strong().color(theme::ACCENT_SOFT),
                        )
                        .id_salt("sec_preview")
                        .default_open(true)
                        .show(ui, |ui| {
                            self.ui_preview_pane(&pane_ctx, ui);
                        });
                        ui.add_space(4.0);
                    }
                    if !self.config.show_nav_pane {
                        return;
                    }
                    egui::CollapsingHeader::new(
                        RichText::new("Quick Access").strong().color(theme::ACCENT_SOFT),
                    )
                    .id_salt("sec_quick")
                    .default_open(true)
                    .show(ui, |ui| {

                    let all_sel = active_loc == TabLocation::AllIndexed;
                    if ui
                        .selectable_label(all_sel, "⭐ All Indexed Files")
                        .clicked()
                    {
                        nav_target = Some(TabLocation::AllIndexed);
                    }

                    let known = self.known_folders.clone();
                    for kf in &known {
                        let is_sel = active_folder_lower.as_deref()
                            == Some(kf.path.to_ascii_lowercase().as_str());
                        let label = format!("{} {}", kf.icon, kf.name);
                        let resp = ui
                            .selectable_label(is_sel, label)
                            .on_hover_text(&kf.path);
                        if is_dragging && resp.hovered() {
                            drop_target = Some(kf.path.clone());
                            ui.painter().rect_stroke(
                                resp.rect,
                                0.0,
                                egui::Stroke::new(1.0_f32, theme::ACCENT),
                            );
                        }
                        if resp.clicked() {
                            nav_target = Some(TabLocation::Folder(kf.path.clone()));
                        }
                        if resp.middle_clicked() {
                            new_tab_target = Some(TabLocation::Folder(kf.path.clone()));
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Open").clicked() {
                                nav_target = Some(TabLocation::Folder(kf.path.clone()));
                                ui.close_menu();
                            }
                            if ui.button("Open in New Tab").clicked() {
                                new_tab_target = Some(TabLocation::Folder(kf.path.clone()));
                                ui.close_menu();
                            }
                        });
                    }

                    let pinned = self.config.pinned_folders.clone();
                    for pf in &pinned {
                        let is_sel = active_folder_lower.as_deref()
                            == Some(pf.to_ascii_lowercase().as_str());
                        let short = Path::new(pf)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(pf.as_str());
                        let resp = ui
                            .selectable_label(is_sel, format!("📌 {}", truncate_str(short, 20)))
                            .on_hover_text(pf);
                        if is_dragging && resp.hovered() {
                            drop_target = Some(pf.clone());
                            ui.painter().rect_stroke(
                                resp.rect,
                                0.0,
                                egui::Stroke::new(1.0_f32, theme::ACCENT),
                            );
                        }
                        if resp.clicked() {
                            nav_target = Some(TabLocation::Folder(pf.clone()));
                        }
                        if resp.middle_clicked() {
                            new_tab_target = Some(TabLocation::Folder(pf.clone()));
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Open in New Tab").clicked() {
                                new_tab_target = Some(TabLocation::Folder(pf.clone()));
                                ui.close_menu();
                            }
                            if ui.button("Unpin from Quick Access").clicked() {
                                unpin_target = Some(pf.clone());
                                ui.close_menu();
                            }
                        });
                    }

                    if ui.selectable_label(false, "🗑 Recycle Bin").clicked() {
                        open_recycle = true;
                    }
                    });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(2.0);

                    let this_pc_sel = active_loc == TabLocation::ThisPc;
                    if ui
                        .selectable_label(
                            this_pc_sel,
                            RichText::new("🖥 This PC").strong(),
                        )
                        .clicked()
                    {
                        nav_target = Some(TabLocation::ThisPc);
                    }

                    // Render live system drives + any offline configured drives
                    let mut root_items: Vec<(String, String, &'static str)> = self
                        .system_drives
                        .iter()
                        .map(|d| (d.root_path.clone(), d.display_name(), d.kind.icon()))
                        .collect();

                    for cfg_drv in &self.config.drives {
                        let norm = normalize_windows_path(&cfg_drv.root_path);
                        if !root_items
                            .iter()
                            .any(|(r, _, _)| r.eq_ignore_ascii_case(&norm))
                        {
                            let icon = if cfg_drv.is_archive { "📦" } else { "💾" };
                            root_items.push((norm, cfg_drv.label.clone(), icon));
                        }
                    }

                    let mut toggle_expand: Option<String> = None;
                    for (root_path, label, icon) in root_items {
                        self.render_tree_node(
                            ui,
                            &root_path,
                            &label,
                            icon,
                            0,
                            active_folder_lower.as_deref(),
                            is_dragging,
                            &mut drop_target,
                            &mut nav_target,
                            &mut new_tab_target,
                            &mut toggle_expand,
                        );
                    }

                    if let Some(path) = toggle_expand {
                        if self.tree_expanded.contains(&path) {
                            self.tree_expanded.remove(&path);
                        } else {
                            self.tree_expanded.insert(path.clone());
                            if !self.tree_children_cache.contains_key(&path) {
                                let subs =
                                    list_subdirectories(Path::new(&path), self.config.show_hidden_files);
                                self.tree_children_cache.insert(path, subs);
                            }
                        }
                    }
                });
        });

        if let Some(dt) = drop_target {
            self.drop_target_folder = Some(dt);
        }
        if open_recycle {
            if let Err(e) = open_recycle_bin() {
                self.status_line = e;
            }
        }
        if let Some(p) = unpin_target {
            self.handle_item_actions(ui.ctx(), vec![ItemAction::UnpinFolder(p)]);
        }
        if let Some(loc) = nav_target {
            self.navigate_active_tab(loc, true);
        }
        if let Some(loc) = new_tab_target {
            self.open_new_explorer_tab(loc);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_tree_node(
        &self,
        ui: &mut egui::Ui,
        path: &str,
        label: &str,
        icon: &str,
        depth: usize,
        active_lower: Option<&str>,
        is_dragging: bool,
        drop_target: &mut Option<String>,
        nav_target: &mut Option<TabLocation>,
        new_tab_target: &mut Option<TabLocation>,
        toggle_expand: &mut Option<String>,
    ) {
        if depth > 6 {
            return;
        }
        let expanded = self.tree_expanded.contains(path);
        let is_selected = active_lower == Some(path.to_ascii_lowercase().as_str());

        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 12.0);
            let arrow = if expanded { "▾" } else { "▸" };
            if ui
                .add(egui::Button::new(RichText::new(arrow).small()).frame(false))
                .clicked()
            {
                *toggle_expand = Some(path.to_string());
            }
            let text = format!("{} {}", icon, truncate_str(label, 22));
            let resp = ui
                .selectable_label(is_selected, text)
                .on_hover_text(path);
            if is_dragging && resp.hovered() {
                *drop_target = Some(path.to_string());
                ui.painter().rect_stroke(
                    resp.rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::ACCENT),
                );
            }
            if resp.clicked() {
                *nav_target = Some(TabLocation::Folder(path.to_string()));
            }
            if resp.middle_clicked() {
                *new_tab_target = Some(TabLocation::Folder(path.to_string()));
            }
            resp.context_menu(|ui| {
                if ui.button("Open").clicked() {
                    *nav_target = Some(TabLocation::Folder(path.to_string()));
                    ui.close_menu();
                }
                if ui.button("Open in New Tab").clicked() {
                    *new_tab_target = Some(TabLocation::Folder(path.to_string()));
                    ui.close_menu();
                }
            });
        });

        if expanded {
            if let Some(children) = self.tree_children_cache.get(path) {
                for (child_name, child_path) in children.iter().take(120) {
                    self.render_tree_node(
                        ui,
                        child_path,
                        child_name,
                        "📁",
                        depth + 1,
                        active_lower,
                        is_dragging,
                        drop_target,
                        nav_target,
                        new_tab_target,
                        toggle_expand,
                    );
                }
            }
        }
    }
}
