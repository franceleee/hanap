//! [Claude] 1.0.7: List, Tiles, Content and icon grid views. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_compact_list_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let mut actions: Vec<ItemAction> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let show_cb = self.config.show_item_checkboxes;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();
        // [Claude] 1.0.20: rows and columns grow with the file list font.
        let fs = theme::file_font_size(ui.ctx());
        let row_height = (fs * 1.9).max(26.0);
        let col_w = 290.0 * (fs / 15.0).max(1.0);
        let cols = ((ui.available_width() / col_w).floor() as usize).max(1);
        self.last_grid_cols = cols;
        let total_items = self.search_tabs[self.active_search_tab].results.len();
        let total_rows = (total_items + cols - 1) / cols;

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = restore_y {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut out_metrics: Option<(f32, f32)> = None;
        ui.push_id("compact_list_scroll", |ui| {
            let out = scroll.show_rows(ui, row_height, total_rows, |ui, row_range| {
                scroll_bg = Some(ui.interact(
                    ui.clip_rect(),
                    ui.id().with("scroll_bg_ctx"),
                    egui::Sense::click_and_drag(),
                ));
                for row_idx in row_range {
                    ui.horizontal(|ui| {
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= total_items {
                                break;
                            }
                            let rec =
                                self.search_tabs[self.active_search_tab].results[idx].clone();
                            let is_sel = self.search_tabs[self.active_search_tab]
                                .selected_paths
                                .contains(&rec.path);
                            let is_cut = cut_set.contains(&rec.path);
                            let editing = self
                                .inline_rename
                                .as_ref()
                                .is_some_and(|(p, _)| p.eq_ignore_ascii_case(&rec.path));
                            let label = if editing {
                                String::new()
                            } else if show_cb {
                                format!(
                                    "     {} {}",
                                    category_icon(&rec.category),
                                    display_name_for(&rec, show_ext)
                                )
                            } else {
                                format!(
                                    "{} {}",
                                    category_icon(&rec.category),
                                    display_name_for(&rec, show_ext)
                                )
                            };
                            let resp = paint_aligned_cell_dimmed(
                                ui,
                                Vec2::new(col_w - 6.0, row_height),
                                RichText::new(label).font(theme::file_font(ui.ctx(), 1.0)),
                                if is_sel {
                                    Some(theme::bg_selected())
                                } else {
                                    None
                                },
                                Some(theme::bg_hover()),
                                is_cut,
                            )
                            .on_hover_text(&rec.path);
                            let cell_rect = resp.rect;
                            let cb_rect = if show_cb {
                                let r = egui::Rect::from_min_size(
                                    egui::pos2(
                                        cell_rect.left() + 4.0,
                                        cell_rect.center().y - 7.0,
                                    ),
                                    Vec2::new(14.0, 14.0),
                                );
                                self.paint_item_checkbox(ui, r, is_sel, resp.hovered())
                            } else {
                                None
                            };
                            if editing {
                                let edit_rect = cell_rect.shrink2(Vec2::new(4.0, 2.0));
                                self.render_inline_rename_at(ui, edit_rect, &rec.path);
                            }
                            self.finish_item_interactions(
                                ctx,
                                ui,
                                idx,
                                &rec,
                                cell_rect,
                                cb_rect,
                                &resp,
                                &mut actions,
                            );
                            attach_item_context_menu(
                                &resp,
                                &rec,
                                &selected_snapshot,
                                &pinned_snapshot,
                                &mut actions,
                            );
                        }
                    });
                }
            });
            out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
        });

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = self.selected_index().map(|i| {
                let r = i / cols;
                (r as f32 * row_height, (r + 1) as f32 * row_height)
            });
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    pub(super) fn ui_tiles_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let mut actions: Vec<ItemAction> = Vec::new();
        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();

        let fs = theme::file_font_size(ui.ctx());
        let tile_w = 290.0 * (fs / 15.0).max(1.0);
        let (name_h, small_h) = file_line_heights(ui);
        let tile_h = (name_h + 2.0 * small_h + 12.0).max(68.0);
        let spacing = 8.0;
        let row_step = tile_h + spacing;
        let cols = ((ui.available_width() / (tile_w + spacing)).floor() as usize).max(1);
        self.last_grid_cols = cols;
        let total_items = self.search_tabs[self.active_search_tab].results.len();
        let total_rows = (total_items + cols - 1) / cols;

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = restore_y {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut out_metrics: Option<(f32, f32)> = None;
        ui.push_id("tiles_view_scroll", |ui| {
            let out = scroll.show_rows(ui, row_step, total_rows, |ui, row_range| {
                scroll_bg = Some(ui.interact(
                    ui.clip_rect(),
                    ui.id().with("scroll_bg_ctx"),
                    egui::Sense::click_and_drag(),
                ));
                for row_idx in row_range {
                    ui.horizontal(|ui| {
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= total_items {
                                break;
                            }
                            let rec =
                                self.search_tabs[self.active_search_tab].results[idx].clone();
                            let is_sel = self.search_tabs[self.active_search_tab]
                                .selected_paths
                                .contains(&rec.path);
                            let is_cut = cut_set.contains(&rec.path);
                            self.render_tile_card(
                                ctx,
                                ui,
                                idx,
                                &rec,
                                is_sel,
                                is_cut,
                                show_ext,
                                tile_w,
                                tile_h,
                                &selected_snapshot,
                                &pinned_snapshot,
                                &mut probe_queue,
                                &mut actions,
                            );
                        }
                    });
                    ui.add_space(4.0);
                }
            });
            out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
        });

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = self.selected_index().map(|i| {
                let r = i / cols;
                (r as f32 * row_step, (r + 1) as f32 * row_step)
            });
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        for file in probe_queue {
            self.request_video_probe(&file);
        }
        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_tile_card(
        &mut self,
        ctx: &Context,
        ui: &mut egui::Ui,
        idx: usize,
        rec: &FileRecord,
        is_selected: bool,
        is_cut: bool,
        show_ext: bool,
        tile_w: f32,
        tile_h: f32,
        selected_snapshot: &[String],
        pinned_snapshot: &[String],
        probe_queue: &mut Vec<FileRecord>,
        actions: &mut Vec<ItemAction>,
    ) {
        let name_color = if is_cut {
            theme::text_muted()
        } else {
            ui.visuals().text_color()
        };

        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(tile_w, tile_h), egui::Sense::click_and_drag());
        let resp = resp.on_hover_text(&rec.path);
        let mut cb_rect: Option<egui::Rect> = None;

        if ui.is_rect_visible(rect) {
            if is_selected {
                ui.painter().rect_filled(rect, 0.0, theme::bg_selected());
                ui.painter().rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::border_active()),
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
            }

            if self.config.show_item_checkboxes {
                let r = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + 4.0, rect.top() + 4.0),
                    Vec2::new(14.0, 14.0),
                );
                cb_rect = self.paint_item_checkbox(ui, r, is_selected, resp.hovered());
            }

            let thumb_box = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 8.0, rect.center().y - 24.0),
                Vec2::new(48.0, 48.0),
            );
            self.paint_small_thumb_or_icon(ui, rec, thumb_box, probe_queue);

            let text_left = thumb_box.right() + 10.0;
            let text_w = (rect.right() - text_left - 8.0).max(40.0);
            let disp_name = display_name_for(rec, show_ext);
            let type_line = friendly_type_label(rec);
            let meta_line = if rec.is_dir {
                format_timestamp(rec.modified_ts)
            } else if let Some(dur) = rec.duration_sec {
                format!("{}  •  {}", format_bytes(rec.size_bytes), format_duration(Some(dur)))
            } else {
                format_bytes(rec.size_bytes)
            };

            // Three lines stacked by the file list font's real height, centred in the tile.
            let (name_h, small_h) = file_line_heights(ui);
            let top = rect.top() + ((rect.height() - (name_h + 2.0 * small_h)) / 2.0).max(4.0);
            let title_rect =
                egui::Rect::from_min_size(egui::pos2(text_left, top - 2.0), Vec2::new(text_w, name_h + 4.0));
            if !self.render_inline_rename_at(ui, title_rect, &rec.path) {
                let clip = rect.intersect(ui.clip_rect());
                let painter = ui.painter().with_clip_rect(clip);
                let g1 = egui::WidgetText::from(RichText::new(disp_name).strong().font(theme::file_font(ui.ctx(), 1.0)).color(name_color))
                    .into_galley(ui, Some(egui::TextWrapMode::Truncate), text_w, egui::TextStyle::Body);
                painter.galley(egui::pos2(text_left, top), g1, name_color);
            }

            let clip = rect.intersect(ui.clip_rect());
            let painter = ui.painter().with_clip_rect(clip);
            let g2 = egui::WidgetText::from(RichText::new(type_line).font(theme::file_font(ui.ctx(), SMALL)).color(theme::text_secondary()))
                .into_galley(ui, Some(egui::TextWrapMode::Truncate), text_w, egui::TextStyle::Body);
            painter.galley(egui::pos2(text_left, top + name_h), g2, theme::text_secondary());

            let g3 = egui::WidgetText::from(RichText::new(meta_line).font(theme::file_font(ui.ctx(), SMALL)).color(theme::text_muted()))
                .into_galley(ui, Some(egui::TextWrapMode::Truncate), text_w, egui::TextStyle::Body);
            painter.galley(egui::pos2(text_left, top + name_h + small_h), g3, theme::text_muted());
        }

        self.finish_item_interactions(ctx, ui, idx, rec, rect, cb_rect, &resp, actions);
        attach_item_context_menu(&resp, rec, selected_snapshot, pinned_snapshot, actions);
    }

    pub(super) fn ui_content_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let mut actions: Vec<ItemAction> = Vec::new();
        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let show_cb = self.config.show_item_checkboxes;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();

        self.last_grid_cols = 1;
        let (name_h, small_h) = file_line_heights(ui);
        let row_h = (name_h + small_h + 14.0).max(56.0);
        let total_items = self.search_tabs[self.active_search_tab].results.len();

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = restore_y {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut out_metrics: Option<(f32, f32)> = None;
        ui.push_id("content_view_scroll", |ui| {
            let out = scroll.show_rows(ui, row_h, total_items, |ui, row_range| {
                scroll_bg = Some(ui.interact(
                    ui.clip_rect(),
                    ui.id().with("scroll_bg_ctx"),
                    egui::Sense::click_and_drag(),
                ));
                ui.spacing_mut().item_spacing.y = 0.0;
                let full_w = ui.available_width().max(420.0);
                for idx in row_range {
                    let rec = self.search_tabs[self.active_search_tab].results[idx].clone();
                    let is_sel = self.search_tabs[self.active_search_tab]
                        .selected_paths
                        .contains(&rec.path);
                    let is_cut = cut_set.contains(&rec.path);

                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(full_w, row_h),
                        egui::Sense::click_and_drag(),
                    );
                    let resp = resp.on_hover_text(&rec.path);
                    let mut cb_rect: Option<egui::Rect> = None;

                    if ui.is_rect_visible(rect) {
                        if is_sel {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                theme::bg_selected(),
                            );
                        } else if resp.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                theme::bg_hover(),
                            );
                        }

                        let cb_shift = if show_cb {
                            let r = egui::Rect::from_min_size(
                                egui::pos2(rect.left() + 6.0, rect.center().y - 7.0),
                                Vec2::new(14.0, 14.0),
                            );
                            cb_rect = self.paint_item_checkbox(ui, r, is_sel, resp.hovered());
                            18.0
                        } else {
                            0.0
                        };

                        let thumb_box = egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 8.0 + cb_shift, rect.center().y - 22.0),
                            Vec2::new(44.0, 44.0),
                        );
                        self.paint_small_thumb_or_icon(ui, &rec, thumb_box, &mut probe_queue);

                        let right_meta_w = 240.0 * (theme::file_font_size(ui.ctx()) / 15.0).max(1.0);
                        let left_x = thumb_box.right() + 12.0;
                        let name_w = (rect.right() - left_x - right_meta_w - 16.0).max(120.0);
                        let name_color = if is_cut {
                            theme::text_muted()
                        } else {
                            ui.visuals().text_color()
                        };
                        let disp_name = display_name_for(&rec, show_ext);
                        let top = rect.top() + ((rect.height() - (name_h + small_h)) / 2.0).max(4.0);
                        let name_edit_rect = egui::Rect::from_min_size(
                            egui::pos2(left_x, top - 2.0),
                            Vec2::new(name_w, name_h + 4.0),
                        );
                        if !self.render_inline_rename_at(ui, name_edit_rect, &rec.path) {
                            let clip = rect.intersect(ui.clip_rect());
                            let painter = ui.painter().with_clip_rect(clip);
                            let g_name = egui::WidgetText::from(
                                RichText::new(disp_name).strong().font(theme::file_font(ui.ctx(), 1.0)).color(name_color),
                            )
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                name_w,
                                egui::TextStyle::Body,
                            );
                            painter.galley(egui::pos2(left_x, top), g_name, name_color);
                        }

                        let clip = rect.intersect(ui.clip_rect());
                        let painter = ui.painter().with_clip_rect(clip);
                        let sub_info = if rec.is_dir {
                            rec.parent_dir.clone()
                        } else {
                            format!("{}  •  {}", friendly_type_label(&rec), rec.parent_dir)
                        };
                        let g_sub = egui::WidgetText::from(
                            RichText::new(sub_info).font(theme::file_font(ui.ctx(), SMALL)).color(theme::text_muted()),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            name_w,
                            egui::TextStyle::Body,
                        );
                        painter.galley(
                            egui::pos2(left_x, top + name_h),
                            g_sub,
                            theme::text_muted(),
                        );

                        let meta_x = (rect.right() - right_meta_w).max(left_x + 40.0);
                        let date_txt = format!("Date modified: {}", format_timestamp(rec.modified_ts));
                        let g_date = egui::WidgetText::from(
                            RichText::new(date_txt).font(theme::file_font(ui.ctx(), SMALL)).color(theme::text_secondary()),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            right_meta_w - 10.0,
                            egui::TextStyle::Body,
                        );
                        painter.galley(
                            egui::pos2(meta_x, top + (name_h - small_h).max(0.0) / 2.0),
                            g_date,
                            theme::text_secondary(),
                        );

                        let size_txt = if rec.is_dir {
                            String::new()
                        } else if rec.duration_sec.is_some() {
                            format!(
                                "Size: {}  •  Length: {}",
                                format_bytes(rec.size_bytes),
                                format_duration(rec.duration_sec)
                            )
                        } else {
                            format!("Size: {}", format_bytes(rec.size_bytes))
                        };
                        if !size_txt.is_empty() {
                            let g_size = egui::WidgetText::from(
                                RichText::new(size_txt).font(theme::file_font(ui.ctx(), SMALL)).color(theme::text_muted()),
                            )
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                right_meta_w - 10.0,
                                egui::TextStyle::Body,
                            );
                            painter.galley(
                                egui::pos2(meta_x, top + name_h),
                                g_size,
                                theme::text_muted(),
                            );
                        }
                    }

                    self.finish_item_interactions(ctx, ui, idx, &rec, rect, cb_rect, &resp, &mut actions);
                    attach_item_context_menu(
                        &resp,
                        &rec,
                        &selected_snapshot,
                        &pinned_snapshot,
                        &mut actions,
                    );
                }
            });
            out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
        });

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = self
                .selected_index()
                .map(|i| (i as f32 * row_h, (i + 1) as f32 * row_h));
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        for file in probe_queue {
            self.request_video_probe(&file);
        }
        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    pub(super) fn paint_small_thumb_or_icon(
        &mut self,
        ui: &mut egui::Ui,
        rec: &FileRecord,
        thumb_box: egui::Rect,
        probe_queue: &mut Vec<FileRecord>,
    ) {
        let preview_path = if rec.category == "video" {
            if rec.thumb_path.is_none()
                && probe_queue.len() < 3
                && rec.id > 0
                && !self.probing_ids.contains(&rec.id)
                && rec.probe_status.as_deref() != Some("failed")
            {
                probe_queue.push(rec.clone());
            }
            rec.thumb_path.clone()
        } else if rec.category == "image" || crate::thumbs::is_model(&rec.ext) {
            Some(rec.path.clone())
        } else {
            None
        };

        if let Some(p) = preview_path {
            if let Some(tex) = self.get_or_load_thumb(&p, 128) {
                let sz = fit_aspect(tex.size_vec2(), thumb_box.size());
                let img_rect = egui::Rect::from_center_size(thumb_box.center(), sz);
                ui.painter().image(
                    tex.id(),
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                self.paint_opener_badge(ui, rec, img_rect, false, false);
                return;
            }
        }

        if rec.is_dir && self.paint_folder_with_cover(ui, rec, thumb_box, 128, Color32::WHITE) {
            return;
        }
        crate::art::paint_item(ui, thumb_box, &rec.name, &rec.ext, &rec.category, rec.is_dir, Color32::WHITE);
        self.paint_opener_badge(ui, rec, crate::art::file_page_rect(thumb_box), true, false);
    }

    pub(super) fn ui_icon_grid_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        {
            let tab = &self.search_tabs[self.active_search_tab];
            crate::anim::mark_location(ctx, &format!("{:?}", tab.location));
        }
        let (base_w, base_h, base_thumb_h) = self.config.view_mode.base_card_dims();
        let scale = self.config.thumb_scale.clamp(0.55, 2.2);
        let card_w = (base_w * scale).clamp(105.0, 520.0);
        let thumb_h = (base_thumb_h * scale).clamp(48.0, 320.0);
        // [Claude] 1.0.20: a larger file list font gets taller cards, so two name lines still fit.
        let fs = theme::file_font_size(ui.ctx());
        let name_extra = ui.fonts(|f| {
            let line = |size: f32| f.row_height(&egui::FontId::new(size, theme::files_family()));
            2.0 * (line(fs * SMALL) - line(15.0 * SMALL)).max(0.0)
        });
        let card_h = (base_h * scale).clamp(96.0, 420.0) + name_extra;
        let spacing = 8.0;
        let row_step = card_h + spacing;
        let cols = ((ui.available_width() / (card_w + spacing)).floor() as usize).max(1);
        self.last_grid_cols = cols;

        let mut actions: Vec<ItemAction> = Vec::new();
        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut out_metrics: Option<(f32, f32)> = None;

        if self.config.group_by == GroupBy::None {
            let total_items = self.search_tabs[self.active_search_tab].results.len();
            let total_rows = (total_items + cols - 1) / cols;

            ui.push_id("icon_grid_flat", |ui| {
                let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(y) = restore_y {
                    scroll = scroll.vertical_scroll_offset(y);
                }
                let out = scroll.show_rows(ui, row_step, total_rows, |ui, row_range| {
                    scroll_bg = Some(ui.interact(
                        ui.clip_rect(),
                        ui.id().with("scroll_bg_ctx"),
                        egui::Sense::click_and_drag(),
                    ));
                    for row_idx in row_range {
                        ui.horizontal(|ui| {
                            for col_idx in 0..cols {
                                let idx = row_idx * cols + col_idx;
                                if idx >= total_items {
                                    break;
                                }
                                let rec =
                                    self.search_tabs[self.active_search_tab].results[idx].clone();
                                let is_sel = self.search_tabs[self.active_search_tab]
                                    .selected_paths
                                    .contains(&rec.path);
                                let is_cut = cut_set.contains(&rec.path);
                                self.render_icon_card(
                                    ctx,
                                    ui,
                                    idx,
                                    &rec,
                                    is_sel,
                                    is_cut,
                                    show_ext,
                                    card_w,
                                    card_h,
                                    thumb_h,
                                    &selected_snapshot,
                                    &pinned_snapshot,
                                    &mut probe_queue,
                                    &mut actions,
                                );
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
                out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
            });
        } else {
            let groups = group_results(
                &self.search_tabs[self.active_search_tab].results,
                self.config.group_by,
            );
            let group_by = self.config.group_by;
            ui.push_id("icon_grid_grouped", |ui| {
                let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(y) = restore_y {
                    scroll = scroll.vertical_scroll_offset(y);
                }
                let out = scroll.show(ui, |ui| {
                    scroll_bg = Some(ui.interact(
                        ui.clip_rect(),
                        ui.id().with("scroll_bg_ctx"),
                        egui::Sense::click_and_drag(),
                    ));
                    for (group_name, indices) in groups {
                        let header = format!("{} ({})", group_name, indices.len());
                        let fold_key = group_fold_key(group_by, &group_name);
                        let fold_open = self.config.is_section_open(&fold_key, true);
                        let fold = egui::CollapsingHeader::new(RichText::new(header).strong())
                            .id_salt(&fold_key)
                            .open(Some(fold_open))
                            .show(ui, |ui| {
                                for chunk in indices.chunks(cols) {
                                    ui.horizontal(|ui| {
                                        for &idx in chunk {
                                            let rec = self.search_tabs[self.active_search_tab]
                                                .results[idx]
                                                .clone();
                                            let is_sel = self.search_tabs[self.active_search_tab]
                                                .selected_paths
                                                .contains(&rec.path);
                                            let is_cut = cut_set.contains(&rec.path);
                                            self.render_icon_card(
                                                ctx,
                                                ui,
                                                idx,
                                                &rec,
                                                is_sel,
                                                is_cut,
                                                show_ext,
                                                card_w,
                                                card_h,
                                                thumb_h,
                                                &selected_snapshot,
                                                &pinned_snapshot,
                                                &mut probe_queue,
                                                &mut actions,
                                            );
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                            });
                        if fold.header_response.clicked() {
                            self.config.remember_section(&fold_key, !fold_open);
                            ui.ctx().request_repaint();
                        }
                    }
                });
                out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
            });
        }

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = if self.config.group_by == GroupBy::None {
                self.selected_index().map(|i| {
                    let r = i / cols;
                    (r as f32 * row_step, (r + 1) as f32 * row_step)
                })
            } else {
                None
            };
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        for file in probe_queue {
            self.request_video_probe(&file);
        }
        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_icon_card(
        &mut self,
        ctx: &Context,
        ui: &mut egui::Ui,
        idx: usize,
        rec: &FileRecord,
        is_selected: bool,
        is_cut: bool,
        show_ext: bool,
        card_w: f32,
        card_h: f32,
        thumb_h: f32,
        selected_snapshot: &[String],
        pinned_snapshot: &[String],
        probe_queue: &mut Vec<FileRecord>,
        actions: &mut Vec<ItemAction>,
    ) {
        let (card_rect, card_resp) =
            ui.allocate_exact_size(Vec2::new(card_w, card_h), egui::Sense::click_and_drag());
        let card_resp = card_resp.on_hover_text(&rec.path);
        let mut cb_rect: Option<egui::Rect> = None;

        let is_editing = self
            .inline_rename
            .as_ref()
            .is_some_and(|(p, _)| p.eq_ignore_ascii_case(&rec.path));
        let anim_cfg = self.config.anim.clone();
        let anim_id = egui::Id::new(("card_anim", &rec.path));
        let hover_t = crate::anim::fade(ctx, anim_id.with("hv"), card_resp.hovered(), anim_cfg.hover_fade, &anim_cfg, 0.14);
        let grow_t = if !is_editing && anim_cfg.on(anim_cfg.hover_grow) {
            crate::anim::fade(ctx, anim_id.with("gr"), card_resp.hovered(), true, &anim_cfg, 0.16)
        } else {
            0.0
        };
        let sel_t = crate::anim::fade(ctx, anim_id.with("sel"), is_selected, anim_cfg.select_glow, &anim_cfg, 0.22);
        let sheen_t = if anim_cfg.on(anim_cfg.sheen) {
            ctx.animate_bool_with_time(anim_id.with("sh"), card_resp.hovered(), 0.6 / anim_cfg.speed.clamp(0.25, 4.0))
        } else {
            0.0
        };
        if card_resp.clicked() || card_resp.secondary_clicked() {
            if let Some(p) = card_resp.interact_pointer_pos() {
                crate::anim::ripple_start(ctx, anim_id, p);
            }
        }
        let reveal_t = crate::anim::cascade_t(ctx, idx, &anim_cfg);

        if ui.is_rect_visible(card_rect) {
            if sel_t > 0.0 {
                ui.painter().rect_filled(card_rect, 0.0, theme::bg_selected().gamma_multiply(sel_t));
                if anim_cfg.on(anim_cfg.select_glow) {
                    crate::anim::paint_glow(ui, card_rect, sel_t);
                } else {
                    ui.painter().rect_stroke(card_rect, 0.0, egui::Stroke::new(1.0_f32, theme::accent()));
                }
            }
            if !is_selected && hover_t > 0.0 {
                ui.painter().rect_filled(card_rect, 0.0, theme::bg_hover().gamma_multiply(hover_t));
            }

            if self.config.show_item_checkboxes {
                let r = egui::Rect::from_min_size(
                    egui::pos2(card_rect.left() + 6.0, card_rect.top() + 6.0),
                    Vec2::new(14.0, 14.0),
                );
                cb_rect = self.paint_item_checkbox(ui, r, is_selected, card_resp.hovered());
            }

            let inner = card_rect.shrink(6.0);
            let base_thumb_box = egui::Rect::from_min_size(
                inner.min,
                Vec2::new(inner.width(), thumb_h),
            );
            // Hover grow: the icon swells a little toward the card edge without shifting the name below.
            let thumb_box = base_thumb_box.expand(grow_t * thumb_h * 0.04);

            let preview_path = if rec.category == "video" {
                if rec.thumb_path.is_none()
                    && probe_queue.len() < 3
                    && rec.id > 0
                    && !self.probing_ids.contains(&rec.id)
                    && rec.probe_status.as_deref() != Some("failed")
                {
                    probe_queue.push(rec.clone());
                }
                rec.thumb_path.clone()
            } else if rec.category == "image" || crate::thumbs::is_model(&rec.ext) {
                Some(rec.path.clone())
            } else {
                None
            };

            let thumb_cap = (card_w.max(thumb_h) as u32).clamp(128, 512);
            let mut painted_thumb = false;
            let mut picture_rect = crate::art::file_page_rect(thumb_box);
            if let Some(p) = preview_path {
                if let Some(tex) = self.get_or_load_thumb(&p, thumb_cap) {
                    let img_size = fit_aspect(tex.size_vec2(), thumb_box.size());
                    let img_rect = egui::Rect::from_center_size(thumb_box.center(), img_size);
                    let tint = if is_cut {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 140)
                    } else {
                        Color32::WHITE
                    };
                    ui.painter().image(
                        tex.id(),
                        img_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        tint,
                    );
                    painted_thumb = true;
                    picture_rect = img_rect;
                }
            }

            if !painted_thumb {
                // The icon fills the whole thumbnail area: bigger view = bigger icon.
                let tint = if is_cut {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 140)
                } else {
                    Color32::WHITE
                };
                // [Claude] 1.0.16: a folder shows a picture from inside it on its front.
                if !(rec.is_dir && self.paint_folder_with_cover(ui, &rec, thumb_box, thumb_cap, tint)) {
                    crate::art::paint_item(ui, thumb_box, &rec.name, &rec.ext, &rec.category, rec.is_dir, tint);
                }
            }

            crate::anim::paint_sheen(ui, thumb_box, sheen_t);
            self.paint_opener_badge(ui, rec, picture_rect, !painted_thumb, is_cut);

            // Video duration badge overlay
            if let Some(dur) = rec.duration_sec {
                let dur_str = format_duration(Some(dur));
                let dur_galley = egui::WidgetText::from(
                    RichText::new(dur_str).small().color(Color32::WHITE),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    thumb_box.width(),
                    egui::TextStyle::Body,
                );
                let pill_size = dur_galley.size() + Vec2::new(8.0, 4.0);
                let pill_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        thumb_box.right() - pill_size.x - 4.0,
                        thumb_box.bottom() - pill_size.y - 4.0,
                    ),
                    pill_size,
                );
                ui.painter().rect_filled(
                    pill_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(12, 14, 18, 210),
                );
                ui.painter().galley(
                    pill_rect.min + Vec2::new(4.0, 2.0),
                    dur_galley,
                    Color32::WHITE,
                );
            }

            // Clean two-line wrapped filename anchored to base_thumb_box so hover-grow never jiggles rename.
            let name_top = base_thumb_box.bottom() + 4.0;
            let (name_h, _) = file_line_heights(ui);
            let edit_h = (name_h + 4.0).max(22.0);
            let name_rect = egui::Rect::from_min_max(
                egui::pos2(inner.left(), name_top),
                egui::pos2(inner.right(), inner.bottom().max(name_top + 16.0)),
            );
            if !self.render_inline_rename_at(
                ui,
                egui::Rect::from_min_size(egui::pos2(inner.left(), name_top), Vec2::new(inner.width(), edit_h)),
                &rec.path,
            ) {
                let name_color = if is_cut {
                    theme::text_muted()
                } else {
                    ui.visuals().text_color()
                };
                let disp_name = display_name_for(rec, show_ext);
                let name_galley = egui::WidgetText::from(
                    RichText::new(disp_name).strong().font(theme::file_font(ui.ctx(), SMALL)).color(name_color),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Wrap),
                    inner.width(),
                    egui::TextStyle::Body,
                );
                let name_clip_rect = name_rect.intersect(ui.clip_rect());
                ui.painter()
                    .with_clip_rect(name_clip_rect)
                    .galley(egui::pos2(inner.left(), name_top), name_galley, name_color);
            }
        }

        self.finish_item_interactions(
            ctx,
            ui,
            idx,
            rec,
            card_rect,
            cb_rect,
            &card_resp,
            actions,
        );
        crate::anim::paint_ripple(ui, anim_id, card_rect, &anim_cfg);
        crate::anim::paint_reveal(ui, card_rect.expand(1.0), reveal_t, theme::bg_base());
        attach_item_context_menu(&card_resp, rec, selected_snapshot, pinned_snapshot, actions);
    }
}

/// [Claude] 1.0.20: second-line text in the file views, a step smaller than names.
const SMALL: f32 = 0.87;

/// Heights of a name line and a second line in the file list font.
pub(super) fn file_line_heights(ui: &egui::Ui) -> (f32, f32) {
    let (name, small) = (theme::file_font(ui.ctx(), 1.0), theme::file_font(ui.ctx(), SMALL));
    ui.fonts(|f| (f.row_height(&name) + 2.0, f.row_height(&small) + 2.0))
}
