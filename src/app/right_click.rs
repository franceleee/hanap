//! [Claude] 1.0.25: right-click. One menu, Windows' own, in Windows 10's order; Hanap adds
//! "Open in new tab", its folder views (empty space) and one Hanap submenu. shell_menu.rs shows
//! it; what Hanap does itself comes back through on_menu_picked.

use std::cell::RefCell;

use super::folder_covers::has_chosen_cover;
use super::drive_menu::DriveCmd;
use super::*;
use crate::shell_menu::{Extra, Picked, Popup, Target};
use crate::win_fs::is_drive_root;

fn press_id() -> egui::Id {
    egui::Id::new("hanap_right_press")
}

/// A new right press: forget what the last one was on. Once per frame, before anything is drawn.
pub(super) fn note_right_press(ctx: &Context) {
    if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary)) {
        ctx.data_mut(|d| {
            d.remove::<egui::Id>(press_id());
            d.remove::<bool>(press_id());
        });
    }
}

/// This press became a drag (dragging.rs): no menu when it ends.
pub(super) fn right_press_is_drag(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(press_id(), true));
}

pub(super) fn right_press_was_drag(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(press_id())) == Some(true)
}

/// Right button pressed and let go on this, and nothing on top of it. egui's own test fails when
/// the hand slips a few pixels or the button is held for a moment; then no menu opened.
pub(super) fn right_clicked(resp: &egui::Response) -> bool {
    let ctx = &resp.ctx;
    if right_press_was_drag(ctx) {
        return false;
    }
    if resp.is_pointer_button_down_on() && ctx.input(|i| i.pointer.secondary_down()) {
        ctx.data_mut(|d| d.insert_temp(press_id(), resp.id));
    }
    resp.secondary_clicked()
        || (ctx.input(|i| i.pointer.button_released(egui::PointerButton::Secondary))
            && resp.contains_pointer()
            && ctx.data(|d| d.get_temp::<egui::Id>(press_id())) == Some(resp.id))
}

/// Right-click on a folder or drive outside the file list (tree, Quick Access, address bar...).
pub(super) fn folder_menu(resp: &egui::Response, path: &str, cmds: &RefCell<Vec<DriveCmd>>) {
    if right_clicked(resp) {
        cmds.borrow_mut().push(DriveCmd::Menu(path.to_string()));
    }
}

/// What a line of Hanap's own does.
pub(super) enum MenuCmd {
    Item(ItemAction),
    View(ViewMode),
    Sort(ColumnId),
    Order(SortOrder),
    Group(GroupBy),
    CheckBoxes,
    FoldersOnTop,
    GatherFolders,
    Refresh,
    Undo,
    Scan(String),
    NewWindow(String),
    Explorer(String),
}

/// The menu on screen.
pub(super) struct OpenMenu {
    id: u64,
    cmds: Vec<MenuCmd>,
    /// What it is for: the clicked item and the rest of the selection, or the open folder.
    paths: Vec<String>,
    /// The clicked item of the file list.
    rec: Option<FileRecord>,
}

#[cfg(test)]
impl OpenMenu {
    pub(super) fn id(&self) -> u64 {
        self.id
    }
}

/// Collects Hanap's lines and what they do.
#[derive(Default)]
struct Lines(Vec<MenuCmd>);

impl Lines {
    fn add(&mut self, text: &str, cmd: MenuCmd) -> Extra {
        self.checked(text, false, cmd)
    }

    fn checked(&mut self, text: &str, checked: bool, cmd: MenuCmd) -> Extra {
        self.0.push(cmd);
        Extra::Item { text: text.to_string(), pick: self.0.len() as u32 - 1, enabled: true, checked }
    }

