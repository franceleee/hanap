//! [Claude] 1.0.17: settings saved by other Hanap windows. AppConfig takes them in
//! (reload_if_changed, or while saving); this file refreshes what the app keeps outside the
//! config so the change shows in this window too.

use super::*;

impl HanapApp {
    /// Runs once per frame, before the folder view is synced.
    pub(super) fn take_settings_from_other_windows(&mut self, ctx: &Context) {
        // Not while a column edge or the zoom slider is being dragged.
        let dragging = ctx.input(|i| i.pointer.any_down());
        if !dragging && self.last_config_check.elapsed() >= Duration::from_millis(500) {
            self.last_config_check = Instant::now();
            self.config.reload_if_changed();
        }
        if !std::mem::take(&mut self.config.changed_elsewhere) {
            return;
        }
        // Shows the newest view of the folder on screen (universal or its own).
        self.view_keeper = Default::default();
        self.tree_expanded = self.config.tree_expanded.iter().cloned().collect();
        self.covers_settings_changed();
        let (font, hidden) = self.shared_seen;
        if (self.config.ui_font_size - font).abs() > f32::EPSILON {
            theme::apply_theme(ctx, self.config.ui_font_size);
        }
        if self.config.show_hidden_files != hidden {
            for t in &mut self.search_tabs {
                t.dirty = true;
            }
        }
        self.shared_seen = (self.config.ui_font_size, self.config.show_hidden_files);
    }
}
