//! [Claude] 1.0.7: Preview pane. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    /// Selected folders that need a size. Items inside another selected folder are left out,
    /// so nothing is counted twice.
    pub(super) fn size_targets(&self, selected: &[FileRecord]) -> (Vec<Wanted>, i64) {
        let folders: HashSet<String> = selected
            .iter()
            .filter(|r| r.is_dir)
            .map(|r| r.path.to_lowercase())
            .collect();
        let nested = |path: &str| {
            Path::new(&path.to_lowercase())
                .ancestors()
                .skip(1)
                .any(|a| folders.contains(a.to_string_lossy().as_ref()))
        };
        let mut wanted = Vec::new();
        let mut file_bytes = 0i64;
        for r in selected.iter().filter(|r| !nested(&r.path)) {
            if r.is_dir {
                wanted.push(Wanted {
                    path: r.path.clone(),
                    archive: is_archive_path(&self.config.drives, &r.path),
                });
            } else {
                file_bytes += r.size_bytes;
            }
        }
        (wanted, file_bytes)
    }

    pub(super) fn ui_preview_pane(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let tab = &self.search_tabs[self.active_search_tab];
        let on_this_pc = tab.location == TabLocation::ThisPc && !tab.is_searching();
        let (wanted, selected_file_bytes) = if on_this_pc {
            (Vec::new(), 0)
        } else {
            self.size_targets(&self.selected_records())
        };
        if let Some(note) = self.folder_sizes.update(
            wanted.clone(),
            &self.config.db_path(),
            &self.config.ignored_folder_names,
        ) {
            self.status_line = note;
        }
        if self.folder_sizes.needs_repaint() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // If on This PC and a drive or known folder is selected, preview its details
        let tab = &self.search_tabs[self.active_search_tab];
        if tab.location == TabLocation::ThisPc && !tab.is_searching() {
            if let Some(ref drv_root) = self.selected_drive_root.clone() {
                if let Some(drv) = self
                    .system_drives
                    .iter()
                    .find(|d| d.root_path.eq_ignore_ascii_case(drv_root))
                    .cloned()
                {
                    folder_menu(&ui.label(RichText::new(drv.kind.icon()).size(38.0)), &drv.root_path, &self.drive_cmds);
                    folder_menu(&ui.heading(drv.display_name()), &drv.root_path, &self.drive_cmds);
                    ui.add_space(6.0);
                    egui::Grid::new("preview_drive_grid")
                        .num_columns(2)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Path:").strong());
                            folder_menu(&ui.label(&drv.root_path), &drv.root_path, &self.drive_cmds);
                            ui.end_row();
                            ui.label(RichText::new("Type:").strong());
                            ui.label(drv.kind.default_label());
                            ui.end_row();
                            if drv.is_ready && drv.total_bytes > 0 {
                                ui.label(RichText::new("Used:").strong());
                                ui.label(format_bytes(drv.used_bytes() as i64));
                                ui.end_row();
                                ui.label(RichText::new("Free:").strong());
                                ui.label(format_bytes(drv.free_bytes as i64));
                                ui.end_row();
                                ui.label(RichText::new("Capacity:").strong());
                                ui.label(format_bytes(drv.total_bytes as i64));
                                ui.end_row();
                            } else {
                                ui.label(RichText::new("State:").strong());
                                ui.label(drv.empty_text());
                                ui.end_row();
                            }
                        });
                    ui.add_space(10.0);
                    if crate::ui_icons::button(ui, crate::ui_icons::Icon::Open, "Open drive", true).clicked() {
                        self.navigate_active_tab(TabLocation::Folder(drv.root_path), true);
                    }
                    return;
                }
            }
            ui.add_space(24.0);
            ui.label(
                RichText::new("Click a drive or double-click to browse its folders and files.")
                    .color(theme::text_muted()),
            );
            return;
        }

        let selected_recs = self.selected_records();
        if selected_recs.is_empty() {
            ui.add_space(30.0);
            ui.label(
                RichText::new(
                    "Click any file, folder, or video (or use ↑/↓ arrow keys) to see its preview and details.",
                )
                .color(theme::text_muted()),
            );
            return;
        }

        if selected_recs.len() > 1 {
            let folder_count = selected_recs.iter().filter(|r| r.is_dir).count();
            let file_count = selected_recs.len() - folder_count;

            ui.heading(format!("{} items selected", selected_recs.len()));
            ui.add_space(6.0);
            ui.label(format!(
                "{} file(s), {} folder(s)",
                file_count, folder_count
            ));
            ui_total_size(ui, &self.folder_sizes, &wanted, selected_file_bytes);
            ui.add_space(10.0);

            let paths: Vec<String> = selected_recs.iter().map(|r| r.path.clone()).collect();
            let mut actions: Vec<ItemAction> = Vec::new();
            ui.horizontal_wrapped(|ui| {
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Copy, "Copy (Ctrl+C)", true).clicked() {
                    actions.push(ItemAction::CopyFiles(paths.clone()));
                }
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Cut, "Cut (Ctrl+X)", true).clicked() {
                    actions.push(ItemAction::CutFiles(paths.clone()));
                }
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Delete, "Move to Recycle Bin (Del)", true).clicked() {
                    actions.push(ItemAction::Trash(paths));
                }
                let can_refresh = !wanted.is_empty() && !self.folder_sizes.is_refreshing();
                let tip = size_refresh_tip(&wanted);
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, tip, can_refresh).clicked() {
                    self.folder_sizes.refresh_selection();
                    ctx.request_repaint();
                }
            });
            if !actions.is_empty() {
                self.handle_item_actions(ctx, actions);
            }
            return;
        }

        let rec = selected_recs[0].clone();

        let preview_path = if rec.category == "video" {
            rec.thumb_path.clone()
        } else if rec.category == "image" || crate::thumbs::is_model(&rec.ext) {
            Some(rec.path.clone())
        } else {
            None
        };

        let box_w = (ui.available_width() - 8.0).max(200.0);
        let max_size = Vec2::new(box_w, 230.0);

        if let Some(p) = preview_path {
            if let Some(tex) = self.get_or_load_thumb(&p, 640) {
                let sz = fit_aspect(tex.size_vec2(), max_size);
                ui.image(egui::load::SizedTexture::new(tex.id(), sz));
            } else if self.pending_thumbs.contains(&p) {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading preview...");
                });
            } else {
                ui.label("Could not load preview image.");
            }
        } else if rec.category == "video" {
            if self.probing_ids.contains(&rec.id) {
                ui.label("Grabbing video frame...");
            } else if !self.ffmpeg_status.0 {
                ui.colored_label(
                    theme::warning(),
                    "FFmpeg not found — set FFmpeg path in Drives & Settings to enable video frames.",
                );
            } else if rec.id > 0 && ui.button("Grab Preview Frame Now").clicked() {
                self.request_video_probe(&rec);
            } else if rec.id <= 0 {
                ui.label(
                    RichText::new("Scan this drive in Drives & Settings to cache video previews.")
                        .small()
                        .color(theme::text_muted()),
                );
            }
        } else if !rec.is_dir && is_text_previewable(&rec.ext) {
            ui.label(
                RichText::new(format!("{}  {}", category_icon(&rec.category), friendly_type_label(&rec)))
                    .size(15.0)
                    .color(theme::text_secondary()),
            );
            let cached = match &self.text_preview_cache {
                Some((p, text, trunc)) if p.eq_ignore_ascii_case(&rec.path) => {
                    Some((text.clone(), *trunc))
                }
                _ => {
                    let loaded = read_text_preview(Path::new(&rec.path), 32 * 1024);
                    if let Some((ref t, trunc)) = loaded {
                        self.text_preview_cache = Some((rec.path.clone(), t.clone(), trunc));
                    }
                    loaded
                }
            };
            if let Some((text, truncated)) = cached {
                ui.add_space(4.0);
                egui::Frame::none()
                    .fill(theme::bg_surface())
                    .stroke(egui::Stroke::new(1.0_f32, theme::border_subtle()))
                    .inner_margin(egui::Margin::same(6.0))
                    .rounding(0.0)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(("text_preview_scroll", &rec.path))
                            .max_height(210.0)
                            .show(ui, |ui| {
                                let body = ui.add(
                                    egui::Label::new(
                                        RichText::new(&text)
                                            .monospace()
                                            .size(11.5)
                                            .color(theme::text_primary()),
                                    )
                                    .wrap(),
                                );
                                crate::ui_icons::copy_menu(&body, &[("shown text", &text)]);
                            });
                    });
                if truncated {
                    ui.label(
                        RichText::new("(preview truncated at 32 KB)")
                            .small()
                            .color(theme::text_muted()),
                    );
                }
            }
        } else {
            ui.label(
                RichText::new(format!("{}  {}", category_icon(&rec.category), friendly_type_label(&rec)))
                    .size(16.0)
                    .color(theme::text_secondary()),
            );
        }

        ui.add_space(8.0);
        crate::ui_icons::copy_menu(
            &ui.label(RichText::new(&rec.name).strong().size(15.0)),
            &[("name", &rec.name), ("full path", &rec.path)],
        );
        ui.add_space(4.0);

        egui::Grid::new("preview_meta_grid")
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Drive:").strong());
                ui.label(&rec.drive);
                ui.end_row();

                ui.label(RichText::new("Type:").strong());
                ui.label(friendly_type_label(&rec));
                ui.end_row();

                if !rec.is_dir {
                    ui.label(RichText::new("Size:").strong());
                    ui.label(format_bytes(rec.size_bytes));
                    ui.end_row();
                } else if let Some(folder) = wanted.first() {
                    ui_folder_size_rows(ui, &self.folder_sizes, folder);
                }

                if rec.category == "video" {
                    ui.label(RichText::new("Length:").strong());
                    ui.label(format_duration(rec.duration_sec));
                    ui.end_row();

                    ui.label(RichText::new("Resolution:").strong());
                    ui.label(format_resolution(rec.width, rec.height));
                    ui.end_row();

                    if let Some(ref codec) = rec.codec {
                        ui.label(RichText::new("Codec:").strong());
                        ui.label(codec);
                        ui.end_row();
                    }
                }

                ui.label(RichText::new("Modified:").strong());
                ui.label(format_timestamp(rec.modified_ts));
                ui.end_row();
            });

        if let Some(folder) = wanted.first().filter(|_| rec.is_dir) {
            ui_folder_size_notes(ui, &self.folder_sizes, folder);
        }

        let mut opener_actions: Vec<ItemAction> = Vec::new();
        self.ui_openers_list(ui, &rec, &mut opener_actions);

        ui.add_space(6.0);
        ui.label(RichText::new("Folder:").strong());
        crate::ui_icons::copy_menu(
            &ui.label(RichText::new(&rec.parent_dir).small().color(theme::text_secondary())),
            &[("folder path", &rec.parent_dir), ("full path", &rec.path)],
        );

        ui.add_space(10.0);
        let mut actions: Vec<ItemAction> = Vec::new();
        ui.horizontal_wrapped(|ui| {
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Open, "Open (Enter)", true).clicked() {
                actions.push(ItemAction::Open(rec.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Reveal, "Show in Windows Explorer", true).clicked() {
                actions.push(ItemAction::RevealInExplorer(rec.path.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Rename, "Rename (F2)", true).clicked() {
                actions.push(ItemAction::BeginRename(rec.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Info, "Properties (Alt+Enter)", true).clicked() {
                actions.push(ItemAction::OpenProperties(rec.path.clone()));
            }
            if rec.is_dir {
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::NewTab, "Open in new tab", true).clicked() {
                    actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
                }
                let can_refresh = !self.folder_sizes.is_refreshing();
                let tip = size_refresh_tip(&wanted);
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, tip, can_refresh).clicked() {
                    self.folder_sizes.refresh_selection();
                    ctx.request_repaint();
                }
            } else if crate::ui_icons::button(ui, crate::ui_icons::Icon::NewTab, "Open its folder in a new tab", true).clicked() {
                actions.push(ItemAction::OpenFolderInNewTab(rec.parent_dir.clone()));
            }
            if rec.category == "video" && rec.id > 0 && crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, "Refresh preview frame", true).clicked() {
                actions.push(ItemAction::RefreshVideoFrame(rec.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Delete, "Move to Recycle Bin (Del)", true).clicked() {
                actions.push(ItemAction::Trash(vec![rec.path.clone()]));
            }
        });

        actions.extend(opener_actions);
        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }
}

pub(super) fn size_refresh_tip(wanted: &[Wanted]) -> &'static str {
    if wanted.iter().any(|w| w.archive) {
        "Check archive folder for changes (reads the drive)"
    } else {
        "Recount folder size"
    }
}

pub(super) fn counts_text(t: Totals) -> String {
    format!("{} file(s), {} folder(s)", t.files, t.folders)
}

pub(super) fn size_note(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::text_muted()));
}