    /// The Hanap submenu lines for a folder or drive.
    fn folder(&mut self, ctx: &Context, path: &str) -> Vec<Extra> {
        let p = || path.to_string();
        let mut out = vec![self.checked("Own view for this folder", has_own_view(ctx, path), MenuCmd::Item(ItemAction::ToggleOwnView(p())))];
        if has_chosen_cover(ctx, path) {
            out.push(self.add("Use automatic folder cover", MenuCmd::Item(ItemAction::ClearFolderCover(p()))));
        }
        out.push(self.add("Exclude from Duplicates", MenuCmd::Item(ItemAction::ExcludeFromDuplicates(p()))));
        out.push(self.add("Scan now", MenuCmd::Scan(p())));
        out.push(Extra::Line);
        out.push(self.add("Copy path", MenuCmd::Item(ItemAction::CopyText(p(), "path"))));
        out.push(self.add("Open in Windows Explorer", MenuCmd::Explorer(p())));
        out
    }
}

impl HanapApp {
    fn is_pinned(&self, path: &str) -> bool {
        self.config.pinned_folders.iter().any(|p| p.eq_ignore_ascii_case(path))
    }

    fn open_popup(&mut self, popup: Popup, lines: Lines, paths: Vec<String>, rec: Option<FileRecord>) {
        match self.shell_menu.popup(popup) {
            Ok(id) => self.open_menu = Some(OpenMenu { id, cmds: lines.0, paths, rec }),
            Err(e) => self.status_line = e,
        }
    }

    /// Screen position of an item's lower left corner, for the menu opened from the keyboard.
    pub(super) fn screen_place_of(&self, ctx: &Context, path: &str) -> Option<(i32, i32)> {
        let rect = self.last_item_rects.iter().find(|(p, _)| p == path)?.1;
        let window = ctx.input(|i| i.viewport().inner_rect)?;
        let at = (window.min + rect.left_bottom().to_vec2()).to_vec2() * ctx.pixels_per_point();
        Some((at.x as i32, at.y as i32))
    }

    /// The menu of an item in the file list. Like Explorer, right-clicking something outside the
    /// selection selects it first.
    pub(super) fn show_item_menu(&mut self, rec: FileRecord, at: Option<(i32, i32)>) {
        let ctx = self.shell_menu.ctx();
        let tab = &mut self.search_tabs[self.active_search_tab];
        if !tab.selected_paths.contains(&rec.path) {
            tab.selected_paths.clear();
            tab.selected_paths.insert(rec.path.clone());
            tab.selection_anchor = tab.results.iter().position(|r| r.path == rec.path);
        }
        tab.primary_selected = Some(rec.path.clone());
        let found = tab.is_searching() || tab.location == TabLocation::AllIndexed;

        let mut paths = vec![rec.path.clone()];
        paths.extend(self.selected_paths_ordered().into_iter().filter(|p| *p != rec.path));
        // Windows builds one menu per folder. With search results from several folders its items
        // apply to the clicked one; Cut, Copy and Delete still take the whole selection.
        let parent = parent_of_path(&rec.path);
        let together = paths.iter().all(|p| parent_of_path(p) == parent);
        let shown = if together { paths.clone() } else { vec![rec.path.clone()] };

        let mut lines = Lines::default();
        let mut after_open = Vec::new();
        let hanap;
        let open = lines.add("Open", MenuCmd::Item(ItemAction::Open(rec.clone())));
        if rec.is_dir {
            after_open.push(lines.add("Open in new tab", MenuCmd::Item(ItemAction::OpenFolderInNewTab(rec.path.clone()))));
            after_open.push(lines.add("Open in new window", MenuCmd::NewWindow(rec.path.clone())));
            hanap = lines.folder(&ctx, &rec.path);
        } else {
            let folder = rec.parent_dir.clone();
            if found && !folder.is_empty() {
                after_open.push(lines.add("Open file location", MenuCmd::Item(ItemAction::OpenFileLocation(rec.path.clone()))));
            }
            let mut h = Vec::new();
            if crate::folder_cover::can_be_cover(&rec.category, &rec.ext) && !folder.is_empty() {
                let cmd = ItemAction::SetFolderCover { folder, picture: rec.path.clone() };
                h.push(lines.add("Use as folder cover", MenuCmd::Item(cmd)));
            }
            if rec.category == "video" && rec.id > 0 {
                h.push(lines.add("Refresh preview picture", MenuCmd::Item(ItemAction::RefreshVideoFrame(rec.clone()))));
            }
            if !h.is_empty() {
                h.push(Extra::Line);
            }
            h.push(lines.add("Copy path", MenuCmd::Item(ItemAction::CopyText(rec.path.clone(), "path"))));
            h.push(lines.add("Copy name", MenuCmd::Item(ItemAction::CopyText(rec.name.clone(), "file name"))));
            h.push(lines.add("Show in Windows Explorer", MenuCmd::Item(ItemAction::RevealInExplorer(rec.path.clone()))));
            hanap = h;
        }
        let offline = std::iter::once(open).chain(after_open.clone()).chain([Extra::Line]).chain(hanap.clone()).collect();
        let popup = Popup {
            target: Some(Target::Items(shown)),
            at,
            extended: ctx.input(|i| i.modifiers.shift) && at.is_none(),
            can_rename: true,
            pinned: self.is_pinned(&rec.path),
            after_open,
            hanap,
            offline,
            ..Default::default()
        };
        self.open_popup(popup, lines, paths, Some(rec));
    }

