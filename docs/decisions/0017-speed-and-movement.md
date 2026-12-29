<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0017: Speed of the window, and short movements

**Status:** Accepted (2026-12-29). Changes the rule on animations in section 10 of `Instruction.md`, see below.

## Context
- The owner found the window not smooth enough, and asked for fluid animations for navigation and icons.
- The time from a click to the finished picture was measured before anything was changed. The code that handles the click
  takes about 1 ms. Most of the rest was waiting: background work was finished, but the window looked for it only every
  8 to 100 ms, and timers of Windows are often late by up to 16 ms. Every step into a folder also drew an empty list first.
- The command palette drew all of its commands in every frame, also those outside its box.

## Decision: speed
- Background work wakes the window (`signal.rs`), where a person waits for it: folders, columns, branches of the sidebar,
  thumbnails, previews and the search in the index. A slow timer stays as a safety net. Progress of copies and downloads,
  and the check for changes in a folder, still use timers, because nobody waits for a single step of them.
- The last 30 folders, at most 200,000 entries, are kept in memory (`browser/visited.rs`). Such a folder is shown at once
  and is always read again behind it. Nothing is written to the disk. Archives, the flat view and filtered lists are not
  kept. File operations do not use this list to decide anything: they look at the disk again, as before.
- The size of a selected folder is added up for the preview only after the selection stayed for half a second.
- The command palette draws only the rows that can be seen.
- An item is scrolled into view while the list is drawn, because only then it is known how many items stand side by side.
- A drive that was too busy for a question is asked again after 5 seconds. Before, the list stayed old until the next
  refresh.

## Decision: movement
- The rule was: "Animations 100-150 ms. Never animate opening a folder. Respect reduced motion." The first and the last
  part stay. **Opening a folder may now have a short entrance**, with these limits:
  - The rows are there and can be clicked from the first frame. Nothing waits for a movement.
  - The next key or navigation ends it.
  - It does not come again for a refresh, for a change in the folder, or while more rows arrive.
- All durations are in `motion.rs`: 100 ms for buttons, tabs and arrows, 140 ms for folders, dialogs, menus and pictures.
  They are fast at first and then slower, without bouncing. Nothing moves without end.
- A folder comes 8 pixels from the side of its direction, or 4 pixels from above for the parent folder. Another tab only
  fades in. Dialogs and menus come 6 pixels. A thumbnail fades in over its icon once, not again while scrolling back.
- While nothing moves, no frame is drawn. A test checks this.
- There is one switch, `App::set_reduce_motion`, which the interface library also follows. Movements are off when
  "Animation effects" is off in Windows (`SPI_GETCLIENTAREAANIMATION` [1]), and in battery saver. The value is read away
  from the UI thread.

## Not done: a sidebar that is kept between frames
GPUI can keep the picture of a part of the window. Without the sidebar, a frame took about a fifth less time in a debug
build. But a kept part loses its entries for screen readers, and can show something old. That is too much for this gain.

## Consequences
- A known folder can show something for a moment that is not there any more. An action on it fails with a message, as it
  does when another program is faster.
- The lists in memory need some space, which is given back when the program ends.
- A movement costs a few frames that were not drawn before. They come after the first complete picture.
- The measurements were made with debug builds. `docs/benchmarks.md` gets numbers only from release builds.

## Sources
1. <https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-systemparametersinfow>
