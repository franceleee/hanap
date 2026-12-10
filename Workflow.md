# Workflow.md (Hanap)

Shared record for every AI that touches this code. Add a dated line per change set, newest first.

## Version (Franz, 2026-12-09)
- Every push carries its branch's version: Cargo.toml `version` and Cargo.lock's `hanap` version set to the numbered branch (for example 1.0.8). The window title, Guide and GUIDE.md show it.

## Log
- 2026-12-10 [Claude] 1.0.9: one view for every folder, with exceptions (Franz). The universal view (layout, sort, groups, zoom, columns) is used by every folder and new tab; changing it in a normal folder changes it everywhere. Folders on the exceptions list keep their own view (optionally with subfolders): toolbar folder-view button, folder right-click menu, empty-space View menu, Drives & Settings > Folder Views. Logic in folder_view.rs (ViewKeeper, tested), UI in app/folder_views.rs. Config: sort_field, sort_order, folder_view_exceptions (old config files load unchanged). Tried in the running app with messages sent to a test window: exception kept Large Icons, a normal subfolder showed the universal Details, the sort change went to the universal view, Settings list and × removal worked.
- 2026-12-10 [Claude] 1.0.9: files can be dragged out of Hanap into other programs (browsers, chat apps, editors, Explorer, desktop). Inside the window the drag works as before; once the pointer leaves it, drag_out.rs hands the drag to Windows (DoDragDrop) with Explorer's shell data, or a plain file list (CF_HDROP) when the items sit in different folders. Dropping back onto Hanap is ignored and reported. Test: drag_data_lists_the_files. Tried in the running app: the drag left the window and Windows took it.
- 2026-12-09 [Claude] 1.0.8: version set to 1.0.8 (Cargo.toml was left at 1.0.5 in 1.0.6 and 1.0.7); the version rule above added. No code changed.
- 2026-12-09 [Claude] 1.0.7: app.rs (8,454 lines) split into 17 files in src/app/ with every line unchanged; app.rs now 1,345 lines. No behavior change. Tests: 15 passed, 0 failed, 1 ignored (same as before).
- 2026-12-09 [Claude] 1.0.6: Hanap runs at Above Normal priority so it stays usable while another program saturates the CPU; video preview frames are decoded on the NVIDIA GPU (ffmpeg -hwaccel cuda) with automatic fallback to the CPU (remembered after the first failure).
- 2026-12-08 [Claude] 1.0.4: copy and paste. Ctrl+C/X/V and Shift+Del in Seeker now work (egui-winit swallows those key presses); cut/copy interoperates with Explorer; Paste follows the Windows clipboard; pasting onto itself can no longer Replace-delete the source; right-click Copy on displayed text. Open audit: HANDOFF.md.
- 2026-12-08 [Claude] 1.0.3: app icon is the generic steel folder, redrawn cleanly per size (assets/hanap.ico, 16 to 256 px, embedded by build.rs with winresource; assets/app_icon.png for the window).
- 2026-12-08 [Claude] 1.0.2: clicking the address bar copies the path; "More Windows options" in the right-click menus opens the Windows shell menu (shell_menu.rs, own thread, new `windows` dependency); Duplicates can exclude folders (config duplicate_excluded_folders).
- 2026-12-08 [Claude] 1.0.1: folder sizes in the Preview (foldersize.rs). Normal drives counted from disk after a 0.5 s settle; Archive drives use the saved list and only a manual Refresh reads the drive, re-listing folders whose modified date changed. Multi-selection total now includes folder contents.
- 2026-12-07 [Claude] 1.0.0: Show in Hanap opens a new Hanap window (hanap.exe --select <file>). Preview scan speed setting (Gentle default / Normal / Full): lower ffmpeg priority, fewer decoder threads, rest between videos, folder view refreshed at most every 20 s during the scan. Metal sheen on hover now off by default (new config key metal_sheen).
- 2026-12-07 [Claude] 1.0.0: Duplicates: Show in Hanap (opens the folder in Seeker with the file selected) added next to Show in Explorer; Show in Explorer fixed (paths with spaces opened Documents; missing files now say so). Duplicate scan and video preview scan get Pause/Resume + Stop (Stop keeps work done so far); big progress bar on Duplicates. Guide tab "?" replaced with a book symbol.
- 2026-12-07 [Claude] 1.0.0: Seeker rename, header shows folder/path, left panel (Preview on top, Quick Access, This PC, collapsible; right panel removed), symbol buttons with tooltips, fixed Up/Back/Forward/Refresh order, subtle breadcrumb arrows, sharp corners, select all/none/invert, right-click menus in text boxes, icon art from Franz's sheet, icons fill cards, animations with toggles, in-app Guide (F1) + GUIDE.md, Win+E redirect in Default File Manager.

## Open items
- AI integration in the Guide: skipped for 1.0.0 by Franz.
- Replacing Windows Open/Save dialogs in other apps: separate experiment, not started.
- File dialog hand-off (Listary style) and --pick mode: not started.