    /// The menu of a folder or drive shown elsewhere: tree, Quick Access, This PC, address bar.
    pub(super) fn show_folder_menu(&mut self, path: String) {
        let ctx = self.shell_menu.ctx();
        let mut lines = Lines::default();
        let open = lines.add("Open", MenuCmd::Item(ItemAction::OpenFolderInCurrentTab(path.clone())));
        let new_tab = lines.add("Open in new tab", MenuCmd::Item(ItemAction::OpenFolderInNewTab(path.clone())));
        let new_window = lines.add("Open in new window", MenuCmd::NewWindow(path.clone()));
        let hanap = lines.folder(&ctx, &path);
        let pinned = self.is_pinned(&path);
        // A pinned folder that is gone or on a drive that is not plugged in can still be unpinned.
        let mut offline = vec![open, new_tab.clone(), new_window.clone(), Extra::Line];
        if pinned {
            offline.push(lines.add("Unpin from Quick access", MenuCmd::Item(ItemAction::UnpinFolder(path.clone()))));
        }
        offline.extend(hanap.clone());
        if self.search_tabs[self.active_search_tab].location == TabLocation::ThisPc && is_drive_root(&path) {
            self.selected_drive_root = Some(path.clone());
        }
        let popup = Popup {
            target: Some(Target::Items(vec![path.clone()])),
            extended: ctx.input(|i| i.modifiers.shift),
            // Folders are renamed in the file list, drives anywhere.
            can_rename: is_drive_root(&path),
            pinned,
            after_open: vec![new_tab, new_window],
            hanap,
            offline,
            ..Default::default()
        };
        self.open_popup(popup, lines, vec![path], None);
    }