/// Size, Contains and Checked rows inside the Preview's details grid.
pub(super) fn ui_folder_size_rows(ui: &mut egui::Ui, sizes: &FolderSizes, folder: &Wanted) {
    let report = sizes.report(folder);
    let totals = report.and_then(|r| r.totals()).or_else(|| sizes.partial(folder));
    let size = match report {
        Some(Report::Live(t)) => format_bytes(t.bytes as i64),
        Some(Report::Saved { totals, .. }) => format!("{} (saved)", format_bytes(totals.bytes as i64)),
        Some(Report::NothingSaved) => "Nothing saved".to_string(),
        Some(Report::Ignored) => "Not counted".to_string(),
        Some(Report::Link) => "Link".to_string(),
        Some(Report::Failed(_)) => "Unavailable".to_string(),
        None => match sizes.partial(folder) {
            Some(t) => format!("Calculating… {}", format_bytes(t.bytes as i64)),
            None => "Calculating…".to_string(),
        },
    };
    ui.label(RichText::new("Size:").strong());
    ui.label(size);
    ui.end_row();

    if let Some(t) = totals {
        ui.label(RichText::new("Contains:").strong());
        ui.label(counts_text(t));
        ui.end_row();
    }
    if folder.archive {
        let checked = match report {
            _ if sizes.is_refreshing() => "Checking…".to_string(),
            Some(Report::Saved { checked_ts, .. }) => format_timestamp(*checked_ts),
            _ => "—".to_string(),
        };
        ui.label(RichText::new("Checked:").strong());
        ui.label(checked);
        ui.end_row();
    }
}

