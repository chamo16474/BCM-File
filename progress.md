# Progress

What was done, how it was tested, and what is open. Newest entries first.
Ground rules for the unattended work: nothing outside `C:\bcm\bcm-files` is written, changed or
deleted. No service, driver or registry change is made. Features are ticked in `FEATURES.md`
only when they work and were tested.

## For the owner: start here

93 of 107 features work and are tested. To try the program: `target/package/APILAGEFile-0.1.0-portable.zip`,
or `cargo run --release --bin apilagefile`. A short guide is in `README.md`.

**Only you can do or decide these**
1. Done: the fingerprint is in `provenance.rs`, and the check for a release accepts it.
2. For updates that install themselves: run `target\release\xtask.exe update-key`. Put the public key into `UPDATE_KEY`
   in `provenance.rs`, and the secret key into a GitHub secret with the name `APILAGE_UPDATE_KEY`. Keep a copy of the secret key in
   a safe place, and never in the project. Without it, the program only opens the download page.
3. Read the decisions that I made without you: 0008 (SFTP through the SSH program of Windows instead
   of `russh`), 0009 (`wasmi` instead of `wasmtime`), 0010 (servers, phones and clouds, without `opendal`), 0011 (signed
   updates), 0012 (right to left) and 0013 (locked files without a virtual drive).
4. A certificate for signing programs, which costs money every year. Without it Windows warns at the setup.
5. Somebody independent has to review the vault before it loses the word "beta".
6. Somebody who speaks them well has to read the Sinhala and Tamil texts.

**Please test, because it needs a person or your devices**
- Settings > Copy and search > "Keep running after the last window is closed": close the window, and look for the icon beside the clock.
  A click opens a window, and the right button has "Quit". Nobody has seen this icon yet.
- `cargo xtask measure-opening` compares the opening of folders with File Explorer. It presses keys for some minutes, so
  start it from a normal terminal and leave the computer alone.
- The new setup window: start `APILAGEFile-0.1.0-setup.exe`. It installs for real, so do this when you want the new version.
- "Eject" on the tile of a USB stick in Home.
- Drag files to File Explorer and back. Type Sinhala into a text field. Use a second screen with another scaling.
- Switch `Z:` off and on while the program shows it.
- A OneDrive folder with files that are only online: browsing must not download them, and pictures that Windows already
  knows should appear.
- Move files to a USB drive. Unplug one during a copy that does not matter.
- Something that needs an administrator, such as a new folder in `C:\Program Files`.
- "Connect to a server..." with a server or NAS of yours, with its password question.
- A phone with a cable: unlock it and allow the transfer of files. It appears in the sidebar.
- Google Drive and Dropbox, if you use their programs.
- The see-through window on your desktop: Windows Settings > Personalization > Colors > "Transparency effects" has to be on.
- "Share" and a program from "Open with" in the right-click menu, and entries of apps such as WinRAR or PowerToys.

**Not finished, and why**
- *High-DPI, drag and drop, OneDrive, Mica:* built, but not ticked until the tests above.
- *Linux systems:* shown in the sidebar. There is none on this computer to test with.
- *Phones, Google Drive, Dropbox:* built, but not ticked, because no real one was here to test with.
- *Vault as a drive:* not built. It needs the WinFsp driver, so it needs your agreement and a look at its license.
  Instead, "Look inside a locked file..." shows names, text and pictures without unpacking.
- *Updates and signing:* built and tested in parts, but never with a real release. They need your key and certificate.

## 2026-12-31

### The name of the developer is shown less often
- The owner does not want to see their name so often. It is now once in the About window, once in `--about`, and in the
  text of the MIT License, which needs it. The first page of the simple setup no longer has it.
- The list of apps in Windows and the details of all programs say "APILAGEFile developer".

### The name APILAGEFile, and the MIT License (decision 0030)
- **Name:** changed from "BCM Files" everywhere: windows, setup, programs, crates, file endings, registry entries, documents.
- **The old version is taken over.** Settings, tags, profiles, plugins, the index, unfinished work and saved passwords are used by the new
  version, and `.bcmlock` files still open. Setup removes the old program, with its shortcuts and registry entries. If
  folders and Win+E have opened with it, they open with the new one.
- **License:** MIT, in `LICENSE`, in every source file, in the setup, and in the About window.
- *Tested:* the takeover of settings, unfinished work and locked files with automatic tests, and the setup over an old installation
  only on GitHub, because it changes the registry. The saved passwords were not tested, because that needs the real Credential
  Manager.
- *Open:* the address on GitHub still has the old name, which only the owner can change.

## 2026-12-30

### Network folders, several windows, drives for shared folders (decision 0029)
- **Windows that disturbed each other:** the owner works as the built-in Administrator. There, every start became a separate
  program that knew nothing about the others. Now there is one program for all windows, they share one line of operations, and a second
  start or Ctrl+N opens a new window.
