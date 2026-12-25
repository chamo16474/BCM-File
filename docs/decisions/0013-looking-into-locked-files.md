<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0013: Locked files are looked into without a virtual drive

**Status:** Accepted for now (made during unattended work). The virtual drive is for the owner to decide.

## Context
The plan has "Vault opened as a virtual drive". Every program could then open locked files directly.
On Windows a real drive needs a driver, or a server that Windows connects to as a drive.

## Options
| Option | For | Against |
|---|---|---|
| WinFsp | A real drive | It is a driver, so an administrator installs it. GPLv3 or a paid license |
| WebDAV server on this computer | No driver | The WebDAV client of Windows keeps copies of opened files on the drive, not encrypted |
| Look inside from the app | No driver, no copy on the drive | Other programs cannot open the files |

## Decision
"Look inside a locked file..." lists the contents, and shows text and pictures. All of that is only in
the memory of the app. One item can be taken out as a normal copy, if the user asks for that.
The virtual drive is **not** built. The owner must first agree to a driver and its license.

## Consequences
- The recovery key and the shown contents are in memory until the page is closed. Windows can write memory
  to its page file, so this is not a protection against someone who controls the computer.
- Text is shown as plain text, without links, so a document cannot load anything.
- A locked file is one stream. Reaching an item far back in it means reading everything before it.
- Office documents, PDF, music and videos must be taken out to be opened, because other programs read them.
