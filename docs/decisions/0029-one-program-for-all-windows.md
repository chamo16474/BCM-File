<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0029: One program for all windows, and quiet network folders

**Status:** Accepted
**Date:** 2026-12-30
**Deciders:** the owner reported slow and "crashing" copies to network folders, windows that disturb each other,
missing pictures for shares and phones, and no way to make a shared folder a drive. The coding agent decided how.

## Context
- **Separate programs.** A second start gives its folders to the first program through a named pipe, and only trusts a
  pipe of the same user. For the built-in account "Administrator", Windows makes the group Administrators the owner of
  new objects. So every start believed that the pipe belonged to somebody else, and became a program of its own.
  These programs did not know each other's operations, and each wrote the same settings.
- **Separate lines.** Also two windows of one program had a queue each, so two copies to one folder ran at the same time.
- **Busy servers.** Every write to an unfinished file is a change in the folder. The window listed the network folder up
  to twice a second during a copy. The listing had to share the connection with the copy, needed more than five seconds,
  and the rows were replaced by "not responding", although the copy was going on.
- **Many questions.** Each small file needed 35 requests to the server, one after the other, and each costs a round trip.
  `robocopy` needs 26. This was counted with the performance counters of Windows (`share_speed`).

## Decision
1. **The pipe is owned by the user by name**, not by the default owner of the session. The check stays as strict.
2. **A start without folders opens a new window** in the running program, like File Explorer. So does Ctrl+N.
3. **All windows share one line of operations.** Each window shows only its own. An operation waits for an earlier one if
   their folders overlap, or if both need the same slow drive. A paused operation holds up only what overlaps.
4. **A network folder is listed again at most every 2 s**, and it rests four times as long as the listing took. Changes of
   our own unfinished files do not count. The final names do.
5. **Rows never disappear because a server is slow.** A line above them says that they may be old, with "Try again".
6. **Fewer requests for each file: 19.** A file of up to 1 MB is read and written by us, and gets its dates, attributes and
   final name while it is still open. Files with extra data, encrypted ones and online-only ones still go through `CopyFile2`, as
   do large ones. Windows can lose the end of a file on its way to a server without telling anybody, so the sizes on the
   server are compared afterwards, with one list for each folder. An incomplete file is removed and reported. If 64 or more files are chosen, the names at the destination are listed once. A name that was taken since then
   is still noticed, because giving the final name never replaces anything.
7. **"Map a network drive..." is our own form.** The folder is filled in, and the last free letter is chosen. Windows itself asks
   for a password, and keeps it. We never see it.
8. **A place has the picture of what it is:** computer, shared folder, network drive, phone, or storage of a phone.

## Options considered
| Option | Good | Problem |
|---|---|---|
| Separate programs that lock the settings and the folders | One crash closes one window | Hard to get right, and nothing can wait in one line |
| The dialog of Windows for network drives | No work | It does not take the folder that is shown, and looks foreign |
| Write directly with the final name | One request less | A broken connection leaves half a file with a good name |
| No refresh during a copy | No load at all | Changes by other people would not appear |

## Trade-offs
- All windows are one program, so a crash closes all of them. The journals keep unfinished operations safe.
- A slow connection stays slow. We only stop to make it worse.
- Two copies to one server run at the same time, if they are for different folders.

## Action items
- [ ] The owner tries it with the real server and the real phone.
