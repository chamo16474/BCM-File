<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0023: Going on without a window

**Status:** Accepted (2026-12-30)
**Deciders:** the owner asked for the option. How it works was decided while building.

## Context
Every start of the program loads the graphics, reads the settings, and brings the search index up to date. A program that is
already running can show a window much sooner. But a program that nobody sees takes memory, so it must be the user's decision.

## Decision
A setting, off by default: "Keep running after the last window is closed" (Settings, Copy and search).

- **Closing.** If nothing is running, the last window closes for real, and all its tabs, pictures and watchers end
  with it. Then GPUI is asked to go on without windows (`App::request_windowing`), which ends the thread that follows the screen and frees the graphics card.
- **If something is still running or waits for an answer,** closing asks as it does without this setting. The question has one
  more answer, "Go on in the background". The window is then only hidden, because the jobs belong to it, and it is closed
  when they are finished. It comes back by itself if a job has a question or could not do everything. The answer is not
  offered while a question is open, because that needs the window.
- **Several windows** (ADR 0027). Only the last window that can be seen leaves the program running. As long as there is
  another one, a window closes or asks as before, and nothing is hidden.
- **The icon** beside the clock is there exactly as long as no window can be seen. A click or Enter opens a window, and its
  menu has "Open" and "Quit". "Quit" asks if something is still running, with the same question as closing does today.
- **Its own thread.** Explorer can hang, and `Shell_NotifyIcon` waits for it. The hidden window of the icon is a normal one, because the
  message `TaskbarCreated`, which says that Explorer has started again, is only sent to top-level windows.
- **The next window** comes from the icon or from another start of the program, through the same pipe as in ADR 0018. The settings are
  read again from the file, on another thread. The search index goes on as it is, if the drives are the same.
- **No icon, no program without a window.** If the taskbar has not taken the icon after five tries in five seconds, the program ends as if the
  setting was off, and a hidden window with running work comes back with a message.
- **One index for all windows** of the program. It also belongs to the program and not to a window.
- Only the program that other starts call can stay. One that was started with `--new-window` ends with its window.
- What wakes the program without a window: changes of files on the indexed drives, another start, the icon, and one look
  every ten minutes, both for missed calls and for saving the index.
- The command "Quit BCM Files" closes all windows and ends the program, whatever the setting is. Windows in which something
  is still running ask first.

- **Updates and removing.** The setup runs `bcm-files.exe --end-background`, which calls the running program through the
  same pipe. Without a window it ends at once, also if it was started from the old files. With a window it ends when
  the last one is closed, whatever the setting is, and a hidden window finishes its work first. The setup ends no program by force.

## Options considered

| | Close the window, keep the process | Hide the window | A second small process |
|---|---|---|---|
| Memory in the background | the index and the libraries | everything, also pictures | the index, twice while a window is open |
| Next window | a new one, without starting the program | at once | a full start |
| Running jobs | need the hidden window until the end | go on | would have to move |

## Starting with Windows (not built)
It needs an entry in the registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) or a shortcut in the startup folder, and an
option such as `--background` that begins without a window. Changes of the registry need the owner's agreement. Then these
points have to be decided: a switch that shows what Windows really does, because the user can switch the entry off
in the Task Manager; and removing the entry in the uninstaller.

## Trade-offs
- The memory of the index and of the loaded libraries stays in use.
- A job that fails after the window was hidden brings it back, which can surprise.
- As with all settings, another window that is already open knows a change of this one only when it is opened again.
- A new fixed drive is only indexed when the next window opens.

## Consequences
- Closing the window and ending the program are two things now, but only for users who choose this.
- Everything that has to go on without a window must not belong to a window. The index was moved out of it, the jobs were not.

## Action items
- [ ] Starting with Windows, if the owner wants it.
- [x] Tell the setup and the updater to end a program that runs without a window (see below).
- [ ] Give the queue of jobs to the program instead of the window. Then no window has to be hidden.

## Sources
- [Shell_NotifyIconW](https://learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw)
- [Taskbar creation notification](https://learn.microsoft.com/windows/win32/shell/taskbar#taskbar-creation-notification)
- [TrackPopupMenu](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-trackpopupmenu)
- [ShowWindowAsync](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-showwindowasync)