- **Slow and "crashing" network folders:** during a copy the folder was listed up to twice a second, and a busy server lost its rows to
  "not responding". Now the program lists it seldom, and the rows stay, with a line that they may be old. Each small file needs
  19 instead of 35 requests to the server (`robocopy` 26), and many chosen files need one list of the destination. The gain in a real
  network was not measured. The event log of Windows had no crash of the program.
- **Pictures:** computers, shared folders, network drives, phones and the storage of a phone look different everywhere: Home, sidebar, tabs
  and list. A phone shows how much of its storage is free.
- **A real crash:** a small picture file that claims a huge size made the program ask for 10.8 GB, and it ended if Windows did not have that.
  Previews and the converter now refuse such a file before they ask for memory.
- **"Map a network drive...":** our own form, also in the right-click menu of a shared folder.
- *Tested:* here with automatic tests on local folders. Real shares and mapping only on GitHub, because they need an administrator. The
  owner's own server and phone were not tested.
- *Disk space:* C: had 0.2 GB left. The large build files in `target/debug` were compressed with `compact /exe:xpress8k`, and nothing was
  deleted. That gave back about 4.7 GB.

### Tools with a purpose, disk usage, quick setup, About and a new setup window (decision 0028)
- **Tools know when they are useful.** One rule for each command (`purpose.rs`) says whether it can do something here, with
  what is selected. A tool that comes by itself appears only then: "Eject" on a USB drive, "Extract" on an archive, "Reconnect" on a
  network drive that is gone, "Compare" with two files, and so on. A tool that you have put on the toolbar stays there, but faint until it has a
  purpose. A click on a faint one says why.
- **Disk usage** opens at once and shows how far it is. Then it shows rings around the folder or a map, a bar with the kinds of files, and
  a list of what is largest. Files and folders can go to the Recycle Bin from there. Folders that Windows needs have no such button.
- **Home:** every local drive has a button for its disk usage, and drives that can be plugged in have one to eject them.
- **Quick setup** at the top of Home: theme, language, opening folders here, and four switches. It goes away with "Done", and comes
  back with "Quick setup" in the command palette or in About.
- **About** has the folder of the icon in 3D, the version to copy, and the ways to updates, help and licenses.
- **Setup** has a new window: one page, one click, and files that fly into the folder as far as the work is. The old wizard opens
  only if the new window cannot.
- **A full drive is explained honestly:** the page says how much of the drive it could not count, because folders of other users
  and of Windows are closed to it. On this computer that is 252 of 439 GB, and before it was only "681 folders could not be read".
- *Tested:* automatic tests for all of it, and pictures of the real windows in light and dark. Setup itself was only looked at
  with a pretended installation, because a real one writes to the registry. The first run on GitHub failed: its test pressed
  the buttons of the old wizard. Now it installs for real with `/silent`, with the new window, and with `/classic`, which
  opens the old wizard.
- *Windows Defender* took our helper `xtask.exe` for `Trojan:Win32/Wacatac.C!ml` on 2026-12-30 at 12:57, so the package
  could not be built on this computer. At 13:28 it took the test program of `apilage-remote` for the same, so the full check
  could not finish here either. Names with `!ml` are guesses of a model, and the source of both had not changed, so it is
  probably a false alarm, but that is not proven. Nothing in Defender was changed; what to do is a decision of the owner. The files in `target/package` are therefore from 10:15,
  before this work; the new ones are made by GitHub.
- *Found on the way:* an open window that shows nothing new uses about 9 % of one processor core, in the drawing library. Not solved yet.

### Two mistakes that only the tests on GitHub showed
- **Going on after a crash** took a file for the finished copy if it had the size and date of the original. An older file with the
  same ones stayed, and nobody heard that it was not replaced. Nothing was lost. Now the content is always compared,
  which takes longer after a crash. The test now gives all files the same date, so it finds this every time.
- **After tidying up with rules** the message was sometimes "Moved 2 items." instead of the whole result.

### Search and speed (groups C and D of `docs/plan.md`, decisions 0022 to 0024)
- **The search index asks Windows what has changed** since the last time, and does not read whole NTFS drives again at every
  start. If the journal does not go back far enough, the drive is read as before.
- **Every name is kept once.** With one million invented names, an item needs 66.7 bytes instead of 113.7 if all names are
  different, and 38.5 bytes if many are the same. The slowest search got faster (60.5 to 19.5 ms), but short ones got
  slower: `a` needs 10 to 13 ms instead of 4.2 ms, and `report` 7 instead of 3.5 ms. The target is 50 ms.
- **After this update all drives are read once more**, because the old index file is not understood.
- **The program can go on without a window**, off by default. The next window came after 90 ms instead of about 280 ms (debug
  build, tried by hand), and the program kept 37 MB instead of 76 MB. Installing an update or removing the program ends it.
  **Not seen yet:** the icon beside the clock. Windows refused it in the session in which this was built.
