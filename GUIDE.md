# Hanap 1.0.31 Guide

Open it inside Hanap with F1 or the Guide tab. This file is generated from src/guide_text.rs.

## Start here

### What Hanap is

Hanap is a fast file browser and search tool for Windows 10 and 11. Seeker browses folders, search finds files across your indexed drives in an instant.

Hanap has five tabs along the top: Seeker (browse folders and drives), Duplicates (find exact copies), SQL Playground (practice SQL on your own file list), Drives & Settings, and Guide. The window title follows the folder you are in. Quick Access and This PC are on the left and the Preview is on the right. Everything you click while browsing is a symbol button; hover any of them to see its name and shortcut. A button lights up and takes a click only while the pointer is on the button itself.

*Also searched as: what is this, overview, about*

### Your first run

Open Drives & Settings, confirm your drives, then press Scan All Active Drives. Search works once the scan finishes.

1. Open Drives & Settings.
2. Check the drive list. Mark slow or rarely used drives (like B:) as Archive so they stay searchable without constant rescans.
3. Press Scan All Active Drives. Press Scan Now on an archive drive once.
4. Optional: set the FFmpeg folder and press Scan Video Lengths & Previews to get video durations and preview frames.
5. Go back to Seeker and start browsing or searching. Ctrl+F jumps to the search box.

*Also searched as: setup, getting started, index drives, scan*

### This Guide

Press F1 or the Guide tab. Type in the search box to filter; click a topic to read it.

The Guide search matches titles, the text and everyday phrases (for example "go back a folder" finds Back). Topics link to related topics at the bottom. The same text is saved in GUIDE.md in the app folder so you can read it outside the app.

*Also searched as: help, manual, how do i, f1*

## Seeker

### Header and window title

The large name at the top left is the folder you are in. The smaller grey text next to it is the full path.

On This PC the header reads This PC. On the other tabs it shows the tab name. Hover the name to see the full path. The window title (taskbar) follows the same path, so you can tell Hanap windows apart.

*Also searched as: title bar, where am i, current folder, path*

### Up, Back, Forward, Refresh

The four arrows at the far left: Up goes to the parent folder, then Back, Forward, and Refresh. They never move or disappear.

Up (Alt+Up) goes to the folder that contains this one. Back (Alt+Left or Backspace) and Forward (Alt+Right) step through the folders you visited in this tab. Refresh (F5) re-reads the folder. When a button cannot do anything (for example Back on the first folder) it dims but stays in place, so your hand always finds it.

*Also searched as: go back, previous folder, parent folder, go up, reload*

### Address bar

Click a folder name in the bar to jump there. Click the small arrow after a name to pick one of its subfolders.

The bar shows the path as clickable pieces. The small arrow after each piece lists that folder's subfolders. The arrow after This PC lists your drives. Click the empty part of the bar, or press Ctrl+L or Alt+D, to type or paste a path. The whole path is selected, so a paste replaces it and Ctrl+C copies it; the click itself leaves the clipboard alone. Tab completes what you type and Enter goes there. The path of a file opens its folder with the file selected. If a path is not found, the bar stays open and says so, and you can correct it. If you click away before Enter, what you typed is still there at the next click; Esc, or opening another folder, drops it. Middle-click a piece to open it in a new tab. Drag files onto a piece to move them there.

*Also searched as: breadcrumb, type a path, path bar, jump to folder, paste a path, copy the path, path not found*

### Right-click menu

Right-click shows one menu, the same one Windows 10 Explorer shows, with everything your programs add to it.

It is Windows' own menu, so the order and the items are the ones you know: Open at the top, your programs (VLC, ShareX, Git, PowerRename and so on), Send to, Cut, Copy, Create shortcut, Delete, Rename and Properties. A new program's items show by themselves.

Hanap adds only a few lines: Open in new tab and Open in new window on folders, Open file location on search results, and one Hanap submenu for what Explorer does not have (folder cover, own view, Exclude from Duplicates, Scan now, Copy path, Copy name, Show in Windows Explorer).

