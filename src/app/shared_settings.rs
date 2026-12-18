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
        self.follow_windows_colors(ctx);
        if !std::mem::take(&mut self.config.changed_elsewhere) {
            return;
        }
        // Shows the newest view of the folder on screen (universal or its own).
        self.view_keeper = Default::default();
        self.tree_expanded = self.config.tree_expanded.iter().cloned().collect();
        self.covers_settings_changed();
        let (font, hidden, ref look) = self.shared_seen;
        if (self.config.ui_font_size - font).abs() > f32::EPSILON || *look != self.config.appearance {
            theme::apply_appearance(ctx, &self.config.appearance, self.config.ui_font_size);
        }
        if self.config.show_hidden_files != hidden {
            for t in &mut self.search_tabs {
                t.dirty = true;
            }
        }
        self.shared_seen = (self.config.ui_font_size, self.config.show_hidden_files, self.config.appearance.clone());
    }

    /// [Claude] 1.0.20: with Follow Windows on, a change of Windows' light/dark mode or accent
    /// colour shows within a few seconds.
    fn follow_windows_colors(&mut self, ctx: &Context) {
        if self.config.appearance.scheme != theme::Scheme::Windows {
            return;
        }
        const EVERY: Duration = Duration::from_secs(3);
        if self.last_windows_colors_check.elapsed() >= EVERY {
            self.last_windows_colors_check = Instant::now();
            if theme::refresh_windows_colors() {
                theme::apply_appearance(ctx, &self.config.appearance, self.config.ui_font_size);
            }
        }
        ctx.request_repaint_after(EVERY);
    }

    /// Applies a change made on this window's Settings tab and saves it.
    pub(super) fn appearance_changed(&mut self, ctx: &Context) {
        theme::apply_appearance(ctx, &self.config.appearance, self.config.ui_font_size);
        self.shared_seen = (self.config.ui_font_size, self.config.show_hidden_files, self.config.appearance.clone());
        let _ = self.config.save();
    }
}
