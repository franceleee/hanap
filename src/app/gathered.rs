//! [Claude] 1.0.26: "Folders in one entry" (off by default). In a folder with both files and
//! subfolders, the subfolders sit behind one Folders row above the files. Clicking it opens a
//! layer over the window with the folders, sorted their own way; choosing one goes there and
//! closes the layer. It exists only on screen. The row is not an item of the list, so Delete,
//! Cut, drag and the like cannot act on something that is not on the disk.

use super::*;
use crate::ui_icons::{self, Icon};

impl ExplorerTabState {
    /// Splits what was read into the list (returned) and the folders behind the row.
    pub(super) fn gather(&mut self, records: Vec<FileRecord>) -> Vec<FileRecord> {
        self.folders.clear();
        let wanted = self.gather_folders
            && !self.is_searching()
            && self.current_folder().is_some()
            // With only folders there is nothing to keep them apart from.
            && records.iter().any(|r| !r.is_dir);
        if !wanted {
            return records;
        }
        // A selected folder stays in the list: a new one gets its name typed there, and nothing
        // stays selected out of sight, where Delete would still act on it.
        let pending = self.pending_restore_selection.clone();
        let selected = &self.selected_paths;
        let stays = |r: &FileRecord| {
            !r.is_dir
                || selected.contains(&r.path)
                || pending.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&r.path))
        };
        let (list, folders) = records.into_iter().partition(stays);
        self.folders = folders;
        list
    }
}