On empty space the menu starts with View, Sort by, Group by and Refresh, then Paste, New and Properties.

Right-clicking something that is not selected selects it first. Hold Shift for the extra items Windows hides, such as Copy as path and Open PowerShell window here; Shift while choosing Delete deletes permanently. Shift+F10 opens the menu from the keyboard. If the selected items are in different folders (search results), your programs' items apply to the clicked one; Cut, Copy and Delete take all of them.

*Also searched as: right click, context menu, google drive, send to, show more options, mediainfo, count frames, my own actions*

### Drive menu: Eject, Format, Rename

Right-click a drive anywhere it is shown to eject, format or rename it, or see its properties.

The Windows menu of the drive opens in This PC, the folder tree, Quick Access, the address bar, the Preview, Drives & Settings and the Command Palette.

Eject shows for USB sticks and disks, memory cards, discs and mounted disk images. A network drive shows Disconnect. Before ejecting, every open Hanap window lets go of the drive.

For USB drives and memory cards Hanap has its own Eject. Windows' Eject often says a drive is in use when nothing is; Hanap asks the background programs of Windows (Explorer, Windows Search, Defender) to let go, keeps trying for a few seconds, and cuts them off if they are the only ones left. When another program has a file open, or Explorer is still copying, Hanap names it and lets you choose Eject Anyway or Cancel. Eject Anyway is fine when you are done with the drive; only a file still being saved at that moment could be lost. The status line says when it is safe to unplug. If a drive stays in the list after that, it shows as empty and safe to unplug.

Format opens Windows' own Format window; nothing is erased until you press Start there.

Rename (F2 on a selected drive in This PC) changes the drive's name; Windows may ask for permission. Alt+Enter opens Properties.

Drives you plug in or remove show up by themselves. A tab on a drive that is gone goes to This PC, unless the drive is set up in Drives & Settings: then its saved list of files stays open.

*Also searched as: eject usb, remove usb, format drive, rename drive, safely remove, disconnect drive, drive right click, drive in use, safe to unplug, eject anyway*

### Tabs

Each tab browses its own folder. Ctrl+T opens a tab, Ctrl+W closes one, middle-click a folder to open it in a new tab.

Tabs keep their own history for Back and Forward and their own search. The plus button at the end of the tab strip opens a new Seeker tab.

Folder memory: every Hanap window remembers its own tabs and which one is in front, and saves them every time they change. Next time Hanap starts:
- If you closed the windows one at a time, the window you closed last comes back.
- If all windows ended at once (End task in Task Manager, Windows shutting down or restarting, or a crash), every one of them comes back as its own window with its own tabs. Windows closed within a few seconds of each other count as closed together.
A window opens at the size and place the last one had, a little further down when another one is open. Folders that are gone, or on a drive that is not plugged in, are skipped; a window with none left starts at This PC. Nothing is reopened when another Hanap window is already open, or when Hanap is opened at a folder from elsewhere (Win+E, Open in Hanap, Show in Hanap): that folder opens on its own. Turn it off in Drives & Settings, Behavior: Reopen the folders that were open last time.

*Also searched as: new tab, close tab, multiple folders, folder memory, remember tabs, reopen folders, restore tabs, session*

## Side panels

### Side panels

As in Windows 10: Quick Access and This PC on the left, the Preview on the right. Fold any section.

The tabs, address bar and toolbar run over the full width of the window; the side panels start below them. Click a section title to fold it. The arrows on Quick Access and This PC swap their order. Drag a panel's edge to resize it. Alt+P shows or hides the Preview, and the two toolbar buttons show or hide each side. In a small window the Preview goes first, then the left side, so the files keep their room; they come back when the window is larger.

Hanap remembers what you fold and unfold: the panel sections, the folders you unfolded in the This PC tree, the Folders and Devices and drives groups on the This PC page, file groups (for example Today or Videos when you group by date or type) and Excluded folders in Duplicates. They stay that way when you come back, also after closing Hanap.