- **Going back selects the folder one came from**, as in File Explorer. Going forward does the same after going up.
- **Limits:** another open window knows a changed setting only when it is opened again. A new fixed drive is indexed when the
  next window opens. Starting with Windows is described in 0023, but not built.
- **Settings of the release build:** measured, and mostly taken back. Thin LTO and one code unit made nothing noticeably faster, but
  builds almost four times as slow. The program has no symbols and build paths now.
- **Copying large files** on this NVMe disk: four at once need 286 ms for 1 GB instead of 479 ms, about as fast as `robocopy`.
- **Not measured:** the comparison with File Explorer. The tool for it is ready.

### More features (group F of `docs/plan.md`, decisions 0025 to 0027)
- **RAR files with a password** open, also with encrypted names. The password goes to the helper program through a pipe, never
  on a command line.
- **The Recycle Bin opens in a tab**, with restore, delete, empty, progress and Stop. Restoring never replaces anything.
- **Rules tidy up a folder:** they move, rename or recycle files, after a preview, and one undo takes it all back. They
  never run by themselves, look only at the folder itself, and are not offered again after a crash.
- **Ctrl and the wheel** go through the views and sizes, and keep the item under the mouse. **Shift and a click** sort by
  several columns.
- **Folders, tabs and places open** when dragged files are held over them for 0.8 seconds.
- **A tab can be pulled out** into a window of its own, also with Ctrl+Shift+W. It cannot be dropped into another window yet.
- **ARM64:** on 2026-12-30 GitHub built it for the first time, on a computer with such a processor. All tests and the setup work
  there. It is not ticked yet, because nobody has used it. The files are in the results of the run, as `APILAGEFile-arm64`.
- The test with the real Recycle Bin passed on GitHub. Not tried: a real wheel, a real drag from Explorer, two screens.
- Too much room was subtracted for skipped files that only get a new name. Fixed, with a test.

## 2026-12-29

### Copying plans first, fits the disk, and goes on after a crash (group B of `docs/plan.md`, decision 0019)
- **Before the first change** the program looks at everything. If several names are taken, all of them come in one list, with
  an answer for each or for all. If there is not enough room, it says so before anything is copied.
- **How many files at once** depends on the disk: one on a hard disk or USB stick, up to 16 small and 4 large ones on an NVMe
  SSD. Before, it was always 16 small ones and one large one.
- **After a crash** or a power failure, the program cleans up as before, and then offers to go on. Files that are complete are
  not copied again. A move deletes an original only after every byte of its copy was compared.
- **The Recycle Bin** has progress and Stop. The time left is shown, and the button in the taskbar shows the progress.
- **A second look at the code found two gaps, both fixed with a test:** after a power failure *and* another crash, copies that
  nobody had compared yet were trusted. And a move that went on could lose extra data (streams) of a file, if the same file
  without them was at the destination already.
- **Tested:** a crash at every step of a copy and of a move, then going on until every file has arrived.
- **Measured later** (2026-12-30) on NVMe. Hard disk, USB stick and network are careful guesses, because there is no
  such device here. Stop works with the real Recycle Bin: that test passed on GitHub on 2026-12-30.
- **Limits:** a large file that was half copied begins again. Answers from before the crash are asked again.

### Daily use (group A of `docs/plan.md`, decision 0018)
- Items are selected with a frame. Names are changed in the list. Several letters find a name. The window opens where it was.
- Borders of columns can be dragged, a double click fits a column, and titles and tabs can be moved. A second start opens its
  folder as a tab in the window that is open (`--new-window` opens another one).
- **Limits:** with the keyboard, columns can be shown and hidden, but not resized. New files and folders still ask for
  the name in a dialog.
- The new texts in Sinhala and Tamil need somebody who speaks them.

### APILAGEFile in the default apps of Windows
- The setup now registers the program under Settings > Apps > Default apps, only for this user. Before, nothing did, so
  Windows could not list it. It can be chosen there for archives, such as ZIP, 7z, RAR and ISO, which it opens like folders.
  Nothing opens with it before somebody chooses it, and removing the program takes the entries out.
- Windows has no such choice for folders. For folders and Win+E, the command in the program is still the way.
- **Proven only by CI, when it runs:** the entries themselves. The registry was not touched on this computer. That a ZIP file
  given by Windows opens like a folder was tried here.

### A window that is see-through also where Windows does not blur
- Settings > Appearance > Window material has a new choice, **Clear**. It shows what is behind the window, without blur.
- **Why:** on the PC of the owner, Windows shows a plain color instead of Acrylic. Measured with colored stripes behind the
  window: with Acrylic nothing shines through, with Clear all colors do. Why Windows does not blur there is not known.
- The new texts in Sinhala and Tamil need somebody who speaks them.

### Five wishes of the owner, and a third review
- **A click on nothing** in a folder selects nothing, so the folder itself is meant, as in File Explorer. The preview pane
  is then about the folder. The gallery always keeps one item. Dragging a frame around items does not exist yet.
