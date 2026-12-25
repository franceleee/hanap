//! [Claude] 1.0.9: one view for every folder, with exceptions. The rules live in
//! crate::folder_view; this file runs them each frame and holds the buttons and Settings list.

use super::*;
use crate::folder_view::{exception_for, folder_key, FolderView, FolderViewException};

const OWN_VIEW_KEYS: &str = "hanap_own_view_keys";

/// True when this folder has its own view (for right-click menus, which only see the ctx).
pub(super) fn has_own_view(ctx: &Context, folder: &str) -> bool {
    let key = folder_key(folder);
    ctx.data(|d| d.get_temp::<Arc<Vec<String>>>(egui::Id::new(OWN_VIEW_KEYS)))
        .is_some_and(|keys| keys.contains(&key))
}

fn folder_name(folder: &str) -> String {
    let trimmed = folder.trim_end_matches(['\\', '/']);
    Path::new(trimmed)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| folder.to_string())
}

impl HanapApp {
    /// Runs once per frame before the folder is drawn: keeps the user's view changes and
    /// shows the right view for the folder in the active tab.
    pub(super) fn sync_folder_view(&mut self, ctx: &Context) {
        // A column edge or the zoom slider is being dragged: save once it is let go.
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let shown_sort = self
            .view_keeper
            .shown_tab()
            .and_then(|id| self.search_tabs.iter().find(|t| t.id == id))
            .map(|t| (t.query.sort_field, t.query.sort_order));
        let tab = &self.search_tabs[self.active_search_tab];
        let id = tab.id;
        let folder = tab.current_folder().map(|s| s.to_string());
        let sort = (tab.query.sort_field, tab.query.sort_order);
        let res = self
            .view_keeper
            .sync(&mut self.config, shown_sort, id, folder.as_deref(), sort);
        if let Some((field, order)) = res.sort {
            let tab = &mut self.search_tabs[self.active_search_tab];
            tab.query.sort_field = field;
            tab.query.sort_order = order;
            tab.dirty = true;
        }
        // Folders on top was switched, here or in another window: sort again.
        let folders_first = self.config.folders_on_top;
        let tab = &mut self.search_tabs[self.active_search_tab];
        if tab.query.folders_first != folders_first {
            tab.query.folders_first = folders_first;
            tab.dirty = true;
        }
        if tab.gather_folders != self.config.gather_folders {
            tab.gather_folders = self.config.gather_folders;
            tab.selected_paths.clear();
            tab.primary_selected = None;
            tab.selection_anchor = None;
            tab.dirty = true;
        }
        if res.save {
            if let Err(e) = self.config.save() {
                self.status_line = format!("The folder view was not saved: {}", e);
            }
        }
        let keys: Arc<Vec<String>> = Arc::new(
            self.config
                .folder_view_exceptions
                .iter()
                .map(|e| folder_key(&e.path))
                .collect(),
        );
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(OWN_VIEW_KEYS), keys));
    }

    /// Gives a folder its own view (starting from the view it shows now), or takes it away.
    pub(super) fn toggle_own_view(&mut self, folder: &str) {
        let key = folder_key(folder);
        let name = folder_name(folder);
        let list = &mut self.config.folder_view_exceptions;
        if let Some(i) = list.iter().position(|e| folder_key(&e.path) == key) {
            list.remove(i);
            self.status_line = format!("{} uses the universal view again.", name);
        } else {
            let tab = &self.search_tabs[self.active_search_tab];
            let sort = (tab.query.sort_field, tab.query.sort_order);
            let view = self.view_keeper.view_for(&self.config, folder, sort);
            self.config.folder_view_exceptions.push(FolderViewException {
                path: normalize_windows_path(folder),
                include_subfolders: false,
                view,
            });
            self.status_line = format!(
                "{} now keeps its own view. Change the view inside it; other folders keep the universal view.",
                name
            );
        }
        if let Err(e) = self.config.save() {
            self.status_line = format!("The own-view setting was not saved: {}", e);
        }
    }

    /// Toolbar button: lit when the folder has its own view (or its parent's).
    pub(super) fn ui_own_view_button(&mut self, ui: &mut egui::Ui, folder: Option<&str>) {
        let list = &self.config.folder_view_exceptions;
        let idx = folder.and_then(|f| exception_for(f, list));
        let tip = match (folder, idx) {
            (None, _) => "Own folder view: open a folder first (this page uses the universal view)".to_string(),
            (Some(_), None) => {
                "This folder uses the universal view, like every folder. Click to give it its own view.".to_string()
            }
            (Some(f), Some(i)) if folder_key(&list[i].path) == folder_key(f) => {
                "This folder keeps its own view. Click to make it use the universal view again.".to_string()
            }
            (Some(_), Some(i)) => format!(
                "This folder uses the own view of {} (subfolders included). Click to give it a view of its own.",
                list[i].path
            ),
        };
        let resp = crate::ui_icons::toggle_button(
            ui,
            crate::ui_icons::Icon::FolderView,
            &tip,
            folder.is_some(),
            idx.is_some(),
        );
        if resp.clicked() {
            if let Some(f) = folder {
                self.toggle_own_view(f);
            }
        }
    }

    /// Drives & Settings: the universal view and the folders that keep their own.
    pub(super) fn ui_folder_view_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Folder Views");
        ui.label(
            RichText::new(
                "Every folder uses the universal view. Changing the layout, sort, groups, zoom or columns in a normal folder changes it for all of them. The folders below keep their own view instead: add one with the folder-view button in the toolbar or by right-clicking a folder.",
            )
            .small()
            .color(theme::text_secondary()),
        );
        ui.add_space(6.0);
        ui.label(format!(
            "Universal view: {}",
            FolderView::universal(&self.config).summary()
        ));
        ui.add_space(4.0);

        let mut open: Option<String> = None;
        let mut remove: Option<usize> = None;
        let mut changed = false;
        if self.config.folder_view_exceptions.is_empty() {
            ui.label(RichText::new("No folders with their own view.").color(theme::text_muted()));
        } else {
            egui::Grid::new("folder_view_exceptions")
                .spacing([14.0, 4.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Folder").strong());
                    ui.label(RichText::new("Subfolders too").strong());
                    ui.label(RichText::new("Its view").strong());
                    ui.label("");
                    ui.end_row();
                    for (i, ex) in self.config.folder_view_exceptions.iter_mut().enumerate() {
                        crate::ui_icons::copy_menu(&ui.label(&ex.path), &[("folder path", &ex.path)]);
                        if ui
                            .checkbox(&mut ex.include_subfolders, "")
                            .on_hover_text("Its subfolders use this view too (unless they have their own)")
                            .changed()
                        {
                            changed = true;
                        }
                        ui.label(RichText::new(ex.view.summary()).small().color(theme::text_secondary()));
                        ui.horizontal(|ui| {
                            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Open, "Open this folder", true).clicked() {
                                open = Some(ex.path.clone());
                            }
                            if ui.small_button("×").on_hover_text("Use the universal view again").clicked() {
                                remove = Some(i);
                            }
                        });
                        ui.end_row();
                    }
                });
        }
        if let Some(i) = remove {
            let path = self.config.folder_view_exceptions[i].path.clone();
            self.toggle_own_view(&path);
        } else if changed {
            if let Err(e) = self.config.save() {
                self.status_line = format!("The folder view list was not saved: {}", e);
            }
        }
        if let Some(path) = open {
            let ctx = ui.ctx().clone();
            self.active_tab = ActiveTab::Explorer;
            self.handle_item_actions(&ctx, vec![ItemAction::OpenFolderInCurrentTab(path)]);
        }
    }
}
