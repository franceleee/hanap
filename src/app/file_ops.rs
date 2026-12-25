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
        if !paths.is_empty() {
            self.start_file_job(FileJob::Recycle(paths.to_vec()), JobKind::New);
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
                ItemAction::ShowMenu(rec) => self.show_item_menu(rec, None),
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
                ItemAction::OpenFileLocation(path) => self.reveal_in_hanap(&path),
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
                        // Windows asks "Are you sure" itself.
                        self.start_file_job(FileJob::Delete(paths), JobKind::New);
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

    /// Paste and drop. Windows itself asks about equal names and shows the progress.
    pub(super) fn start_transfer(&mut self, sources: Vec<String>, dest_dir: String, is_cut: bool) -> Option<u64> {
        if sources.is_empty() {
            return None;
        }
        let dest = normalize_windows_path(&dest_dir);
        let job = if is_cut {
            FileJob::Move { sources, dest }
        } else {
            FileJob::Copy { sources, dest }
        };
        Some(self.start_file_job(job, JobKind::New))
    }

    /// Hands the work to Windows. on_file_job_done hears how it went.
    pub(super) fn start_file_job(&mut self, job: FileJob, kind: JobKind) -> u64 {
        let id = self.next_file_job;
        self.next_file_job += 1;
        let (tx, ctx) = (self.bg_tx.clone(), self.shell_menu.ctx());
        file_engine::start(job.clone(), self.main_window, self.config.db_path(), move |report| {
            let _ = tx.send(BgEvent::FileJobDone { id, report });
            ctx.request_repaint();
        });
        self.file_jobs.insert(id, (job, kind));
        id
    }

    pub(super) fn on_file_job_done(&mut self, id: u64, report: FileReport) {
        // The program the files came from may go on now.
        self.drop_receipts.remove(&id);
        let Some((job, kind)) = self.file_jobs.remove(&id) else {
            return;
        };
        // Folders whose contents changed, for the tree on the left.
        let mut touched: Vec<String> = match &job {
            FileJob::Copy { dest, .. } | FileJob::Move { dest, .. } => vec![dest.clone()],
            FileJob::Recycle(paths) | FileJob::Delete(paths) => {
                paths.iter().filter_map(|p| parent_of_path(p)).collect()
            }
            _ => Vec::new(),
        };
        touched.extend(report.pairs.iter().flat_map(|(a, b)| [parent_of_path(a), parent_of_path(b)]).flatten());
        touched.sort();
        touched.dedup();
        for folder in &touched {
            self.invalidate_tree_cache_for(folder);
        }
        self.folder_sizes.invalidate();
        self.invalidate_covers();
        self.request_drives();
        self.finish_cut();
        self.status_line = job_message(&job, &kind, &report);

        match (&job, &kind) {
            (FileJob::Rename { path, .. }, JobKind::New) => {
                if let Some((_, new)) = report.pairs.first() {
                    let (old, new) = (path.clone(), new.clone());
                    self.after_rename(&old, &new, JobKind::New);
                }
                return;
            }
            (FileJob::Rename { .. }, JobKind::Undo(op) | JobKind::Redo(op)) => {
                let undo = matches!(kind, JobKind::Undo(_));
                match (report.pairs.first(), op) {
                    (Some((old, new)), _) => self.after_rename(old, new, kind.clone()),
                    // Not done: it can be tried again.
                    (None, op) if undo => self.undo_stack.push(op.clone()),
                    (None, op) => self.redo_stack.push(op.clone()),
                }
                return;
            }
            (FileJob::NewFolder { .. }, JobKind::New) => {
                if let Some((_, path)) = report.pairs.first() {
                    self.after_new_folder(path.clone());
                }
                return;
            }
            _ => {}
        }

        if matches!(job, FileJob::Recycle(_) | FileJob::Delete(_)) && !self.duplicate_groups.is_empty() {
            if let Some(ref db) = self.db {
                if let Ok(groups) = load_duplicate_groups(
                    db,
                    (self.config.duplicate_min_kb * 1024) as i64,
                    &self.config.duplicate_excluded_folders,
                ) {
                    self.duplicate_groups = groups;
                }
            }
        }

        match kind {
            JobKind::New => {
                let pairs = report.pairs;
                if let FileJob::Copy { dest, .. } | FileJob::Move { dest, .. } = &job {
                    self.select_arrived(dest, &pairs);
                }
                let op = match job {
                    FileJob::Copy { .. } => UndoOp::Copy { pairs },
                    FileJob::Move { .. } => UndoOp::Move { pairs },
                    FileJob::Recycle(_) => UndoOp::Recycle { pairs },
                    _ => return,
                };
                if !op.is_empty() {
                    self.undo_stack.push(op);
                    self.redo_stack.clear();
                }
            }
            JobKind::Undo(op) => {
                let (undone, rest) = op.after_undo();
                self.redo_stack.extend(undone);
                self.undo_stack.extend(rest);
            }
            JobKind::Redo(op) => {
                let (redone, rest) = op.after_redo(report.pairs);
                self.undo_stack.extend(redone);
                self.redo_stack.extend(rest);
            }
        }
    }

    /// What was pasted or dropped is selected afterwards, as in Explorer.
    fn select_arrived(&mut self, dest: &str, pairs: &[Pair]) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        if tab.is_searching() || !tab.current_folder().is_some_and(|f| file_engine::same(f, dest)) {
            return;
        }
        let arrived: Vec<String> = pairs
            .iter()
            .map(|(_, to)| to.clone())
            .filter(|to| parent_of_path(to).is_some_and(|p| file_engine::same(&p, dest)))
            .collect();
        if let Some(first) = arrived.first() {
            tab.primary_selected = Some(first.clone());
            tab.selected_paths = arrived.into_iter().collect();
            tab.selection_anchor = None;
        }
    }

    pub(super) fn commit_inline_rename(&mut self, old_path: &str, new_name: &str, kind: JobKind) {
        let trimmed = new_name.trim();
        let old_file_name = Path::new(old_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if trimmed.is_empty() || trimmed == old_file_name {
            return;
        }
        if let Err(e) = check_new_name(trimmed) {
            self.status_line = e;
            return;
        }
        match rename_entry(Path::new(old_path), trimmed) {
            Ok(new) => {
                let new = normalize_windows_path(&new.to_string_lossy());
                self.after_rename(old_path, &new, kind);
            }
            // The name is taken, the file is in use, or it needs an administrator: Windows asks.
            Err(_) => {
                self.start_file_job(
                    FileJob::Rename { path: old_path.to_string(), name: trimmed.to_string() },
                    kind,
                );
            }
        }
    }

    fn after_rename(&mut self, old_path: &str, new_path: &str, kind: JobKind) {
        let new = Path::new(new_path);
        let name = new.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let is_dir = new.is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            new.extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default()
        };
        let category = classify_extension(&ext, is_dir).to_string();
        if let Some(ref mut db) = self.db {
            let _ = db.rename_path(old_path, new_path, &name, &ext, &category);
        }
        self.folder_sizes.invalidate();
        self.invalidate_covers();
        if let Some(parent) = parent_of_path(old_path) {
            self.invalidate_tree_cache_for(&parent);
        }
        match kind {
            JobKind::New => {
                self.undo_stack.push(UndoOp::Rename {
                    old_path: old_path.to_string(),
                    new_path: new_path.to_string(),
                });
                self.redo_stack.clear();
            }
            JobKind::Undo(op) => self.redo_stack.push(op),
            JobKind::Redo(op) => self.undo_stack.push(op),
        }
        self.mark_all_tabs_dirty();
        self.refresh_active_tab();
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.selected_paths.clear();
        tab.selected_paths.insert(new_path.to_string());
        tab.primary_selected = Some(new_path.to_string());
        self.status_line = format!("Renamed to '{}'", name);
    }

    pub(super) fn perform_undo(&mut self) {
        let Some(op) = self.undo_stack.pop() else {
            self.status_line = "Nothing to undo.".to_string();
            return;
        };
        let what = op.name();
        let back = |pairs: &[Pair]| -> Vec<Pair> {
            pairs
                .iter()
                .filter(|(_, now)| file_engine::exists(now))
                .map(|(was, now)| (now.clone(), was.clone()))
                .collect()
        };
        let job = match &op {
            UndoOp::Rename { old_path, new_path } if file_engine::exists(new_path) => {
                let name = file_name_of(old_path);
                let path = new_path.clone();
                self.commit_inline_rename(&path, &name, JobKind::Undo(op));
                return;
            }
            UndoOp::Rename { .. } => None,
            UndoOp::Move { pairs } | UndoOp::Recycle { pairs } => {
                Some(FileJob::MoveTo(back(pairs))).filter(|j| *j != FileJob::MoveTo(Vec::new()))
            }
            UndoOp::Copy { pairs } => {
                let copies: Vec<String> = back(pairs).into_iter().map(|(copy, _)| copy).collect();
                (!copies.is_empty()).then_some(FileJob::Recycle(copies))
            }
            UndoOp::NewFolder { path } => {
                file_engine::exists(path).then(|| FileJob::Recycle(vec![path.clone()]))
            }
        };
        match job {
            Some(job) => {
                self.start_file_job(job, JobKind::Undo(op));
            }
            None => self.status_line = format!("Cannot undo {what}: the files are no longer there."),
        }
    }

    pub(super) fn perform_redo(&mut self) {
        let Some(op) = self.redo_stack.pop() else {
            self.status_line = "Nothing to redo.".to_string();
            return;
        };
        let what = op.name();
        let again = |pairs: &[Pair]| -> Vec<Pair> {
            pairs.iter().filter(|(was, _)| file_engine::exists(was)).cloned().collect()
        };
        let job = match &op {
            UndoOp::Rename { old_path, new_path } if file_engine::exists(old_path) => {
                let name = file_name_of(new_path);
                let path = old_path.clone();
                self.commit_inline_rename(&path, &name, JobKind::Redo(op));
                return;
            }
            UndoOp::Rename { .. } => None,
            UndoOp::Move { pairs } => {
                Some(FileJob::MoveTo(again(pairs))).filter(|j| *j != FileJob::MoveTo(Vec::new()))
            }
            UndoOp::Copy { pairs } => {
                Some(FileJob::CopyTo(again(pairs))).filter(|j| *j != FileJob::CopyTo(Vec::new()))
            }
            UndoOp::Recycle { pairs } => {
                let paths: Vec<String> = again(pairs).into_iter().map(|(was, _)| was).collect();
                (!paths.is_empty()).then_some(FileJob::Recycle(paths))
            }
            UndoOp::NewFolder { path } => parent_of_path(path)
                .filter(|_| !file_engine::exists(path))
                .map(|dir| FileJob::NewFolder { dir, name: file_name_of(path) }),
        };
        match job {
            Some(job) => {
                self.start_file_job(job, JobKind::Redo(op));
            }
            None => self.status_line = format!("Cannot redo {what}: the files are no longer there."),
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
            Ok(path) => self.after_new_folder(normalize_windows_path(&path.to_string_lossy())),
            // Perhaps it needs an administrator: Windows asks, or says why not.
            Err(_) => {
                self.start_file_job(
                    FileJob::NewFolder { dir, name: "New folder".to_string() },
                    JobKind::New,
                );
            }
        }
    }

    /// Selects the new folder with its name ready to be typed.
    fn after_new_folder(&mut self, path: String) {
        self.undo_stack.push(UndoOp::NewFolder { path: path.clone() });
        self.redo_stack.clear();
        let Some(dir) = parent_of_path(&path) else { return };
        self.invalidate_tree_cache_for(&dir);
        // The user may have gone elsewhere while Windows was asking.
        if !self.search_tabs[self.active_search_tab]
            .current_folder()
            .is_some_and(|f| file_engine::same(f, &dir))
        {
            return;
        }
        // In the list, not behind the Folders row, so its name can be typed (gathered.rs).
        self.search_tabs[self.active_search_tab].pending_restore_selection = Some(path.clone());
        self.refresh_active_tab();
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.selected_paths.clear();
        tab.selected_paths.insert(path.clone());
        tab.primary_selected = Some(path.clone());
        tab.scroll_to_selected = true;
        let name = file_name_of(&path);
        self.inline_rename = Some((path, name));
        self.inline_rename_focus = true;
    }
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Splits pairs in done and still possible. Pairs that can never be done again are dropped.
fn split(pairs: Vec<Pair>, done: impl Fn(&Pair) -> bool, possible: impl Fn(&Pair) -> bool) -> (Vec<Pair>, Vec<Pair>) {
    let (did, rest): (Vec<Pair>, Vec<Pair>) = pairs.into_iter().partition(|p| done(p));
    (did, rest.into_iter().filter(|p| possible(p)).collect())
}

