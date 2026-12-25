//! [Claude] 1.0.7: This PC view. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_this_pc_view(&mut self, ui: &mut egui::Ui) {
        let mut open_folder: Option<String> = None;
        let mut open_new_tab: Option<String> = None;

        self.drive_keys(ui);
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
                                            (theme::bg_selected(), egui::Stroke::new(1.0_f32, theme::border_active()))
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
                                                                .color(theme::text_muted()),
                                                        );
                                                    });
                                                });
                                            })
                                            .response;
                                        let resp = ui.interact(
                                            frame_resp.rect,
                                            ui.id().with(("this_pc_folder", &kf.name)),
                                            egui::Sense::click(),
                                        );
                                        self.drop_spots.push(folder_spot(ui, resp.rect, &kf.path));
                                        if resp.hovered() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                            if !is_sel {
                                                ui.painter().rect_filled(
                                                    frame_resp.rect,
                                                    0.0,
                                                    theme::bg_hover(),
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
                                        folder_menu(&resp, &kf.path, &self.drive_cmds);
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
                                                        .color(theme::text_muted()),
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
                                self.drop_spots.push(Spot {
                                    rect: rb_click.rect.intersect(ui.clip_rect()),
                                    place: Place::RecycleBin,
                                    on_top: false,
                                });
                                if rb_click.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    ui.painter().rect_filled(
                                        rb_resp.rect,
                                        0.0,
                                        theme::bg_hover(),
                                    );
                                }
                                if self.open_click(&rb_click) {
                                    open_recycle = true;
                                }
                                rb_click.context_menu(|ui| {
                                    theme::menu_look(ui);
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
                                        theme::bg_selected()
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
                                            egui::Stroke::new(1.0_f32, theme::border_active())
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
                                                    let art = if !drv.is_ready && !drv.no_media {
                                                        crate::art::Art::DriveOffline
                                                    } else if full {
                                                        crate::art::Art::DriveRed
                                                    } else {
                                                        crate::art::Art::DriveGray
                                                    };
                                                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(52.0), egui::Sense::hover());
                                                    if !crate::art::paint_art(ui, art, ir, Color32::WHITE) {
                                                        ui.painter().text(ir.center(), egui::Align2::CENTER_CENTER, drv.kind.icon(), egui::FontId::proportional(26.0), theme::text_primary());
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
                                                                    .color(theme::warning()),
                                                            );
                                                        }
                                                    });

                                                    if drv.is_ready && drv.total_bytes > 0 {
                                                        let frac = (drv.used_bytes() as f32
                                                            / drv.total_bytes as f32)
                                                            .clamp(0.0, 1.0);
                                                        let bar_color = if frac >= 0.90 {
                                                            theme::danger()
                                                        } else {
                                                            theme::success()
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
                                                            theme::border_subtle(),
                                                        );
                                                        let filled_w = (bar_rect.width() * frac).max(2.0);
                                                        let filled_rect = egui::Rect::from_min_size(
                                                            bar_rect.min,
                                                            Vec2::new(filled_w, bar_rect.height()),
                                                        );
                                                        ui.painter().rect_filled(filled_rect, 0.0, bar_color);

                                                        ui.label(
                                                            RichText::new(if self.ejecting.contains(&drv.root_path) {
                                                                "Ejecting...".to_string()
                                                            } else {
                                                                format!(
                                                                    "{} free of {}",
                                                                    format_bytes(drv.free_bytes as i64),
                                                                    format_bytes(drv.total_bytes as i64)
                                                                )
                                                            })
                                                            .small()
                                                            .color(theme::text_secondary()),
                                                        );
                                                    } else {
                                                        ui.label(
                                                            RichText::new(drv.empty_text())
                                                                .small()
                                                                .color(theme::text_muted()),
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
                                                                .color(theme::accent_soft()),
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
                                    self.drop_spots.push(folder_spot(ui, resp.rect, &drv.root_path));
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        if !is_sel {
                                            ui.painter().rect_filled(
                                                frame_resp.rect,
                                                0.0,
                                                theme::bg_hover(),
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
                                    folder_menu(&resp, &drv.root_path, &self.drive_cmds);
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
                                            theme::bg_selected()
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .rounding(0.0)
                                        .stroke(if is_sel {
                                            egui::Stroke::new(1.0_f32, theme::border_active())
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
                                                    .color(theme::warning()),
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
                                    folder_menu(&resp, &norm, &self.drive_cmds);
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
            if right_clicked(&bg) {
                self.selected_drive_root = None;
                self.show_background_menu();
            }
        }

        if let Some(f) = open_folder {
            self.navigate_active_tab(TabLocation::Folder(f), true);
        }
        if let Some(f) = open_new_tab {
            self.open_new_explorer_tab(TabLocation::Folder(f));
        }
    }
}
