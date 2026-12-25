//! [Claude] 1.0.30: the window's side of drag and drop (drag_drop.rs): what is dragged, what
//! files can be dropped on, scrolling and unfolding on the way, and the work after a drop.

use super::*;
use crate::drag_drop::Task;

/// How far the right button must move to drag; less is a slip of the hand and opens the menu.
const RIGHT_DRAG: f32 = 12.0;
/// How long the pointer rests on a tab or folder before it opens.
const REST: Duration = Duration::from_millis(800);
/// Near the top or bottom of a list it scrolls.
const EDGE: f32 = 28.0;

pub(super) fn folder_spot(ui: &egui::Ui, rect: egui::Rect, path: &str) -> Spot {
    Spot { rect: rect.intersect(ui.clip_rect()), place: Place::Folder(path.to_string()), on_top: false }
}

impl HanapApp {
    pub(super) fn begin_drag_frame(&mut self) {
        self.drop_spots.clear();
        if !self.drag_drop.over() {
            self.drag_rest = None;
        }
    }

    /// Empty space of the open folder. Called before the items, which lie on top of it.
    pub(super) fn spot_open_folder(&mut self, rect: egui::Rect) {
        let tab = &self.search_tabs[self.active_search_tab];
        if tab.is_searching() || tab.is_offline_archive {
            return;
        }
        if let Some(dir) = tab.current_folder() {
            let place = Place::Here(dir.to_string());
            self.drop_spots.push(Spot { rect, place, on_top: false });
        }
    }

    pub(super) fn end_drag_frame(&mut self, ctx: &Context, modal_open: bool) {
        let mut spots = std::mem::take(&mut self.drop_spots);
        if modal_open || self.active_tab != ActiveTab::Explorer || !self.drag_drop.over() {
            spots.clear();
        }
        self.drag_drop.set_spots(spots);
        if let Some(rect) = self.drag_drop.hot_rect() {
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_target"));
            let stroke = egui::Stroke::new(2.0_f32, theme::accent());
            ctx.layer_painter(layer).rect_stroke(rect.shrink(1.0), 0.0, stroke);
        }
        if let Some(message) = self.drag_drop.take_message() {
            self.status_line = message;
        }
        for (task, receipt) in self.drag_drop.take_tasks() {
            let job = match task {
                Task::Copy { files, to } => self.start_transfer(files, to, false),
                Task::Move { files, to } => self.start_transfer(files, to, true),
                Task::Recycle(files) => Some(self.start_file_job(FileJob::Recycle(files), JobKind::New)),
                Task::Delete(files) => Some(self.start_file_job(FileJob::Delete(files), JobKind::New)),
                Task::Pin(folders) => {
                    let pins = folders.into_iter().map(ItemAction::PinFolder).collect();
                    self.handle_item_actions(ctx, pins);
                    None
                }
            };
            if let Some(id) = job {
                self.drop_receipts.insert(id, receipt);
            }
        }
    }

    /// An item of the file list: dragging it, and dropping on it.
    pub(super) fn item_drag_and_drop(
        &mut self,
        ui: &egui::Ui,
        idx: usize,
        rec: &FileRecord,
        rect: egui::Rect,
        resp: &egui::Response,
    ) {
        let path = rec.path.clone();
        let place = if rec.is_dir { Place::Folder(path) } else { Place::File(path) };
        self.drop_spots.push(Spot { rect: rect.intersect(ui.clip_rect()), place, on_top: false });

        let ctx = ui.ctx();
        let left = resp.drag_started_by(egui::PointerButton::Primary);
        let right = resp.dragged_by(egui::PointerButton::Secondary)
            && !right_press_was_drag(ctx)
            && ctx.input(|i| {
                let moved = i.pointer.press_origin().zip(i.pointer.latest_pos());
                moved.is_some_and(|(a, b)| a.distance(b) > RIGHT_DRAG)
            });
        if !left && !right {
            return;
        }
        if right {
            right_press_is_drag(ctx);
        }
        // Something that is not selected is selected first, and dragged alone (Ctrl adds it).
        let tab = &mut self.search_tabs[self.active_search_tab];
        if !tab.selected_paths.contains(&rec.path) {
            if !ctx.input(|i| i.modifiers.command) {
                tab.selected_paths.clear();
            }
            tab.selected_paths.insert(rec.path.clone());
            tab.selection_anchor = Some(idx);
        }
        tab.primary_selected = Some(rec.path.clone());
        let mut files = self.selected_paths_ordered();
        if files.is_empty() {
            files.push(rec.path.clone());
        }
        self.drag_drop.begin(files, right);
    }

    /// True once, when a drag has rested on `rect` for a moment.
    pub(super) fn rests_on(&mut self, name: &str, rect: egui::Rect) -> bool {
        if !self.drag_drop.at().is_some_and(|p| rect.contains(p)) {
            if self.drag_rest.as_ref().is_some_and(|(n, _)| n == name) {
                self.drag_rest = None;
            }
            return false;
        }
        match &mut self.drag_rest {
            Some((n, since)) if n == name => {
                // Long ago once it has opened, so it does not open again.
                let open = since.elapsed() >= REST && since.elapsed() < Duration::from_secs(3600);
                if open {
                    *since = since.checked_sub(Duration::from_secs(7200)).unwrap_or(*since);
                }
                open
            }
            _ => {
                self.drag_rest = Some((name.to_string(), Instant::now()));
                false
            }
        }
    }

    pub(super) fn rested_on_tab(&mut self, tabs: &[egui::Rect]) -> Option<usize> {
        let at = self.drag_drop.at()?;
        let i = tabs.iter().position(|r| r.contains(at))?;
        (self.rests_on(&format!("tab {i}"), tabs[i]) && i != self.active_search_tab).then_some(i)
    }

    /// The folder in the tree a drag has rested on.
    pub(super) fn rested_on(&mut self, spots: &[Spot]) -> Option<String> {
        let at = self.drag_drop.at()?;
        let spot = spots.iter().find(|s| s.rect.contains(at))?;
        let Place::Folder(path) = &spot.place else { return None };
        self.rests_on(&format!("tree {path}"), spot.rect).then(|| path.clone())
    }

    /// Points to scroll this frame: faster the closer to the edge.
    fn drag_scroll(&self, ctx: &Context, area: egui::Rect) -> f32 {
        let Some(at) = self.drag_drop.at().filter(|p| area.contains(*p)) else { return 0.0 };
        let dt = ctx.input(|i| i.unstable_dt).min(0.1);
        let up = (EDGE - (at.y - area.top())).max(0.0) / EDGE;
        let down = (EDGE - (area.bottom() - at.y)).max(0.0) / EDGE;
        (down - up) * 900.0 * dt
    }

    pub(super) fn scroll_list_while_dragging(&mut self, ctx: &Context, area: egui::Rect) {
        let by = self.drag_scroll(ctx, area);
        if by != 0.0 {
            let tab = &mut self.search_tabs[self.active_search_tab];
            tab.restore_scroll_y = Some((tab.scroll_y + by).max(0.0));
        }
    }

    pub(super) fn scroll_tree_while_dragging(&mut self, ui: &mut egui::Ui) {
        let by = self.drag_scroll(ui.ctx(), ui.clip_rect());
        if by != 0.0 {
            ui.scroll_with_delta(Vec2::new(0.0, -by));
        }
    }
}
