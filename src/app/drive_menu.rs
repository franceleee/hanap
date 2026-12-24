//! Drive commands: Eject, Rename and Properties, and what the right-click menu asks for while
//! the rest of the app is borrowed. The menu itself is in right_click.rs.

use super::*;
use crate::shell_menu::DriveAction;
use crate::win_fs::is_drive_root;

/// Chosen in a drive menu, carried out at the end of the frame (menus are drawn while the rest
/// of the app is borrowed).
pub(super) enum DriveCmd {
    /// Right-click on a folder or drive that is not in the file list.
    Menu(String),
    BeginRename(String),
    Properties(String),
    Windows(String, DriveAction),
}

/// Name being typed for a drive.
pub(super) struct DriveRename {
    root: String,
    name: String,
    focus: bool,
}

impl HanapApp {
    /// F2 and Alt+Enter on the drive selected in This PC.
    pub(super) fn drive_keys(&self, ui: &egui::Ui) {
        let Some(root) = self.selected_drive_root.as_ref().filter(|r| is_drive_root(r)) else {
            return;
        };
        if ui.ctx().wants_keyboard_input() {
            return;
        }
        let (f2, props) = ui.input(|i| {
            (i.key_pressed(egui::Key::F2), i.modifiers.alt && i.key_pressed(egui::Key::Enter))
        });
        if f2 {
            self.drive_cmds.borrow_mut().push(DriveCmd::BeginRename(root.clone()));
        }
        if props {
            self.drive_cmds.borrow_mut().push(DriveCmd::Properties(root.clone()));
        }
    }

    pub(super) fn run_drive_cmds(&mut self) {
        for cmd in self.drive_cmds.take() {
            let done = match cmd {
                DriveCmd::Menu(path) => {
                    self.show_folder_menu(path);
                    Ok(())
                }
                DriveCmd::Properties(root) => open_properties_dialog(&root),
                DriveCmd::BeginRename(root) => {
                    let name = self.system_drives.iter().find(|d| d.root_path.eq_ignore_ascii_case(&root));
                    if let Some(d) = name.filter(|d| d.is_ready) {
                        let name = d.volume_name.trim().to_string();
                        self.drive_rename = Some(DriveRename { root, name, focus: true });
                    }
                    Ok(())
                }
                DriveCmd::Windows(root, action) => {
                    if matches!(action, DriveAction::Eject | DriveAction::EjectAnyway) {
                        self.status_line = format!("Ejecting {}...", root);
                        #[cfg(windows)]
                        if crate::eject::handles(&root) && !self.ejecting.contains(&root) {
                            self.ejecting.push(root.clone());
                        }
                    }
                    self.shell_menu.drive(&root, action)
                }
            };
            if let Err(e) = done {
                self.status_line = e;
            }
        }
    }