    /// The menu on empty space.
    pub(super) fn show_background_menu(&mut self) {
        let ctx = self.shell_menu.ctx();
        let dir = self.search_tabs[self.active_search_tab].current_folder().map(str::to_string);
        let this_pc = self.search_tabs[self.active_search_tab].location == TabLocation::ThisPc;
        let (sort, order) = {
            let q = &self.search_tabs[self.active_search_tab].query;
            (q.sort_field, q.sort_order)
        };
        let mut lines = Lines::default();
        let mut top = Vec::new();
        if !this_pc {
            let mode = self.config.view_mode;
            let mut views: Vec<Extra> =
                ViewMode::ALL.iter().map(|v| lines.checked(v.label(), mode == *v, MenuCmd::View(*v))).collect();
            views.push(Extra::Line);
            views.push(lines.checked("Item check boxes", self.config.show_item_checkboxes, MenuCmd::CheckBoxes));
            top.push(Extra::Sub { text: "View".into(), items: views });

            // Explorer's four, then whatever other columns are shown.
            let mut fields = vec![ColumnId::Name, ColumnId::Modified, ColumnId::Category, ColumnId::Size];
            for c in self.config.column_specs.iter().filter(|c| c.visible || c.id == sort) {
                if !fields.contains(&c.id) {
                    fields.push(c.id);
                }
            }
            let mut sorts: Vec<Extra> =
                fields.iter().map(|f| lines.checked(f.label(), sort == *f, MenuCmd::Sort(*f))).collect();
            sorts.push(Extra::Line);
            sorts.push(lines.checked("Ascending", order == SortOrder::Asc, MenuCmd::Order(SortOrder::Asc)));
            sorts.push(lines.checked("Descending", order == SortOrder::Desc, MenuCmd::Order(SortOrder::Desc)));
            sorts.push(Extra::Line);
            sorts.push(lines.checked("Folders on top", self.config.folders_on_top, MenuCmd::FoldersOnTop));
            sorts.push(lines.checked("Folders in one entry", self.config.gather_folders, MenuCmd::GatherFolders));
            top.push(Extra::Sub { text: "Sort by".into(), items: sorts });

            let group = self.config.group_by;
            let mut groups: Vec<Extra> = GroupBy::ALL
                .iter()
                .filter(|g| **g != GroupBy::None)
                .map(|g| lines.checked(g.label(), group == *g, MenuCmd::Group(*g)))
                .collect();
            groups.push(lines.checked("(None)", group == GroupBy::None, MenuCmd::Group(GroupBy::None)));
            top.push(Extra::Sub { text: "Group by".into(), items: groups });
        }
        top.push(lines.add("Refresh", MenuCmd::Refresh));
        if let Some(what) = self.undo_stack.last().map(UndoOp::name) {
            top.push(Extra::Line);
            top.push(lines.add(&format!("Undo {what}\tCtrl+Z"), MenuCmd::Undo));
        }
        let hanap = match &dir {
            Some(d) => lines.folder(&ctx, d),
            None => Vec::new(),
        };
        let paste = dir.as_ref().map(|d| {
            let mut line = lines.add("Paste", MenuCmd::Item(ItemAction::PasteInto(d.clone())));
            if let Extra::Item { enabled, .. } = &mut line {
                *enabled = crate::win_fs::clipboard_has_files();
            }
            line
        });
        let popup = Popup {
            target: dir.clone().map(Target::Background),
            paste,
            extended: ctx.input(|i| i.modifiers.shift && !i.key_pressed(egui::Key::F10)),
            // A folder that is not plugged in: the views still work.
            offline: top.clone(),
            top,
            hanap,
            ..Default::default()
        };
        self.open_popup(popup, lines, dir.into_iter().collect(), None);
    }

    /// Carries out what was chosen in the menu.
    pub(super) fn on_menu_picked(&mut self, ctx: &Context, id: u64, pick: Picked) {
        let Some(mut menu) = self.open_menu.take() else { return };
        if menu.id != id {
            self.open_menu = Some(menu);
            return;
        }
        match pick {
            Picked::Own(n) => {
                if (n as usize) < menu.cmds.len() {
                    let cmd = menu.cmds.swap_remove(n as usize);
                    self.run_menu_cmd(ctx, cmd);
                }
            }
            Picked::Made(path) => self.select_and_rename(&path),
            Picked::Verb(verb) => self.run_menu_verb(ctx, &verb, menu),
        }
    }

