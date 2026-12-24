//! [Claude] 1.0.7: Right-click menu on files and folders. Moved out of app.rs unchanged.

use super::*;
use super::folder_covers::has_chosen_cover;
use super::windows_items::with_windows_items;
use crate::shell_menu::{Have, Target};

pub(super) fn attach_item_context_menu(
    resp: &egui::Response,
    rec: &FileRecord,
    selected_snapshot: &[String],
    pinned_snapshot: &[String],
    actions: &mut Vec<ItemAction>,
) {
    let target_paths: Vec<String> = if selected_snapshot.contains(&rec.path) && selected_snapshot.len() > 1
    {
        selected_snapshot.to_vec()
    } else {
        vec![rec.path.clone()]
    };
    let is_pinned = rec.is_dir
        && pinned_snapshot
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&rec.path));

    resp.context_menu(|ui| {
        theme::menu_look(ui);
        // The clicked item first; Windows builds one menu per folder, so a selection spread over
        // folders (search results) gets the clicked item only.
        let same_folder = target_paths.iter().all(|p| parent_of_path(p) == parent_of_path(&rec.path));
        let mut paths = vec![rec.path.clone()];
        if same_folder {
            paths.extend(target_paths.iter().filter(|p| **p != rec.path).cloned());
        }
        with_windows_items(ui, Target::Items(paths), Have::ItemMenu, |ui| {
            if ui.button("▶ Open").clicked() {
                actions.push(ItemAction::Open(rec.clone()));
                ui.close_menu();
            }
            if !rec.is_dir && ui.button("🔧 Open with…").clicked() {
                actions.push(ItemAction::OpenWith(rec.path.clone()));
                ui.close_menu();
            }
            if !rec.is_dir
                && rec.ext.eq_ignore_ascii_case("zip")
                && ui.button("📦 Extract All…").clicked()
            {
                actions.push(ItemAction::ExtractZip(rec.path.clone()));
                ui.close_menu();
            }
            if rec.is_dir {
                if ui.button("➕ Open in New Tab").clicked() {
                    actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
                    ui.close_menu();
                }
                if is_pinned {
                    if ui.button("📌 Unpin from Quick Access").clicked() {
                        actions.push(ItemAction::UnpinFolder(rec.path.clone()));
                        ui.close_menu();
                    }
                } else if ui.button("📌 Pin to Quick Access").clicked() {
                    actions.push(ItemAction::PinFolder(rec.path.clone()));
                    ui.close_menu();
                }
                if ui.button("♊ Exclude from Duplicates").clicked() {
                    actions.push(ItemAction::ExcludeFromDuplicates(rec.path.clone()));
                    ui.close_menu();
                }
                let own_label = if has_own_view(ui.ctx(), &rec.path) {
                    "🗂 Use the Universal View"
                } else {
                    "🗂 Give This Folder Its Own View"
                };
                if ui.button(own_label).clicked() {
                    actions.push(ItemAction::ToggleOwnView(rec.path.clone()));
                    ui.close_menu();
                }
                if has_chosen_cover(ui.ctx(), &rec.path) && ui.button("🖼 Use Automatic Folder Cover").clicked() {
                    actions.push(ItemAction::ClearFolderCover(rec.path.clone()));
                    ui.close_menu();
                }
            } else {
                if ui.button("🔍 Open Parent Folder").clicked() {
                    actions.push(ItemAction::OpenFolderInCurrentTab(rec.parent_dir.clone()));
                    ui.close_menu();
                }
                if ui.button("➕ Open Parent in New Tab").clicked() {
                    actions.push(ItemAction::OpenFolderInNewTab(rec.parent_dir.clone()));
                    ui.close_menu();
                }
                if crate::folder_cover::can_be_cover(&rec.category, &rec.ext)
                    && !rec.parent_dir.is_empty()
                    && ui
                        .button("🖼 Use as Folder Cover")
                        .on_hover_text("Show this on the front of the folder it is in.")
                        .clicked()
                {
                    actions.push(ItemAction::SetFolderCover {
                        folder: rec.parent_dir.clone(),
                        picture: rec.path.clone(),
                    });
                    ui.close_menu();
                }
            }

            ui.separator();
            if ui.button("✂ Cut (Ctrl+X)").clicked() {
                actions.push(ItemAction::CutFiles(target_paths.clone()));
                ui.close_menu();
            }
            if ui.button("📋 Copy (Ctrl+C)").clicked() {
                actions.push(ItemAction::CopyFiles(target_paths.clone()));
                ui.close_menu();
            }
            if ui.button("🗜 Compress to ZIP").clicked() {
                actions.push(ItemAction::CompressZip(target_paths.clone()));
                ui.close_menu();
            }
            if ui.button("🔗 Create Shortcut").clicked() {
                actions.push(ItemAction::CreateShortcut(rec.path.clone()));
                ui.close_menu();
            }
            if ui.button("✏ Rename (F2)").clicked() {
                actions.push(ItemAction::BeginRename(rec.clone()));
                ui.close_menu();
            }
            if ui
                .button(RichText::new("🗑 Move to Recycle Bin (Del)").color(theme::danger()))
                .clicked()
            {
                actions.push(ItemAction::Trash(target_paths.clone()));
                ui.close_menu();
            }
            if ui
                .button(RichText::new("⚠ Delete Permanently (Shift+Del)").color(theme::danger()))
                .clicked()
            {
                actions.push(ItemAction::RequestPermanentDelete(target_paths.clone()));
                ui.close_menu();
            }

            ui.separator();
            if ui.button("📂 Open File Location (Explorer)").clicked() {
                actions.push(ItemAction::RevealInExplorer(rec.path.clone()));
                ui.close_menu();
            }
            if ui.button("📋 Copy as Path").clicked() {
                let quoted = target_paths
                    .iter()
                    .map(|p| format!("\"{}\"", p))
                    .collect::<Vec<_>>()
                    .join("\n");
                actions.push(ItemAction::CopyText(quoted, "path"));
                ui.close_menu();
            }
            if ui.button("📋 Copy Full Path").clicked() {
                actions.push(ItemAction::CopyText(rec.path.clone(), "full path"));
                ui.close_menu();
            }
            if ui.button("📋 Copy File Name").clicked() {
                actions.push(ItemAction::CopyText(rec.name.clone(), "file name"));
                ui.close_menu();
            }
            if rec.category == "video" && rec.id > 0 && ui.button("🔄 Refresh Preview Frame").clicked()
            {
                actions.push(ItemAction::RefreshVideoFrame(rec.clone()));
                ui.close_menu();
            }
            ui.separator();
            if ui.button("ℹ Properties (Alt+Enter)").clicked() {
                actions.push(ItemAction::OpenProperties(rec.path.clone()));
                ui.close_menu();
            }
            if cfg!(windows) && ui.button("⋯ More Windows options").clicked() {
                let mut paths = vec![rec.path.clone()];
                paths.extend(target_paths.iter().filter(|p| **p != rec.path).cloned());
                actions.push(ItemAction::WindowsMenu(paths));
                ui.close_menu();
            }
        });
    });
}
