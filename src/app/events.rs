//! [Claude] 1.0.7: Background events, thumbnails, video probes and drive scans. Moved out of app.rs unchanged.

use super::*;
use crate::shell_menu::DriveAction;

impl HanapApp {
    pub(super) fn process_bg_events(&mut self, ctx: &Context) {
        let mut need_refresh = false;
        let mut need_stats = false;

        // Folders, searches, totals and drive lists read on the loader threads (loader.rs).
        self.drain_loader();

        // Drain async decoded thumbnail images
        while let Some((path, img_opt)) = self.thumb_loader.try_recv() {
            self.pending_thumbs.remove(&path);
            if self.textures.len() > 320 {
                self.textures.clear();
            }
            match img_opt {
                Some(img) => {
                    let handle = ctx.load_texture(&path, img, egui::TextureOptions::LINEAR);
                    self.textures.insert(path, handle);
                }
                None => {
                    self.failed_textures.insert(path);
                }
            }
        }

        self.drain_covers(ctx);
        self.drain_openers(ctx);

        while let Ok(ev) = self.bg_rx.try_recv() {
            match ev {
                BgEvent::ScanProgress { drive, scanned } => {
                    self.status_line = format!("Scanning {} — {} items indexed...", drive, scanned);
                }
                BgEvent::ScanFinished {
                    drive,
                    total_indexed,
                    removed,
                } => {
                    self.status_line = format!(
                        "Finished scanning {}: {} items ({} stale entries cleaned).",
                        drive, total_indexed, removed
                    );
                    self.folder_sizes.invalidate();
                    self.invalidate_covers();
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::VideoProbed { file_id, .. } => {
                    self.probing_ids.remove(&file_id);
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::VideoBatchProgress {
                    processed,
                    remaining,
                } => {
                    if !self.video_batch_running {
                        // Late tick from a stopped worker: keep the "stopped" message.
                    } else if remaining == 0 {
                        self.video_batch_running = false;
                        self.status_line = format!(
                            "Video preview scan complete ({} videos processed).",
                            processed
                        );
                    } else {
                        self.status_line = format!(
                            "Reading video lengths & previews ({}): {} done, {} remaining...",
                            self.config.preview_scan_speed.label(),
                            processed,
                            remaining
                        );
                    }
                    // Reloading the open folder every few videos is what made browsing sluggish;
                    // refresh at most every 20 s while the scan runs (the end of the scan always refreshes).
                    if remaining == 0
                        || self.video_batch_last_refresh.elapsed() >= Duration::from_secs(20)
                    {
                        self.video_batch_last_refresh = Instant::now();
                        need_refresh = true;
                        need_stats = true;
                    }
                }
                BgEvent::VideoBatchEnded {
                    run_id,
                    processed,
                    remaining,
                    stopped,
                } => {
                    // Only the current run may change the button state.
                    if run_id == self.video_batch_run_id {
                        let was_running = self.video_batch_running;
                        self.video_batch_running = false;
                        self.video_batch_pause.store(false, AtomicOrdering::Relaxed);
                        if stopped {
                            if was_running {
                                self.status_line = format!(
                                    "Preview scan ended early ({} done). Previews made so far are kept.",
                                    processed
                                );
                            }
                        } else if remaining == 0 {
                            self.status_line = format!(
                                "Video preview scan complete ({} videos processed).",
                                processed
                            );
                        } else {
                            self.status_line = format!(
                                "Preview scan finished ({} done). {} videos could not be read and are still pending.",
                                processed, remaining
                            );
                        }
                    }
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::DuplicateProgress { stage, done, total } => {
                    self.dup_progress_text = format!("{} ({}/{})", stage, done, total);
                    self.dup_progress_frac = if total > 0 {
                        (done as f32 / total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    self.status_line = self.dup_progress_text.clone();
                }
                BgEvent::DuplicateFailed(msg) => {
                    self.dup_scanning = false;
                    self.dup_pause.store(false, AtomicOrdering::Relaxed);
                    self.dup_progress_text.clear();
                    self.status_line = msg;
                }
                BgEvent::DuplicateFinished { groups, stopped } => {
                    self.dup_scanning = false;
                    self.dup_pause.store(false, AtomicOrdering::Relaxed);
                    let total_wasted: i64 = groups.iter().map(|g| g.wasted_bytes()).sum();
                    self.status_line = if stopped {
                        format!(
                            "Duplicate scan stopped. Showing {} groups confirmed so far ({} recoverable). Checks already done are kept, so the next scan continues from there.",
                            groups.len(),
                            format_bytes(total_wasted)
                        )
                    } else {
                        format!(
                            "Duplicate scan complete: {} groups ({} recoverable).",
                            groups.len(),
                            format_bytes(total_wasted)
                        )
                    };
                    self.dup_progress_text.clear();
                    // The list may have been edited while the scan ran.
                    let mut groups = groups;
                    for g in &mut groups {
                        g.files
                            .retain(|f| !is_excluded(&f.path, &self.config.duplicate_excluded_folders));
                    }
                    groups.retain(|g| g.files.len() > 1);
                    self.duplicate_groups = groups;
                    self.selected_dup_group = if self.duplicate_groups.is_empty() {
                        None
                    } else {
                        Some(0)
                    };
                }
                BgEvent::WatcherChanged => {
                    // [Claude] 1.0.14: the index watcher covers whole drives and fires for every
                    // file any program writes. Reloading the folder and counting the whole index
                    // on each one is what froze the window while the PC was busy. The open folder
                    // has its own watcher (ActiveDirChanged); here only searches and totals
                    // follow the index, at most every few seconds (see below).
                    self.stats_wanted = true;
                    self.index_refresh_wanted = true;
                }
                BgEvent::StatusMessage(msg) => {
                    self.status_line = msg;
                }
                BgEvent::FileOpProgress(msg) => {
                    self.status_line = msg;
                }
                BgEvent::FileOpFinished { message, dest_dir } => {
                    self.status_line = message;
                    self.folder_sizes.invalidate();
                    self.invalidate_covers();
                    self.finish_cut();
                    self.invalidate_tree_cache_for(&dest_dir);
                    self.request_drives();
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::FileTransferTick(prog) => {
                    self.active_transfer = Some(prog);
                }
                BgEvent::FileTransferFinished {
                    message,
                    dest_dir,
                    moved_pairs,
                } => {
                    self.active_transfer = None;
                    self.status_line = message;
                    self.folder_sizes.invalidate();
                    self.invalidate_covers();
                    if !moved_pairs.is_empty() {
                        self.undo_stack.push(UndoOp::Move { pairs: moved_pairs });
                        self.redo_stack.clear();
                    }
                    self.finish_cut();
                    self.invalidate_tree_cache_for(&dest_dir);
                    self.request_drives();
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::ShellClipboardChanged => {
                    // Let Paste use what Windows now holds, not an older Hanap copy.
                    self.clipboard_paths.clear();
                    self.clipboard_is_cut = false;
                }
                BgEvent::DrivesChanged => self.on_drives_changed(),
                BgEvent::EjectDone { root, in_use } => self.on_eject_done(root, in_use),
                BgEvent::EjectWithWindows(root) => {
                    if let Err(e) = self.shell_menu.drive(&root, DriveAction::EjectWithWindows) {
                        self.status_line = e;
                    }
                }
                BgEvent::DriveWatchAgain => self.watch_drives_again(),
                BgEvent::ActiveDirChanged => {
                    if let Some(dir) = self.search_tabs[self.active_search_tab]
                        .current_folder()
                        .map(|s| s.to_string())
                    {
                        self.invalidate_tree_cache_for(&dir);
                    }
                    need_refresh = true;
                }
                BgEvent::LiveSearchResults {
                    tab_id,
                    generation,
                    mut records,
                } => {
                    if let Some(tab) = self.search_tabs.iter_mut().find(|t| t.id == tab_id) {
                        if tab.search_generation == generation {
                            sort_records(&mut records, tab.query.sort_field, tab.query.sort_order);
                            tab.results = records;
                            tab.is_live_searching = false;
                        }
                    }
                }
            }
        }

        if need_stats {
            self.refresh_stats();
        }
        if need_refresh {
            self.mark_all_tabs_dirty();
            // Do not wait: the answer is applied when the loader has it.
            self.refresh_active_tab_waiting(Duration::ZERO);
        }

        // Index changes from the drive watcher, throttled.
        const INDEX_FOLLOW: Duration = Duration::from_secs(3);
        if self.stats_wanted {
            let since = self.last_stats_request.elapsed();
            if since >= INDEX_FOLLOW {
                self.refresh_stats();
            } else {
                ctx.request_repaint_after(INDEX_FOLLOW - since);
            }
        }
        if self.index_refresh_wanted {
            let since = self.last_index_refresh.elapsed();
            if since >= INDEX_FOLLOW {
                self.index_refresh_wanted = false;
                self.last_index_refresh = Instant::now();
                let mut active_follows = false;
                for (i, t) in self.search_tabs.iter_mut().enumerate() {
                    let follows_index = t.is_searching() || t.is_offline_archive;
                    if follows_index && !t.is_live_searching {
                        t.dirty = true;
                        if i == self.active_search_tab {
                            active_follows = true;
                        }
                    }
                }
                if active_follows {
                    self.refresh_active_tab_waiting(Duration::ZERO);
                }
            } else {
                ctx.request_repaint_after(INDEX_FOLLOW - since);
            }
        }

        if !self.pending_thumbs.is_empty()
            || self.open_with.waiting()
            || self.covers_busy()
            || self.active_transfer.is_some()
            || self.search_tabs.iter().any(|t| t.is_live_searching)
        {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    pub(super) fn invalidate_tree_cache_for(&mut self, folder: &str) {
        self.tree_children_cache.remove(folder);
        if let Some(parent) = parent_of_path(folder) {
            self.tree_children_cache.remove(&parent);
        }
    }

    pub(super) fn get_or_load_thumb(&mut self, image_path: &str, max_dim: u32) -> Option<TextureHandle> {
        if let Some(tex) = self.textures.get(image_path) {
            return Some(tex.clone());
        }
        if self.failed_textures.contains(image_path) {
            return None;
        }
        if !self.pending_thumbs.contains(image_path) && self.pending_thumbs.len() < 24 {
            self.pending_thumbs.insert(image_path.to_string());
            self.thumb_loader.request(image_path.to_string(), max_dim);
        }
        None
    }

    pub(super) fn request_video_probe(&mut self, file: &FileRecord) {
        if file.category != "video" || file.id <= 0 || self.probing_ids.contains(&file.id) {
            return;
        }
        self.probing_ids.insert(file.id);
        probe_single_video_in_background(
            self.config.db_path(),
            self.config.thumbs_dir(),
            self.config.ffmpeg_dir.clone(),
            file.id,
            file.path.clone(),
            self.bg_tx.clone(),
        );
    }

    pub(super) fn trigger_scan_drive(&mut self, root_path: String) {
        self.status_line = format!("Starting scan on {}...", root_path);
        scan_drive_in_background(
            self.config.db_path(),
            root_path,
            self.config.ignored_folder_names.clone(),
            self.bg_tx.clone(),
        );
    }

    pub(super) fn start_video_batch_probe(&mut self) {
        if self.video_batch_running {
            return;
        }
        // Fresh flags per run: a worker still finishing its last video after Stop can never be revived.
        self.video_batch_cancel = Arc::new(AtomicBool::new(false));
        self.video_batch_pause = Arc::new(AtomicBool::new(false));
        self.video_batch_run_id += 1;
        self.video_batch_running = true;
        self.video_batch_last_refresh = Instant::now();
        self.status_line = format!(
            "Reading video lengths & generating previews in background ({})...",
            self.config.preview_scan_speed.label()
        );
        probe_pending_videos_in_background(
            self.config.db_path(),
            self.config.thumbs_dir(),
            self.config.ffmpeg_dir.clone(),
            self.video_batch_cancel.clone(),
            self.video_batch_pause.clone(),
            self.video_batch_speed.clone(),
            self.video_batch_run_id,
            self.bg_tx.clone(),
        );
    }
}
