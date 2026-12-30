<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License. -->
# 0028: One 3D scene, and setup draws its own window

**Status:** Accepted
**Date:** 2026-12-30
**Deciders:** the owner asked for a setup with 3D animations and good colors, and a neat About window. The coding agent
decided how.

## Context
- Setup used the classic wizard pages of Windows. They work everywhere, but look like twenty years ago.
- The design rules want short animations of 100 to 150 ms and no effects without a reason. The owner asked for this
  one, so setup and About are the exception.
- GPUI draws flat shapes, gradients and soft shadows. It has no 3D and no film player.

## Decision
1. **A small engine of our own, in the crate `apilage-scene`.** Points are turned and projected, and shapes are drawn from
   the farthest to the nearest. A thick shape is a stack of thin layers. It has no dependency except GPUI.
2. **The scene means something:** it is the folder of the program icon, with five kinds of files. During the installation the
   files fly in as far as the work is, and at the end the folder closes. In About they only circle.
3. **It stands still** if Windows shows no animations, and while the window is in the background.
4. **`apilage-setup.exe` draws its window itself**, with GPUI. One page has everything: the folder, the shortcut, and
   "Install". The license is one click away.
5. **The wizard of Windows stays in the program.** It opens if our window does not come, for example with very old graphics.
   Both use the same code for the work itself, and `/silent` uses neither. `/classic` asks for the old wizard, so that
   it can be used if our window is drawn badly, and GitHub installs with both.
6. **Every page has its own window title.** The taskbar and screen readers tell it, and the test on GitHub waits for it.

## Options considered
| Option | Good | Problem |
|---|---|---|
| A film that was drawn before | Any quality | Large, one size and one theme, and it cannot follow the progress |
| Setup unpacks the program, which draws the window | Setup stays small | Windows examines every new program before it starts. That took up to 14 s, with nothing to see |
| A 3D library | Real light | Another large dependency with its own window code |
| **Setup draws it, with our own small engine** | At once, one process, no temporary files | Setup is larger |

## Trade-offs
- Setup needs the graphics code of GPUI. The sizes will be in `docs/benchmarks.md` when a package was built.
- The files fly for at least 1.7 s, also if the work takes less. The number shown is never ahead of the work.
- The window cannot be closed during the seconds of the installation, as before.
- Setup is in English only, as before.

## Action items
- [ ] See it once on Windows 10, and on a computer without a graphics card.