    fn run_menu_verb(&mut self, ctx: &Context, verb: &str, menu: OpenMenu) {
        let Some(first) = menu.paths.first().cloned() else { return };
        let action = match verb {
            "open" | "explore" => {
                self.active_tab = ActiveTab::Explorer;
                // Several folders: the clicked one here, the others in tabs behind it.
                let here = self.active_search_tab;
                for p in menu.paths.iter().skip(1).filter(|p| Path::new(p).is_dir()) {
                    self.open_new_explorer_tab(TabLocation::Folder(p.clone()));
                }
                self.active_search_tab = here;
                ItemAction::OpenFolderInCurrentTab(first)
            }
            "cut" => ItemAction::CutFiles(menu.paths),
            "copy" => ItemAction::CopyFiles(menu.paths),
            "paste" => ItemAction::PasteInto(first),
            "delete" => ItemAction::Trash(menu.paths),
            "deleteforever" => ItemAction::RequestPermanentDelete(menu.paths),
            "pintohome" if self.is_pinned(&first) => ItemAction::UnpinFolder(first),
            "pintohome" => ItemAction::PinFolder(first),
            "rename" => match menu.rec {
                Some(rec) => ItemAction::BeginRename(rec),
                None => {
                    self.drive_cmds.borrow_mut().push(DriveCmd::BeginRename(first));
                    return;
                }
            },
            "newfolder" => return self.create_folder_in_active_dir(),
            "refresh" => return self.refresh_all(),
            "undo" => return self.perform_undo(),
            "redo" => return self.perform_redo(),
            _ => return,
        };
        self.handle_item_actions(ctx, vec![action]);
    }

    fn run_menu_cmd(&mut self, ctx: &Context, cmd: MenuCmd) {
        let mut save = true;
        match cmd {
            MenuCmd::Item(action) => {
                if matches!(action, ItemAction::OpenFolderInCurrentTab(_)) {
                    self.active_tab = ActiveTab::Explorer;
                }
                self.handle_item_actions(ctx, vec![action]);
                save = false;
            }
            MenuCmd::View(v) => self.config.view_mode = v,
            MenuCmd::Group(g) => self.config.group_by = g,
            MenuCmd::CheckBoxes => self.config.show_item_checkboxes = !self.config.show_item_checkboxes,
            MenuCmd::FoldersOnTop => self.config.folders_on_top = !self.config.folders_on_top,
            MenuCmd::GatherFolders => self.config.gather_folders = !self.config.gather_folders,
            MenuCmd::Sort(f) => {
                if self.search_tabs[self.active_search_tab].query.sort_field != f {
                    self.toggle_sort_column(f);
                }
            }
            MenuCmd::Order(o) => {
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.query.sort_order = o;
                tab.dirty = true;
            }
            MenuCmd::Refresh => {
                self.refresh_all();
                save = false;
            }
            MenuCmd::Undo => {
                self.perform_undo();
                save = false;
            }
            MenuCmd::NewWindow(p) => {
                self.folders_layer = None; // chosen there: done with it
                self.open_folder_in_new_window(&p);
                save = false;
            }
            MenuCmd::Scan(p) => {
                self.trigger_scan_drive(p);
                save = false;
            }
            MenuCmd::Explorer(p) => {
                if let Err(e) = open_in_explorer(&p) {
                    self.status_line = e;
                }
                save = false;
            }
        }
        if save {
            if let Err(e) = self.config.save() {
                self.status_line = e;
            }
        }
    }

    pub(super) fn refresh_all(&mut self) {
        self.request_drives();
        self.tree_children_cache.clear();
        self.folder_sizes.invalidate();
        self.invalidate_covers();
        self.refresh_openers();
        self.refresh_active_tab();
    }

    /// Selects a file just made in the open folder and starts renaming it.
    pub(super) fn select_and_rename(&mut self, path: &str) {
        let path = normalize_windows_path(path);
        let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        self.refresh_active_tab();
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.selected_paths.clear();
        tab.selected_paths.insert(path.clone());
        tab.primary_selected = Some(path.clone());
        tab.scroll_to_selected = true;
        self.inline_rename = Some((path, name));
        self.inline_rename_focus = true;
    }
}