- **This PC** is above Recent in the sidebar.
- **Free space:** headings are 36 pixels high in every view, and items share the width of the list. Icons and flat
  pictures stand on their name.
- **Speed:** the window is woken when something is ready, instead of looking for it now and then. The last 30 folders
  appear at once and are read again behind that. In debug builds, a folder with 10,000 items opened in about 45 ms instead
  of about 65 ms. No gain was measured for scrolling. Switching tabs and opening menus were not faster, perhaps a little slower.
- **Movement:** short ones (100-140 ms) for folders, tabs, menus, dialogs, arrows, buttons and thumbnails. None if "Animation
  effects" is off in Windows, or in battery saver. This changes a rule, see decision 0017.
- **Files that are only online** show the thumbnail that Windows already has, or else their icon, and a button that downloads
  the file for the preview. Nothing is downloaded without that button (decision 0016).
- **Corrected by the review:** after "Up", the folder that we came from could be out of sight; folders sorted by size jumped
  after "Back"; the keyboard did nothing after a download for the preview; and a list stayed old for good if its drive was busy
  for more than 5 seconds at the wrong moment. Each has a test that fails without the correction.
- 395 tests pass here. **Not tested:** a real file of OneDrive that is only online, the movements on a real screen, and speed
  in a release build. Eight new lines in Sinhala and Tamil need somebody who speaks them.

### Second review: 8 errors corrected
- **Could lose data:** saving the settings removed a file of the user such as `settings.lock`, if there was one beside them;
  two uploads into the same folder of a server at the same time could mix up or delete each other's unfinished file, and so
  could two picture conversions. Every unfinished file now has a name that is never used twice.
- **Did not end or did not start:** "Replace" for a file that another program writes to all the time (gives up after five
  questions, and both files stay); two downloads into one folder, and joining two split files in one folder (the second
  one failed); extracting an archive although there was enough space.
- **After a crash:** one journal that could not be read or removed stopped the clean-up of all others.
- **Said something wrong:** the number of renamed items after two names were swapped.
- Removed: eight separate ways to make temporary names, a copy of `hex`, and a checksum that nobody looked at.
- 357 tests pass here. **Not tested:** two uploads at once to a real server. The tests that run only on the build server
  have not run for this yet.

## 2026-12-28

### Much less work for the processor in the background
- **Cause:** the index for the instant search read all drives again whenever many files changed at once, and kept doing it
  while the changes went on. Each changed folder also needed a look at every item of the index.
- Now a folder knows its own content, Windows can report far more changes at once, all drives are read again at most every
  5 minutes, and the index rests after busy moments. After 60,000 written files: 3 % of one core instead of 72 %.
- After an extreme burst of changes, the search can miss a few new files for some minutes. Folders on the screen are not
  affected. The numbers are in `docs/benchmarks.md`.

### A close button for every pane, and `\\server` in the path field
- With two or more panes, each has an X at its top right. It closes the pane with all its tabs.
- `\\AD` or `\\192.168.1.5` in the path field (`Ctrl+L`) lists the shared folders of that computer, as Explorer does. Hidden
  shares, such as `C$`, are not listed, but open when their whole path is typed. "Up" goes from a share to its server.
- If a server or a share does not open, "Sign in..." lets Windows ask for the user name and the password. The program never
  sees them.
- A share as a whole cannot be deleted, renamed, moved or copied. A server that does not answer holds up only itself.
- Tested here with `\\localhost`, which shares nothing. A test with a real share runs in CI, because sharing a folder
  needs an administrator. **Please test:** your own servers, and "Sign in...", which needs a person.

### "Sort" and "View" in the toolbar, and five more views
- One button "View" has all views, and one button "Sort" the order and its direction. A dot shows what counts now.
  They take the place of the separate buttons once, also in toolbars of older versions. The old buttons can be added again.
- New views: extra large, large and small icons, tiles, and content. "Grid" is called "Medium icons" now. Its size in the
  settings also sets that of the larger ones. Gallery and columns are still there.
- Seen in the real window with a dark theme: tiles, content, small and large icons, and both menus.

### A question for the recovery key, and a clean-up
- **"Did you save the key?"** is asked before the page with a recovery key closes: with Escape, "Close", "Keep the originals"
  or by closing the window. Everything but "I saved the key" shows the key again.
- Removed: the prototypes of Phase 0 (last in commit 95d654d), an unused function and an unused dependency. `hex` and
  `stream_path` exist once.
- `ui.rs` and `browser.rs` had nearly 2,000 lines each. Parts of them are now in `ui/` and `browser/`. The code was only
  moved.

### Review of the whole code: 14 errors corrected
- **Could lose data:** a failed replacement of a locked file, an archive or a photo (Windows now keeps a backup until it
  has worked); "Replace" after another program had saved the file again (asks again now); the recovery key, whose page
  could be replaced by a finished search; settings and tags of two open windows (each window now writes only its own
  changes); joining split files with a missing part (now an error that names it).
