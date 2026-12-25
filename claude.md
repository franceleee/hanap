# claude.md (Hanap)

Notes for Claude agents working on Hanap. Shared rules for every AI are in Workflow.md.

## Rules
- Work only in your own clone. Never edit Franz's local checkout.
- Push only to the branch Franz names (the next number after the newest branch). Never force-push.
- Start every commit message with [Claude].
- Read GUIDE.md / src/guide_text.rs before changing behaviour, and update the guide text when behaviour changes (cargo test regenerates GUIDE.md).

## Design rules
- Behave like Windows 10 Explorer in everything except looks (Franz, 2026-12-24): same menus, names, order, keys, window behaviour. No Windows 11 conventions. When unsure, do what Windows 10 does.
- One right-click menu: Windows' own (shell_menu.rs). Never draw a second list beside it; Hanap extras go in its Hanap submenu.
- Sharp corners everywhere (theme.rs uses Rounding::ZERO; do not add rounded rects).
- No word buttons in browsing UI: use ui_icons::button with a hover tooltip naming the action and shortcut.
- Disabled buttons dim but never move or disappear.
- Every TextEdit gets ui_icons::text_menu for right-click Cut/Copy/Paste/Select all/Clear.
- Icons: art.rs (brushed metal art in assets/icons, cut from Franz's icon sheet) and painted file pages that fill the thumbnail box.
- Animations live in anim.rs, each behind config.anim switches; they must only repaint while moving.

## Map
- app.rs: HanapApp, its types, new(), update() and the main tab layout. The rest of the UI is in src/app/ (one file per area: navigation, events, file_ops, shortcuts, nav_pane, top_chrome, this_pc, details_view, item_views, preview_pane, interaction, duplicates_tab, sql_tab, settings_tab, live_search, columns, right_click, folder_views, gathered); each starts with `use super::*;`. New UI code goes in the file for its area. header_location() (shortcuts.rs) feeds header + window title.
- folder_view.rs: one view for every folder plus exceptions (FolderView, ViewKeeper, run once per frame by app/folder_views.rs sync_folder_view). While an exception folder is shown, config's view fields hold its view and config.universal_view_backup holds the universal one; AppConfig::disk_json writes the universal one.
- ui_icons.rs: symbol buttons, crumb arrows, icon menus, text_menu.
- art.rs, anim.rs, guide.rs, guide_text.rs: see above.
- shell_menu.rs: Windows' right-click menu on its own thread, with Hanap's lines put in (Popup, Extra), and drive commands. What Hanap does itself comes back as BgEvent::MenuPicked. app/right_click.rs decides what each menu holds and carries out what was picked; use right_clicked(&resp) and folder_menu(&resp, path, &self.drive_cmds), never resp.context_menu, for files, folders and drives. Test for real: menu_opens_and_answers (ignored; run it on a hidden desktop).
- window_place.rs: window size and place, kept in hanap_windows\place.txt.
- drive_release.rs: every folder watcher goes through hold(), so Eject and Format can make all Hanap windows let go of a drive.
- eject.rs: Hanap's own Eject for USB, FireWire and memory cards (removes the device, else locks and ejects the media, retries, names who holds it). Discs and disk images use Windows' Eject. Test on a throwaway drive: throwaway_drive_ejects_when_let_go (ignored).
- theme.rs: every palette keeps its areas apart (test windows_palette_follows_mode_and_accent); a new menu closure starts with theme::menu_look(ui).
- assets/make_app_icon.ps1 draws app_icon.png and hanap.ico.
- file_engine.rs: all copy, move, delete, undo and redo, through Windows' IFileOperation (one thread per job, Windows' own dialogs). app/file_ops.rs start_file_job starts one, on_file_job_done gets BgEvent::FileJobDone with old -> new pairs, which is what UndoOp holds. Never copy, move or delete the user's files with std::fs. In tests it is silent; windows_asks_over_hanap (ignored) shows the real dialogs, run it on a hidden desktop.
- drag_drop.rs: all dragging and dropping, run by Windows (SHDoDragDrop and an IDropTarget that replaces winit's), also inside Hanap. app/dragging.rs is the window's side: UI code pushes a Spot into drop_spots for everything files can be dropped on; egui gets no pointer during a drag, use drag_drop.at(). Copies and moves go to file_engine.rs, the rest to Windows' own drop target. The drag runs from the window procedure (WM_BEGIN), never inside update(), or nothing is drawn meanwhile. drag_out.rs makes the drag data. a_real_window_takes_drops (ignored) needs a hidden desktop and a hanap_config.json next to the test exe.
- util.rs: registry integration (default file manager, Win+E key, right-click menu). reveal_in_folder passes `/select,"path"` via raw_arg: plain .arg() quoting breaks paths with spaces (Explorer falls back to Documents).
- hanap.exe --select <file> opens a window at the file's folder with it selected (Duplicates' Show in Hanap).
- Preview scan speed: config.preview_scan_speed, live via Arc<AtomicU8>; video.rs maps it to ffmpeg priority class, -threads and rest per video. Don't refresh the folder view on every scan tick (throttled to 20 s).
- Long background jobs (duplicate scan, video preview scan) use fresh Arc<AtomicBool> pause/cancel flags per run; start button becomes Pause/Resume, Stop sits beside it and keeps finished work.
