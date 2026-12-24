//! [Claude] 1.0.7: Keyboard shortcuts, select all / none / invert, header location. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    pub(super) fn handle_explorer_shortcuts(&mut self, ctx: &Context) {
        let text_editing = ctx.wants_keyboard_input();

        // Mouse Back/Forward buttons work even when hovering anywhere
        let mouse_back = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra1));
        let mouse_fwd = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra2));
        if mouse_back {
            self.go_back();
            return;
        }
        if mouse_fwd {
            self.go_forward();
            return;
        }

        if text_editing {
            return;
        }

        let alt_left = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft));
        let alt_right = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight));
        let alt_up = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp));
        let backspace = ctx.input(|i| i.key_pressed(egui::Key::Backspace));

        if alt_left {
            self.go_back();
            return;
        }
        if alt_right {
            self.go_forward();
            return;
        }
        if backspace {
            if !self.search_tabs[self.active_search_tab].back_stack.is_empty() {
                self.go_back();
            } else {
                self.go_up();
            }
            return;
        }
        if alt_up {
            self.go_up();
            return;
        }

        let ctrl_z = ctx.input(|i| i.modifiers.command && !i.modifiers.shift && i.key_pressed(egui::Key::Z));
        let ctrl_y = ctx.input(|i| {
            i.modifiers.command
                && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z)))
        });
        if ctrl_z {
            self.perform_undo();
            return;
        }
        if ctrl_y {
            self.perform_redo();
            return;
        }

        let ctrl_shift_n =
            ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::N));
        if ctrl_shift_n {
            self.create_folder_in_active_dir();
            return;
        }

        let ctrl_a = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A));
        if ctrl_a {
            self.select_all_active();
            return;
        }
        let ctrl_i = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::I));
        if ctrl_i {
            self.invert_selection_active();
            return;
        }
        if !text_editing
            && !self.search_tabs[self.active_search_tab].selected_paths.is_empty()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.select_none_active();
            return;
        }

        // The UI library turns Ctrl+C / Ctrl+X (and Shift+Del) into Copy / Cut events and never
        // reports the key press, so listen for those events instead of the keys.
        let (copy_event, cut_event, shift, command) = ctx.input(|i| {
            (
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                i.events.iter().any(|e| matches!(e, egui::Event::Cut)),
                i.modifiers.shift,
                i.modifiers.command,
            )
        });
        let shift_del_event = cut_event && shift && !command;

        if self.paste_key_pressed {
            if let Some(dir) = self.search_tabs[self.active_search_tab]
                .current_folder()
                .map(|s| s.to_string())
            {
                self.handle_item_actions(ctx, vec![ItemAction::PasteInto(dir)]);
            }
            return;
        }

        if copy_event {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::CopyFiles(paths)]);
            }
            return;
        }
        if cut_event && !shift_del_event {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::CutFiles(paths)]);
            }
            return;
        }

        // Shift+F10, the right-click menu from the keyboard.
        if ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::F10)) {
            let tab = &self.search_tabs[self.active_search_tab];
            let primary = tab.primary_selected.clone();
            let rec = primary.and_then(|p| tab.results.iter().find(|r| r.path == p).cloned());
            match rec {
                Some(rec) => {
                    let at = self.screen_place_of(ctx, &rec.path);
                    self.show_item_menu(rec, at);
                }
                None => self.show_background_menu(),
            }
            return;
        }

        let f2 = ctx.input(|i| i.key_pressed(egui::Key::F2));
        if f2 {
            let tab = &self.search_tabs[self.active_search_tab];
            if let Some(ref primary) = tab.primary_selected {
                if let Some(rec) = tab.results.iter().find(|r| &r.path == primary).cloned() {
                    self.handle_item_actions(ctx, vec![ItemAction::BeginRename(rec)]);
                }
            }
            return;
        }

        let alt_enter = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::Enter));
        if alt_enter {
            let tab = &self.search_tabs[self.active_search_tab];
            if let Some(target) = tab
                .primary_selected
                .clone()
                .or_else(|| tab.current_folder().map(|s| s.to_string()))
            {
                self.handle_item_actions(ctx, vec![ItemAction::OpenProperties(target)]);
            }
            return;
        }

        let shift_del = shift_del_event
            || ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::Delete));
        let plain_del = ctx.input(|i| !i.modifiers.shift && i.key_pressed(egui::Key::Delete));
        if shift_del {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::RequestPermanentDelete(paths)]);
            }
            return;
        }
        if plain_del {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::Trash(paths)]);
            }
            return;
        }

        // Space toggles Quick Look on the selected item
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(egui::Key::Space)) {
            if self.search_tabs[self.active_search_tab].primary_selected.is_some() {
                self.show_quick_look = !self.show_quick_look;
            }
            return;
        }

        // Arrow navigation & Enter
        let move_down = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowDown));
        let move_up = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp));
        let move_right = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight));
        let move_left = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft));
        let press_enter = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::Enter));
        let shift_held = ctx.input(|i| i.modifiers.shift);

        let is_grid = self.config.view_mode.is_icon_grid() || self.config.view_mode == ViewMode::Tiles;
        let stride = if is_grid { self.last_grid_cols.max(1) } else { 1 };

        let tab = &self.search_tabs[self.active_search_tab];
        if tab.results.is_empty() {
            return;
        }
        let current_pos = tab
            .primary_selected
            .as_ref()
            .and_then(|p| tab.results.iter().position(|r| &r.path == p));

        let next_pos = if move_down {
            Some(match current_pos {
                Some(p) => (p + stride).min(tab.results.len() - 1),
                None => 0,
            })
        } else if move_up {
            Some(match current_pos {
                Some(p) => p.saturating_sub(stride),
                None => 0,
            })
        } else if move_right && is_grid {
            Some(match current_pos {
                Some(p) => (p + 1).min(tab.results.len() - 1),
                None => 0,
            })
        } else if move_left && is_grid {
            Some(match current_pos {
                Some(p) => p.saturating_sub(1),
                None => 0,
            })
        } else {
            None
        };

        if let Some(pos) = next_pos {
            let rec = tab.results[pos].clone();
            self.handle_item_actions(
                ctx,
                vec![ItemAction::Select {
                    idx: pos,
                    rec,
                    ctrl: false,
                    shift: shift_held,
                }],
            );
            self.search_tabs[self.active_search_tab].scroll_to_selected = true;
            return;
        } else if press_enter {
            if let Some(pos) = current_pos {
                let rec = tab.results[pos].clone();
                self.handle_item_actions(ctx, vec![ItemAction::Open(rec)]);
                return;
            }
        }

        // Type-ahead jump when typing printable characters in the file list
        let has_cmd_or_alt = ctx.input(|i| i.modifiers.command || i.modifiers.alt);
        if !has_cmd_or_alt {
            let typed: String = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|ev| match ev {
                        egui::Event::Text(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .collect()
            });
            let clean: String = typed
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .to_ascii_lowercase();
            if !clean.is_empty() {
                let expired = self
                    .typeahead_last
                    .map(|t| t.elapsed() > Duration::from_millis(900))
                    .unwrap_or(true);
                if expired {
                    self.typeahead_buf.clear();
                }
                self.typeahead_buf.push_str(&clean);
                self.typeahead_last = Some(Instant::now());

                let tab = &self.search_tabs[self.active_search_tab];
                let start_idx = if self.typeahead_buf.chars().count() == 1 {
                    current_pos.map(|p| (p + 1) % tab.results.len()).unwrap_or(0)
                } else {
                    0
                };
                let found = (0..tab.results.len())
                    .map(|offset| (start_idx + offset) % tab.results.len())
                    .find(|&idx| {
                        tab.results[idx]
                            .name
                            .to_ascii_lowercase()
                            .starts_with(&self.typeahead_buf)
                    });
                if let Some(pos) = found {
                    let rec = tab.results[pos].clone();
                    self.handle_item_actions(
                        ctx,
                        vec![ItemAction::Select {
                            idx: pos,
                            rec,
                            ctrl: false,
                            shift: false,
                        }],
                    );
                    self.search_tabs[self.active_search_tab].scroll_to_selected = true;
                }
            }
        }
    }

    pub(super) fn select_all_active(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.selected_paths = tab.results.iter().map(|r| r.path.clone()).collect();
        if tab.primary_selected.is_none() {
            tab.primary_selected = tab.results.first().map(|r| r.path.clone());
        }
    }

    pub(super) fn select_none_active(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.selected_paths.clear();
        tab.primary_selected = None;
    }

    pub(super) fn invert_selection_active(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        let flipped: Vec<String> = tab
            .results
            .iter()
            .filter(|r| !tab.selected_paths.contains(&r.path))
            .map(|r| r.path.clone())
            .collect();
        tab.primary_selected = flipped.first().cloned();
        tab.selected_paths = flipped.into_iter().collect();
    }

    /// Header text: the folder name (and full path) being browsed, not the app name.
    pub(super) fn header_location(&self) -> (String, String) {
        if self.active_tab != ActiveTab::Explorer {
            let n = match self.active_tab {
                ActiveTab::Duplicates => "Duplicates",
                ActiveTab::SqlPlayground => "SQL Playground",
                ActiveTab::DrivesAndSettings => "Drives & Settings",
                ActiveTab::Guide => "Guide",
                ActiveTab::Explorer => "Seeker",
            };
            return (n.to_string(), String::new());
        }
        let tab = &self.search_tabs[self.active_search_tab];
        match &tab.location {
            TabLocation::ThisPc => ("This PC".to_string(), String::new()),
            TabLocation::AllIndexed => ("All Indexed Files".to_string(), String::new()),
            TabLocation::Folder(f) => {
                let trimmed = f.trim().trim_end_matches(['\\', '/']);
                let name = if trimmed.len() == 2 && trimmed.ends_with(':') {
                    format!("{}\\", trimmed)
                } else {
                    Path::new(trimmed)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(trimmed)
                        .to_string()
                };
                (name, f.clone())
            }
        }
    }
}
