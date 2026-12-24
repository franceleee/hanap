//! Single right-side panel: Preview, Quick Access, and This PC (all collapsible and reorderable).

use super::*;
use super::windows_items::with_windows_items;
use crate::shell_menu::{Have, Target};
use crate::win_fs::is_drive_root;
use crate::config::SidebarSection;
use crate::ui_icons::{self, Icon};

impl HanapApp {
    pub(super) fn ui_nav_pane(&mut self, ui: &mut egui::Ui) {
        let pane_ctx = ui.ctx().clone();
        let mut nav_target: Option<TabLocation> = None;
        let mut new_tab_target: Option<TabLocation> = None;
        let mut unpin_target: Option<String> = None;
        let mut open_recycle = false;
        let is_dragging = self.dragging_paths.is_some();
        let mut drop_target: Option<String> = None;
        let mut swap_sections: Option<(usize, usize)> = None;

        let active_loc = self.search_tabs[self.active_search_tab].location.clone();
        let active_folder_lower = match &active_loc {
            TabLocation::Folder(p) => Some(p.to_ascii_lowercase()),
            _ => None,
        };

        // Determine which sections are currently visible, preserving user order.
        let order_snap: Vec<SidebarSection> = self.config.sidebar_order.clone();
        let visible_indices: Vec<(usize, SidebarSection)> = order_snap
            .iter()
            .enumerate()
            .filter(|(_, sec)| match sec {
                SidebarSection::Preview => self.config.show_preview_pane,
                SidebarSection::QuickAccess | SidebarSection::ThisPc => self.config.show_nav_pane,
            })
            .map(|(i, &s)| (i, s))
            .collect();

        ui.push_id("nav_pane_scroll", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    let vis_len = visible_indices.len();

                    for (vis_pos, &(cfg_idx, section)) in visible_indices.iter().enumerate() {
                        if vis_pos > 0 {
                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(4.0);
                        }

                        let can_up = vis_pos > 0;
                        let can_down = vis_pos + 1 < vis_len;
                        let up_cfg_idx = if can_up { visible_indices[vis_pos - 1].0 } else { cfg_idx };
                        let down_cfg_idx = if can_down { visible_indices[vis_pos + 1].0 } else { cfg_idx };

                        let header_id = ui.make_persistent_id(("sidebar_sec", section.label()));
                        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            header_id,
                            true,
                        );
                        let fold_key = format!("sidebar:{}", section.label());
                        let want_open = self.config.is_section_open(&fold_key, true);
                        if state.is_open() != want_open {
                            state.set_open(want_open);
                        }
                        let mut fold_clicked = false;

                        ui.horizontal(|ui| {
                            let arrow = if state.is_open() { "▾" } else { "▸" };
                            let hdr_resp = ui.add(
                                egui::Button::new(
                                    RichText::new(format!("{} {}", arrow, section.label()))
                                        .strong()
                                        .color(theme::accent_soft()),
                                )
                                .frame(false),
                            );
                            if hdr_resp.clicked() {
                                state.toggle(ui);
                                fold_clicked = true;
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if ui_icons::mini_button(
                                    ui,
                                    Icon::MoveDown,
                                    "Move section down",
                                    can_down,
                                )
                                .clicked()
                                {
                                    swap_sections = Some((cfg_idx, down_cfg_idx));
                                }
                                if ui_icons::mini_button(
                                    ui,
                                    Icon::MoveUp,
                                    "Move section up",
                                    can_up,
                                )
                                .clicked()
                                {
                                    swap_sections = Some((cfg_idx, up_cfg_idx));
                                }
                            });
                        });

                        if fold_clicked {
                            self.config.remember_section(&fold_key, state.is_open());
                        }

                        state.show_body_unindented(ui, |ui| {
                            ui.add_space(2.0);
                            match section {
                                SidebarSection::Preview => {
                                    self.ui_preview_pane(&pane_ctx, ui);
                                }
                                SidebarSection::QuickAccess => {
                                    self.ui_sidebar_quick_access(
                                        ui,
                                        &active_loc,
                                        active_folder_lower.as_deref(),
                                        is_dragging,
                                        &mut drop_target,
                                        &mut nav_target,
                                        &mut new_tab_target,
                                        &mut unpin_target,
                                        &mut open_recycle,
                                    );
                                }
                                SidebarSection::ThisPc => {
                                    self.ui_sidebar_this_pc(
                                        ui,
                                        &active_loc,
                                        active_folder_lower.as_deref(),
                                        is_dragging,
                                        &mut drop_target,
                                        &mut nav_target,
                                        &mut new_tab_target,
                                    );
                                }
                            }
                        });
                    }
                    ui.add_space(8.0);
                });
        });

        if let Some((a, b)) = swap_sections {
            if a < self.config.sidebar_order.len() && b < self.config.sidebar_order.len() {
                self.config.sidebar_order.swap(a, b);
                let _ = self.config.save();
            }
        }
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
    fn ui_sidebar_quick_access(
        &self,
        ui: &mut egui::Ui,
        active_loc: &TabLocation,
        active_folder_lower: Option<&str>,
        is_dragging: bool,
        drop_target: &mut Option<String>,
        nav_target: &mut Option<TabLocation>,
        new_tab_target: &mut Option<TabLocation>,
        unpin_target: &mut Option<String>,
        open_recycle: &mut bool,
    ) {
        ui.spacing_mut().item_spacing.y = 1.0;

        let all_sel = *active_loc == TabLocation::AllIndexed;
        if ui_icons::sidebar_row(ui, Icon::Star, "All Indexed Files", all_sel).clicked() {
            *nav_target = Some(TabLocation::AllIndexed);
        }

        for kf in &self.known_folders {
            let is_sel = active_folder_lower == Some(kf.path.to_ascii_lowercase().as_str());
            let resp = ui_icons::sidebar_row(ui, Icon::Folder, &kf.name, is_sel)
                .on_hover_text(&kf.path);
            if is_dragging && resp.hovered() {
                *drop_target = Some(kf.path.clone());
                ui.painter().rect_stroke(
                    resp.rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::accent()),
                );
            }
            if resp.clicked() {
                *nav_target = Some(TabLocation::Folder(kf.path.clone()));
            }
            if resp.middle_clicked() {
                *new_tab_target = Some(TabLocation::Folder(kf.path.clone()));
            }
            resp.context_menu(|ui| {
                theme::menu_look(ui);
                let target = Target::Items(vec![kf.path.clone()]);
                with_windows_items(ui, target, Have::ShortMenu, |ui| {
                    if ui.button("Open").clicked() {
                        *nav_target = Some(TabLocation::Folder(kf.path.clone()));
                        ui.close_menu();
                    }
                    if ui.button("Open in New Tab").clicked() {
                        *new_tab_target = Some(TabLocation::Folder(kf.path.clone()));
                        ui.close_menu();
                    }
                });
            });
        }

        for pf in &self.config.pinned_folders {
            let is_sel = active_folder_lower == Some(pf.to_ascii_lowercase().as_str());
            let short = Path::new(pf)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(pf.as_str());
            let resp = ui_icons::sidebar_row(ui, Icon::Pin, short, is_sel).on_hover_text(pf);
            if is_dragging && resp.hovered() {
                *drop_target = Some(pf.clone());
                ui.painter().rect_stroke(
                    resp.rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::accent()),
                );
            }
            if resp.clicked() {
                *nav_target = Some(TabLocation::Folder(pf.clone()));
            }
            if resp.middle_clicked() {
                *new_tab_target = Some(TabLocation::Folder(pf.clone()));
            }
            if is_drive_root(pf) {
                self.drive_menu(&resp, pf);
            } else {
                resp.context_menu(|ui| {
                    theme::menu_look(ui);
                    let target = Target::Items(vec![pf.clone()]);
                    with_windows_items(ui, target, Have::ShortMenu, |ui| {
                        if ui.button("Open in New Tab").clicked() {
                            *new_tab_target = Some(TabLocation::Folder(pf.clone()));
                            ui.close_menu();
                        }
                        if ui.button("Unpin from Quick Access").clicked() {
                            *unpin_target = Some(pf.clone());
                            ui.close_menu();
                        }
                    });
                });
            }
        }

        if ui_icons::sidebar_row(ui, Icon::Trash, "Recycle Bin", false).clicked() {
            *open_recycle = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ui_sidebar_this_pc(
        &mut self,
        ui: &mut egui::Ui,
        active_loc: &TabLocation,
        active_folder_lower: Option<&str>,
        is_dragging: bool,
        drop_target: &mut Option<String>,
        nav_target: &mut Option<TabLocation>,
        new_tab_target: &mut Option<TabLocation>,
    ) {
        ui.spacing_mut().item_spacing.y = 1.0;

        let this_pc_sel = *active_loc == TabLocation::ThisPc;
        if ui_icons::sidebar_row(ui, Icon::ThisPc, "This PC", this_pc_sel).clicked() {
            *nav_target = Some(TabLocation::ThisPc);
        }

        // Render live system drives (with optional capacity ratio) + offline configured drives.
        let mut root_items: Vec<(String, String, Option<f32>)> = self
            .system_drives
            .iter()
            .map(|d| {
                let ratio = if d.is_ready && d.total_bytes > 0 {
                    Some((d.used_bytes() as f32 / d.total_bytes as f32).clamp(0.0, 1.0))
                } else {
                    None
                };
                (d.root_path.clone(), d.display_name(), ratio)
            })
            .collect();

        for cfg_drv in &self.config.drives {
            let norm = normalize_windows_path(&cfg_drv.root_path);
            if !root_items
                .iter()
                .any(|(r, _, _)| r.eq_ignore_ascii_case(&norm))
            {
                root_items.push((norm, cfg_drv.label.clone(), None));
            }
        }

        let mut toggle_expand: Option<String> = None;
        let mut load_children: Vec<String> = Vec::new();
        for (root_path, label, usage_ratio) in root_items {
            self.render_tree_node(
                ui,
                &root_path,
                &label,
                Icon::Drive,
                usage_ratio,
                0,
                active_folder_lower,
                is_dragging,
                drop_target,
                nav_target,
                new_tab_target,
                &mut toggle_expand,
                &mut load_children,
            );
        }

        // Unfolded folders drawn without their subfolders listed yet (remembered from last
        // time, or the list was cleared by a refresh): the loader lists them and they show
        // when it is done ([Claude] 1.0.14: no longer read on the UI thread).
        for path in load_children {
            self.request_tree_children(path);
        }

        if let Some(path) = toggle_expand {
            if self.tree_expanded.contains(&path) {
                self.tree_expanded.remove(&path);
                self.remember_tree_expanded();
            } else {
                self.tree_expanded.insert(path.clone());
                if !self.tree_children_cache.contains_key(&path) {
                    self.request_tree_children(path);
                }
                self.remember_tree_expanded();
            }
        }
    }

    /// Asks the loader for a tree folder's subfolders (once while it is being listed).
    pub(super) fn request_tree_children(&mut self, path: String) {
        if self.tree_loading.insert(path.clone()) {
            self.loader.load_tree(path, self.config.show_hidden_files);
        }
    }

    /// Saves which tree folders are unfolded so they open the same way next time.
    fn remember_tree_expanded(&mut self) {
        let mut list: Vec<String> = self.tree_expanded.iter().cloned().collect();
        list.sort();
        self.config.tree_expanded = list;
        let _ = self.config.save();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_tree_node(
        &self,
        ui: &mut egui::Ui,
        path: &str,
        label: &str,
        icon: Icon,
        usage_ratio: Option<f32>,
        depth: usize,
        active_lower: Option<&str>,
        is_dragging: bool,
        drop_target: &mut Option<String>,
        nav_target: &mut Option<TabLocation>,
        new_tab_target: &mut Option<TabLocation>,
        toggle_expand: &mut Option<String>,
        load_children: &mut Vec<String>,
    ) {
        if depth > 6 {
            return;
        }
        let expanded = self.tree_expanded.contains(path);
        let is_selected = active_lower == Some(path.to_ascii_lowercase().as_str());

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(depth as f32 * 12.0);
            let arrow = if expanded { "▾" } else { "▸" };
            if ui
                .add(
                    egui::Button::new(RichText::new(arrow).small().color(theme::text_muted()))
                        .frame(false),
                )
                .clicked()
            {
                *toggle_expand = Some(path.to_string());
            }
            let resp = ui_icons::sidebar_row(ui, icon, label, is_selected).on_hover_text(path);
            if is_dragging && resp.hovered() {
                *drop_target = Some(path.to_string());
                ui.painter().rect_stroke(
                    resp.rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::accent()),
                );
            }
            if resp.clicked() {
                *nav_target = Some(TabLocation::Folder(path.to_string()));
            }
            if resp.middle_clicked() {
                *new_tab_target = Some(TabLocation::Folder(path.to_string()));
            }
            if is_drive_root(path) {
                self.drive_menu(&resp, path);
            } else {
                resp.context_menu(|ui| {
                    theme::menu_look(ui);
                    let target = Target::Items(vec![path.to_string()]);
                    with_windows_items(ui, target, Have::ShortMenu, |ui| {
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
            }
        });

        // Subtle muted storage bar for ready drives at depth 0
        if let Some(ratio) = usage_ratio {
            let bar_h = 2.5;
            let bar_w = (ui.available_width() - 32.0).max(40.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_w + 26.0, bar_h + 3.0), egui::Sense::hover());
            if ui.is_rect_visible(rect) {
                let track = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + 24.0, rect.top()),
                    Vec2::new(bar_w, bar_h),
                );
                ui.painter().rect_filled(track, 0.0, theme::bg_surface());
                let fill_col = if ratio >= 0.90 {
                    theme::danger()
                } else if ratio >= 0.78 {
                    theme::warning()
                } else {
                    theme::accent().gamma_multiply(0.75)
                };
                let fill = egui::Rect::from_min_size(
                    track.min,
                    Vec2::new((bar_w * ratio).max(2.0), bar_h),
                );
                ui.painter().rect_filled(fill, 0.0, fill_col);
            }
        }

        if expanded {
            if !self.tree_children_cache.contains_key(path) {
                load_children.push(path.to_string());
            }
            if let Some(children) = self.tree_children_cache.get(path) {
                for (child_name, child_path) in children.iter().take(120) {
                    self.render_tree_node(
                        ui,
                        child_path,
                        child_name,
                        Icon::Folder,
                        None,
                        depth + 1,
                        active_lower,
                        is_dragging,
                        drop_target,
                        nav_target,
                        new_tab_target,
                        toggle_expand,
                        load_children,
                    );
                }
            }
        }
    }
}