impl HanapApp {
    /// Esc closes the layer and does nothing else.
    pub(super) fn folders_layer_esc(&mut self, ctx: &Context) {
        if self.folders_layer.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.folders_layer = None;
        }
    }

    /// The Folders row above the list, and its layer when open.
    pub(super) fn ui_folders_row(&mut self, ui: &mut egui::Ui) {
        let tab = &self.search_tabs[self.active_search_tab];
        let here = (tab.id, tab.location.clone());
        let count = tab.folders.len();
        if count == 0 || self.folders_layer.as_ref().is_some_and(|l| *l != here) {
            self.folders_layer = None;
        }
        if count == 0 {
            return;
        }
        let row = ui_icons::sidebar_row(ui, Icon::Folder, &format!("Folders ({count})"), self.folders_layer.is_some())
            .on_hover_text("Show the folders in here. This row is only on screen, not on the disk");
        ui.add_space(4.0);
        if row.clicked() {
            self.folders_layer = Some(here);
        }
        if self.folders_layer.is_some() {
            self.ui_folders_layer(ui.ctx(), row.rect);
        }
    }

    fn ui_folders_layer(&mut self, ctx: &Context, row: egui::Rect) {
        let screen = ctx.screen_rect();
        // Takes every click beside the layer, so closing it does not also click a file.
        let beside = egui::Area::new(egui::Id::new("folders_layer_beside"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| ui.allocate_response(screen.size(), egui::Sense::click()))
            .inner;
        // The second click of a double-click on the row lands here and must not close it.
        let again = beside.double_clicked() || beside.triple_clicked();
        let mut close = (beside.clicked() && !again) || beside.secondary_clicked();

        let mut field = self.config.folders_sort_field;
        let mut order = self.config.folders_sort_order;
        let sort = SearchQuery { sort_field: field, sort_order: order, ..Default::default() };
        let tab = &mut self.search_tabs[self.active_search_tab];
        sort_records(&mut tab.folders, &sort);
        let folders = &tab.folders;
        let (mut go, mut new_tab) = (None, None);
        let width = row.width().clamp(200.0, 520.0);
        let date_w = 150.0_f32.min(width * 0.4);
        let row_h = (theme::file_font_size(ctx) * 1.7).max(24.0);
        let room = (screen.bottom() - row.bottom() - 70.0).max(row_h * 4.0);

        egui::Area::new(egui::Id::new("folders_layer"))
            .order(egui::Order::Foreground)
            .fixed_pos(row.left_bottom())
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme::bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, theme::border_active()))
                    .inner_margin(egui::Margin::same(6.0))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        let font = egui::FontId::new(theme::file_font_size(ctx), theme::files_family());
                        // Two column titles, as in Details: click to sort, again to turn it round.
                        ui.horizontal(|ui| {
                            for (id, w) in [(ColumnId::Name, width - date_w), (ColumnId::Modified, date_w)] {
                                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), egui::Sense::click());
                                if resp.hovered() {
                                    ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
                                }
                                let title = if field == id {
                                    format!("{} {}", id.label(), order.arrow())
                                } else {
                                    id.label().to_string()
                                };
                                ui.painter().text(
                                    egui::pos2(rect.left() + 8.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    title,
                                    egui::TextStyle::Small.resolve(ui.style()),
                                    theme::text_muted(),
                                );
                                if resp.on_hover_text("Sort the folders. The files keep their own sort").clicked() {
                                    if field == id {
                                        order = order.toggle();
                                    } else {
                                        field = id;
                                        order = if id == ColumnId::Name { SortOrder::Asc } else { SortOrder::Desc };
                                    }
                                }
                            }
                        });
                        egui::ScrollArea::vertical()
                            .max_height(room)
                            .auto_shrink([false, true])
                            .show_rows(ui, row_h, folders.len(), |ui, range| {
                                for rec in &folders[range] {
                                    let size = Vec2::new(ui.available_width(), row_h);
                                    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                                    if resp.hovered() {
                                        ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
                                    }
                                    let name_rect = egui::Rect::from_min_max(
                                        rect.min,
                                        egui::pos2(rect.right() - date_w, rect.bottom()),
                                    );
                                    ui.painter().with_clip_rect(name_rect.intersect(ui.clip_rect())).text(
                                        egui::pos2(rect.left() + 8.0, rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        &rec.name,
                                        font.clone(),
                                        theme::text_primary(),
                                    );
                                    ui.painter().text(
                                        egui::pos2(name_rect.right() + 8.0, rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        format_timestamp(rec.modified_ts),
                                        egui::TextStyle::Small.resolve(ui.style()),
                                        theme::text_muted(),
                                    );
                                    folder_menu(&resp, &rec.path, &self.drive_cmds);
                                    if resp.clicked() {
                                        go = Some(rec.path.clone());
                                    } else if resp.middle_clicked() {
                                        new_tab = Some(rec.path.clone());
                                    }
                                }
                            });
                    });
            });

        if (field, order) != (self.config.folders_sort_field, self.config.folders_sort_order) {
            self.config.folders_sort_field = field;
            self.config.folders_sort_order = order;
            if let Err(e) = self.config.save() {
                self.status_line = format!("The folder sort was not saved: {}", e);
            }
        }
        if let Some(path) = go {
            close = true;
            self.navigate_active_tab(TabLocation::Folder(path), true);
        } else if let Some(path) = new_tab {
            close = true;
            self.open_new_explorer_tab(TabLocation::Folder(path));
        }
        if close {
            self.folders_layer = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sim {
        ctx: Context,
        app: HanapApp,
        base: std::path::PathBuf,
        /// Pretend seconds, so two clicks are not taken for a double-click.
        now: f64,
        /// Draws what is on screen, with HANAP_LAYER_PNG set (a file to write).
        canvas: Option<crate::app::appearance_probe::Canvas>,
    }

    impl Sim {
        /// A folder with a.txt, b.txt, one\\deep and two.
        fn new(name: &str) -> Self {
            let base = std::env::temp_dir().join(format!("hanap_gather_{}_{}", name, std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let dir = base.join("place");
            std::fs::create_dir_all(dir.join("one").join("deep")).unwrap();
            std::fs::create_dir_all(dir.join("two")).unwrap();
            std::fs::write(dir.join("a.txt"), "x").unwrap();
            std::fs::write(dir.join("b.txt"), "x").unwrap();
            let mut cfg = AppConfig::load_from(&base.join("hanap_config.json"), true);
            cfg.reopen_last_tabs = false;
            cfg.data_dir = base.join("data").to_string_lossy().to_string();
            cfg.drives.clear();
            cfg.gather_folders = true;
            cfg.sort_field = ColumnId::Name;
            cfg.sort_order = SortOrder::Desc;
            let ctx = Context::default();
            let here = normalize_windows_path(&dir.to_string_lossy());
            let app = HanapApp::with_config(&ctx, cfg, Some(here), None, None);
            let mut sim = Sim {
                ctx,
                app,
                base,
                now: 0.0,
                canvas: std::env::var("HANAP_LAYER_PNG").is_ok().then(crate::app::appearance_probe::Canvas::new),
            };
            sim.settle();
            sim
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            self.now += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1380.0, 860.0))),
                events,
                time: Some(self.now),
                ..Default::default()
            };
            let app = &mut self.app;
            let out = self.ctx.run(raw, |c| app.update_frame(c));
            if let Some(canvas) = &mut self.canvas {
                canvas.draw(&self.ctx, out.clone()).save(std::env::var("HANAP_LAYER_PNG").unwrap()).unwrap();
            }
            out
        }

        fn settle(&mut self) {
            self.frame(vec![]);
            self.app.refresh_active_tab_waiting(Duration::from_secs(10));
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn click(&mut self, pos: egui::Pos2) {
            self.now += 1.0;
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn list(&self) -> Vec<&str> {
            self.app.search_tabs[0].results.iter().map(|r| r.name.as_str()).collect()
        }

        fn folders(&self) -> Vec<&str> {
            self.app.search_tabs[0].folders.iter().map(|r| r.name.as_str()).collect()
        }

        /// Where the text is painted, on the topmost layer that has it.
        fn find(&mut self, text: &str) -> egui::Pos2 {
            let out = self.frame(vec![]);
            out.shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{text} is not on screen"))
        }
    }

    impl Drop for Sim {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn folders_layer_opens_sorts_and_closes() {
        let mut sim = Sim::new("layer");
        assert_eq!(sim.list(), ["b.txt", "a.txt"]);
        assert_eq!(sim.folders().len(), 2);

        // Opens over the list; a click beside it closes it and selects nothing.
        let row = sim.find("Folders (2)");
        sim.click(row);
        assert!(sim.app.folders_layer.is_some());
        assert_eq!(sim.folders(), ["one", "two"]);
        assert_eq!(sim.list(), ["b.txt", "a.txt"], "the files stay underneath");
        sim.click(egui::pos2(1000.0, 800.0));
        assert!(sim.app.folders_layer.is_none());
        assert!(sim.app.search_tabs[0].selected_paths.is_empty());

        // Esc closes it too.
        sim.click(row);
        sim.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert!(sim.app.folders_layer.is_none());

        // The folders' sort is their own.
        sim.click(row);
        let title = format!("{} {}", ColumnId::Name.label(), SortOrder::Asc.arrow());
        let title = sim.find(&title);
        sim.click(title);
        assert_eq!(sim.folders(), ["two", "one"]);
        assert_eq!(sim.list(), ["b.txt", "a.txt"]);
        assert_eq!((sim.app.config.sort_field, sim.app.config.sort_order), (ColumnId::Name, SortOrder::Desc));

        // Choosing one goes there and closes the layer; Back shows the files.
        let one = sim.find("one");
        sim.click(one);
        sim.settle();
        assert!(sim.app.folders_layer.is_none());
        assert!(sim.app.search_tabs[0].current_folder().unwrap().ends_with("one"));
        assert_eq!(sim.list(), ["deep"], "only folders: no Folders row");
        assert!(sim.folders().is_empty());
        sim.app.go_back();
        sim.settle();
        assert_eq!(sim.list(), ["b.txt", "a.txt"]);
        assert!(sim.app.folders_layer.is_none());
    }

    /// A picture to look at: HANAP_LAYER_PNG=layer.png cargo test layer_picture -- --ignored
    #[test]
    #[ignore]
    fn layer_picture() {
        let mut sim = Sim::new("picture");
        for d in ["Invoices", "Setup files", "A folder with a really long name that does not fit in the column at all", "Zips"] {
            std::fs::create_dir_all(sim.base.join("place").join(d)).unwrap();
        }
        sim.app.search_tabs[0].dirty = true;
        sim.settle();
        let row = sim.find("Folders (6)");
        sim.click(row);
        let hover = sim.find("Invoices");
        sim.frame(vec![egui::Event::PointerMoved(hover)]);
        for _ in 0..10 {
            sim.frame(vec![]);
        }
    }

    #[test]
    fn a_new_folder_stays_in_the_list_to_be_named() {
        let mut sim = Sim::new("new");
        sim.app.create_folder_in_active_dir();
        sim.settle();
        assert_eq!(sim.list().len(), 3);
        assert_eq!(sim.folders().len(), 2);
        // Switched off: everything in the list again.
        sim.app.config.gather_folders = false;
        sim.settle();
        assert_eq!(sim.list().len(), 5);
        assert!(sim.folders().is_empty());
    }
}
