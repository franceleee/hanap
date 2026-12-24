//! [Claude] 1.0.7: Details view, its rows and the Choose Details dialog. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_details_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let sort_field = self.search_tabs[self.active_search_tab].query.sort_field;
        let sort_arrow = self.search_tabs[self.active_search_tab].query.sort_order.arrow();

        let mut clicked_sort: Option<ColumnId> = None;
        let mut save_columns = false;
        let mut open_choose_details = false;
        let mut toggle_col_id: Option<ColumnId> = None;
        let mut autofit_col: Option<ColumnId> = None;
        let mut autofit_all = !ctx.wants_keyboard_input()
            && ctx.input(|i| {
                i.modifiers.command
                    && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals))
            });

        let menu_snapshot: Vec<(ColumnId, bool)> = self
            .config
            .column_specs
            .iter()
            .map(|c| (c.id, c.visible))
            .collect();

        let mut actions: Vec<ItemAction> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        // [Claude] 1.0.20: rows use the file list font; the header uses the interface font.
        let row_font_size = theme::file_font_size(ui.ctx());
        let row_font = theme::file_font(ui.ctx(), 1.0);
        let row_height = ui.fonts(|f| f.row_height(&row_font)).max(row_font_size) * 1.55;
        let row_height = row_height.max(28.0);
        let header_height = 30.0;
        let header_font_size = (self.config.ui_font_size - 1.5).max(12.0);

        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll_out_metrics: Option<(f32, f32)> = None;
        let mut drop_col_target: Option<usize> = None;

        ui.push_id("details_h_scroll", |ui| {
            egui::ScrollArea::horizontal()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let header_resp = egui::Frame::none()
                        .fill(theme::bg_base())
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let col_count = self.config.column_specs.len();
                                for spec_idx in 0..col_count {
                                    if !self.config.column_specs[spec_idx].visible {
                                        continue;
                                    }
                                    let col_id = self.config.column_specs[spec_idx].id;
                                    let col_width = self.config.column_specs[spec_idx].width;
                                    let is_sorted = sort_field == col_id;
                                    let title = if is_sorted {
                                        format!("{} {}", col_id.label(), sort_arrow)
                                    } else {
                                        col_id.label().to_string()
                                    };
                                    let resp = details_header_cell(
                                        ui,
                                        col_width,
                                        header_height,
                                        &title,
                                        is_sorted,
                                        header_font_size,
                                    );
                                    if resp.drag_started() {
                                        self.dragging_col = Some(spec_idx);
                                    }
                                    if let Some(drag_idx) = self.dragging_col {
                                        if drag_idx != spec_idx
                                            && ctx.pointer_latest_pos().is_some_and(|p| resp.rect.contains(p))
                                        {
                                            drop_col_target = Some(spec_idx);
                                            let bar_x = if spec_idx < drag_idx {
                                                resp.rect.left() + 1.0
                                            } else {
                                                resp.rect.right() - 1.0
                                            };
                                            ui.painter().line_segment(
                                                [
                                                    egui::pos2(bar_x, resp.rect.top() + 3.0),
                                                    egui::pos2(bar_x, resp.rect.bottom() - 3.0),
                                                ],
                                                egui::Stroke::new(2.0_f32, theme::accent()),
                                            );
                                        }
                                    }
                                    if resp.clicked() {
                                        clicked_sort = Some(col_id);
                                    }
                                    resp.context_menu(|ui| {
                                        theme::menu_look(ui);
                                        if ui.button("↔ Size Column to Fit").clicked() {
                                            autofit_col = Some(col_id);
                                            ui.close_menu();
                                        }
                                        if ui.button("↔ Size All Columns to Fit").clicked() {
                                            autofit_all = true;
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        ui.label(RichText::new("Columns").strong());
                                        for &(cid, is_vis) in &menu_snapshot {
                                            if cid == ColumnId::Name {
                                                continue;
                                            }
                                            let mut checked = is_vis;
                                            if ui.checkbox(&mut checked, cid.label()).changed() {
                                                toggle_col_id = Some(cid);
                                                ui.close_menu();
                                            }
                                        }
                                        ui.separator();
                                        if ui.button("⚙ More… (Choose Details)").clicked() {
                                            open_choose_details = true;
                                            ui.close_menu();
                                        }
                                    });

                                    let mut w = self.config.column_specs[spec_idx].width;
                                    let (drag_stopped, dbl_clicked) = column_resizer(
                                        ui,
                                        &mut w,
                                        col_id.min_width(),
                                        col_id.max_width(),
                                        header_height,
                                    );
                                    self.config.column_specs[spec_idx].width = w;
                                    if drag_stopped {
                                        save_columns = true;
                                    }
                                    if dbl_clicked {
                                        autofit_col = Some(col_id);
                                    }
                                }
                            });
                        })
                        .response;
                    let _ = header_resp;

                    if let Some(drag_idx) = self.dragging_col {
                        if !ctx.input(|i| i.pointer.primary_down()) {
                            if let Some(dst_idx) = drop_col_target {
                                if dst_idx != drag_idx && dst_idx < self.config.column_specs.len() {
                                    let col = self.config.column_specs.remove(drag_idx);
                                    self.config.column_specs.insert(dst_idx, col);
                                    save_columns = true;
                                }
                            }
                            self.dragging_col = None;
                        }
                    }

                    if let Some(cid) = autofit_col {
                        let results = &self.search_tabs[self.active_search_tab].results;
                        if let Some(c) =
                            self.config.column_specs.iter_mut().find(|c| c.id == cid)
                        {
                            c.width = autofit_column_width(ui, cid, results);
                            save_columns = true;
                        }
                    }
                    if autofit_all {
                        let results = &self.search_tabs[self.active_search_tab].results;
                        for c in &mut self.config.column_specs {
                            if c.visible {
                                c.width = autofit_column_width(ui, c.id, results);
                            }
                        }
                        save_columns = true;
                    }
                    if let Some(cid) = toggle_col_id {
                        if let Some(c) =
                            self.config.column_specs.iter_mut().find(|c| c.id == cid)
                        {
                            c.visible = !c.visible;
                            save_columns = true;
                        }
                    }
                    if open_choose_details {
                        self.show_choose_details = true;
                    }
                    if save_columns {
                        let _ = self.config.save();
                    }
                    if let Some(sf) = clicked_sort {
                        self.toggle_sort_column(sf);
                    }

                    let visible_cols: Vec<ColumnSpec> = self
                        .config
                        .column_specs
                        .iter()
                        .filter(|c| c.visible)
                        .cloned()
                        .collect();

                    let selection_snapshot: Vec<String> = self.search_tabs
                        [self.active_search_tab]
                        .selected_paths
                        .iter()
                        .cloned()
                        .collect();

                    let restore_y = self.search_tabs[self.active_search_tab]
                        .restore_scroll_y
                        .take();

                    if self.config.group_by == GroupBy::None {
                        let total_rows =
                            self.search_tabs[self.active_search_tab].results.len();
                        ui.push_id("details_flat_scroll", |ui| {
                            let mut scroll =
                                egui::ScrollArea::vertical().auto_shrink([false, false]);
                            if let Some(y) = restore_y {
                                scroll = scroll.vertical_scroll_offset(y);
                            }
                            let out = scroll.show_rows(ui, row_height, total_rows, |ui, row_range| {
                                scroll_bg = Some(ui.interact(
                                    ui.clip_rect(),
                                    ui.id().with("scroll_bg_ctx"),
                                    egui::Sense::click_and_drag(),
                                ));
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for idx in row_range {
                                    let rec = self.search_tabs[self.active_search_tab].results
                                        [idx]
                                        .clone();
                                    let is_sel = self.search_tabs[self.active_search_tab]
                                        .selected_paths
                                        .contains(&rec.path);
                                    let is_cut = cut_set.contains(&rec.path);
                                    let disp_name = display_name_for(&rec, show_ext);
                                    self.render_details_row(
                                        ctx,
                                        ui,
                                        idx,
                                        &rec,
                                        &disp_name,
                                        is_sel,
                                        is_cut,
                                        0.0,
                                        row_height,
                                        row_font_size,
                                        &visible_cols,
                                        &selection_snapshot,
                                        &pinned_snapshot,
                                        &mut actions,
                                    );
                                }
                            });
                            scroll_out_metrics =
                                Some((out.state.offset.y, out.inner_rect.height()));
                        });
                    } else {
                        let groups = group_results(
                            &self.search_tabs[self.active_search_tab].results,
                            self.config.group_by,
                        );
                        let group_by = self.config.group_by;
                        ui.push_id("details_grouped_scroll", |ui| {
                            let mut scroll =
                                egui::ScrollArea::vertical().auto_shrink([false, false]);
                            if let Some(y) = restore_y {
                                scroll = scroll.vertical_scroll_offset(y);
                            }
                            let out = scroll.show(ui, |ui| {
                                scroll_bg = Some(ui.interact(
                                    ui.clip_rect(),
                                    ui.id().with("scroll_bg_ctx"),
                                    egui::Sense::click_and_drag(),
                                ));
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for (group_name, indices) in groups {
                                    let header =
                                        format!("{} ({})", group_name, indices.len());
                                    let fold_key = group_fold_key(group_by, &group_name);
                                    let fold_open = self.config.is_section_open(&fold_key, true);
                                    let fold = egui::CollapsingHeader::new(
                                        RichText::new(header).strong(),
                                    )
                                    .id_salt(&fold_key)
                                    .open(Some(fold_open))
                                    .show(ui, |ui| {
                                        for idx in indices {
                                            let rec = self.search_tabs
                                                [self.active_search_tab]
                                                .results[idx]
                                                .clone();
                                            let is_sel = self.search_tabs
                                                [self.active_search_tab]
                                                .selected_paths
                                                .contains(&rec.path);
                                            let is_cut = cut_set.contains(&rec.path);
                                            let disp_name =
                                                display_name_for(&rec, show_ext);
                                            self.render_details_row(
                                                ctx,
                                                ui,
                                                idx,
                                                &rec,
                                                &disp_name,
                                                is_sel,
                                                is_cut,
                                                18.0,
                                                row_height,
                                                row_font_size,
                                                &visible_cols,
                                                &selection_snapshot,
                                                &pinned_snapshot,
                                                &mut actions,
                                            );
                                        }
                                    });
                                    if fold.header_response.clicked() {
                                        self.config.remember_section(&fold_key, !fold_open);
                                        ui.ctx().request_repaint();
                                    }
                                }
                            });
                            scroll_out_metrics =
                                Some((out.state.offset.y, out.inner_rect.height()));
                        });
                    }
                });
        });

        if let Some((off_y, vp_h)) = scroll_out_metrics {
            let bounds = if self.config.group_by == GroupBy::None {
                self.selected_index()
                    .map(|i| (i as f32 * row_height, (i + 1) as f32 * row_height))
            } else {
                None
            };
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_details_row(
        &mut self,
        ctx: &Context,
        ui: &mut egui::Ui,
        idx: usize,
        rec: &FileRecord,
        disp_name: &str,
        is_selected: bool,
        is_cut: bool,
        indent_offset: f32,
        row_height: f32,
        font_size: f32,
        visible_cols: &[ColumnSpec],
        selected_snapshot: &[String],
        pinned_snapshot: &[String],
        actions: &mut Vec<ItemAction>,
    ) {
        let total_w: f32 = visible_cols
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let cw = if i == 0 {
                    (c.width - indent_offset).max(60.0)
                } else {
                    c.width
                };
                cw + 8.0
            })
            .sum();

        let (row_rect, resp) = ui.allocate_exact_size(
            Vec2::new(total_w.max(60.0), row_height),
            egui::Sense::click_and_drag(),
        );
        let resp = resp.on_hover_text(&rec.path);
        let mut cb_rect: Option<egui::Rect> = None;

        if ui.is_rect_visible(row_rect) {
            let highlight_rect = row_rect.shrink2(Vec2::new(2.0, 1.0));
            if is_selected {
                ui.painter()
                    .rect_filled(highlight_rect, 0.0, theme::bg_selected());
                ui.painter().rect_stroke(
                    highlight_rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::border_active()),
                );
                let accent_bar = egui::Rect::from_min_size(
                    egui::pos2(highlight_rect.left() + 1.0, highlight_rect.top() + 3.0),
                    Vec2::new(3.0, (highlight_rect.height() - 6.0).max(4.0)),
                );
                ui.painter().rect_filled(accent_bar, 0.0, theme::accent());
            } else if resp.hovered() {
                ui.painter()
                    .rect_filled(highlight_rect, 0.0, theme::bg_hover());
            }

            if self.config.show_item_checkboxes {
                let r = egui::Rect::from_min_size(
                    egui::pos2(row_rect.left() + 6.0, row_rect.center().y - 7.0),
                    Vec2::new(14.0, 14.0),
                );
                cb_rect = self.paint_item_checkbox(ui, r, is_selected, resp.hovered());
            }

            let clip = ui.clip_rect();
            let mut x = row_rect.left();
            let cb_pad = if self.config.show_item_checkboxes {
                20.0
            } else {
                0.0
            };

            for (i, col) in visible_cols.iter().enumerate() {
                let col_w = if i == 0 {
                    (col.width - indent_offset).max(60.0)
                } else {
                    col.width
                };
                let left_pad = if i == 0 { 8.0 + cb_pad } else { 8.0 };
                let text_rect = egui::Rect::from_min_max(
                    egui::pos2(x + left_pad, row_rect.top()),
                    egui::pos2((x + col_w - 4.0).max(x + left_pad), row_rect.bottom()),
                );
                if col.id == ColumnId::Name
                    && self.render_inline_rename_at(ui, text_rect.shrink2(Vec2::new(0.0, 2.0)), &rec.path)
                {
                    x += col_w + 8.0;
                    continue;
                }
                let text = if col.id == ColumnId::Name {
                    format!("{} {}", category_icon(&rec.category), disp_name)
                } else if col.id == ColumnId::Size && rec.is_dir {
                    self.folder_sizes
                        .cached_bytes(&rec.path)
                        .map(|b| format_bytes(b as i64))
                        .unwrap_or_else(|| "—".to_string())
                } else {
                    let max_chars = ((col_w / 5.0) as usize).max(16);
                    format_column_cell(rec, col.id, max_chars)
                };
                let cell_color = if is_cut {
                    theme::text_muted()
                } else if col.id == ColumnId::Name {
                    if is_selected {
                        theme::text_strong()
                    } else {
                        theme::text_primary()
                    }
                } else if is_selected {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                };
                let galley =
                    egui::WidgetText::from(RichText::new(text).font(egui::FontId::new(font_size, theme::files_family())).color(cell_color))
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            text_rect.width().max(1.0),
                            egui::TextStyle::Body,
                        );
                let pos =
                    egui::pos2(text_rect.left(), row_rect.center().y - galley.size().y * 0.5);
                ui.painter()
                    .with_clip_rect(text_rect.intersect(clip))
                    .galley(pos, galley, cell_color);

                x += col_w + 8.0;
            }
        }

        self.finish_item_interactions(ctx, ui, idx, rec, row_rect, cb_rect, &resp, actions);
        attach_item_context_menu(&resp, rec, selected_snapshot, pinned_snapshot, actions);
    }

    pub(super) fn ui_choose_details_dialog(&mut self, ctx: &Context) {
        let mut open = self.show_choose_details;
        let mut close_clicked = false;
        let mut changed = false;

        egui::Window::new("Choose Details")
            .open(&mut open)
            .resizable(true)
            .default_width(440.0)
            .default_height(460.0)
            .show(ctx, |ui| {
                ui.label("Select the details you want to display in Details view, reorder them, or set exact pixel widths:");
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(275.0);
                        ui.push_id("choose_details_list", |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(310.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for (idx, col) in self.config.column_specs.iter_mut().enumerate()
                                    {
                                        let selected = self.choose_details_selected == idx;
                                        ui.horizontal(|ui| {
                                            let is_name = col.id == ColumnId::Name;
                                            let cb = ui.add_enabled(
                                                !is_name,
                                                egui::Checkbox::new(&mut col.visible, ""),
                                            );
                                            if cb.changed() {
                                                changed = true;
                                            }
                                            if ui
                                                .selectable_label(selected, col.id.label())
                                                .clicked()
                                            {
                                                self.choose_details_selected = idx;
                                            }
                                        });
                                    }
                                });
                        });
                    });

                    ui.separator();

                    ui.vertical(|ui| {
                        let len = self.config.column_specs.len();
                        let sel = self.choose_details_selected.min(len.saturating_sub(1));

                        if ui
                            .add_enabled(sel > 0, egui::Button::new("⬆ Move Up").min_size(Vec2::new(115.0, 26.0)))
                            .clicked()
                        {
                            self.config.column_specs.swap(sel, sel - 1);
                            self.choose_details_selected = sel - 1;
                            changed = true;
                        }
                        if ui
                            .add_enabled(
                                sel + 1 < len,
                                egui::Button::new("⬇ Move Down").min_size(Vec2::new(115.0, 26.0)),
                            )
                            .clicked()
                        {
                            self.config.column_specs.swap(sel, sel + 1);
                            self.choose_details_selected = sel + 1;
                            changed = true;
                        }
                        ui.add_space(8.0);
                        if let Some(col) = self.config.column_specs.get_mut(sel) {
                            let is_name = col.id == ColumnId::Name;
                            if ui
                                .add_enabled(
                                    !col.visible,
                                    egui::Button::new("Show").min_size(Vec2::new(115.0, 26.0)),
                                )
                                .clicked()
                            {
                                col.visible = true;
                                changed = true;
                            }
                            if ui
                                .add_enabled(
                                    col.visible && !is_name,
                                    egui::Button::new("Hide").min_size(Vec2::new(115.0, 26.0)),
                                )
                                .clicked()
                            {
                                col.visible = false;
                                changed = true;
                            }
                        }
                        ui.add_space(12.0);
                        if ui
                            .add(egui::Button::new("↺ Reset Defaults").min_size(Vec2::new(115.0, 26.0)))
                            .clicked()
                        {
                            self.config.column_specs = default_column_specs();
                            self.choose_details_selected = 0;
                            changed = true;
                        }
                    });
                });

                ui.separator();
                if let Some(col) = self.config.column_specs.get_mut(self.choose_details_selected) {
                    ui.horizontal(|ui| {
                        ui.label(format!("Width of '{}' (pixels):", col.id.label()));
                        let min_w = col.id.min_width();
                        let max_w = col.id.max_width();
                        if ui
                            .add(egui::DragValue::new(&mut col.width).range(min_w..=max_w).speed(2.0))
                            .changed()
                        {
                            changed = true;
                        }
                    });
                }

                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("OK").clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if changed {
            let _ = self.config.save();
        }
        self.show_choose_details = open;
    }
}
