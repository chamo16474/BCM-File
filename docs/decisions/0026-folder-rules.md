<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License. -->
# 0026: Rules that tidy up a folder

**Status:** Accepted
**Date:** 2026-12-29
**Deciders:** Buddhimal Chamod Madagedara (asked for the feature), coding agent (details)

## Context
- The owner wants rules such as "ZIP files older than 30 days go to the subfolder Archives", with a preview and undo.
- A rule that is wrong can move thousands of files at once. So it must be clear before what will happen, and easy to
  take back.

## Decision
1. **Rules are data.** `apilage-core/src/rules.rs` describes them, and the settings file keeps them. Conditions are the name,
   the ending, the age and the size; all that are given have to fit. A rule without any condition is refused.
2. **Three actions:** move to a folder, give a new name, move to the Recycle Bin. Deleting for good does not exist, also
   not when a drive has no Recycle Bin. Then the file stays.
3. **The plan comes first.** `apilage-ops/src/rules.rs` makes a list with one line for each file, and the page shows it.
   Single files can be taken out. Only the button and a question with the numbers start it. Nothing watches folders, and
   nothing runs in the background.
4. **The first rule that fits counts.** The order can be changed.
5. **What was shown is what happens.** Just before the start, every file is looked at again. If its size or date is not
   as in the preview, it is left alone and counted in the message.
6. **One operation.** All moves and new names are one job of the queue, so the journal, the question for taken names and
   undo work as always. `Operation` got a list of full target paths for this. The Recycle Bin comes after the job, and
   both are remembered as one step for undo.
7. **Left alone:** folders, links, hidden files, files of the system, and the folders of Windows and of programs, both as
   source and as target. Only the folder itself is read, not its subfolders.
8. **Online files** move only inside their synced folder. Everything else would download them, so the preview shows it
   as not possible.
9. **Profiles contain no rules.** Whoever imports a profile keeps the own rules and gets none from the file.

## Options considered
- **One job for each target folder:** no change in `apilage-ops/src/engine.rs`, but several questions, several progress lines
  and several steps for undo. Not taken.
- **Watching folders and running by itself:** practical, but it moves files that somebody is working on. The task says no.
- **Rules bound to folders:** the same rule would be typed again for each folder. Now a rule works in every folder where
  it is started, and a target without a drive is below that folder.

## Trade-offs
- Names that are free only after another file has moved away count as taken. The preview then shows a problem that would
  not really happen, but a wrong guess in the other direction would be worse.
- If the user answers the question for a taken name with "Replace", the replaced file is gone, as in every other move.

## Consequences
- Undo first takes files out of the Recycle Bin and then moves the others back. New folders that are empty then go to the
  Recycle Bin.
- After a crash, unfinished copies are cleaned up as always, but tidying up is not offered again as other copies and moves
  are (ADR 0019), because the journal does not note a target for each file. Starting the rules again makes a new preview
  with what is left.
- The idea of a preview with a line for each file is also in RustyFiles (MIT). No code was taken from it.

## Action items
- Subfolders, and conditions such as "from the internet", if somebody needs them.