    pub(super) fn ui_rename_drive_modal(&mut self, ctx: &Context) {
        let Some(mut rename) = self.drive_rename.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Rename Drive")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(320.0)
            .show(ctx, |ui| {
                ui.label(format!("New name for {}", rename.root));
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut rename.name).char_limit(32).desired_width(300.0),
                );
                crate::ui_icons::text_menu(&resp, &mut rename.name);
                if std::mem::take(&mut rename.focus) {
                    resp.request_focus();
                }
                let menu_keeps = crate::ui_icons::text_menu_keeps_focus(ui.ctx(), resp.id);
                save = !menu_keeps && ui.input(|i| i.key_pressed(egui::Key::Enter));
                cancel = !menu_keeps && ui.input(|i| i.key_pressed(egui::Key::Escape));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    save |= ui.button("Rename").clicked();
                    cancel |= ui.button("Cancel").clicked();
                });
            });
        if save {
            let action = DriveAction::Rename(rename.name.trim().to_string());
            if let Err(e) = self.shell_menu.drive(&rename.root, action) {
                self.status_line = e;
            }
        } else if open && !cancel {
            self.drive_rename = Some(rename);
        }
    }

    /// Hanap's own Eject ended.
    pub(super) fn on_eject_done(&mut self, root: String, in_use: Option<Vec<String>>) {
        self.ejecting.retain(|r| *r != root);
        match in_use {
            None => {
                self.status_line = format!("{} is ejected. Safe to unplug.", root);
                self.ejected = Some((root, Instant::now()));
            }
            Some(programs) => {
                self.status_line = format!("{} is still in use, not ejected.", root);
                self.eject_busy = Some((root, programs));
            }
        }
    }

    pub(super) fn ui_eject_busy_modal(&mut self, ctx: &Context) {
        let Some((root, programs)) = self.eject_busy.take() else {
            return;
        };
        let mut open = true;
        let mut anyway = false;
        let mut cancel = false;
        egui::Window::new("Drive Still in Use")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .show(ctx, |ui| {
                if programs.is_empty() {
                    ui.label(format!("A program still has something open on {root}, but Windows does not say which one."));
                } else {
                    ui.label(format!("{root} is still in use by: {}", programs.join(", ")));
                }
                ui.label("If you are done with the drive, just eject it. Only a file that is still being saved right now could be lost.");
                cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    anyway = ui.button("Eject Anyway").clicked();
                    cancel |= ui.button("Cancel").clicked();
                });
            });
        if anyway {
            self.drive_cmds.borrow_mut().push(DriveCmd::Windows(root, DriveAction::EjectAnyway));
        } else if open && !cancel {
            self.eject_busy = Some((root, programs));
        }
    }

    /// A drive was plugged in, ejected, renamed or formatted.
    pub(super) fn on_drives_changed(&mut self) {
        self.request_drives();
        // A drive just plugged in can need a moment before its name and size can be read.
        self.drives_recheck = Some(Instant::now() + Duration::from_millis(1500));
    }

    pub(super) fn recheck_drives_when_due(&mut self) {
        if self.drives_recheck.is_some_and(|at| Instant::now() >= at) {
            self.drives_recheck = None;
            self.request_drives();
        }
    }

    /// Takes in a new drive list. Tabs on a drive that is gone go to This PC, as Explorer does;
    /// drives set up in Hanap stay, because their saved index can still be browsed.
    pub(super) fn apply_drives(&mut self, drives: Vec<DriveInfo>) {
        let same = |a: &DriveInfo, b: &DriveInfo| {
            a.root_path == b.root_path
                && a.volume_name == b.volume_name
                && a.total_bytes == b.total_bytes
                && a.is_ready == b.is_ready
                && a.no_media == b.no_media
        };
        let changed: Vec<String> = self
            .system_drives
            .iter()
            .filter(|old| !drives.iter().any(|new| same(old, new)))
            .map(|d| d.root_path.clone())
            .collect();
        // Ejected but still plugged in counts as gone: there is nothing left to browse.
        let gone: Vec<String> = changed
            .iter()
            .filter(|root| !drives.iter().any(|d| d.root_path == **root && !d.no_media))
            .cloned()
            .collect();
        self.system_drives = drives;
        if changed.is_empty() {
            return;
        }
        let on = |path: &str, roots: &[String]| {
            let path = path.to_ascii_lowercase();
            roots.iter().any(|r| path.starts_with(&r.to_ascii_lowercase()))
        };
        self.tree_children_cache.retain(|path, _| !on(path, &changed));
        let ejected = self.ejected.as_ref().filter(|(_, at)| at.elapsed() < Duration::from_secs(60));
        let news: Vec<&str> = gone
            .iter()
            .map(String::as_str)
            .filter(|root| !self.ejecting.iter().any(|r| r == root) && ejected.map_or(true, |(r, _)| r != root))
            .collect();
        if !news.is_empty() {
            self.status_line = format!("{} is no longer connected.", news.join(", "));
        }
        if self.selected_drive_root.as_deref().is_some_and(|p| on(p, &gone)) {
            self.selected_drive_root = None;
        }
        let has_index = |path: &str| {
            self.config.drives.iter().any(|d| on(path, &[normalize_windows_path(&d.root_path)]))
        };
        let mut leave_front = false;
        for (i, tab) in self.search_tabs.iter_mut().enumerate() {
            let Some(folder) = tab.current_folder().map(str::to_string) else { continue };
            if on(&folder, &gone) && !has_index(&folder) {
                if i == self.active_search_tab {
                    leave_front = true;
                } else {
                    tab.navigate_to(TabLocation::ThisPc, true);
                }
            } else if on(&folder, &changed) {
                tab.dirty = true;
            }
        }
        if leave_front {
            self.navigate_active_tab(TabLocation::ThisPc, true);
        }
    }

    /// The pause for an Eject or Format is over: watch the drive again if it is still there.
    pub(super) fn watch_drives_again(&mut self) {
        self.restart_watcher();
        self.active_folder_watcher = None;
        self.sync_active_folder_watcher();
        self.on_drives_changed();
    }
}
