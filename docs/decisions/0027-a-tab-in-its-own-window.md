<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0027: A tab moves into a window of its own

**Status:** Accepted
**Date:** 2026-12-29
**Deciders:** the coding agent, within the task "pull a tab out into a new window"

## Context
- A tab can be pulled out of the window, or sent out with a command. The new window has to show the same folder, view,
  selection and way back.
- So far every window was a process of its own (`--new-window`). Settings, marks and journals are already made for
  several windows: a save writes only what this window changed, and recovery skips journals that are in use.

## Decision
1. **The new window belongs to the same process.** GPUI gives the tab itself to the other window, so nothing has to be
   written down and read again. History, selection, view, filter and scroll position stay.
2. **The tab stays in the old window until the new one is open.** Then it moves in one step. If the new window does not
   open, or is closed at once, the tab is put back and a message says so.
3. **What was going on stays behind.** The listing is read again by the new window. Copies and other running work stay
   in the old window, with their progress, questions and undo.
4. **Every window has its own `Browser`**, with its own queue, shell hosts and workers, as if it was another process.
   A crash therefore ends all windows of the process, which is the price of point 1.
5. **What a program does once is done by the first window only:** looking for crashes and updates, and cleaning up
   after an interrupted run.
6. **Other starts of the program** are answered by the window that is used now, not by the first one. So they still
   work after the first window was closed.
7. **Session:** the window that saves last decides which tabs and which place the next start has, as before with
   `--new-window`.

## Options considered
| Option | Keeps | Problem |
|---|---|---|
| A second process with `--new-window` and the folder | Folder, view | History, selection and filter are lost |
| The same with a file or pipe for the rest | Most | A format to keep in step with `Tab`, only for this |
| Two windows, one shared `Browser` | Everything | Nearly every method means "the" window: a rewrite |
| **Two windows, two `Browser`s, one process** | Everything of the tab | More memory for each window |

## Trade-offs
- The only tab of a window cannot be pulled out: that would only close one window and open the same again.
- The picture of the tab ends at the edge of the window, because GPUI draws it inside. The window opens where the mouse
  is released.
- A tab cannot be dropped into another window yet.
- A connection to a server, or the password of an archive, belongs to the old window. The new one asks again if needed.

## Consequences
- `Browser::new` takes what it needs as one value, and a window can be opened from anywhere.
- Changes of settings reach another open window only when it starts again, as before.

## Action items
- [ ] Try it with two screens of different scales. The tests have only one screen.
- [ ] Drop a tab into another window of the program.
