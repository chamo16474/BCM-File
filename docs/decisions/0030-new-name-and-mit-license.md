<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License. -->
# 0030: The name APILAGEFile, and the MIT License

**Status:** Accepted
**Date:** 2026-12-31
**Deciders:** the owner chose the name and the license. The coding agent decided how the old version is replaced.

## Context
Until now, the program was "BCM Files", and all rights were reserved. The old name was not only on the screen. It was
also in the names of folders, programs, crates, registry entries, saved passwords, unfinished files and locked files.
People who have the old version must not lose any of that.

## Decision
1. **The new name is everywhere.** Also in crates (`apilage-...`), variables (`APILAGE_...`), file endings and the first
   bytes of our own files (`APLF`).
2. **The old names are in one place:** `crates/apilage-core/src/old_name.rs`. They are only for finding what the old
   version has left. This page, `progress.md` and the check of the setup name it, too.
3. **What the old version has left is taken over:**
   | What | How |
   |---|---|
   | Settings, journals, tags, profiles, plugins | The folder gets its new name at the first start. If that does not work, for example because the old version is running, the folder is used as it is, and the next start tries again. |
   | Data of the portable version | The same. The new program has to be in the same folder. |
   | Index of all files | Gets its new name, so that the disk is not read again. |
   | Unfinished work | Old journals and old temporary names are still understood. |
   | Saved passwords of servers | Read under the old name once, saved under the new one, and then removed under the old one. |
   | Locked files | `.bcmlock` files open as before. New ones end with `.apilagelock`. |
   | Folders and Win+E | If they have opened with the old program, setup hands them over to the new one. |
4. **Setup removes the old program** after the new one is installed, with its shortcuts and registry entries. It says so
   on its first page. If the old one is running, nothing is changed.
5. **MIT License.** `LICENSE` has its exact text, and every source file names it. The licenses of others stay as they are.

## Options considered
| Option | Problem |
|---|---|
| Change only what is seen on the screen | The owner wants the old name removed from all places. |
| Copy the old data and keep both | Two versions with different settings, and unfinished work that both would clean up. |
| Rename nothing on the computers of users | Settings and passwords would be gone after the update. |

## Consequences
- The new version understands files of the old one, but not the other way round.
- An icon that somebody has pinned to the taskbar belongs to the old program, and has to be pinned again.
- Everybody may use, change and sell copies of the program under the MIT License. That cannot be taken back for versions
  that were given away.
- The address of the project on GitHub still has the old name. Only the owner can change it. GitHub then leads the old
  address to the new one.
- "BCM" in `provenance.rs` stays: these are the initials of the author, not the name of the program.
