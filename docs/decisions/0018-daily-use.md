<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0018: Selecting, naming, columns, tabs and one window

**Status:** Accepted (2026-12-29)
**Deciders:** the owner chose what is built and in which order. How it works was decided while building.

## Context
Compared with File Explorer and RustyFiles, simple things were missing or took more steps: items could not be selected with
a frame, a new name was asked in a dialog, only one letter could be typed to find something, and every start opened another
window in the middle of the screen.

## Decision
- **The frame** is kept in the coordinates of the whole list and belongs to the tab (`frame.rs`). What it touches is worked
  out from the sizes of the rows, so items that are not drawn are selected too, and the list can scroll under it. In the
  details it can begin beside the name of an item that is not selected. Otherwise a full list would have no place for it.
- **A name** is edited in the list (`naming.rs`). Clicking elsewhere keeps the new name, as in Explorer. Using another
  program for a moment does not. A taken or impossible name leaves the field open. New items still have the dialog, so
  nothing is created before the name is known to be possible.
- **Column widths** are the same for all folders, because they depend on the text and its size. The order of the columns
  belongs to the folder, as before. Moving a border changes only the two columns beside it.
- **The place of the window** is part of the session, so profiles and workspaces do not have it. The screen is remembered by
  its name, because the same numbers can be on two screens with different scaling.
- **One window** for all starts with the same settings file and session (`instance.rs`), see below.

## Options for one window

| | Named pipe | Window message (`WM_COPYDATA`) | A file that is watched |
|---|---|---|---|
| Complexity | medium | low | low |
| Who can use it | only the same user, set on the pipe | every program on the same desktop | who can write the file |
| Says whether it arrived | yes | yes, but blocks if the window hangs | no |
| Speed | under 1 ms | under 1 ms | until somebody looks |

**The named pipe was chosen.** The permissions are on the pipe itself, both sides can check it, and the answer comes from a
thread of its own. It needs the most code, about 200 lines with six kinds of Windows calls.

## Consequences
- A folder opened by another program becomes a tab. A tab that shows it already comes to the front instead of a second one.
- If the running program does not answer in 3 seconds, a window of its own opens, so a hanging program blocks nobody.
- `--new-window` opens another window on purpose. Both then write the same settings file, and the last one wins.
- Only the first program with the settings listens. If it ends while a second window is open, the next start opens a new one.
- The pipe accepts only absolute paths to open, one item to select, and a text to search. It cannot change files.
