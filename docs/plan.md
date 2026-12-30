<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# Plan: what is weak or missing

From a comparison with RustyFiles (MIT license) on 2026-12-29. Ideas were taken over, code was not. The owner chose the
order A to F. More languages come later.

Impact and risk count from 1 to 5, and effort from 1 (small) to 5. Priority = (impact + risk) x (6 - effort). The priority
says what is worth the most for its effort. It does not change the order: daily use first.

| | What | Kind | Impact | Risk | Effort | Priority | State |
|---|---|---|---|---|---|---|---|
| **A** | **Daily use** | | | | | | |
| 1 | Select with a frame | missing | 5 | 1 | 2 | 24 | done |
| 2 | Rename in the list | weak | 5 | 2 | 3 | 21 | done |
| 3 | Find by typing several letters | weak | 4 | 1 | 1 | 25 | done |
| 4 | Remember the place of the window | missing | 4 | 1 | 1 | 25 | done |
| 5 | Resize and move columns | missing | 4 | 1 | 2 | 20 | done |
| 6 | Move tabs | missing | 3 | 1 | 1 | 20 | done |
| 7 | One window for all starts | missing | 4 | 2 | 3 | 18 | done |
| **B** | **File operations** | | | | | | |
| 8 | Threads by kind of disk | weak | 4 | 3 | 2 | 28 | done |
| 9 | Look at the free space first | missing | 4 | 4 | 1 | 40 | done |
| 10 | Several large files at once | weak | 4 | 2 | 2 | 24 | done |
| 11 | Progress and Stop for the Recycle Bin | weak | 3 | 3 | 2 | 24 | done |
| 12 | All conflicts in one list | weak | 4 | 2 | 4 | 12 | done |
| 13 | Go on after a crash | missing | 3 | 4 | 4 | 14 | done |
| 14 | Time left, and progress in the taskbar | missing | 4 | 1 | 2 | 20 | done |
| **C** | **Proof** | | | | | | |
| 15 | Tests with real devices | test debt | 3 | 5 | 2 | 32 | needs the owner |
| 16 | From a click to the finished folder, against Explorer | test debt | 3 | 3 | 3 | 18 | tool ready, not measured |
| 17 | Settings of the release build | build debt | 3 | 1 | 1 | 20 | done, measured |
| **D** | **Search and speed** | | | | | | |
| 18 | Read the change journal, not all drives | weak | 4 | 2 | 5 | 6 | done |
| 19 | Store every name once | weak | 3 | 2 | 3 | 15 | done |
| 20 | Keep running in the background | missing | 3 | 2 | 3 | 15 | built, icon not seen |
| **E** | **Release** | | | | | | |
| 21 | Signature and update key | missing | 4 | 5 | 2 | 36 | needs the owner |
| 22 | Sinhala and Tamil read by people who speak them | weak | 3 | 2 | 2 | 20 | needs people |
| 23 | Review of the vault | missing | 3 | 5 | 4 | 16 | needs people |
| **F** | **Features** | | | | | | |
| 24 | Page for the Recycle Bin | missing | 4 | 2 | 3 | 18 | done |
| 25 | Pull a tab out into a new window | missing | 2 | 1 | 4 | 6 | done |
| 26 | Size of icons with Ctrl and the wheel | missing | 3 | 1 | 1 | 20 | done |
| 27 | Folders open under dragged files | missing | 3 | 1 | 2 | 16 | done |
| 28 | Sort by several columns | missing | 2 | 1 | 2 | 12 | done |
| 29 | RAR files with a password | missing | 2 | 1 | 2 | 12 | done |
| 30 | Rules for folders, with preview and undo | missing | 3 | 3 | 4 | 12 | done |
| 31 | Version for ARM64 | missing | 2 | 1 | 3 | 9 | built and tested on GitHub, nobody has used it |

Not planned: a dock, a Start menu, a desktop, weather or an emoji panel.
