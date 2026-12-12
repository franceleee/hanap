//! [Claude] 1.0.7: Drives & Settings tab. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_settings_tab(&mut self, ctx: &Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.push_id("settings_scroll", |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Drives & Indexing");
                    ui.label(
                        RichText::new(format!(
                            "Indexed total: {} files  |  {} videos",
                            self.total_files, self.total_videos
                        ))
                        .small()
                        .color(theme::ACCENT_SOFT),
                    );
                    ui.label(
                        RichText::new(
                            "Mark archive drives (like B:\\) as Archive so Hanap keeps them searchable without constantly rescanning or spinning them up.",
                        )
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        if ui.button("🔄 Scan All Active Drives").clicked() {
                            let active: Vec<String> = self
                                .config
                                .drives
                                .iter()
                                .filter(|d| !d.is_archive)
                                .map(|d| d.root_path.clone())
                                .collect();
                            for root in active {
                                self.trigger_scan_drive(root);
                            }
                        }
                        if ui.button("🎬 Scan Video Lengths & Previews").clicked() {
                            self.start_video_batch_probe();
                        }
                    });
                    ui.horizontal(|ui| {
                        self.ui_preview_speed_picker(ui);
                    });

                    ui.add_space(8.0);

                    let mut scan_now: Option<String> = None;
                    let mut remove_idx: Option<usize> = None;
                    let mut changed = false;

                    egui::Grid::new("drives_grid")
                        .spacing([14.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Path").strong());
                            ui.label(RichText::new("Label").strong());
                            ui.label(RichText::new("Archive").strong());
                            ui.label(RichText::new("Live Watch").strong());
                            ui.label(RichText::new("Indexed").strong());
                            ui.label(RichText::new("Actions").strong());
                            ui.end_row();

                            for (idx, drv) in self.config.drives.iter_mut().enumerate() {
                                crate::ui_icons::copy_menu(&ui.label(RichText::new(&drv.root_path).strong()), &[("path", &drv.root_path)]);
                                ui.label(&drv.label);
                                if ui.checkbox(&mut drv.is_archive, "").changed() {
                                    if drv.is_archive {
                                        drv.watch_enabled = false;
                                    }
                                    changed = true;
                                }
                                if ui
                                    .add_enabled(
                                        !drv.is_archive,
                                        egui::Checkbox::new(&mut drv.watch_enabled, ""),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }

                                let stat_text = self
                                    .drive_stats
                                    .iter()
                                    .find(|s| s.root_path == drv.root_path)
                                    .map(|s| {
                                        format!(
                                            "{} files ({})",
                                            s.file_count,
                                            format_bytes(s.total_bytes)
                                        )
                                    })
                                    .unwrap_or_else(|| "Not scanned yet".to_string());
                                ui.label(stat_text);

                                ui.horizontal(|ui| {
                                    if ui.small_button("Scan Now").clicked() {
                                        scan_now = Some(drv.root_path.clone());
                                    }
                                    if ui.small_button("Remove").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                                ui.end_row();
                            }
                        });

                    if let Some(idx) = remove_idx {
                        self.config.drives.remove(idx);
                        changed = true;
                    }
                    if changed {
                        let _ = self.config.save();
                        if let Some(ref db) = self.db {
                            let _ = db.sync_drive_configs(&self.config.drives);
                        }
                        self.restart_watcher();
                        self.refresh_stats();
                    }
                    if let Some(root) = scan_now {
                        self.trigger_scan_drive(root);
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label("Add drive/folder:");
                        { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.new_drive_path)
                                .hint_text(r"e.g. D:\ or E:\Videos")
                                .desired_width(180.0),
                        ); if crate::ui_icons::text_menu(&__r, &mut self.new_drive_path) { __r.mark_changed(); } __r };
                        { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.new_drive_label)
                                .hint_text("Label")
                                .desired_width(120.0),
                        ); if crate::ui_icons::text_menu(&__r, &mut self.new_drive_label) { __r.mark_changed(); } __r };
                        ui.checkbox(&mut self.new_drive_archive, "Archive");
                        if ui.button("Add").clicked() && !self.new_drive_path.trim().is_empty() {
                            let path = self.new_drive_path.trim().to_string();
                            let label = if self.new_drive_label.trim().is_empty() {
                                path.clone()
                            } else {
                                self.new_drive_label.trim().to_string()
                            };
                            self.config.drives.push(DriveConfig {
                                root_path: path,
                                label,
                                is_archive: self.new_drive_archive,
                                watch_enabled: !self.new_drive_archive,
                            });
                            self.new_drive_path.clear();
                            self.new_drive_label.clear();
                            self.new_drive_archive = false;
                            let _ = self.config.save();
                            if let Some(ref db) = self.db {
                                let _ = db.sync_drive_configs(&self.config.drives);
                            }
                            self.restart_watcher();
                            self.refresh_stats();
                        }
                    });

                    ui.add_space(16.0);
                    ui.separator();
                    ui.heading("Appearance & Text Size");
                    ui.label(
                        RichText::new(
                            "Adjust the base font size across file lists, menus, and panels.",
                        )
                        .small()
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        for (label, size) in [
                            ("Compact (13.5)", 13.5_f32),
                            ("Standard (15.0)", 15.0_f32),
                            ("Large (16.5)", 16.5_f32),
                        ] {
                            let selected = (self.config.ui_font_size - size).abs() < 0.25;
                            if ui.selectable_label(selected, label).clicked() {
                                self.config.ui_font_size = size;
                                theme::apply_theme(ctx, size);
                                let _ = self.config.save();
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("Seasonal flourish:");
                        let prev_flourish = self.config.flourish_mode;
                        egui::ComboBox::from_id_salt("settings_flourish_combo")
                            .selected_text(self.config.flourish_mode.label())
                            .show_ui(ui, |ui| {
                                for m in FlourishMode::ALL {
                                    ui.selectable_value(
                                        &mut self.config.flourish_mode,
                                        m,
                                        m.label(),
                                    );
                                }
                            });
                        if self.config.flourish_mode != prev_flourish {
                            let _ = self.config.save();
                        }
                    });

                    ui.add_space(16.0);
                    ui.separator();
                    ui.heading("Behavior");
                    ui.add_space(6.0);
                    if ui
                        .checkbox(&mut self.config.single_click_open, "Open with one click")
                        .on_hover_text("On: one click opens files, folders and drives; Ctrl+click or Shift+click selects. Off: click selects, double-click opens.")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .checkbox(&mut self.config.show_folder_covers, "Show a picture from inside on folders")
                        .on_hover_text("On: a folder shows one picture or video frame from inside it (or from a subfolder one level down) on its front. Right-click a picture and choose Use as Folder Cover to pick it yourself. Archive drives are never read for this. Off: plain folders.")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .checkbox(&mut self.config.reopen_last_tabs, "Reopen the folders that were open last time")
                        .on_hover_text("On: closing windows one at a time brings back the last one closed; when all windows end at once (End task, Windows shutting down, a crash) every window comes back with its own tabs. Off: Hanap starts at This PC. Nothing reopens while another Hanap window is open, or when Hanap is opened at a folder from elsewhere (Win+E, Open in Hanap).")
                        .changed()
                    {
                        let _ = self.config.save();
                    }

                    ui.add_space(16.0);
                    ui.separator();
                    self.ui_folder_view_settings(ui);

                    ui.add_space(16.0);
                    ui.separator();
                    ui.heading("Windows 10 Explorer Integration ('Open in Hanap')");
                    ui.label(
                        RichText::new(
                            "Adds 'Open in Hanap' when you right-click any folder, drive, or folder background in Windows Explorer (no admin rights needed).",
                        )
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if self.context_menu_installed {
                            ui.colored_label(
                                theme::SUCCESS,
                                "✔ 'Open in Hanap' is installed in Windows right-click menu",
                            );
                            if ui.button("Remove from Right-Click Menu").clicked() {
                                match remove_windows_context_menu() {
                                    Ok(msg) => {
                                        self.context_menu_installed = false;
                                        self.status_line = msg;
                                    }
                                    Err(e) => self.status_line = e,
                                }
                            }
                        } else {
                            ui.label("Not installed yet.");
                            if ui.button("➕ Add 'Open in Hanap' to Windows Right-Click Menu").clicked() {
                                match install_windows_context_menu() {
                                    Ok(msg) => {
                                        self.context_menu_installed = true;
                                        self.status_line = msg;
                                    }
                                    Err(e) => self.status_line = e,
                                }
                            }
                        }
                    });

                    ui.add_space(14.0);
                    ui.heading("Animations");
                    {
                        let an = &mut self.config.anim;
                        let mut ch = false;
                        ch |= ui.checkbox(&mut an.enabled, "Animations on").on_hover_text("Master switch. Off = nothing animates and the app only redraws when something changes.").changed();
                        ui.add_enabled_ui(an.enabled, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Speed");
                                for (lab, v) in [("Slow", 0.5_f32), ("Normal", 1.0), ("Fast", 2.0)] {
                                    if ui.selectable_label((an.speed - v).abs() < 0.01, lab).clicked() {
                                        an.speed = v;
                                        ch = true;
                                    }
                                }
                            });
                            ch |= ui.checkbox(&mut an.hover_fade, "Hover fade").changed();
                            ch |= ui.checkbox(&mut an.hover_grow, "Icon grows on hover").changed();
                            ch |= ui.checkbox(&mut an.sheen, "Metal sheen on hover").changed();
                            ch |= ui.checkbox(&mut an.select_glow, "Selection glow").changed();
                            ch |= ui.checkbox(&mut an.ripple, "Click ripple").changed();
                            ch |= ui.checkbox(&mut an.cascade, "Scan-line reveal when a folder opens").changed();
                            ch |= ui.checkbox(&mut an.drive_bars, "Drive bars fill up").changed();
                        });
                        if ch {
                            let _ = self.config.save();
                        }
                    }

                    ui.add_space(14.0);
                    ui.heading("Default File Manager (Replace Windows Explorer for Folders)");
                    ui.label(
                        RichText::new(
                            "Routes Win+E / desktop / shell folder opens directly into Hanap via per-user HKCU registry keys (no admin needed, CLSID/shell: links auto-forward to explorer.exe). Restorable in 1 click.",
                        )
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if self.default_fm_installed {
                            ui.colored_label(
                                theme::SUCCESS,
                                "✔ Hanap is set as your default folder handler",
                            );
                            if ui.button("Restore Windows Explorer Default").clicked() {
                                match restore_windows_explorer_default() {
                                    Ok(msg) => {
                                        self.default_fm_installed = false;
                                        self.status_line = msg;
                                    }
                                    Err(e) => self.status_line = e,
                                }
                            }
                        } else {
                            ui.label("Windows Explorer is currently the default.");
                            if ui.button("🚀 Make Hanap Default File Manager").clicked() {
                                match install_default_file_manager() {
                                    Ok(msg) => {
                                        self.default_fm_installed = true;
                                        self.status_line = msg;
                                    }
                                    Err(e) => self.status_line = e,
                                }
                            }
                        }
                    });

                    ui.add_space(16.0);
                    ui.separator();
                    ui.heading("Storage & Video Tools (Never uses C:\\ by default)");
                    ui.add_space(6.0);

                    egui::Grid::new("paths_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Database & Thumbnail Cache folder:");
                            { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.config.data_dir)
                                    .desired_width(360.0),
                            ); if crate::ui_icons::text_menu(&__r, &mut self.config.data_dir) { __r.mark_changed(); } __r };
                            ui.end_row();

                            ui.label("FFmpeg / FFprobe folder (optional):");
                            { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.config.ffmpeg_dir)
                                    .hint_text(r"Leave blank for PATH, or e.g. E:\dev\Programs\ffmpeg\bin")
                                    .desired_width(360.0),
                            ); if crate::ui_icons::text_menu(&__r, &mut self.config.ffmpeg_dir) { __r.mark_changed(); } __r };
                            ui.end_row();
                        });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let ff_ok = self.ffmpeg_status.0 && self.ffmpeg_status.1;
                        let ff_text = if ff_ok {
                            "✔ FFmpeg & FFprobe detected (video lengths + single-frame previews ready)"
                        } else {
                            "⚠ FFmpeg/FFprobe not found yet (set folder above or add to PATH)"
                        };
                        ui.colored_label(
                            if ff_ok {
                                theme::SUCCESS
                            } else {
                                theme::WARNING
                            },
                            ff_text,
                        );
                    });

                    ui.add_space(8.0);
                    let save_clicked = ui.button("💾 Save Settings & Re-check Tools").clicked();
                    if save_clicked && self.config.data_dir.trim().is_empty() {
                        self.status_line = "Not saved: the Database & Thumbnail Cache folder can't be empty.".to_string();
                    } else if save_clicked {
                        let _ = self.config.ensure_data_dirs();
                        let _ = self.config.save();
                        self.ffmpeg_status = check_ffmpeg_available(&self.config.ffmpeg_dir);
                        if let Ok(d) = Database::open(&self.config.db_path()) {
                            let _ = d.sync_drive_configs(&self.config.drives);
                            self.db = Some(d);
                        }
                        self.refresh_stats();
                        self.mark_all_tabs_dirty();
                        self.refresh_active_tab();
                        self.status_line = "Settings saved.".to_string();
                    }
                });
            });
        });
    }
}