- **Said something wrong:** `-ext:tmp` in the search showed only those files; "Undone." after a failed or stopped undo
  (the rest can now be undone with Ctrl+Z again); files that a phone refused to delete; finished copies whose journal
  could not be removed; administrator work that ended at the first problem.
- **Rare:** interrupted administrator work is now taken back by the next administrator helper, which believes only
  folders that belong to administrators; many small files in an archive no longer fill the drive; folders copied into
  themselves on drives without file numbers; a failed swap of names in a batch rename.
- `-content:` in the search is refused with a message, because it cannot say anything about files that cannot be read.
- **Limits:** a second window shows the changes of the first one only after a new start. If both change the same setting,
  the last one counts. **Not tested:** a real phone, and a network drive without file numbers. The helper with real
  administrator rights is tested only on the build server.

## 2026-12-27

- **New icons:** all files, folders, drives and places have colored pictures of our own, drawn as vectors, so they are
  sharp in every size. The style follows the pictures that the owner sent. Nothing was copied from Icons8.
- **Icons of programs:** lists show the icon of the program that opens a file, and thumbnails have it in the corner at
  the bottom. Types without a default program show the colored page. Both can be switched off in the settings.
  Seen with VS Code, Word, Excel and Media Player. **Not tested:** programs that were chosen in the Windows settings
  for "Default apps", because this account has none.
- **Settings, "Text and spacing":** size of the text for files, sidebar and everything else, icons, space between rows,
  size and space of the grid, and lines for a name. The old "Row height" is still there as a quick choice.
- **Darker background** in the dark theme, with a slider in "Appearance".
- **Setup with an installation wizard:** welcome, license, folder and desktop shortcut, progress, and finish with
  "Start APILAGEFile now". These are the wizard pages of Windows itself, so there is no new dependency. It needs no
  administrator. An existing version is updated in its folder. The desktop shortcut is removed with the program, but
  only if it leads to it. Every page was looked at in pictures, with a test that installs nothing. The real
  installation runs only on the build server.
- **To decide by the owner:** the license in the wizard says that nobody may use the program without written permission. (Decided on 2026-12-31: MIT.)

## 2026-12-26

- **Copy and paste with phones, servers and archives:** "Copy" was refused there, so "Paste" found nothing on the
  clipboard. Both work now, also for files that were copied from a phone in Explorer (Windows copies those, into a
  temporary folder first, so nothing is replaced). Tested with a server and an archive. The Explorer part is tested
  only on the build server with normal files. **Not tested with a real phone.**
- **Stopped uploads to WebDAV** could leave a small part file, because the server created it after the clean-up. A new
  test shows that, and passes with the correction.
- **My mistake:** while a new test was wrong, it put the name of a temporary file on the real clipboard, which both
  accounts of this PC share. Whatever was copied there before is lost. Tests of the window can no longer reach it.

## 2026-12-25