/// Plain-words explanation under the grid when the size needs one.
pub(super) fn ui_folder_size_notes(ui: &mut egui::Ui, sizes: &FolderSizes, folder: &Wanted) {
    match sizes.report(folder) {
        Some(Report::Saved { .. }) => size_note(
            ui,
            "Archive drive: size from the saved list. Ignored folders are left out.",
        ),
        Some(Report::NothingSaved) => size_note(
            ui,
            "The saved list has nothing inside this folder. Refresh to check the drive.",
        ),
        Some(Report::Ignored) => size_note(ui, "This folder is on the ignored list, so scans leave it out."),
        Some(Report::Link) => size_note(ui, "Links and junctions are not followed."),
        Some(Report::Failed(e)) => size_note(ui, e),
        Some(Report::Live(t)) if t.skipped > 0 => size_note(
            ui,
            &format!("Incomplete: {} item(s) could not be read.", t.skipped),
        ),
        _ => {}
    }
}

/// "Total size" for a multi-selection: selected files plus everything inside selected folders.
pub(super) fn ui_total_size(ui: &mut egui::Ui, sizes: &FolderSizes, folders: &[Wanted], file_bytes: i64) {
    let mut bytes = file_bytes.max(0) as u64;
    let (mut pending, mut missing, mut skipped, mut saved) = (0, 0, 0, 0);
    let mut oldest: Option<i64> = None;
    for folder in folders {
        match sizes.report(folder) {
            Some(Report::Live(t)) => {
                bytes += t.bytes;
                skipped += t.skipped;
            }
            Some(Report::Saved { totals, checked_ts }) => {
                bytes += totals.bytes;
                saved += 1;
                oldest = Some(oldest.map_or(*checked_ts, |o| o.min(*checked_ts)));
            }
            Some(Report::Link) => {}
            Some(_) => missing += 1,
            None => {
                pending += 1;
                bytes += sizes.partial(folder).map(|t| t.bytes).unwrap_or(0);
            }
        }
    }
    let total = format_bytes(bytes as i64);
    if pending > 0 {
        ui.label(format!("Total size: calculating… {}", total));
    } else {
        ui.label(format!("Total size: {}", total));
    }
    if saved > 0 {
        size_note(
            ui,
            &format!(
                "{} archive folder(s) from the saved list, oldest check {}. Ignored folders are left out.",
                saved,
                format_timestamp(oldest.unwrap_or(0))
            ),
        );
    }
    if sizes.is_refreshing() {
        size_note(ui, "Checking archive folders…");
    }
    if missing > 0 {
        size_note(ui, &format!("Incomplete: {} folder(s) have no size.", missing));
    }
    if skipped > 0 {
        size_note(ui, &format!("Incomplete: {} item(s) could not be read.", skipped));
    }
}