All Hanap windows share these, like every other setting: fold something in one window and the others follow within a second. A window only saves what you changed in it, so with many windows open none of them undoes another's changes.

*Also searched as: side panel, sidebar, left panel, collapse, fold, reorder, reposition, remember open, stay open, expand, unfold*

### Preview

Shows the selected item: a picture, a video frame, or drive details, with action buttons under it.

With one item selected you see its preview, size, dates and folder, plus symbol buttons for Open, Show in Windows Explorer, Rename, Properties, Open in new tab, Refresh preview frame (videos) and Move to Recycle Bin. With several items selected it shows a summary with Copy, Cut and Recycle Bin. On This PC, selecting a drive shows its space and an Open drive button.

Opens with: for a file, the Preview lists every program Windows offers for that type, the default first with (default) after it. Click a program to open the file with it; the Open symbol under the list opens Windows' own Open with window to choose another. Program files and shortcuts (.exe, .lnk and the like) have no list. F5 asks Windows again, for programs installed or removed since.

Folder sizes: a selected folder shows its size and how many files and folders are inside, and a multi-selection total includes folder contents. On normal drives Hanap counts from the disk once the folder has stayed selected for half a second; hidden files count, links and junctions are not followed, and the result is kept until you press F5, change files in Hanap or finish a drive scan. On Archive drives selecting a folder never reads the drive for its size: it comes from the saved list, with the date it was last checked, and ignored folders are left out. The Refresh symbol checks the folder dates and re-reads only folders that changed; a file that grew or shrank without being added, removed or renamed can be missed, so use Scan Now in Drives & Settings for a full recheck. Selecting something else stops a count or check.

*Also searched as: preview pane, details, thumbnail, alt+p, folder size, size of folder, archive size, open with, which program, default program, default app*

### Quick Access

Your usual folders (Desktop, Downloads, Documents and so on), All Indexed Files, pinned folders and the Recycle Bin.

Desktop, Downloads, Documents, Pictures, Videos and Music open where Windows has them. To move one, for example Downloads to another drive, right-click it, choose Properties, then the Location tab. Hanap follows by itself. While the drive of a moved folder is not connected, that folder is hidden.

Right-click a folder and choose Pin to Quick access to add it here; right-click a pinned folder and choose Unpin from Quick access to remove it. Middle-click opens in a new tab. Drag files onto an entry to move them there.

*Also searched as: favorites, pinned, shortcuts, pin folder, move downloads, location, downloads folder*

### This PC tree

Your drives and their folders as a tree. Click to open, use the arrows to unfold.

Offline drives you configured still show so you can see their indexed files. Drag files onto a folder in the tree to move them. Folders you unfold stay unfolded next time you open Hanap.

*Also searched as: drives, tree, navigation pane*

## Views and icons

### Views

Eight views: Extra large, Large, Medium and Small icons, List, Details, Tiles and Content. Pick one from View, or press Ctrl+Shift+1 to 8.

Details shows columns you can sort, resize and choose (Columns button). Icon views show pictures and video frames as thumbnails. Group lets you group by type, date, size and more; a group you fold stays folded until you open it again. Folders and files are mixed and Sort by decides the order. To keep folders above files whatever the sort or group, turn on Folders on top under Sort & Group or right-click, Sort by.

Folders in one entry, in the same two menus, puts the subfolders of a folder behind one Folders row above the files. Click the row and the folders open in a layer over the window, in the same view as the folder (icons, tiles, details and so on); click one to go there (middle-click: in a new tab), or click beside it or press Esc to close it. Click Name or Date modified in the layer, or any column title in Details, to sort the folders; the files keep their own sort. The row is only on screen: nothing on the disk is made or moved, and Select all takes only the files. A folder you just made stays in the list so you can name it. A folder without files, and search results, show everything as usual. Right-click empty space for the same View, Sort by and Group by menus.

*Also searched as: change view, list view, details view, thumbnails, folders first, folders on top, folders in one entry, virtual folder, hide folders*

