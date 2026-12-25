//! [Claude] 1.0.7: Inline rename, marquee and scrolling, item clicks. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn render_inline_rename_at(&mut self, ui: &mut egui::Ui, rect: egui::Rect, item_path: &str) -> bool {
        let Some((ref target_path, _)) = self.inline_rename else {
            return false;
        };
        if !target_path.eq_ignore_ascii_case(item_path) {
            return false;
        }
        let Some((old_path, mut buf)) = self.inline_rename.take() else {
            return false;
        };
        let just_focused = self.inline_rename_focus;
        let te_id = egui::Id::new(("inline_rename_te", &old_path));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let output = egui::TextEdit::singleline(&mut buf)
            .id(te_id)
            .desired_width(rect.width().max(40.0))
            .show(&mut child);
        if just_focused {
            output.response.request_focus();
            let stem_chars = Path::new(&old_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|_| !Path::new(&old_path).is_dir())
                .map(|s| s.chars().count())
                .unwrap_or_else(|| buf.chars().count());
            let mut state = output.state;
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(stem_chars),
            )));
            state.store(ui.ctx(), te_id);
            self.inline_rename_focus = false;
        }
        crate::ui_icons::text_menu(&output.response, &mut buf);
        let menu_keeps = crate::ui_icons::text_menu_keeps_focus(ui.ctx(), te_id);
        let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if esc_pressed && !menu_keeps {
            return true;
        }
        if (enter_pressed && !menu_keeps)
            || (!just_focused && !output.response.has_focus() && !menu_keeps)
        {
            self.commit_inline_rename(&old_path, &buf, JobKind::New);
            return true;
        }
        self.inline_rename = Some((old_path, buf));
        true
    }

    pub(super) fn handle_scroll_bg_and_marquee(
        &mut self,
        ctx: &Context,
        scroll_bg: Option<egui::Response>,
    ) {
        if self.layer_pass.is_some() {
            return;
        }
        if let Some(ref bg) = scroll_bg {
            self.scroll_list_while_dragging(ctx, bg.rect);
            if bg.drag_started_by(egui::PointerButton::Primary)
                && !ctx.input(|i| i.modifiers.alt)
            {
                if let Some(pos) = bg.interact_pointer_pos().or_else(|| ctx.pointer_interact_pos()) {
                    self.marquee_start = Some(pos);
                    self.marquee_additive = ctx.input(|i| i.modifiers.command || i.modifiers.shift);
                }
            }
            if bg.clicked() && self.marquee_start.is_none() {
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.primary_selected = None;
                tab.selection_anchor = None;
            }
            if right_clicked(bg) {
                self.select_none_active();
                self.show_background_menu();
            }
        }

        if let Some(start) = self.marquee_start {
            let primary_down = ctx.input(|i| i.pointer.primary_down());
            if let Some(cur) = ctx.pointer_latest_pos() {
                let mrect = egui::Rect::from_two_pos(start, cur);
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("marquee_selection_box"),
                ));
                painter.rect_filled(
                    mrect,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        theme::accent().r(),
                        theme::accent().g(),
                        theme::accent().b(),
                        38,
                    ),
                );
                painter.rect_stroke(mrect, 0.0, egui::Stroke::new(1.0_f32, theme::accent()));

                let tab = &mut self.search_tabs[self.active_search_tab];
                if !self.marquee_additive {
                    tab.selected_paths.clear();
                }
                let mut last_hit: Option<String> = None;
                for (path, r) in &self.frame_item_rects {
                    if mrect.intersects(*r) {
                        tab.selected_paths.insert(path.clone());
                        last_hit = Some(path.clone());
                    }
                }
                if let Some(hit) = last_hit {
                    tab.primary_selected = Some(hit);
                } else if !self.marquee_additive {
                    tab.primary_selected = None;
                }
            }
            if !primary_down {
                self.marquee_start = None;
            }
        }
    }

    pub(super) fn selected_index(&self) -> Option<usize> {
        let tab = &self.search_tabs[self.active_search_tab];
        let prim = tab.primary_selected.as_deref()?;
        tab.results.iter().position(|r| r.path == prim)
    }

    pub(super) fn apply_scroll_tracking(
        &mut self,
        out_offset: f32,
        viewport_h: f32,
        target_bounds: Option<(f32, f32)>,
    ) {
        if self.layer_pass.is_some() {
            return;
        }
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.scroll_y = out_offset;
        if tab.scroll_to_selected {
            tab.scroll_to_selected = false;
            if let Some((top, bottom)) = target_bounds {
                if top < out_offset {
                    tab.restore_scroll_y = Some(top.max(0.0));
                } else if bottom > out_offset + viewport_h {
                    tab.restore_scroll_y = Some((bottom - viewport_h).max(0.0));
                }
            }
        }
    }

    pub(super) fn paint_item_checkbox(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        is_selected: bool,
        hovered: bool,
    ) -> Option<egui::Rect> {
        if !self.config.show_item_checkboxes || self.layer_pass.is_some() {
            return None;
        }
        if !is_selected && !hovered {
            return Some(rect);
        }
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            0.0,
            if is_selected {
                theme::accent()
            } else {
                theme::bg_surface()
            },
        );
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(
                1.0_f32,
                if is_selected {
                    theme::accent()
                } else {
                    theme::border_subtle()
                },
            ),
        );
        if is_selected {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "✓",
                egui::FontId::proportional(10.5),
                Color32::WHITE,
            );
        }
        Some(rect)
    }

    /// True when this click should open the thing clicked: a plain single click in
    /// one-click mode (not the second click of a double), otherwise a double click.
    pub(super) fn open_click(&self, resp: &egui::Response) -> bool {
        if self.config.single_click_open {
            let mods = resp.ctx.input(|i| i.modifiers);
            resp.clicked() && !resp.double_clicked() && !mods.command && !mods.shift
        } else {
            resp.double_clicked()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_item_interactions(
        &mut self,
        ctx: &Context,
        ui: &egui::Ui,
        idx: usize,
        rec: &FileRecord,
        rect: egui::Rect,
        cb_rect: Option<egui::Rect>,
        resp: &egui::Response,
        actions: &mut Vec<ItemAction>,
    ) {
        // In the Folders layer one click goes there; nothing is selected or dragged.
        if let Some(pass) = &mut self.layer_pass {
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            self.drop_spots.push(Spot {
                rect: rect.intersect(ui.clip_rect()),
                place: Place::Folder(rec.path.clone()),
                on_top: true,
            });
            if resp.clicked() {
                pass.go = Some(rec.path.clone());
            } else if resp.middle_clicked() {
                pass.new_tab = Some(rec.path.clone());
            }
            folder_menu(resp, &rec.path, &self.drive_cmds);
            return;
        }
        self.frame_item_rects.push((rec.path.clone(), rect));

        let single = self.config.single_click_open;
        if single && resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            let clicked_cb = cb_rect.is_some_and(|r| {
                resp.interact_pointer_pos()
                    .is_some_and(|p| r.expand(2.0).contains(p))
            });
            if clicked_cb {
                actions.push(ItemAction::ToggleCheck {
                    idx,
                    rec: rec.clone(),
                });
            } else {
                let mods = ui.input(|i| i.modifiers);
                actions.push(ItemAction::Select {
                    idx,
                    rec: rec.clone(),
                    ctrl: mods.command,
                    shift: mods.shift,
                });
                // One-click mode: a plain click opens. The second click of a double
                // click is skipped so it does not open whatever lands under the pointer.
                if single && !mods.command && !mods.shift && !resp.double_clicked() {
                    actions.push(ItemAction::Open(rec.clone()));
                }
            }
        }
        if !single && resp.double_clicked() {
            actions.push(ItemAction::Open(rec.clone()));
        }
        if right_clicked(resp) {
            actions.push(ItemAction::ShowMenu(rec.clone()));
        }
        if resp.middle_clicked() && rec.is_dir {
            actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
        }
        self.item_drag_and_drop(ui, idx, rec, rect, resp);
    }
}
