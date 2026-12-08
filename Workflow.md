# Workflow.md (Hanap)

Shared record for every AI that touches this code. Add a dated line per change set, newest first.

## Log
- 2026-12-07 [Claude] 1.0.0: Show in Hanap opens a new Hanap window (hanap.exe --select <file>). Preview scan speed setting (Gentle default / Normal / Full): lower ffmpeg priority, fewer decoder threads, rest between videos, folder view refreshed at most every 20 s during the scan. Metal sheen on hover now off by default (new config key metal_sheen).
- 2026-12-07 [Claude] 1.0.0: Duplicates: Show in Hanap (opens the folder in Seeker with the file selected) added next to Show in Explorer; Show in Explorer fixed (paths with spaces opened Documents; missing files now say so). Duplicate scan and video preview scan get Pause/Resume + Stop (Stop keeps work done so far); big progress bar on Duplicates. Guide tab "?" replaced with a book symbol.
- 2026-12-07 [Claude] 1.0.0: Seeker rename, header shows folder/path, left panel (Preview on top, Quick Access, This PC, collapsible; right panel removed), symbol buttons with tooltips, fixed Up/Back/Forward/Refresh order, subtle breadcrumb arrows, sharp corners, select all/none/invert, right-click menus in text boxes, icon art from Franz's sheet, icons fill cards, animations with toggles, in-app Guide (F1) + GUIDE.md, Win+E redirect in Default File Manager.

## Open items
- AI integration in the Guide: skipped for 1.0.0 by Franz.
- Replacing Windows Open/Save dialogs in other apps: separate experiment, not started.
- File dialog hand-off (Listary style) and --pick mode: not started.