### Icon size and zoom

Ctrl + mouse wheel or the Zoom slider makes icons bigger or smaller. The icon itself grows; the gap around it stays small.

Folders use the brushed metal art (Music, Pictures, Documents, Videos, Downloads and Desktop have their own). Files show a steel page with a coloured band for their kind and the extension written on it. Pictures and videos show their real thumbnail when one is available, and 3D models show a picture of the model (see 3D models). In the corner of a file's icon or thumbnail sits a small picture of the program that opens it (turn it off in Drives & Settings, Appearance). Folders have a blue glow around them; Appearance can turn it off for plain steel folders. A folder with pictures or videos in it shows one of them on its front (see Folder pictures).

*Also searched as: bigger icons, zoom, icon size, make icons larger*

### 3D models

3D model files show a picture of the model as their thumbnail in every view with pictures, in the Preview and in Quick Look.

Hanap draws .glb, .gltf, .stl and .obj models itself: seen from the front-right and a little above, lit from two sides, in the model's own colours and textures, on a see-through background. A .gltf or .obj that keeps its textures or materials in separate files next to it uses them. STL files (from 3D printing and CAD) are turned so their up is up.

Other 3D types (.3mf, .fbx, .ply, .dae, .3ds, .blend, .usdz, .step and more) show a picture when a program you installed gives Windows thumbnails for them, the same picture Explorer shows. A model Hanap cannot read keeps the steel page icon, and so does a model file over 512 MB. In a model with more than 4 million triangles, the first 4 million are drawn.

Drawn pictures are kept in the thumbnail cache in the data folder, so a model is drawn once; changing the file draws it again.

*Also searched as: 3d, glb, gltf, stl, obj, fbx, 3mf, model preview, 3d thumbnail, mesh*

### Folder pictures

A folder shows a picture or video frame from inside it on its front, so you can see what it holds without opening it. Right-click a picture and choose Hanap, Use as folder cover to pick it yourself.

The picture fills the front of the folder and is cut to fit, never stretched and never over the edges. Hanap uses the first picture or video frame by name directly in the folder. If there is none, it looks in the folder's subfolders, one level down only. Folders without pictures or videos stay plain.

To choose the picture yourself, right-click a picture or video and choose Hanap, Use as folder cover: it goes on the folder it is in. Right-click that folder and choose Hanap, Use automatic folder cover to let Hanap pick again. Your choices are kept after closing Hanap.

Videos show the preview frame from the video preview scan; a video without one is skipped. Pictures already shown elsewhere in Hanap are reused, not loaded again. Archive drives are never read for this: their folders use the saved list. F5 looks for the pictures again.

Turn it off in Drives & Settings, Behavior: Show a picture from inside on folders. The Details view keeps its small symbols.

*Also searched as: folder thumbnail, folder preview, what is inside a folder, folder cover, folder picture, thumbnail on folder, choose folder picture, set folder icon*

### One view for every folder

Every folder uses the same view. Change the view in any folder and all folders follow, except folders you give their own view.

The universal view is the layout (View), sort, groups, zoom and columns. Changing any of them in a normal folder changes them for every normal folder and every new tab, so you set it up once.

To make one folder different, open it and click the folder-view button in the toolbar (next to Sort), or right-click the folder and choose Hanap, Own view for this folder. The button is lit while you are in such a folder. Any view change you make there stays with that folder only. Click the button again (or choose the same menu line again) to put the folder back on the universal view.

Drives & Settings, Folder Views, lists these folders. Tick Subfolders too to give a folder's subfolders the same view; a subfolder with its own view still keeps its own. The × button puts a folder back on the universal view.

*Also searched as: same view for all folders, universal view, default view, folder settings, remember view, exceptions, per folder view, own view, sort every folder*

## Selecting

### Select all, none, invert

Select all (Ctrl+A), Select none (Esc) and Invert selection (Ctrl+I) are available via shortcuts and the ••• menu in the toolbar.

