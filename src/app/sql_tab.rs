//! [Claude] 1.0.7: SQL tab. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn ui_sql_tab(&mut self, ctx: &Context) {
        egui::SidePanel::left("sql_sidebar")
            .resizable(true)
            .default_width(270.0)
            .show(ctx, |ui| {
                ui.heading("Starter Queries");
                ui.label(
                    RichText::new("Click any example to load and run it:")
                        .small()
                        .color(Color32::LIGHT_GRAY),
                );
                ui.separator();

                let mut run_now = false;
                for q in STARTER_QUERIES {
                    if ui
                        .button(RichText::new(q.title).strong())
                        .on_hover_text(q.description)
                        .clicked()
                    {
                        self.sql_input = q.sql.to_string();
                        run_now = true;
                    }
                    ui.label(RichText::new(q.description).small().color(Color32::GRAY));
                    ui.add_space(4.0);
                }

                ui.separator();
                ui.heading("Tables Cheat Sheet");
                ui.label(
                    RichText::new(
                        "files:\n  id, path, name, parent_dir,\n  drive, ext, category, is_dir,\n  size_bytes, modified_ts, full_hash\n\nvideos:\n  file_id, duration_sec,\n  width, height, codec, thumb_path\n\ndrives:\n  root_path, label, is_archive,\n  file_count, last_scan_ts",
                    )
                    .monospace()
                    .small(),
                );

                if run_now {
                    self.execute_playground_sql();
                }
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("SQL Playground");
                ui.label(
                    RichText::new("  (Read-Only Safe Mode — cannot modify or delete your index)")
                        .small()
                        .color(theme::SUCCESS),
                );
            });

            { let mut __r = ui.add(egui::TextEdit::multiline(&mut self.sql_input)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            ); if crate::ui_icons::text_menu_multiline(&__r, &mut self.sql_input) { __r.mark_changed(); } __r };

            ui.add_space(4.0);
            let run_hotkey = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("▶ Run Query (Ctrl+Enter)").clicked() || run_hotkey {
                    self.execute_playground_sql();
                }
                if let Some(ref res) = self.sql_result {
                    ui.label(
                        RichText::new(format!(
                            "{} rows in {:.1} ms (capped at 1,000 rows)",
                            res.rows.len(),
                            res.elapsed_ms
                        ))
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                }
            });

            ui.separator();

            if let Some(ref err) = self.sql_error {
                ui.colored_label(Color32::from_rgb(255, 120, 120), err);
                return;
            }

            if let Some(ref res) = self.sql_result {
                if res.columns.is_empty() {
                    ui.label("Query returned no columns.");
                    return;
                }
                ui.push_id("sql_results_scroll", |ui| {
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("sql_output_grid")
                                .spacing([16.0, 4.0])
                                .show(ui, |ui| {
                                    for col in &res.columns {
                                        ui.label(RichText::new(col).strong());
                                    }
                                    ui.end_row();

                                    for row in &res.rows {
                                        for cell in row {
                                            let resp = ui.label(cell);
                                            if resp.secondary_clicked() || resp.context_menu_opened() {
                                                let line = row.join("\t");
                                                crate::ui_icons::copy_menu(&resp, &[("cell", cell), ("row", &line)]);
                                            }
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                });
            }
        });
    }

    pub(super) fn execute_playground_sql(&mut self) {
        match Database::run_readonly_sql(&self.config.db_path(), &self.sql_input) {
            Ok(res) => {
                self.sql_result = Some(res);
                self.sql_error = None;
            }
            Err(e) => {
                self.sql_error = Some(e);
            }
        }
    }
}
