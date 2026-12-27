<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0015: Own icons, icons of programs, and sizes that the user chooses

**Status:** Accepted, on the owner's request (2026-12-27).

## Icons
- The pictures of files, folders, drives and places are drawn in `crates/bcm-app/src/symbols.rs`, as SVG text.
  The owner pointed to the Fluency style of Icons8 as inspiration. Nothing was copied from it: the site refuses automated
  access, so its license could not be read, and icons of others need permission or a notice. No logo of another company
  is drawn.
- GPUI draws them on a background thread and keeps every size. So there are only some sizes, and only names from a
  fixed table. An unknown ending gets an empty page.
- Pages show the ending in letters from 40 pixels on, and a sign below that, because letters would not be readable.

## Icons of programs
- A list shows the icon of the program that opens a file. A thumbnail has it in its corner. Both can be switched off.
- `AssocQueryStringW` names the program: `ASSOCSTR_APPID` for apps from the Store, else `ASSOCSTR_EXECUTABLE`. With
  `ASSOCF_INIT_IGNOREUNKNOWN` it fails for unknown types, instead of naming the dialog "How do you want to open this?".
- Parts of Windows that only host something else, such as `rundll32.exe`, count as no program.
- This happens in the shell host, once for each type and size, and reads no file of that type. "Refresh" asks again.
- Until the answer comes, and without one, the drawn page is shown.

## Sizes
- `Measure` in `bcm-core` names every size with its limits. Values from a file are brought into these limits.
- The old setting `density` is read once and becomes the spacing of rows.
- Thumbnails are made with 192, 320 or 512 pixels. They are now limited by memory, not only by their number.