impl UndoOp {
    fn is_empty(&self) -> bool {
        match self {
            UndoOp::Move { pairs } | UndoOp::Copy { pairs } | UndoOp::Recycle { pairs } => pairs.is_empty(),
            UndoOp::Rename { .. } | UndoOp::NewFolder { .. } => false,
        }
    }

    /// What an undo really did (it can be cancelled halfway): (for redo, still to undo).
    fn after_undo(self) -> (Option<UndoOp>, Option<UndoOp>) {
        let there = |p: &str| file_engine::exists(p);
        let some = |op: UndoOp| Some(op).filter(|o| !o.is_empty());
        match self {
            UndoOp::Move { pairs } => {
                let (did, rest) = split(pairs, |(_, now)| !there(now), |(_, now)| there(now));
                (some(UndoOp::Move { pairs: did }), some(UndoOp::Move { pairs: rest }))
            }
            UndoOp::Copy { pairs } => {
                let (did, rest) = split(pairs, |(_, now)| !there(now), |(_, now)| there(now));
                (some(UndoOp::Copy { pairs: did }), some(UndoOp::Copy { pairs: rest }))
            }
            UndoOp::Recycle { pairs } => {
                let (did, rest) = split(pairs, |(_, now)| !there(now), |(_, now)| there(now));
                (some(UndoOp::Recycle { pairs: did }), some(UndoOp::Recycle { pairs: rest }))
            }
            UndoOp::NewFolder { path } if there(&path) => (None, Some(UndoOp::NewFolder { path })),
            op => (Some(op), None),
        }
    }