### 23:50 Third feedback of the owner: the toolbar editor and "New"
- **"New" in the toolbar** opens a list, as in Explorer: folder, text file, shortcut, and every type that the programs on the computer offer, with their icons. The new file is selected and asks for its name. The old button "New folder" is replaced once in saved settings, and can be switched on again.
- **Toolbar in the settings:** a preview that looks like the toolbar. Buttons are dragged in it, or clicked and moved with buttons or arrow keys. Below is a switch for every button, in groups. The search of the settings finds single buttons.
- **"Wallpaper" as a material of the window:** Windows blurs nothing on the desktop of the owner, not even in Explorer (its menu in the owner's picture has one plain color). This glass is made by the program, so it works there. See decision 0014.
- **Tried with the real program** in new test folders: a folder and a Word document were made with the keyboard.

### 22:30 Second feedback of the owner: see-through window, settings, Home
- **See-through window:** the whole window is Acrylic now, also behind the files. Settings > Appearance has the material (Acrylic, Mica, solid), the strength from 0 to 100 percent, and a switch for a solid file list. See decision 0014.
- **Home:** a page with the user's folders, the drives with their free space, clouds, servers, favorites and recent folders. It opens from the sidebar, from the house in the path, and with Alt+Home. It is also the start page if no tabs are remembered.
- **Settings:** a list of topics on the left, a search, and one row for each setting with a short explanation.
- **From the review:** readable text on selected rows, a warning sign besides the red color for full drives, sizes aligned to the right, "New folder" and "Paste" in an empty folder, larger arrows in the sidebar, no empty "Status" column, and no repeated icons or cut-off text in menus.
- **Wrong in the review:** it said that the buttons of the toolbar do not show their shortcuts. They did already.
- **Found with pictures of the real window, and corrected before this version:** the buttons to minimize, maximize and close were invisible; a call to Windows put a gray layer of 80 percent over the glass; "Paste" in an empty folder would have pasted twice.
- **Not seen:** the blur of Windows itself. On this desktop Windows shows a plain color instead, also for an empty test window. The most likely reason is that transparency effects are off for the account of the desktop. The pictures used a blurred picture behind the window.

### 13:41 Servers, phones, plugins that report, mirrored layout, locked files
- **Fingerprint** of the owner is in the program. The check for a release accepts it.
- **"Connect to a server..."**: FTP, FTPS, WebDAV and S3 besides SFTP. Passwords are saved only if the user ticks it, in the Credential Manager of Windows.
- **Phones** (MTP), **Dropbox** and **Google Drive** appear in the sidebar. Not tested with real ones, so not ticked.
- **Plugins** can write reports. Example: `docs/plugins/count.wasm`.
- **Right-to-left layout** as a setting. Nobody who reads such a language has tried it.
- **"Look inside a locked file..."** shows names, text and pictures without unpacking, and takes out single items. The virtual drive is not built, see decision 0013.
- **Updates** can install themselves if the owner's signature is right. They are off until the owner makes a key. Never tried with a real release.
- **Found by tests with real servers** (on the build server): WebDAV servers that say "made" for a folder that was there; an answer of FTP servers that was misread, so good copies were refused; 30 seconds of waiting after stopping an encrypted FTP copy. All corrected. The outdated FTPS on port 990 is refused, because a server there can report a full folder as empty.
- **Tested:** 297 tests passed here, and the whole run on the build server passed (commit a6b6613), with FTP, FTPS, WebDAV and S3 against servers written by others. In one earlier run a drag test failed on a busy computer. It passed 48 repeats, and its helper now waits until an item is drawn. The cause is likely, but not proven.
- **A mistake while testing:** a picture of the report dialog pressed "Copy", so the clipboard of the owner was replaced with one line of text.
- New dependencies: `schannel` (MIT) and `hmac` (MIT or Apache-2.0). `gpui-base` was already used indirectly.
### 10:05 First feedback of the owner: thumbnails, details and right-click menu
- **Thumbnails:** one helper process made all of them, one after another and from the bottom up. Now four do it from top to bottom. Large photos go to Windows first, which reads only what it needs and remembers the result: 38 ms for a photo of 12 megapixels without its memory. The helpers end after a minute without work. Shortcuts, programs and documents now have their Windows icons.
- **Preview pane:** below the picture stands everything that is known, also what Windows knows (camera, length, author, version...). Folders are counted and added up. A click on a line copies it.
- **Right-click menu:** a row of buttons at the top, submenus at the side, "Open with" with the programs, Share, quick ZIP and 7z, "New" with all document types, "View" and "Sort by", and the commands of other programs with their pictures. The menu is read once after the start, because the first time takes Windows 1 to 3 seconds.
- **Errors found on the way:** "Ubuntu (Linux)" in the sidebar pointed to a wrong path and could not open. Asking an extension for a number that does not exist crashed the helper. The setup gave up when a virus scanner held a file for a moment; it now tries for five seconds.
- **Tested:** 269 tests passed. Not tested: the Share dialog, starting a program from "Open with", and apps from the Store, such as Clipchamp. They need a person, or an account that has them.
- New dependency: `windows-collections` 0.3.2 (MIT or Apache-2.0), a part of the Windows bindings that was already used indirectly.
### 08:42 A real SSH login works
- On the build server: login with a password to the SSH server of Windows, 30 MB there and back, deleting, and a clear message for a wrong user.
- Found by that test: the message for a server that is not there was empty. Now it always says something useful.
- New: `README.md`, and an overview for the owner at the top of this file.
### 08:20 Copying many small files is three times faster
- The comparison with `robocopy /MT:16` was still open. Result: 15 s against 3 s for 10,000 small files. Now it is 5 s.
- Reason 1: every copy was forced to the disk. That stays for moves and replacements, where something is deleted afterwards. Plain copies keep their originals, so there it only cost time.
- Reason 2: Windows changes one folder only one file at a time. Copies now fill several folders at once.
- Still true: temporary name first, nothing is ever replaced silently, every copy is compared in size, dates and extra data. New tests: a crash at every step of a copy, two files with the same name in one copy, dates of folders in a large tree.
- The build server now reaches a real SSH server and asks both questions. The login was refused, because Windows Server 2025 admits only one group. The test user is now in that group.
### 07:53 Sandboxed plugins, and results of the build server
- New command "Rename with a plugin...": plugins are WebAssembly files that suggest names. They cannot reach files or the network, and their time and memory are limited. All names are shown before anything is renamed; Undo works. Description and a sample: `docs/plugins`.
- New dependency: `wasmi` 2.0.6 (MIT or Apache-2.0), and `wat` only for tests.
- Found while testing: the default mode of `wasmi` can overflow the stack in builds without optimization. The safe mode is now always used.
- The build server confirmed: previews of fonts and videos, Open With, Properties, and running a command of the Windows menu. Ticked in `FEATURES.md`.
- Copies from a server can no longer replace a file that appears at the last moment, on any kind of drive. Files opened from a server are marked as coming from the internet, so Windows checks programs before they run.
- The first test with a real SSH login failed only because it did not find its own helper program. Corrected, runs again now.
### 07:34 Servers over SFTP
- New command "Connect to a server (SFTP)...", and the address bar understands `sftp://user@server/folder`.
- Browse, copy to and from this PC, new folder, rename, delete (asks first), open a copy. Everything else is refused with a message; a test runs every command to prove it.
- The SSH program of Windows does all encryption, keys and server checks. No new dependency. Passwords are asked for in a Windows dialog and never stored. Decision: `docs/decisions/0008-servers-over-sftp.md`.
- Tested here against the real OpenSSH SFTP server program (from Git) without a network: 11 new tests, among them 5 MB files both ways, stopping, taken names, links that must not be followed. A real login with a password is tested only in CI.
- Not tested: the password dialog itself, because no server is reachable here.
### 06:57 Crash reports, updates, and proven network features

- **Network, proven in CI with real shares:** browsing, changes by others, searching, the warning before a permanent delete, a mapped drive that goes offline and comes back, disconnecting, and a dead server that delays nothing else. Your own `Z:` was not touched, so please try it once.
- The administrator helper was proven there, too, and files on the clipboard to and from PowerShell.
- After a fault, a report is written on this computer, without names of files. The next start offers to show it. Nothing is ever sent by itself. Faults inside graphics drivers or Windows itself are not covered.
- "Check for updates" asks GitHub. At every start only if you switch it on in the settings. It never installs anything by itself: that would only be safe with signed files, so "Auto-update and code signing" stays open until you have a certificate.
- A tag such as `v0.1.0` makes a draft release. It fails until you have set your fingerprint (`cargo xtask fingerprint`), as you wanted.
- 240 tests pass here.
### 06:46 Portable version and setup program

- `cargo xtask package` makes `APILAGEFile-0.1.0-portable.zip` (16 MB) and `APILAGEFile-0.1.0-setup.exe` (17 MB) in `target/package`, with checksums and the license texts of all 575 crates.
- Portable: everything stays in the folder "APILAGEFile data" beside the program. Tried here.
- Setup: installs for one user, without administrator rights. An update works even while the program runs, and a failed one keeps the old version. Removing takes away only its own files, and gives folders and Win+E back to File Explorer first. It changes the registry and the start menu, so I tested it only in CI, never on this computer.
- Neither is signed yet, so Windows SmartScreen will warn. Signing needs a certificate that you have to buy.
- 235 tests pass here.
### 06:31 Sinhala, Tamil, and search speed

- Settings > Language: English, Sinhala or Tamil. It changes at once. Commands, menus, settings, columns, buttons and everyday messages are translated. English command names still work in the command palette.
- **Please have both checked by native speakers.** I wrote them, and nobody has reviewed them. Long warnings about passwords, shredding and permanent loss stay in English on purpose, because a wrong word there could cost data. Names of files are never translated.
- Search in one million names takes 1 to 15 ms (target: 50 ms). See `docs/benchmarks.md`.
- New CI tests: a picture of a font and of a video, made by Windows.
- 228 tests pass here.
### 06:06 Administrator helper, network drives, and a hidden race

- When Windows refuses to copy, move, delete, rename or make a folder, the app offers to continue as administrator. Only the small program `apilage-admin.exe` gets those rights, for this one order. It never replaces anything.
- **Bug fixed:** a file that changed right after a folder was listed could stay invisible until the next refresh, on a busy computer. A test that keeps the processor busy fails with the old code and passes now.
- **Bug fixed:** "Disconnect this network drive" was refused while the drive was open in a tab, because the app itself used it. "Reconnect" now lists the folder again, and errors appear in the app.
- New tests that run only in CI: a real share, a mapped drive that goes offline and comes back, a server that does not answer, Properties and Open With, and files on the clipboard to and from PowerShell.
- 223 tests pass here.
### 05:37 Previews of documents and music

- Text of Word, Excel, PowerPoint, OpenDocument and EPUB files, without any installed program. Excel shows columns and real dates. Macros and links are never followed, and sizes are limited.
- Music shows title, artist, length, bit rate and cover.
- New dependencies in the app: `quick-xml` 0.41 (MIT, without the known weaknesses of 0.37) and `zip`, which the archives use already.
- CI proved with a virtual disk that ejecting works, and that the entries for Win+E are added and removed completely. Still open for you: pressing Win+E for real, and a real USB drive.
- 217 tests pass here.
### 05:26 Views, panes and command line (Phase 3)

- New: gallery, column view, flat view (all files of all subfolders), up to four panes, saved workspaces, folder sizes, jump to any folder (Ctrl+J), command line options.
- Shortcuts are shown as "Ctrl+Shift+P" everywhere.
- **Security:** the license and advisory check found two known weaknesses in `quick-xml` 0.37, used by `little_exif`. One could be reached with a prepared PNG. Such files are now refused, with a test. The two entries in `deny.toml` say why they are safe and when to remove them.
- **Security:** an imported profile could have marked Git repositories as trusted. It cannot any more.
- New dependency: `windows-registry` 0.6 (Microsoft, MIT or Apache-2.0). It was already part of GPUI.
- Written, but proven only by CI: ejecting a drive (with a virtual disk), and opening folders and Win+E with APILAGEFile. The registry was not touched on this computer.
- 212 tests pass here.
- **04:48, rest of phase 4:** details of photos (EXIF, including removing the location) and music (ID3 and
  others), extra data streams and permissions, and Git: letters in the list, branch in the status bar, choosing files
  and committing (Ctrl+Shift+G). Git runs only in repositories that you have said you trust, because the settings
  of a repository can start programs.
- **Limits:** WebP photos are left out, because the library damages them. The check before replacing caught that.
  Permissions are shown here and changed in the Windows dialog.
- **04:14, tags, colors, ratings and comments** (Ctrl+Shift+M). They show in the list, move with files that
  are moved or renamed here, and are found again by file number when another program moved the file. They are kept in
  our own file, so no file of yours is changed. "Show marked items" lists them by tag.
- **Renaming** selects the name without its ending, like Explorer.
- **Fixed, found by CI:** a search typed before the drives were read for the first time stayed empty for ever.
  It now repeats itself when the index is ready.
- **Fixed, found by a test that failed now and then:** a virus scanner can hold a new file for a moment, and
  then the last rename failed with "Access is denied". It now tries again for two seconds.
- **04:04, security:** folders and files can be locked with a password (`age`, post-quantum keys),
  with a recovery key that is shown once. The originals go only after the result was opened again and the user
  has agreed. Shredder with an honest note about SSD, USB, network and OneDrive. Tests change and cut the
  locked file at many places, and every damage is noticed. Marked as beta until someone independent has reviewed it.
- **03:43, file tools:** checksums (SHA-256, SHA-512, BLAKE3) with comparison, split and join with
  a built-in check, duplicate finder, comparing and synchronizing two folders, comparing two files line by
  line, a map of the used space, and converting, resizing and rotating pictures. All are in the right-click
  menu or the command palette (Ctrl+Shift+P). One file of every duplicate group always stays, removing goes to the
  Recycle Bin, and picture tools never change the original.
- **04:00, archives:** ZIP, 7z, TAR, RAR, ISO and CAB open like folders. Extract, test, passwords,
  create, add to and delete from ZIP and 7z. Names from archives cannot leave the destination, and
  nothing is replaced. RAR files with a password cannot be opened (Windows does not support them).
- **Batch rename:** F2 with several items selected, with a live preview, numbers, dates, regular
  expressions, and undo.
- **Found on the way:** the `tar.exe` of Windows crashes on Sinhala file names, so RAR and ISO files
  are read through the library behind it, in the separate host process.
- **03:30, look and settings:** app icon, Windows 11 grays, sidebar with Desktop, Downloads and so on,
  drive names with a bar for the used space, toolbar with an editor (drag and drop), settings page
  (Ctrl+,), translucency slider, profiles, own buttons that ask before their first start.
- **Fixed on the way:** a photo of the real window showed that search results were invisible although
  the tests passed. The test now also checks that the rows have a size.
- **03:00, previews:** preview pane (Alt+P), large preview with Space, thumbnails in the grid. Pictures,
  PDF pages, Markdown, code and text work and are tested. Office files, video, music and fonts use
  the pictures that Windows has for them, which is not tested yet.
- **Fixed on the way:** Ctrl+Z right after a copy could undo the action before it.
- **CI:** the run of 02:30 failed in one test. The reason is only visible after signing in, so CI now
  publishes the names of failed tests.
- **02:05, power:** the laptop runs on battery (19 %, about 30 minutes left), and Windows has halved
  the processor speed. If the work stops early in the night, this is why. All files are on disk.
  Until power is back, checking and saving what is written comes before new features.
- **02:30, checked:** power is back. 116 tests pass (5 more run only online or on request), and clippy
  is clean. New since the last push: Explorer's right-click menu, drag and drop, Open With,
  Properties, network drives, OneDrive keep/free up, parallel and verified copying, and search.
  Five of the tests click, drag and type in a real window layout.
- **Fixed on the way:** a search could wait behind the low-priority index thread; the reason why an
  undo did not remove a file was covered by "Undone 0 items."
- **Work area:** tools, temporary files and the package cache moved to `.work/` (ignored by Git).
  Tests that need the real Recycle Bin run only online (CI), because the bin is outside this folder.
- **Phase 2, done earlier:** safe copy, move, rename, delete, new file and folder; conflicts;
  queue with pause, speed limit and stop; crash recovery; Recycle Bin; undo and redo.
