//! [Claude] 1.0.26: "Folders in one entry" (off by default). In a folder with both files and
//! subfolders, the subfolders sit behind one Folders row above the files. Clicking it opens a
//! layer over the window with the folders, in the view of the open folder and sorted their own
//! way; choosing one goes there and closes the layer. It exists only on screen. The row is not an item of the list, so Delete,
//! Cut, drag and the like cannot act on something that is not on the disk.

use super::*;
use crate::ui_icons::{self, Icon};

/// What was clicked while a view drew the layer (finish_item_interactions).
#[derive(Default)]
pub(super) struct LayerPass {
    pub go: Option<String>,
    pub new_tab: Option<String>,
}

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
        let rested = self.folders_layer.is_none() && self.rests_on("folders row", row.rect);
        if row.clicked() || rested {
            self.folders_layer = Some(here);
            self.layer_height = None;
        }
        if self.folders_layer.is_some() {
            self.ui_folders_layer(ui.ctx(), row.rect);
        }
    }

    /// Groups are for the file list; the layer always shows one plain set of folders.
    pub(super) fn one_flat_list(&self) -> bool {
        self.config.group_by == GroupBy::None || self.layer_pass.is_some()
    }

    pub(super) fn note_layer_height(&mut self, height: f32) {
        if self.layer_pass.is_some() {
            self.layer_height = Some(height);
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

        let sort = SearchQuery {
            sort_field: self.config.folders_sort_field,
            sort_order: self.config.folders_sort_order,
            ..Default::default()
        };
        sort_records(&mut self.search_tabs[self.active_search_tab].folders, &sort);

        let details = self.config.view_mode == ViewMode::Details;
        // Details gets nearly the full width, so columns that fit the list also fit here.
        let margin = if details { 1.0 } else { 6.0 };
        // Details has its column titles and, under wide columns, a scroll bar.
        let extra = if details { 46.0 } else { 4.0 };
        let sort_bar = if details { 0.0 } else { 26.0 };
        let room = (screen.bottom() - row.bottom() - sort_bar - 62.0).max(120.0);
        let known = self.layer_height;
        let height = known.map_or(room, |h| (h + extra).min(room));
        let mut pass = LayerPass::default();

        egui::Area::new(egui::Id::new("folders_layer"))
            .order(egui::Order::Foreground)
            .fixed_pos(row.left_bottom())
            .show(ctx, |ui| {
                // Drawn once unseen, to learn how high the folders are.
                if known.is_none() {
                    ui.set_invisible();
                    ui.ctx().request_repaint();
                }
                egui::Frame::none()
                    .fill(theme::bg_surface())
                    .stroke(egui::Stroke::new(1.0_f32, theme::border_active()))
                    .inner_margin(egui::Margin::same(margin))
                    .show(ui, |ui| {
                        ui.set_width(row.width() - 2.0 * margin);
                        if !details {
                            self.ui_layer_sort_bar(ui, sort_bar);
                        }
                        let size = Vec2::new(ui.available_width(), height);
                        ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_min_size(size);
                            ui.set_max_size(size);
                            pass = self.draw_folders_with_view(ctx, ui, known.is_none());
                        });
                    });
            });
        if self.layer_height != known {
            ctx.request_repaint();
        }

        if let Some(path) = pass.go {
            close = true;
            self.navigate_active_tab(TabLocation::Folder(path), true);
        } else if let Some(path) = pass.new_tab {
            close = true;
            self.open_new_explorer_tab(TabLocation::Folder(path));
        }
        if close {
            self.folders_layer = None;
        }
    }

    /// Draws the folders with the view this folder uses, exactly as the file list would: the
    /// view reads the tab, so the folders take the files' place in it for this one call.
    fn draw_folders_with_view(&mut self, ctx: &Context, ui: &mut egui::Ui, just_opened: bool) -> LayerPass {
        let folders_sort = (self.config.folders_sort_field, self.config.folders_sort_order);
        let grid_cols = self.last_grid_cols;
        let tab = &mut self.search_tabs[self.active_search_tab];
        let folders = std::mem::take(&mut tab.folders);
        let files = std::mem::replace(&mut tab.results, folders);
        let selected = std::mem::take(&mut tab.selected_paths);
        let primary = tab.primary_selected.take();
        let scroll = std::mem::replace(&mut tab.restore_scroll_y, just_opened.then_some(0.0));
        let files_sort = (tab.query.sort_field, tab.query.sort_order);
        (tab.query.sort_field, tab.query.sort_order) = folders_sort;
        let dirty = tab.dirty;
        self.layer_pass = Some(LayerPass::default());

        self.ui_current_view(ctx, ui);

        let pass = self.layer_pass.take().unwrap_or_default();
        self.last_grid_cols = grid_cols;
        let tab = &mut self.search_tabs[self.active_search_tab];
        // A click on a column title in Details.
        let sort = (tab.query.sort_field, tab.query.sort_order);
        (tab.query.sort_field, tab.query.sort_order) = files_sort;
        tab.folders = std::mem::replace(&mut tab.results, files);
        tab.selected_paths = selected;
        tab.primary_selected = primary;
        tab.restore_scroll_y = scroll;
        tab.dirty = dirty;
        self.set_folders_sort(sort);
        pass
    }

    fn set_folders_sort(&mut self, sort: (ColumnId, SortOrder)) {
        if sort != (self.config.folders_sort_field, self.config.folders_sort_order) {
            (self.config.folders_sort_field, self.config.folders_sort_order) = sort;
            if let Err(e) = self.config.save() {
                self.status_line = format!("The folder sort was not saved: {}", e);
            }
        }
    }

    /// Name and Date modified above the views without column titles: click to sort, again to
    /// turn it round.
    fn ui_layer_sort_bar(&mut self, ui: &mut egui::Ui, height: f32) {
        let (field, order) = (self.config.folders_sort_field, self.config.folders_sort_order);
        let mut sort = (field, order);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for id in [ColumnId::Name, ColumnId::Modified] {
                let on = field == id;
                let title = if on { format!("{} {}", id.label(), order.arrow()) } else { id.label().to_string() };
                let color = if on { theme::text_primary() } else { theme::text_muted() };
                let font = egui::TextStyle::Small.resolve(ui.style());
                let text = ui.painter().layout_no_wrap(title, font, color);
                let size = Vec2::new(text.size().x + 24.0, height - 4.0);
                let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
                }
                ui.painter().galley(rect.center() - text.size() * 0.5, text, color);
                if resp.on_hover_text("Sort the folders. The files keep their own sort").clicked() {
                    sort = if on {
                        (id, order.toggle())
                    } else {
                        (id, if id == ColumnId::Name { SortOrder::Asc } else { SortOrder::Desc })
                    };
                }
            }
        });
        self.set_folders_sort(sort);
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
        /// Draws what is on screen into `picture`.
        picture: Option<image::RgbaImage>,
        canvas: Option<crate::app::appearance_probe::Canvas>,
    }

    impl Sim {
        /// A folder with a.txt, b.txt, one\\deep and two.
        fn new(name: &str) -> Self {
            Self::with_canvas(name, None)
        }

        /// The canvas has to see the first frame: that one brings the letters.
        fn with_canvas(name: &str, canvas: Option<crate::app::appearance_probe::Canvas>) -> Self {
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
                picture: None,
                canvas,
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
                self.picture = Some(canvas.draw(&self.ctx, out.clone()));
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
                    egui::Shape::Text(t) if t.galley.text().trim_start_matches(|c: char| !c.is_ascii_alphanumeric()) == text => {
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

    /// The layer uses the view of the folder, also with groups on; a click in it goes there and
    /// the file list underneath keeps its items, selection and sort.
    #[test]
    fn layer_uses_the_view_of_the_folder() {
        let mut sim = Sim::new("views");
        sim.app.config.group_by = GroupBy::Modified;
        for mode in ViewMode::ALL {
            sim.app.config.view_mode = mode;
            sim.settle();
            let file = sim.app.search_tabs[0].results[0].path.clone();
            sim.app.search_tabs[0].selected_paths.insert(file);
            let row = sim.find("Folders (2)");
            sim.click(row);
            assert!(sim.app.folders_layer.is_some(), "{mode:?}");
            assert_eq!(sim.list(), ["b.txt", "a.txt"], "{mode:?}");
            assert_eq!(sim.app.search_tabs[0].selected_paths.len(), 1, "{mode:?}");
            let (one, two) = (sim.find("one"), sim.find("two"));
            // Side by side in the views that fill a row, under each other in the others.
            let beside = (one.y - two.y).abs() < 2.0;
            assert_eq!(beside, !matches!(mode, ViewMode::Details | ViewMode::Content), "{mode:?}");
            sim.click(two);
            sim.settle();
            assert!(sim.app.folders_layer.is_none(), "{mode:?}");
            assert!(sim.app.search_tabs[0].current_folder().unwrap().ends_with("two"), "{mode:?}");
            sim.app.go_back();
            sim.settle();
            assert_eq!(sim.app.search_tabs[0].query.sort_order, SortOrder::Desc);
        }
        // The bar above the views without column titles.
        sim.app.config.view_mode = ViewMode::LargeIcons;
        sim.settle();
        let row = sim.find("Folders (2)");
        sim.click(row);
        let title = sim.find(&format!("{} {}", ColumnId::Name.label(), SortOrder::Asc.arrow()));
        sim.click(title);
        assert_eq!(sim.folders(), ["two", "one"]);
        assert_eq!(sim.list(), ["b.txt", "a.txt"]);
    }

    /// Pictures to look at, one per view: HANAP_LAYER_PNG=layer cargo test layer_picture -- --ignored
    #[test]
    #[ignore]
    fn layer_picture() {
        let mut sim = Sim::with_canvas("picture", Some(crate::app::appearance_probe::Canvas::new()));
        for i in 0..14 {
            std::fs::create_dir_all(sim.base.join("place").join(format!("Invoices {i}"))).unwrap();
        }
        std::fs::create_dir_all(sim.base.join("place").join("A folder with a really long name that does not fit")).unwrap();
        sim.app.config.flourish_mode = crate::models::FlourishMode::Off;
        let name = std::env::var("HANAP_LAYER_PNG").unwrap_or_else(|_| "layer".into());
        for mode in ViewMode::ALL {
            sim.app.config.view_mode = mode;
            sim.app.search_tabs[0].dirty = true;
            sim.settle();
            let row = sim.find("Folders (17)");
            sim.click(row);
            let hover = sim.find("Invoices 3");
            sim.frame(vec![egui::Event::PointerMoved(hover)]);
            for _ in 0..12 {
                std::thread::sleep(Duration::from_millis(20));
                sim.frame(vec![]);
            }
            sim.picture.take().unwrap().save(format!("{name}_{mode:?}.png")).unwrap();
            sim.app.folders_layer = None;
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
