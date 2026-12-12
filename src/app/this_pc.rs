//! [Claude] 1.0.7: This PC view and the empty-space right-click menu. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_this_pc_view(&mut self, ui: &mut egui::Ui) {
        let mut open_folder: Option<String> = None;
        let mut open_new_tab: Option<String> = None;
        let mut scan_drive: Option<String> = None;
        let mut open_in_win_explorer: Option<String> = None;
        let mut open_props: Option<String> = None;

        if !ui.ctx().wants_keyboard_input()
            && ui.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::Enter))
        {
            if let Some(ref sel) = self.selected_drive_root {
                open_folder = Some(sel.clone());
            }
        }

        let known = self.known_folders.clone();
        let sys_drives = self.system_drives.clone();

        // Include any configured offline archive drives that are not currently mounted
        let mut offline_configs: Vec<DriveConfig> = Vec::new();
        for cfg in &self.config.drives {
            let norm = normalize_windows_path(&cfg.root_path);
            if !sys_drives
                .iter()
                .any(|d| d.root_path.eq_ignore_ascii_case(&norm))
            {
                offline_configs.push(cfg.clone());
            }
        }

        let mut scroll_bg: Option<egui::Response> = None;
        ui.push_id("this_pc_scroll", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    scroll_bg = Some(ui.interact(
                        ui.clip_rect(),
                        ui.id().with("this_pc_scroll_bg"),
                        egui::Sense::click(),
                    ));
                    ui.add_space(6.0);

                    // 1. Folders section (plus Recycle Bin)
                    let mut open_recycle = false;
                    if !known.is_empty() || cfg!(windows) {
                        let folders_open = self.config.is_section_open("thispc:folders", true);
                        let fold = egui::CollapsingHeader::new(
                            RichText::new(format!(
                                "Folders ({})",
                                known.len() + usize::from(cfg!(windows))
                            ))
                            .strong(),
                        )
                        .id_salt("thispc:folders")
                        .open(Some(folders_open))
                        .show(ui, |ui| {
                            let card_w = 210.0;
                            let cols = ((ui.available_width() / (card_w + 10.0)).floor() as usize).max(1);
                            for chunk in known.chunks(cols) {
                                ui.horizontal(|ui| {
                                    for kf in chunk {
                                        let is_sel = self.selected_drive_root.as_deref()
                                            == Some(kf.path.as_str());
                                        let (fill, stroke) = if is_sel {
                                            (theme::BG_SELECTED, egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE))
                                        } else {
                                            (Color32::TRANSPARENT, egui::Stroke::NONE)
                                        };
                                        let frame_resp = egui::Frame::none()
                                            .fill(fill)
                                            .rounding(0.0)
                                            .stroke(stroke)
                                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                            .show(ui, |ui| {
                                                ui.set_width(card_w - 20.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(kf.icon).size(22.0));
                                                    ui.vertical(|ui| {
                                                        ui.label(RichText::new(&kf.name).strong());
                                                        ui.label(
                                                            RichText::new(truncate_str(&kf.path, 24))
                                                                .small()
                                                                .color(Color32::GRAY),
                                                        );
                                                    });
                                                });
                                            })
                                            .response;
                                        let resp = ui.interact(
                                            frame_resp.rect,
                                            ui.id().with(("this_pc_folder", &kf.path)),
                                            egui::Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                            if !is_sel {
                                                ui.painter().rect_filled(
                                                    frame_resp.rect,
                                                    0.0,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                                );
                                            }
                                        }
                                        if resp.clicked() {
                                            self.selected_drive_root = Some(kf.path.clone());
                                        }
                                        if self.open_click(&resp) {
                                            open_folder = Some(kf.path.clone());
                                        }
                                        if resp.middle_clicked() {
                                            open_new_tab = Some(kf.path.clone());
                                        }
                                        resp.context_menu(|ui| {
                                            if ui.button("▶ Open").clicked() {
                                                open_folder = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("➕ Open in New Tab").clicked() {
                                                open_new_tab = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("📂 Open in Windows Explorer").clicked() {
                                                open_in_win_explorer = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("ℹ Properties").clicked() {
                                                open_props = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                        });
                                    }
                                });
                                ui.add_space(6.0);
                            }

                            if cfg!(windows) {
                                let rb_resp = egui::Frame::none()
                                    .fill(Color32::TRANSPARENT)
                                    .rounding(0.0)
                                    .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                    .show(ui, |ui| {
                                        ui.set_width(card_w - 20.0);
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new("🗑").size(22.0));
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new("Recycle Bin").strong());
                                                ui.label(
                                                    RichText::new("Windows Recycle Bin")
                                                        .small()
                                                        .color(Color32::GRAY),
                                                );
                                            });
                                        });
                                    })
                                    .response;
                                let rb_click = ui.interact(
                                    rb_resp.rect,
                                    ui.id().with("this_pc_recycle_bin"),
                                    egui::Sense::click(),
                                );
                                if rb_click.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    ui.painter().rect_filled(
                                        rb_resp.rect,
                                        0.0,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                    );
                                }
                                if self.open_click(&rb_click) {
                                    open_recycle = true;
                                }
                                rb_click.context_menu(|ui| {
                                    if ui.button("▶ Open Recycle Bin").clicked() {
                                        open_recycle = true;
                                        ui.close_menu();
                                    }
                                });
                            }
                        });
                        if fold.header_response.clicked() {
                            self.config.remember_section("thispc:folders", !folders_open);
                            ui.ctx().request_repaint();
                        }
                    }
                    if open_recycle {
                        if let Err(e) = open_recycle_bin() {
                            self.status_line = e;
                        }
                    }

                    ui.add_space(8.0);

                    // 2. Devices and drives section
                    let total_drives = sys_drives.len() + offline_configs.len();
                    let drives_open = self.config.is_section_open("thispc:drives", true);
                    let fold = egui::CollapsingHeader::new(
                        RichText::new(format!("Devices and drives ({})", total_drives)).strong(),
                    )
                    .id_salt("thispc:drives")
                    .open(Some(drives_open))
                    .show(ui, |ui| {
                        let card_w = 275.0;
                        let cols = ((ui.available_width() / (card_w + 10.0)).floor() as usize).max(1);
                        for chunk in sys_drives.chunks(cols) {
                            ui.horizontal(|ui| {
                                for drv in chunk {
                                    let is_sel = self.selected_drive_root.as_deref()
                                        == Some(drv.root_path.as_str());
                                    let fill = if is_sel {
                                        theme::BG_SELECTED
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    let indexed_cnt = self
                                        .drive_stats
                                        .iter()
                                        .find(|s| {
                                            normalize_windows_path(&s.root_path)
                                                .eq_ignore_ascii_case(&drv.root_path)
                                        })
                                        .map(|s| s.file_count);
                                    let is_arch = self
                                        .config
                                        .drives
                                        .iter()
                                        .any(|c| {
                                            c.is_archive
                                                && normalize_windows_path(&c.root_path)
                                                    .eq_ignore_ascii_case(&drv.root_path)
                                        });

                                    let frame_resp = egui::Frame::none()
                                        .fill(fill)
                                        .rounding(0.0)
                                        .stroke(if is_sel {
                                            egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE)
                                        } else {
                                            egui::Stroke::NONE
                                        })
                                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.set_width(card_w - 20.0);
                                            ui.horizontal(|ui| {
                                                {
                                                    let full = drv.is_ready && drv.total_bytes > 0
                                                        && (drv.used_bytes() as f32 / drv.total_bytes as f32) >= 0.90;
                                                    let art = if !drv.is_ready {
                                                        crate::art::Art::DriveOffline
                                                    } else if full {
                                                        crate::art::Art::DriveRed
                                                    } else {
                                                        crate::art::Art::DriveGray
                                                    };
                                                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(52.0), egui::Sense::hover());
                                                    if !crate::art::paint_art(ui, art, ir, Color32::WHITE) {
                                                        ui.painter().text(ir.center(), egui::Align2::CENTER_CENTER, drv.kind.icon(), egui::FontId::proportional(26.0), theme::TEXT_PRIMARY);
                                                    }
                                                }
                                                ui.vertical(|ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(drv.display_name()).strong(),
                                                        );
                                                        if is_arch {
                                                            ui.label(
                                                                RichText::new("Archive")
                                                                    .small()
                                                                    .color(Color32::from_rgb(255, 195, 100)),
                                                            );
                                                        }
                                                    });

                                                    if drv.is_ready && drv.total_bytes > 0 {
                                                        let frac = (drv.used_bytes() as f32
                                                            / drv.total_bytes as f32)
                                                            .clamp(0.0, 1.0);
                                                        let bar_color = if frac >= 0.90 {
                                                            Color32::from_rgb(224, 82, 82)
                                                        } else {
                                                            Color32::from_rgb(64, 190, 96)
                                                        };
                                                        let anim_cfg = self.config.anim.clone();
                                                        let frac = crate::anim::value(
                                                            ui.ctx(),
                                                            egui::Id::new(("drive_bar", &drv.root_path)),
                                                            frac,
                                                            anim_cfg.drive_bars,
                                                            &anim_cfg,
                                                            0.7,
                                                        );
                                                        let (bar_rect, _) = ui.allocate_exact_size(
                                                            Vec2::new(card_w - 72.0, 10.0),
                                                            egui::Sense::hover(),
                                                        );
                                                        ui.painter().rect_filled(
                                                            bar_rect,
                                                            0.0,
                                                            Color32::from_rgb(48, 52, 62),
                                                        );
                                                        let filled_w = (bar_rect.width() * frac).max(2.0);
                                                        let filled_rect = egui::Rect::from_min_size(
                                                            bar_rect.min,
                                                            Vec2::new(filled_w, bar_rect.height()),
                                                        );
                                                        ui.painter().rect_filled(filled_rect, 0.0, bar_color);

                                                        ui.label(
                                                            RichText::new(format!(
                                                                "{} free of {}",
                                                                format_bytes(drv.free_bytes as i64),
                                                                format_bytes(drv.total_bytes as i64)
                                                            ))
                                                            .small()
                                                            .color(Color32::LIGHT_GRAY),
                                                        );
                                                    } else {
                                                        ui.label(
                                                            RichText::new("Drive not ready")
                                                                .small()
                                                                .color(Color32::GRAY),
                                                        );
                                                    }

                                                    if let Some(cnt) = indexed_cnt {
                                                        if cnt > 0 {
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "{} indexed in Hanap",
                                                                    cnt
                                                                ))
                                                                .small()
                                                                .color(Color32::from_rgb(130, 215, 255)),
                                                            );
                                                        }
                                                    }
                                                });
                                            });
                                        })
                                        .response;

                                    let resp = ui.interact(
                                        frame_resp.rect,
                                        ui.id().with(("this_pc_drive", &drv.root_path)),
                                        egui::Sense::click(),
                                    );
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        if !is_sel {
                                            ui.painter().rect_filled(
                                                frame_resp.rect,
                                                0.0,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                            );
                                        }
                                    }
                                    if resp.clicked() {
                                        self.selected_drive_root = Some(drv.root_path.clone());
                                    }
                                    if self.open_click(&resp) {
                                        open_folder = Some(drv.root_path.clone());
                                    }
                                    if resp.middle_clicked() {
                                        open_new_tab = Some(drv.root_path.clone());
                                    }
                                    resp.context_menu(|ui| {
                                        if ui.button("▶ Open").clicked() {
                                            open_folder = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("➕ Open in New Tab").clicked() {
                                            open_new_tab = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.button("🔄 Scan in Hanap").clicked() {
                                            scan_drive = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("📂 Open in Windows Explorer").clicked() {
                                            open_in_win_explorer = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("ℹ Properties").clicked() {
                                            open_props = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                    });
                                }
                            });
                            ui.add_space(6.0);
                        }

                        if !offline_configs.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for cfg in &offline_configs {
                                    let norm = normalize_windows_path(&cfg.root_path);
                                    let is_sel = self.selected_drive_root.as_deref()
                                        == Some(norm.as_str());
                                    let frame_resp = egui::Frame::none()
                                        .fill(if is_sel {
                                            theme::BG_SELECTED
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .rounding(0.0)
                                        .stroke(if is_sel {
                                            egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE)
                                        } else {
                                            egui::Stroke::NONE
                                        })
                                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.set_width(card_w - 20.0);
                                            ui.label(
                                                RichText::new(format!("📦 {} ({})", cfg.label, norm))
                                                    .strong(),
                                            );
                                            ui.label(
                                                RichText::new("Offline — browse cached SQLite index")
                                                    .small()
                                                    .color(Color32::from_rgb(255, 195, 100)),
                                            );
                                        })
                                        .response;
                                    let resp = ui.interact(
                                        frame_resp.rect,
                                        ui.id().with(("this_pc_offline", &norm)),
                                        egui::Sense::click(),
                                    );
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if self.open_click(&resp) {
                                        open_folder = Some(norm.clone());
                                    }
                                    if resp.clicked() {
                                        self.selected_drive_root = Some(norm.clone());
                                    }
                                    resp.context_menu(|ui| {
                                        if ui.button("▶ Open").clicked() {
                                            open_folder = Some(norm.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("➕ Open in New Tab").clicked() {
                                            open_new_tab = Some(norm.clone());
                                            ui.close_menu();
                                        }
                                    });
                                }
                            });
                        }
                    });
                    if fold.header_response.clicked() {
                        self.config.remember_section("thispc:drives", !drives_open);
                        ui.ctx().request_repaint();
                    }
                });
        });

        if let Some(bg) = scroll_bg {
            if bg.clicked() {
                self.selected_drive_root = None;
            }
            self.attach_background_context_menu(&bg);
        }

        if let Some(f) = open_folder {
            self.navigate_active_tab(TabLocation::Folder(f), true);
        }
        if let Some(f) = open_new_tab {
            self.open_new_explorer_tab(TabLocation::Folder(f));
        }
        if let Some(d) = scan_drive {
            self.trigger_scan_drive(d);
        }
        if let Some(p) = open_in_win_explorer {
            let _ = open_file(&p);
        }
        if let Some(p) = open_props {
            if let Err(e) = open_properties_dialog(&p) {
                self.status_line = e;
            }
        }
    }

    pub(super) fn attach_background_context_menu(&mut self, resp: &egui::Response) {
        let in_folder = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string());
        let has_clip = self.clipboard_holds_files();

        let mut new_view: Option<ViewMode> = None;
        let mut toggle_checkboxes = false;
        let mut new_sort: Option<ColumnId> = None;
        let mut new_sort_order: Option<SortOrder> = None;
        let mut new_group: Option<GroupBy> = None;
        let mut do_refresh = false;
        let mut do_paste: Option<String> = None;
        let mut do_new_folder = false;
        let mut do_new_txt = false;
        let mut do_pin: Option<String> = None;
        let mut do_scan: Option<String> = None;
        let mut do_win_exp: Option<String> = None;
        let mut do_ps: Option<String> = None;
        let mut do_win_menu: Option<String> = None;
        let mut do_toggle_own: Option<String> = None;

        resp.context_menu(|ui| {
            ui.menu_button("👁 View", |ui| {
                for vm in ViewMode::ALL {
                    if ui
                        .selectable_label(self.config.view_mode == vm, vm.label())
                        .clicked()
                    {
                        new_view = Some(vm);
                        ui.close_menu();
                    }
                }
                ui.separator();
                let mut cb = self.config.show_item_checkboxes;
                if ui.checkbox(&mut cb, "Item check boxes").changed() {
                    toggle_checkboxes = true;
                    ui.close_menu();
                }
                if let Some(ref dir) = in_folder {
                    ui.separator();
                    if ui
                        .selectable_label(has_own_view(ui.ctx(), dir), "Own view for this folder")
                        .on_hover_text("On: this folder keeps its own view. Off: it uses the universal view, like every folder.")
                        .clicked()
                    {
                        do_toggle_own = Some(dir.clone());
                        ui.close_menu();
                    }
                }
            });
            ui.menu_button("↕ Sort by", |ui| {
                let cur_sort = self.search_tabs[self.active_search_tab].query.sort_field;
                let cur_order = self.search_tabs[self.active_search_tab].query.sort_order;
                for sf in ColumnId::ALL {
                    if ui.selectable_label(cur_sort == sf, sf.label()).clicked() {
                        new_sort = Some(sf);
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui
                    .selectable_label(cur_order == SortOrder::Asc, "↑ Ascending")
                    .clicked()
                {
                    new_sort_order = Some(SortOrder::Asc);
                    ui.close_menu();
                }
                if ui
                    .selectable_label(cur_order == SortOrder::Desc, "↓ Descending")
                    .clicked()
                {
                    new_sort_order = Some(SortOrder::Desc);
                    ui.close_menu();
                }
            });
            ui.menu_button("🗂 Group by", |ui| {
                for gb in GroupBy::ALL {
                    if ui
                        .selectable_label(self.config.group_by == gb, gb.label())
                        .clicked()
                    {
                        new_group = Some(gb);
                        ui.close_menu();
                    }
                }
            });
            if ui.button("⟳ Refresh (F5)").clicked() {
                do_refresh = true;
                ui.close_menu();
            }

            if let Some(ref dir) = in_folder {
                ui.separator();
                if ui
                    .add_enabled(has_clip, egui::Button::new("📌 Paste (Ctrl+V)"))
                    .clicked()
                {
                    do_paste = Some(dir.clone());
                    ui.close_menu();
                }
                ui.menu_button("➕ New", |ui| {
                    if ui.button("📁 Folder (Ctrl+Shift+N)").clicked() {
                        do_new_folder = true;
                        ui.close_menu();
                    }
                    if ui.button("📄 Text Document").clicked() {
                        do_new_txt = true;
                        ui.close_menu();
                    }
                });
                ui.separator();
                if ui.button("📌 Pin Folder to Quick Access").clicked() {
                    do_pin = Some(dir.clone());
                    ui.close_menu();
                }
                if ui.button("🔄 Scan Folder in Hanap").clicked() {
                    do_scan = Some(dir.clone());
                    ui.close_menu();
                }
                if ui.button("📂 Open in Windows Explorer").clicked() {
                    do_win_exp = Some(dir.clone());
                    ui.close_menu();
                }
                if ui.button("💻 Open PowerShell Here").clicked() {
                    do_ps = Some(dir.clone());
                    ui.close_menu();
                }
                if cfg!(windows) && ui.button("⋯ More Windows options").clicked() {
                    do_win_menu = Some(dir.clone());
                    ui.close_menu();
                }
            }
        });

        if let Some(vm) = new_view {
            self.config.view_mode = vm;
            let _ = self.config.save();
        }
        if let Some(dir) = do_toggle_own {
            self.toggle_own_view(&dir);
        }
        if toggle_checkboxes {
            self.config.show_item_checkboxes = !self.config.show_item_checkboxes;
            let _ = self.config.save();
        }
        if let Some(sf) = new_sort {
            self.toggle_sort_column(sf);
        }
        if let Some(ord) = new_sort_order {
            let tab = &mut self.search_tabs[self.active_search_tab];
            tab.query.sort_order = ord;
            tab.dirty = true;
        }
        if let Some(gb) = new_group {
            self.config.group_by = gb;
            let _ = self.config.save();
        }
        if do_refresh {
            self.request_drives();
            self.tree_children_cache.clear();
            self.folder_sizes.invalidate();
            self.invalidate_covers();
            self.refresh_active_tab();
        }
        if let Some(dir) = do_paste {
            let ctx_copy = resp.ctx.clone();
            self.handle_item_actions(&ctx_copy, vec![ItemAction::PasteInto(dir)]);
        }
        if do_new_folder {
            self.create_folder_in_active_dir();
        }
        if do_new_txt {
            self.create_text_file_in_active_dir();
        }
        if let Some(dir) = do_pin {
            let ctx_copy = resp.ctx.clone();
            self.handle_item_actions(&ctx_copy, vec![ItemAction::PinFolder(dir)]);
        }
        if let Some(dir) = do_scan {
            self.trigger_scan_drive(dir);
        }
        if let Some(dir) = do_win_exp {
            let _ = open_file(&dir);
        }
        if let Some(dir) = do_win_menu {
            self.show_windows_background_menu(dir);
        }
        if let Some(dir) = do_ps {
            if let Err(e) = open_terminal_here(&dir) {
                self.status_line = e;
            }
        }
    }
}