Click selects one item. Ctrl+click adds or removes items. Shift+click selects a range. Drag a box on empty space to select many (hold Ctrl or Shift to add). Turn on item check boxes in the View menu to select with ticks. Arrow keys move the selection; Enter opens it.

Open with one click (View menu, or Drives & Settings under Behavior): one click opens a file, folder or drive instead of a double click, and the pointer turns into a hand over items. Ctrl+click, Shift+click, the check boxes, a box drag and the arrow keys still select without opening.

*Also searched as: select everything, deselect, invert, check boxes, marquee, single click, one click, double click*

## Files

### Toolbar buttons

New folder, Cut, Copy, Paste, Rename, Delete, Properties, Sort & Group, View & Display, Own-View, and Selection are compact symbol buttons.

Buttons that cannot act right now are dimmed and stay in place (for example Paste with nothing copied). Sort & Group combines sort field, direction, and grouping. View & Display holds the 8 layouts, thumbnail zoom, Columns (in Details view), and Hidden / Extensions / Checkboxes toggles. Filters (funnel) sits next to the search box.

*Also searched as: buttons, commands, tool bar*

### Copy, cut, paste, move

Ctrl+C copies, Ctrl+X cuts, Ctrl+V pastes into the open folder. Drag files anywhere, as in Explorer: Ctrl copies, Shift moves, the right button asks.

Paste works with files copied in Windows Explorer too, and files copied in Hanap can be pasted in Explorer. Windows does the work, just as in Explorer: its own progress window with Pause and Cancel, its own question when a name is taken (Replace, Skip or Compare), and its administrator question for protected folders. Folders with the same name are merged. Files keep their dates. You can keep using Hanap meanwhile and start more copies; closing Hanap does not break off a copy. What you pasted is selected afterwards.

Dragging works as in Explorer, inside Hanap, between Hanap windows, and to and from Explorer, the desktop and other programs. On the same drive a drag moves, to another drive it copies. Ctrl copies, Shift moves, Alt (or Ctrl+Shift) makes a shortcut; the text at the pointer says what will happen. Drag with the right button for a menu: Copy here, Move here, Create shortcuts here, plus what programs like 7-Zip add. Esc cancels.

Drop on folders, drives, the address bar, tabs, the panels on the left, a program (opens the file with it), a zip (adds it) or the Recycle Bin. Drop a folder on the Quick Access title to pin it. Near the top or bottom edge the list scrolls; resting on a tab, a folder in the tree or the Folders row opens it. Undo works after a drop, except for shortcuts and what Windows puts in a zip.

*Also searched as: copy files, move files, paste, drag and drop, duplicate name, drag out, drag to another program, drag into browser, upload file, drag to discord*

### Rename and new folder

F2 renames in place; Ctrl+Shift+N makes a new folder and starts renaming it.

When renaming a file only the name part is selected, so the extension stays unless you change it. Enter saves, Esc cancels and leaves the old name.

*Also searched as: rename file, new folder, f2*

### Delete and undo

Del moves to the Recycle Bin. Shift+Del deletes permanently after Windows asks. Ctrl+Z undoes, Ctrl+Y redoes.

Undo and redo cover copy, move, delete, rename and new folder, also between drives, and step back through everything since this window opened. Undoing a delete puts the files back where they were. Undoing a copy moves the copies to the Recycle Bin; a file that a copy replaced does not come back. Permanent deletes cannot be undone.

If a file is too large for the Recycle Bin, or its drive has none, Windows asks before deleting it for good.

*Also searched as: remove, recycle bin, undo, redo, trash*

### Right-click in text boxes

Every text box (address bar, search, rename, settings, SQL) has a right-click menu: Cut, Copy, Paste, Select all, Clear.

Copy copies the selected text, or the whole box when nothing is selected. Ctrl+C, Ctrl+X, Ctrl+V and Ctrl+A keep working as usual.

*Also searched as: copy paste not working, right click text, clipboard*

## Search

### Searching