    /// The same for a redo: (for undo, still to redo). `new` is what Windows reported.
    fn after_redo(self, new: Vec<Pair>) -> (Option<UndoOp>, Option<UndoOp>) {
        let there = |p: &str| file_engine::exists(p);
        let some = |op: UndoOp| Some(op).filter(|o| !o.is_empty());
        let made = |p: &Pair| new.iter().any(|n| file_engine::same(&n.0, &p.0));
        match self {
            UndoOp::Move { pairs } => {
                let (_, rest) = split(pairs, made, |(was, _)| there(was));
                (some(UndoOp::Move { pairs: new.clone() }), some(UndoOp::Move { pairs: rest }))
            }
            UndoOp::Copy { pairs } => {
                let (_, rest) = split(pairs, made, |(was, _)| there(was));
                (some(UndoOp::Copy { pairs: new.clone() }), some(UndoOp::Copy { pairs: rest }))
            }
            UndoOp::Recycle { pairs } => {
                let (_, rest) = split(pairs, made, |(was, _)| there(was));
                (some(UndoOp::Recycle { pairs: new.clone() }), some(UndoOp::Recycle { pairs: rest }))
            }
            UndoOp::NewFolder { path } if !there(&path) => (None, Some(UndoOp::NewFolder { path })),
            op => (Some(op), None),
        }
    }
}

/// The line at the bottom when a job ends.
fn job_message(job: &FileJob, kind: &JobKind, report: &FileReport) -> String {
    let n = report.done;
    let items = if n == 1 { "1 item".to_string() } else { format!("{n} items") };
    if n == 0 {
        return match &report.error {
            Some(e) => e.clone(),
            None if report.stopped => "Cancelled.".to_string(),
            None => "Nothing to do.".to_string(),
        };
    }
    let mut text = match (kind, job) {
        (JobKind::Undo(op), _) => format!("Undid {}.", op.name()),
        (JobKind::Redo(op), _) => format!("Redid {}.", op.name()),
        (_, FileJob::Copy { dest, .. }) => format!("Copied {items} to {dest}."),
        (_, FileJob::Move { dest, .. }) => format!("Moved {items} to {dest}."),
        (_, FileJob::Recycle(_)) => format!("Deleted {items}."),
        (_, FileJob::Delete(_)) => format!("Permanently deleted {items}."),
        _ => "Done.".to_string(),
    };
    if let Some(e) = &report.error {
        text.push_str(&format!(" Not everything: {e}"));
    } else if report.stopped {
        text.push_str(" Not everything: cancelled or skipped.");
    }
    text
}
