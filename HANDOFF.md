# Handoff: find and fix Explorer behaviours that do not work

Written 2026-12-08 [Claude] on branch 1.0.4. Franz's request: find and fix everything a Windows
Explorer user would expect that is missing or broken, beyond what is already listed below.

## Before starting
- Read the global CLAUDE.md (wait for Franz's "go"; stop after three test failures), claude.md,
  Workflow.md, GUIDE.md.
- Branch: next number after the newest (1.0.5 at time of writing). Never push to main.

## Why things break
Hanap draws its own window with egui, so nothing comes free from Explorer. Features have been
listed as done without anyone pressing the key in the running app. Unit tests do not cover input.
Treat every shortcut and menu item as unverified until tried.

Known trap: egui-winit turns Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+Insert, Shift+Insert and Shift+Delete
into Copy/Cut/Paste events and never reports the key press. With files (no text) on the clipboard,
Ctrl+V reports only the V release. See handle_explorer_shortcuts and track_paste_key in app.rs.

## How to test without touching Franz's data
1. Copy target/release/hanap.exe into target/uitest/ with its own hanap_config.json
   (data_dir inside target/uitest, drives pointing at test folders). The config lives beside the exe.
2. Mouse: PostMessage WM_MOUSEMOVE / button messages to the window (the real pointer does not move).
   Screenshot with PrintWindow.
3. Keyboard: keybd_event, only after checking GetForegroundWindow is the test window.
4. Save and restore the clipboard around any clipboard test.
5. `cargo test clipboard_round_trip -- --ignored` overwrites the clipboard; run it deliberately.
6. Remove target/uitest afterwards.

## Verified working in the running app (1.0.4)
Ctrl+C, Ctrl+X, Ctrl+V on files; paste of an Explorer-style cut; paste into the same folder;
Shift+Delete shows the confirmation; Duplicates right-click Copy path and Exclude folder; Ctrl+C on
highlighted text; Preview text right-click menu.

## Not yet tried (check each one)
- Keys: F1, F2, F5, Del, Enter, Alt+Enter, Alt+P, Alt+D, Ctrl+L, Ctrl+F, Ctrl+T, Ctrl+W, Ctrl+A,
  Ctrl+I, Esc, Backspace, Alt+Left/Right/Up, Ctrl+Z, Ctrl+Y, Ctrl+Shift+N, Ctrl+Shift+1..8,
  type-to-jump, arrow keys, mouse back/forward.
- Ctrl + mouse wheel zoom (suspect: it reads raw_scroll_delta while Ctrl is held, and egui treats
  that combination as zoom).
- Every item in the file, folder, empty-space, tree, Quick Access, drive and column-header menus,
  in all 8 views and in search results.
- More Windows options: empty-space menu, Send to and other submenus.
- Click, Ctrl+click, Shift+click, marquee selection, inline rename, drag and drop between folders,
  dropping files in from Explorer.
- Right-click Copy on SQL results, Drives & Settings paths, header path, status message.

## Problems found by reading the code (not fixed)
1. Dragging files OUT of Hanap into other programs: there is no code for it. (Fixed in 1.0.9, drag_out.rs.)
2. Replace in the name-conflict dialog deletes the existing item permanently, not to the Recycle
   Bin (win_fs.rs, run_file_transfer_in_background). Replacing a folder removes all of it.
3. Scan Now on a folder entry (not a whole drive) removes the saved entries for the rest of that
   drive letter (db.rs, prune_stale_for_drive).
4. A drive scan skips unreadable folders silently and then drops their saved entries (scanner.rs).
5. Moving or deleting a folder inside Hanap removes only its own saved entry; its contents stay in
   search results until the next scan (delete_by_path).
6. Many errors are discarded with `let _ =` (database updates after rename, delete and transfer,
   config saves). Franz's rule says these must be reported.
7. The Size column shows a dash for folders (the Preview has folder sizes).
8. Text with no copy menu yet: Guide, dialogs, tooltips. A right-click clears egui's highlight, so
   menus copy the whole item; Ctrl+C copies the highlighted part.

Item 2, 3 and 4 can lose data or index entries; look at them first.

## Done means
A pass/fail table for every item above, fixes for the failures Franz picks, and each fix tried in
the running app.