Type in the search box (Ctrl+F). Inside a folder it searches that folder; on This PC it searches every indexed drive.

Search words can be mixed with filters: ext:mp4, kind:video, kind:image, size:>100mb, date:today, date:week, date:month. The funnel button adds these for you. The x clears the search.

*Also searched as: find file, filter, search syntax, ctrl+f*

## Other tabs

### Duplicates

Finds files that are exactly the same, byte for byte. Nothing is deleted unless you choose it.

The scan checks size first, then the start and end of each file, then a full BLAKE3 hash. While it runs, the Scan button turns into Pause (press again to Resume), with Stop next to it; Stop keeps the matches confirmed so far and the next scan continues from there. Each copy has Show in Hanap (opens a new Hanap window at its folder with the file selected) and Show in Explorer (the same in Windows Explorer). Right-click a name or path to copy it or to exclude that folder. You pick which copies go to the Recycle Bin. The video preview scan in the bottom bar also has Pause, Resume and Stop, plus a speed choice: Gentle (default, made to leave running while you work), Normal or Full speed. The same speed choice is next to Scan Video Lengths & Previews in Drives & Settings, and a change applies from the next video.

Excluded folders: open Excluded folders on the Duplicates tab to add a folder by typing or pasting its path, or right-click a folder in Seeker and choose Exclude from Duplicates. The duplicate scan does not read those folders or anything inside them, and their files are not listed. They stay searchable and browsable, and the list is separate from the ignored folders used by drive scans. After removing one, scan again so its files get compared.

*Also searched as: duplicate files, same files, exclude folder, skip folder, free space, pause scan, show in explorer, show in hanap*

### SQL Playground

Practice SQL on your own file list. It is read-only, so nothing can be changed or broken.

Click a starter query or write your own and press Ctrl+Enter. The cheat sheet lists the tables and columns.

*Also searched as: sql, query, learn sql*

### Drives and Settings

Add or remove drives and folders to index, set the data folder and FFmpeg folder, and change behaviour.

The data folder holds the database and thumbnail cache; keep it off C:. Archive drives are searchable without constant rescans.

*Also searched as: settings, options, preferences, add drive*

## Look

### Colours and fonts

Drives & Settings, Appearance: pick a colour scheme or follow Windows, change any colour, and choose the font and size for the interface, the file list and SQL. Changes show at once in every Hanap window.

Colours: Follow Windows uses Windows' light or dark app mode and your accent colour, and follows a change made in Windows Settings within a few seconds. The presets are Slate (Hanap's own, with a mint accent), Midnight, Graphite, Light, Paper and High contrast. Open Edit colours to change any of the 19 colours by clicking it or typing its #rrggbb code; that switches to Custom, starting from the colours on screen. Custom is kept when you pick a preset, so you can switch back to it.

Fonts: three settings, each any font installed in Windows. Interface is menus, buttons, panels, tabs and dialogs. File list is file and folder names and the columns beside them in every view (Same as interface, or its own size). SQL and code is the SQL Playground. In the font lists every name is written in its own font, so you see each one before picking it; a symbol font (Wingdings and the like) shows its name in the normal font with a sample of its pictures beside it. Type in a font list to filter it. Headings use the font's bold face when it has one. A font that is uninstalled later falls back to the default and says so. Characters a font does not have (symbols, other alphabets) come from Segoe UI.

Sizes go from 8 to 32: smaller is hard to read, and larger no longer fits the bars and rows. Click a size to type one, or drag it. Rows, tiles and icon cards grow with the file list size so names never sit on each other.

Also here: Blue glow around folders (off gives plain steel folders) and Show the program that opens each file (the small program picture on icons).

*Also searched as: theme, dark mode, light mode, colors, colour, color scheme, accent, font, font size, text size, bigger text, smaller text, windows colors, high contrast, glow, folder glow*

## Animations

### Animations

Hover fade, icon grow, metal sheen (off by default), selection glow, click ripple, scan-line reveal and drive bars. One master switch and a speed setting in Drives & Settings.

