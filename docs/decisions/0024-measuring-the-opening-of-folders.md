<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0024: Measuring how fast a folder opens, beside File Explorer

**Status:** Accepted (2026-12-29)
**Deciders:** the owner chose to measure it. How it is measured was decided while building.

## Context
`docs/benchmarks.md` has the time to read a folder and the time to scroll. Nobody had measured what the user feels: from the
key to the list on the screen. A comparison with File Explorer is only worth something if both are measured in the same way.

## Decision
`cargo xtask measure-opening` presses a real Enter key (`SendInput`) on a selected folder, and takes a picture of the window
from the screen after every new picture that Windows puts together (`DwmFlush`, `BitBlt`). Nothing in either program
is asked, so both are judged by what is visible.

- **First rows:** from then on the names in the middle of the window look as they do at the end. Rows that come first and
  then change their order do not count.
- **Finished:** from then on everything beside the sidebar looks as it does at the end, also the number of files and the scroll
  bar. The end is when nothing has changed for 4 seconds.
- **The sidebar does not count.** Ours shows how full the drives are, and looks every two seconds. In a first try one of two runs
  was "finished" only after 2.9 seconds, while other programs wrote to the disk. This is probably why, but it was not proven.
- **For the first time:** in a new window. **Again:** after going back in the same window. There, the arrow key down makes
  sure that the folder is selected. This is before the measured time.
- The files are empty and were just created, so the folder is in the memory of Windows. The two programs take turns.

## Options considered

| | Pictures of the screen | UI Automation | A log in our program |
|---|---|---|---|
| The same for both programs | yes | the lists are built differently | no |
| What it sees | what the user sees | what a program tells about itself | what we think we drew |
| Disturbs what is measured | a little, the same for both | much with 100,000 items | hardly |
| Resolution | one picture of the screen | tens of milliseconds | under 1 ms |

## Where the comparison is not fair
- File Explorer runs all the time, and has everything loaded. Each new window of BCM Files is a new process. That counts
  against us in "for the first time". The start itself is not in the times of either.
- BCM Files is measured with a solid window, and not with the see-through one that it has at first. What moves behind it would look
  like a change in the window.
- File Explorer uses the view, columns and sorting that the user has chosen for such folders. The tool does not change
  that, because it is in the registry. `--pictures` keeps a picture of each, so that one can see what was compared.
- File Explorer also loads the extensions of other programs. That is part of what users feel, but differs on every computer.
- An animation at the end counts as "not finished" in both programs.
- If the window stops changing for 4 seconds although it still loads, the time is too short. The pictures show that.
- The time has a step of one picture of the screen, and is never too short because of that. The tool prints the step.

## Consequences
- Keys are pressed and windows open, so nobody can use the computer while it runs. A key is only pressed if the window that
  the tool opened is in front. Otherwise it stops.
- It closes only its own windows, ends only its own process, and removes only its own temporary folder. BCM Files gets a
  settings file in there, so neither the settings nor the index of the user are touched.
- If one program cannot be measured, the results of the other are still shown, and the command ends with an error.
- It cannot run on the build server, which has no real screen.

## Action items
- [ ] Measure with the release build on a quiet computer, and put the table into `docs/benchmarks.md`.

## Sources
- [SendInput](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-sendinput)
- [DwmFlush](https://learn.microsoft.com/windows/win32/api/dwmapi/nf-dwmapi-dwmflush)
- [BitBlt](https://learn.microsoft.com/windows/win32/api/wingdi/nf-wingdi-bitblt)
