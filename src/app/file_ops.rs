//! [Claude] 1.0.7: Cut / copy / paste, delete, item actions, transfers, rename, undo / redo, new folder and file. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    /// Whether Paste has files to paste. Read again only when Windows' clipboard counter moves,
    /// not on every frame ([Claude] 1.0.14).
    pub(super) fn clipboard_holds_files(&mut self) -> bool {
        let seq = clipboard_sequence();
        if self.clip_seq != Some(seq) {
            self.clip_seq = Some(seq);
            self.clip_has_files = clipboard_has_files();
        }
        self.clip_has_files
    }

    /// After a move, forget the cut files (and clear them from the clipboard, as Explorer does).
    pub(super) fn finish_cut(&mut self) {
        if !self.clipboard_is_cut
            || self.clipboard_paths.iter().any(|p| Path::new(p).exists())
        {
            return;
        }
        if get_clipboard_files() == self.clipboard_paths {
            clear_clipboard();
        }
        self.clipboard_paths.clear();
        self.clipboard_is_cut = false;
    }

    /// Ctrl+V never arrives as a key press (and with files on the clipboard nothing arrives at
    /// all), only the V release does. A release with no ordinary V press before it is a paste.
    pub(super) fn track_paste_key(&mut self, ctx: &Context) {
        let (command, v_events) = ctx.input(|i| {
            let v: Vec<(bool, bool)> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key: egui::Key::V, pressed, modifiers, .. } => {
                        Some((*pressed, modifiers.command))
                    }
                    _ => None,
                })
                .collect();
            (i.modifiers.command, v)
        });
        if command {
            self.ctrl_seen_at = Some(Instant::now());
        }
        self.paste_key_pressed = false;
        for (pressed, ctrl_on_event) in v_events {
            if pressed {
                self.plain_v_down = true;
            } else {
                // Ctrl may be let go a moment before V.
                let ctrl_recent = ctrl_on_event
                    || self
                        .ctrl_seen_at
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(700));
                self.paste_key_pressed |= !self.plain_v_down && ctrl_recent;
                self.plain_v_down = false;
            }
        }
    }

    /// Says "Copied" when highlighted or typed text went to the clipboard.
    pub(super) fn confirm_text_copy(&mut self, ctx: &Context) {
        if let Some(before) = self.copy_check.take() {
            if clipboard_sequence() != before && get_clipboard_files().is_empty() {
                self.status_line = "Copied text to clipboard.".to_string();
                self.clipboard_paths.clear();
                self.clipboard_is_cut = false;
            }
        }
        let copying = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Copy | egui::Event::Cut))
        });
        if copying {
            self.copy_check = Some(clipboard_sequence());
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        let note_id = crate::ui_icons::copied_note_id();
        if let Some(note) = ctx.data_mut(|d| d.remove_temp::<String>(note_id)) {
            self.status_line = note;
        }
    }

    pub(super) fn trash_paths(&mut self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let mut trashed = 0usize;
        let mut last_err: Option<String> = None;
        for p in paths {
            match move_to_recycle_bin(p) {
                Ok(()) => {
                    trashed += 1;
                    if let Some(ref db) = self.db {
                        let _ = db.delete_by_path(p);
                    }
                    if let Some(parent) = parent_of_path(p) {
                        self.invalidate_tree_cache_for(&parent);
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }
        if trashed > 0 {
            self.folder_sizes.invalidate();
            self.invalidate_covers();
            self.status_line = if let Some(err) = last_err {
                format!("Moved {} item(s) to Recycle Bin (warning: {})", trashed, err)
            } else {
                format!("Moved {} item(s) to Recycle Bin.", trashed)
            };
            self.refresh_stats();
            self.mark_all_tabs_dirty();
            self.refresh_active_tab();
            if let Some(ref db) = self.db {
                if let Ok(groups) =
                    load_duplicate_groups(
                    db,
                    (self.config.duplicate_min_kb * 1024) as i64,
                    &self.config.duplicate_excluded_folders,
                )
                {
                    self.duplicate_groups = groups;
                }
            }
        } else if let Some(err) = last_err {
            self.status_line = err;
        }
    }

    pub(super) fn execute_permanent_delete(&mut self, paths: &[String]) {
        let mut deleted = 0usize;
        let mut last_err: Option<String> = None;
        for p in paths {
            match permanent_delete(Path::new(p)) {
                Ok(()) => {
                    deleted += 1;
                    if let Some(ref db) = self.db {
                        let _ = db.delete_by_path(p);
                    }
                    if let Some(parent) = parent_of_path(p) {
                        self.invalidate_tree_cache_for(&parent);
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }
        if deleted > 0 {
            self.folder_sizes.invalidate();
            self.invalidate_covers();
            self.status_line = format!("Permanently deleted {} item(s).", deleted);
            self.refresh_stats();
            self.mark_all_tabs_dirty();
            self.refresh_active_tab();
        } else if let Some(err) = last_err {
            self.status_line = err;
        }
    }

    pub(super) fn restart_watcher(&mut self) {
        let watch_roots: Vec<String> = self
            .config
            .drives
            .iter()
            .filter(|d| !d.is_archive && d.watch_enabled)
            .map(|d| d.root_path.clone())
            .collect();
        self._watcher = start_live_watcher(
            self.config.db_path(),
            watch_roots,
            self.config.ignored_folder_names.clone(),
            self.bg_tx.clone(),
        );
    }

    pub(super) fn selected_records(&self) -> Vec<FileRecord> {
        let tab = &self.search_tabs[self.active_search_tab];
        tab.results
            .iter()
            .filter(|r| tab.selected_paths.contains(&r.path))
            .cloned()
            .collect()
    }

    pub(super) fn selected_paths_ordered(&self) -> Vec<String> {
        self.selected_records().into_iter().map(|r| r.path).collect()
    }

    pub(super) fn handle_item_actions(&mut self, ctx: &Context, actions: Vec<ItemAction>) {
        for action in actions {
            match action {
                ItemAction::Select {
                    idx,
                    rec,
                    ctrl,
                    shift,
                } => {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    if shift {
                        let anchor = tab.selection_anchor.unwrap_or(idx);
                        let (lo, hi) = if anchor <= idx {
                            (anchor, idx)
                        } else {
                            (idx, anchor)
                        };
                        if !ctrl {
                            tab.selected_paths.clear();
                        }
                        for i in lo..=hi {
                            if let Some(item) = tab.results.get(i) {
                                tab.selected_paths.insert(item.path.clone());
                            }
                        }
                        tab.primary_selected = Some(rec.path.clone());
                    } else if ctrl {
                        if tab.selected_paths.contains(&rec.path) {
                            tab.selected_paths.remove(&rec.path);
                            if tab.primary_selected.as_deref() == Some(rec.path.as_str()) {
                                tab.primary_selected = tab.selected_paths.iter().next().cloned();
                            }
                        } else {
                            tab.selected_paths.insert(rec.path.clone());
                            tab.primary_selected = Some(rec.path.clone());
                        }
                        tab.selection_anchor = Some(idx);
                    } else {
                        tab.selected_paths.clear();
                        tab.selected_paths.insert(rec.path.clone());
                        tab.primary_selected = Some(rec.path.clone());
                        tab.selection_anchor = Some(idx);
                    }
                    if rec.category == "video" && rec.thumb_path.is_none() {
                        self.request_video_probe(&rec);
                    }
                }
                ItemAction::ToggleCheck { idx, rec } => {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    if tab.selected_paths.contains(&rec.path) {
                        tab.selected_paths.remove(&rec.path);
                        if tab.primary_selected.as_deref() == Some(rec.path.as_str()) {
                            tab.primary_selected = tab.selected_paths.iter().next().cloned();
                        }
                    } else {
                        tab.selected_paths.insert(rec.path.clone());
                        tab.primary_selected = Some(rec.path.clone());
                    }
                    tab.selection_anchor = Some(idx);
                }
                ItemAction::Open(rec) => {
                    if rec.is_dir {
                        self.navigate_active_tab(TabLocation::Folder(rec.path), true);
                    } else if let Err(e) = open_file(&rec.path) {
                        self.status_line = e;
                    }
                }
                ItemAction::OpenWith(path) => {
                    if let Err(e) = open_with_dialog(&path) {
                        self.status_line = e;
                    }
                }
                ItemAction::OpenFolderInCurrentTab(folder) => {
                    self.navigate_active_tab(
                        TabLocation::Folder(normalize_windows_path(&folder)),
                        true,
                    );
                }
                ItemAction::OpenFolderInNewTab(folder) => {
                    self.open_new_explorer_tab(TabLocation::Folder(normalize_windows_path(
                        &folder,
                    )));
                }
                ItemAction::RevealInExplorer(path) => {
                    if let Err(e) = reveal_in_folder(&path) {
                        self.status_line = e;
                    }
                }
                ItemAction::ExcludeFromDuplicates(folder) => self.exclude_from_duplicates(&folder),
                ItemAction::ToggleOwnView(folder) => self.toggle_own_view(&folder),
                ItemAction::SetFolderCover { folder, picture } => self.set_folder_cover(&folder, &picture),
                ItemAction::ClearFolderCover(folder) => self.clear_folder_cover(&folder),
                ItemAction::WindowsMenu(paths) => self.show_windows_menu(paths),
                ItemAction::CopyText(text, label) => {
                    ctx.copy_text(text);
                    self.status_line = format!("Copied {} to clipboard.", label);
                }
                ItemAction::CopyFiles(paths) => {
                    if !paths.is_empty() {
                        let result = set_clipboard_files(&paths, false);
                        self.clipboard_paths = paths;
                        self.clipboard_is_cut = false;
                        self.status_line = match result {
                            Ok(()) => format!(
                                "Copied {} item(s) to clipboard.",
                                self.clipboard_paths.len()
                            ),
                            Err(e) => e,
                        };
                    }
                }
                ItemAction::CutFiles(paths) => {
                    if !paths.is_empty() {
                        let result = set_clipboard_files(&paths, true);
                        self.clipboard_paths = paths;
                        self.clipboard_is_cut = result.is_ok();
                        self.status_line = match result {
                            Ok(()) => format!(
                                "Cut {} item(s) — ready to move.",
                                self.clipboard_paths.len()
                            ),
                            Err(e) => e,
                        };
                    }
                }
                ItemAction::PasteInto(dest_dir) => {
                    // The Windows clipboard is the truth: it may have changed since Hanap's last copy.
                    let sources = get_clipboard_files();
                    let is_cut = clipboard_prefers_move();
                    if is_cut {
                        self.clipboard_paths = sources.clone();
                        self.clipboard_is_cut = true;
                    }
                    if sources.is_empty() {
                        self.status_line = "Clipboard has no files to paste.".to_string();
                    } else {
                        self.start_transfer(sources, dest_dir, is_cut);
                    }
                }
                ItemAction::CompressZip(paths) => {
                    if let Some(first) = paths.first() {
                        let dest_dir = Path::new(first)
                            .parent()
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf();
                        self.status_line = "Compressing to ZIP...".to_string();
                        compress_to_zip_in_background(paths, dest_dir, self.bg_tx.clone());
                    }
                }
                ItemAction::ExtractZip(zip_path) => {
                    self.status_line = "Extracting ZIP archive...".to_string();
                    extract_zip_in_background(zip_path, self.bg_tx.clone());
                }
                ItemAction::CreateShortcut(target_path) => {
                    let dest_dir = self.search_tabs[self.active_search_tab]
                        .current_folder()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| {
                            Path::new(&target_path)
                                .parent()
                                .unwrap_or_else(|| Path::new("."))
                                .to_path_buf()
                        });
                    match create_shortcut_in_dir(&target_path, &dest_dir) {
                        Ok(lnk) => {
                            self.status_line = format!("Created shortcut: {}", lnk.display());
                            self.refresh_active_tab();
                        }
                        Err(e) => self.status_line = e,
                    }
                }
                ItemAction::BeginRename(rec) => {
                    self.inline_rename = Some((rec.path.clone(), rec.name.clone()));
                    self.inline_rename_focus = true;
                }
                ItemAction::PinFolder(folder) => {
                    let norm = normalize_windows_path(&folder);
                    if !self
                        .config
                        .pinned_folders
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(&norm))
                    {
                        self.config.pinned_folders.push(norm.clone());
                        let _ = self.config.save();
                        self.status_line = format!("Pinned '{}' to Quick Access.", norm);
                    }
                }
                ItemAction::UnpinFolder(folder) => {
                    self.config
                        .pinned_folders
                        .retain(|p| !p.eq_ignore_ascii_case(&folder));
                    let _ = self.config.save();
                    self.status_line = format!("Unpinned '{}' from Quick Access.", folder);
                }
                ItemAction::RefreshVideoFrame(rec) => {
                    if let Some(ref tp) = rec.thumb_path {
                        let _ = std::fs::remove_file(tp);
                        self.textures.remove(tp);
                        self.failed_textures.remove(tp);
                    }
                    self.request_video_probe(&rec);
                }
                ItemAction::Trash(paths) => {
                    self.trash_paths(&paths);
                }
                ItemAction::RequestPermanentDelete(paths) => {
                    if !paths.is_empty() {
                        self.confirm_perm_delete = Some(paths);
                    }
                }
                ItemAction::OpenProperties(path) => {
                    if let Err(e) = open_properties_dialog(&path) {
                        self.status_line = e;
                    }
                }
            }
        }
    }

    pub(super) fn toggle_sort_column(&mut self, field: ColumnId) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        if tab.query.sort_field == field {
            tab.query.sort_order = tab.query.sort_order.toggle();
        } else {
            tab.query.sort_field = field;
            tab.query.sort_order = match field {
                ColumnId::Name
                | ColumnId::Drive
                | ColumnId::Category
                | ColumnId::Extension
                | ColumnId::FolderPath
                | ColumnId::FullPath => SortOrder::Asc,
                _ => SortOrder::Desc,
            };
        }
        tab.dirty = true;
    }

    pub(super) fn start_transfer(&mut self, sources: Vec<String>, dest_dir: String, is_cut: bool) {
        if sources.is_empty() {
            return;
        }
        let dest_norm = normalize_windows_path(&dest_dir);
        let conflicts = detect_transfer_conflicts(&sources, Path::new(&dest_norm), is_cut);
        if !conflicts.is_empty() {
            self.transfer_conflict = Some(PendingTransferConflict {
                sources,
                dest_dir: dest_norm,
                is_cut,
                conflicts,
                current_idx: 0,
                resolutions: HashMap::new(),
                apply_all: false,
            });
            return;
        }
        self.transfer_cancel.store(false, AtomicOrdering::Relaxed);
        run_file_transfer_in_background(
            sources,
            std::path::PathBuf::from(&dest_norm),
            is_cut,
            HashMap::new(),
            self.transfer_cancel.clone(),
            self.config.db_path(),
            self.bg_tx.clone(),
        );
    }

    pub(super) fn commit_inline_rename(&mut self, old_path: &str, new_name: &str, record_undo: bool) {
        let trimmed = new_name.trim();
        let old_file_name = Path::new(old_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if trimmed.is_empty() || trimmed == old_file_name {
            return;
        }
        match rename_entry(Path::new(old_path), trimmed) {
            Ok(new_path_buf) => {
                let new_path = normalize_windows_path(&new_path_buf.to_string_lossy());
                let final_name = new_path_buf
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(trimmed)
                    .to_string();
                let is_dir = new_path_buf.is_dir();
                let new_ext = if is_dir {
                    String::new()
                } else {
                    new_path_buf
                        .extension()
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default()
                };
                let new_cat = classify_extension(&new_ext, is_dir).to_string();
                if let Some(ref mut db) = self.db {
                    let _ = db.rename_path(old_path, &new_path, &final_name, &new_ext, &new_cat);
                }
                self.folder_sizes.invalidate();
                self.invalidate_covers();
                if let Some(parent) = parent_of_path(old_path) {
                    self.invalidate_tree_cache_for(&parent);
                }
                if record_undo {
                    self.undo_stack.push(UndoOp::Rename {
                        old_path: old_path.to_string(),
                        new_path: new_path.clone(),
                    });
                    self.redo_stack.clear();
                }
                self.mark_all_tabs_dirty();
                self.refresh_active_tab();
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.selected_paths.insert(new_path.clone());
                tab.primary_selected = Some(new_path);
                self.status_line = format!("Renamed to '{}'", final_name);
            }
            Err(e) => {
                self.status_line = e;
            }
        }
    }

    pub(super) fn perform_undo(&mut self) {
        let Some(op) = self.undo_stack.pop() else {
            self.status_line = "Nothing to undo.".to_string();
            return;
        };
        match op {
            UndoOp::Rename { old_path, new_path } => {
                let orig_name = Path::new(&old_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if !orig_name.is_empty() && Path::new(&new_path).exists() {
                    self.commit_inline_rename(&new_path, &orig_name, false);
                    self.redo_stack.push(UndoOp::Rename { old_path, new_path });
                }
            }
            UndoOp::Move { pairs } => {
                let mut undone_pairs = Vec::new();
                for (orig_path, moved_path) in &pairs {
                    let mp = Path::new(moved_path);
                    let op = Path::new(orig_path);
                    if mp.exists() && !op.exists() {
                        if let Some(orig_parent) = op.parent() {
                            if orig_parent.exists() && std::fs::rename(mp, op).is_ok() {
                                undone_pairs.push((orig_path.clone(), moved_path.clone()));
                            }
                        }
                    }
                }
                if !undone_pairs.is_empty() {
                    self.redo_stack.push(UndoOp::Move { pairs: undone_pairs });
                    self.tree_children_cache.clear();
                    self.mark_all_tabs_dirty();
                    self.refresh_active_tab();
                    self.status_line = "Undid file move.".to_string();
                }
            }
            UndoOp::NewFolder { path } => {
                if Path::new(&path).exists() {
                    self.trash_paths(&[path.clone()]);
                    self.redo_stack.push(UndoOp::NewFolder { path });
                    self.status_line = "Undid new folder.".to_string();
                }
            }
        }
    }

    pub(super) fn perform_redo(&mut self) {
        let Some(op) = self.redo_stack.pop() else {
            self.status_line = "Nothing to redo.".to_string();
            return;
        };
        match op {
            UndoOp::Rename { old_path, new_path } => {
                let target_name = Path::new(&new_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if !target_name.is_empty() && Path::new(&old_path).exists() {
                    self.commit_inline_rename(&old_path, &target_name, false);
                    self.undo_stack.push(UndoOp::Rename { old_path, new_path });
                }
            }
            UndoOp::Move { pairs } => {
                let mut redone = Vec::new();
                for (orig_path, moved_path) in &pairs {
                    let op = Path::new(orig_path);
                    let mp = Path::new(moved_path);
                    if op.exists() && !mp.exists() && std::fs::rename(op, mp).is_ok() {
                        redone.push((orig_path.clone(), moved_path.clone()));
                    }
                }
                if !redone.is_empty() {
                    self.undo_stack.push(UndoOp::Move { pairs: redone });
                    self.tree_children_cache.clear();
                    self.mark_all_tabs_dirty();
                    self.refresh_active_tab();
                    self.status_line = "Redid file move.".to_string();
                }
            }
            UndoOp::NewFolder { path } => {
                if !Path::new(&path).exists() && std::fs::create_dir_all(&path).is_ok() {
                    self.undo_stack.push(UndoOp::NewFolder { path });
                    self.tree_children_cache.clear();
                    self.mark_all_tabs_dirty();
                    self.refresh_active_tab();
                    self.status_line = "Redid new folder.".to_string();
                }
            }
        }
    }

    pub(super) fn create_folder_in_active_dir(&mut self) {
        let Some(dir) = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string())
        else {
            self.status_line = "Open a folder first to create a new folder.".to_string();
            return;
        };
        match create_new_folder(Path::new(&dir)) {
            Ok(new_path) => {
                let norm = normalize_windows_path(&new_path.to_string_lossy());
                let name = new_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("New folder")
                    .to_string();
                self.undo_stack.push(UndoOp::NewFolder { path: norm.clone() });
                self.redo_stack.clear();
                self.invalidate_tree_cache_for(&dir);
                self.refresh_active_tab();
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.selected_paths.insert(norm.clone());
                tab.primary_selected = Some(norm.clone());
                tab.scroll_to_selected = true;
                self.inline_rename = Some((norm, name));
                self.inline_rename_focus = true;
            }
            Err(e) => self.status_line = e,
        }
    }

    pub(super) fn create_text_file_in_active_dir(&mut self) {
        let Some(dir) = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string())
        else {
            return;
        };
        match create_new_text_file(Path::new(&dir)) {
            Ok(new_path) => {
                let norm = normalize_windows_path(&new_path.to_string_lossy());
                let name = new_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("New Text Document.txt")
                    .to_string();
                self.refresh_active_tab();
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.selected_paths.insert(norm.clone());
                tab.primary_selected = Some(norm.clone());
                tab.scroll_to_selected = true;
                self.inline_rename = Some((norm, name));
                self.inline_rename_focus = true;
            }
            Err(e) => self.status_line = e,
        }
    }
}