Every effect is drawn directly and only runs while it is moving, so Hanap uses no extra CPU when you are not touching it. Turn off the master switch and nothing animates. Speed: Slow, Normal or Fast. Each effect also has its own switch.

Seasonal flourish (Drives & Settings): falling snow, petals, fireflies, leaves or a starfield drawn over the window, or Off. Snow falls as soft, round bits of fluff. Blossoms and autumn leaves fall as petal- and leaf-shaped pieces that turn over as they drift. With Starfield, every Back, Forward and Up looks at a slightly different part of the sky: Back looks left, Forward right, Up higher, so Back then Forward shows the same stars again.

*Also searched as: effects, motion, turn off animations, speed, flourish, starfield, snow, blossoms, leaves, fireflies*

## Replace Explorer

### Making Hanap your file manager

Drives & Settings can make Hanap open folders instead of Windows Explorer, and add Open in Hanap to the right-click menu. Both can be undone with one button. Win+E opens Hanap too.

Make Hanap Default File Manager: folders and drives opened from other apps and shortcuts open in Hanap, and so does Win+E. Restore Windows Explorer Default puts it back. Add Open in Hanap to Windows Right-Click Menu adds a menu entry on folders, drives and folder backgrounds. These changes only touch your own user settings (no admin rights). Special Windows places like Control Panel and Recycle Bin still open in Explorer. Windows Open and Save dialogs inside other apps are not replaced; that is a separate experiment, not part of 1.0.0.

*Also searched as: default file manager, replace explorer, open with hanap, right click menu*

## Reference

### When the PC is busy

Hanap keeps drawing while other programs load the CPU or disk: folders, searches, the folder tree and drive list are read in the background, and a slow folder shows Loading instead of freezing the window.

Folders, searches, folder-tree branches, drive lists and index totals are read on background threads, the way Explorer does it, so the window keeps answering clicks and scrolling. A folder that answers quickly still appears at once; one that takes longer shows Loading until it is read.

Hanap's own long jobs (drive scans, duplicate scan, folder sizes, video previews) run at the same priority as other programs, below the window, so they share the CPU fairly and never hold up clicks. Thumbnails and file copies run just below the window.

When programs write files on a watched drive, Hanap updates the open folder at most once a second, and search results and totals at most every 3 seconds.

A moment where Hanap takes longer than 50 ms to draw is noted in slow_frames.log in the data folder, with what it was doing, so a slowdown can be traced. The file stays small.

*Also searched as: slow, lag, freezes, unresponsive, performance, cpu, busy*

### Keyboard shortcuts

F1 Guide, Ctrl+K Command Palette, Space Quick Look, Ctrl+F search, Ctrl+L or Alt+D address bar, Ctrl+T / Ctrl+W tabs, Alt+Left / Alt+Right / Alt+Up navigate, F5 refresh, F2 rename, Del recycle.

Ctrl+K opens the Command Palette to jump to folders, drives, views, toggles, or SQL starter queries. Space opens Quick Look on the selected image, video preview, or text file (use arrow keys to step through files, Space or Esc to close).

Ctrl+A select all, Ctrl+I invert selection, Esc clear selection, Ctrl+C / Ctrl+X / Ctrl+V copy, cut, paste, Ctrl+Z / Ctrl+Y undo and redo, Ctrl+Shift+N new folder, Shift+Del permanent delete, Alt+Enter properties, Shift+F10 right-click menu, Alt+P preview, Ctrl+Shift+1 to 8 views, Ctrl + mouse wheel zoom, Backspace back, Enter open.

Copy, cut and paste use the Windows clipboard, so they work between Hanap and Explorer; Paste takes whatever is on the clipboard now. Pasting a copy into its own folder makes a "- Copy". Text that is only shown (paths, names, the Preview, Duplicates, SQL results, the message at the bottom) has a right-click Copy menu that copies the whole item; Ctrl+C copies just the part you highlighted.

*Also searched as: hotkeys, keys, keyboard*
