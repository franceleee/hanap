//! [Claude] 1.0.7: Duplicates tab. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_duplicates_tab(&mut self, ctx: &Context) {
        let total_wasted: i64 = self.duplicate_groups.iter().map(|g| g.wasted_bytes()).sum();

        egui::TopBottomPanel::top("dup_controls").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Min file size (KB):");
                ui.add(egui::DragValue::new(&mut self.config.duplicate_min_kb).range(1..=1_048_576));

                if self.dup_scanning {
                    // The Scan button becomes Pause / Resume in the same spot; Stop sits beside it.
                    let paused = self.dup_pause.load(AtomicOrdering::Relaxed);
                    let stopping = self.dup_cancel.load(AtomicOrdering::Relaxed);
                    let label = if paused { "▶ Resume scan" } else { "⏸ Pause scan" };
                    if ui.add_enabled(!stopping, egui::Button::new(label)).clicked() {
                        self.dup_pause.store(!paused, AtomicOrdering::Relaxed);
                        self.status_line = if paused {
                            "Duplicate scan resumed.".to_string()
                        } else {
                            "Duplicate scan paused.".to_string()
                        };
                    }
                    if ui
                        .add_enabled(!stopping, egui::Button::new("⏹ Stop"))
                        .on_hover_text("Stop the scan and keep the matches confirmed so far")
                        .clicked()
                    {
                        self.dup_cancel.store(true, AtomicOrdering::Relaxed);
                        self.dup_pause.store(false, AtomicOrdering::Relaxed);
                        self.status_line = "Stopping duplicate scan...".to_string();
                    }
                } else if ui.button("🔍 Scan for Exact Duplicates").clicked() {
                    let _ = self.config.save();
                    self.dup_scanning = true;
                    self.dup_progress_text = "Starting duplicate scan...".to_string();
                    self.dup_progress_frac = 0.0;
                    // Fresh flags per run so a finished scan's Stop can never affect the next one.
                    self.dup_pause = Arc::new(AtomicBool::new(false));
                    self.dup_cancel = Arc::new(AtomicBool::new(false));
                    run_duplicate_scan_in_background(
                        self.config.db_path(),
                        self.config.duplicate_min_kb,
                        self.config.duplicate_excluded_folders.clone(),
                        self.dup_pause.clone(),
                        self.dup_cancel.clone(),
                        self.bg_tx.clone(),
                    );
                }

                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} groups  •  {} recoverable",
                        self.duplicate_groups.len(),
                        format_bytes(total_wasted)
                    ))
                    .strong(),
                );
            });
            if self.dup_scanning {
                // Big, plain-view progress while a scan runs.
                let paused = self.dup_pause.load(AtomicOrdering::Relaxed);
                let stopping = self.dup_cancel.load(AtomicOrdering::Relaxed);
                let text = if stopping {
                    "Stopping...".to_string()
                } else if paused {
                    format!("Paused  •  {}", self.dup_progress_text)
                } else {
                    self.dup_progress_text.clone()
                };
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(self.dup_progress_frac)
                        .text(RichText::new(text).strong().size(16.0))
                        .animate(!paused && !stopping),
                );
            }
            self.ui_duplicate_exclusions(ui);
            ui.add_space(4.0);
        });

        egui::SidePanel::left("dup_groups_list")
            .resizable(true)
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.heading("Duplicate Groups");
                ui.separator();

                if self.duplicate_groups.is_empty() {
                    ui.label("No duplicates loaded yet. Click 'Scan for Exact Duplicates' above.");
                    return;
                }

                ui.push_id("dup_group_scroll", |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (idx, group) in self.duplicate_groups.iter().enumerate() {
                                let selected = self.selected_dup_group == Some(idx);
                                let first_name = group
                                    .files
                                    .first()
                                    .map(|f| f.name.as_str())
                                    .unwrap_or("File");
                                let label = format!(
                                    "{} ({} copies • save {})",
                                    truncate_str(first_name, 26),
                                    group.files.len(),
                                    format_bytes(group.wasted_bytes())
                                );
                                let resp = ui.selectable_label(selected, label);
                                crate::ui_icons::copy_menu(&resp, &[("file name", first_name)]);
                                if resp.clicked() {
                                    self.selected_dup_group = Some(idx);
                                }
                            }
                        });
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            let group_opt = self
                .selected_dup_group
                .and_then(|i| self.duplicate_groups.get(i).cloned());

            let Some(group) = group_opt else {
                ui.label("Select a duplicate group on the left to inspect copies safely.");
                return;
            };

            ui.heading(format!(
                "Exact Match — {} each ({} copies, save {})",
                format_bytes(group.size_bytes),
                group.files.len(),
                format_bytes(group.wasted_bytes())
            ));
            ui.label(
                RichText::new(
                    "Hanap never deletes files automatically. Review the preview and move extras to the Recycle Bin.",
                )
                .small()
                .color(theme::text_secondary()),
            );
            ui.separator();

            if let Some(first) = group.files.first() {
                let preview_path = if first.category == "video" {
                    first.thumb_path.clone()
                } else if first.category == "image" || crate::thumbs::is_model(&first.ext) {
                    Some(first.path.clone())
                } else {
                    None
                };
                if let Some(p) = preview_path {
                    if let Some(tex) = self.get_or_load_thumb(&p, 480) {
                        let sz = fit_aspect(tex.size_vec2(), Vec2::new(340.0, 190.0));
                        ui.image(egui::load::SizedTexture::new(tex.id(), sz));
                        ui.add_space(6.0);
                    }
                }
            }

            let mut trash_path: Option<String> = None;
            let mut show_in_hanap: Option<String> = None;
            let mut reveal_error: Option<String> = None;
            let mut exclude_folder: Option<String> = None;

            ui.push_id("dup_copies_scroll", |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for file in &group.files {
                            egui::Frame::none()
                                .fill(theme::bg_surface())
                                .rounding(0.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&file.drive)
                                                .strong()
                                                .color(theme::accent_soft()),
                                        );
                                        let name_resp = ui.label(RichText::new(&file.name).strong());
                                        dup_copy_menu(&name_resp, file, &mut exclude_folder);
                                        if file.duration_sec.is_some() {
                                            ui.label(format_duration(file.duration_sec));
                                        }
                                    });
                                    let path_resp = ui.label(
                                        RichText::new(&file.path)
                                            .small()
                                            .color(theme::text_secondary()),
                                    );
                                    dup_copy_menu(&path_resp, file, &mut exclude_folder);
                                    ui.horizontal(|ui| {
                                        if ui.small_button("▶ Open").clicked() {
                                            if let Err(e) = open_file(&file.path) {
                                                reveal_error = Some(e);
                                            }
                                        }
                                        if ui
                                            .small_button("📁 Show in Hanap")
                                            .on_hover_text("Open a new Hanap window at this file's folder, with the file selected")
                                            .clicked()
                                        {
                                            show_in_hanap = Some(file.path.clone());
                                        }
                                        if ui
                                            .small_button("📂 Show in Explorer")
                                            .on_hover_text("Open this file's folder in Windows Explorer with the file selected")
                                            .clicked()
                                        {
                                            if let Err(e) = reveal_in_folder(&file.path) {
                                                reveal_error = Some(e);
                                            }
                                        }
                                        if ui
                                            .small_button(
                                                RichText::new("🗑 Move to Recycle Bin")
                                                    .color(theme::danger()),
                                            )
                                            .clicked()
                                        {
                                            trash_path = Some(file.path.clone());
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    });
            });

            if let Some(e) = reveal_error {
                self.status_line = e;
            }
            if let Some(p) = trash_path {
                self.trash_paths(&[p]);
            }
            if let Some(p) = show_in_hanap {
                self.open_in_new_hanap_window(&p);
            }
            if let Some(folder) = exclude_folder {
                self.exclude_from_duplicates(&folder);
            }
        });
    }
}

/// Right-click on a duplicate's name or path.
pub(super) fn dup_copy_menu(resp: &egui::Response, file: &FileRecord, exclude: &mut Option<String>) {
    resp.context_menu(|ui| {
        theme::menu_look(ui);
        for (what, text) in [
            ("path", &file.path),
            ("folder path", &file.parent_dir),
            ("file name", &file.name),
        ] {
            if ui.button(format!("Copy {}", what)).clicked() {
                crate::ui_icons::copy_and_note(ui.ctx(), what, text.clone());
                ui.close_menu();
            }
        }
        ui.separator();
        if ui.button("Exclude this folder from Duplicates").clicked() {
            *exclude = Some(file.parent_dir.clone());
            ui.close_menu();
        }
    });
}
