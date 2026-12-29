<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0014: A see-through window, and a Home page that is no folder

**Status:** Accepted, on the owner's request (2026-12-25).

## Context

`Instruction.md` asks for Mica on the sidebar and tab bar, and a solid file list. The owner
compared the result with two pictures of acrylic file managers. There, the whole window blurs
what is behind it, also under the files. Mica shows only a hint of the wallpaper, and in the
dark theme it looks almost solid. The owner also wants to choose the strength, and missed a
"This PC" page.

## Decision

- The window is made of Acrylic by default. Mica and solid colors can be chosen in the settings.
- The strength goes from 0 (solid) to 100 percent. The window always keeps at least 40 percent of
  its own color. At the usual 60 percent, file names keep a contrast of 4.5 to 1 even over pure
  white or pure black. Unit tests in `appearance.rs` check this.
- The file list is see-through too. A switch makes only the list solid, as `Instruction.md` says.
- Dialogs, menus and settings stay solid, so that they can be read over anything.
- The window draws its own title bar with the `TitleBar` of `gpui-component`, because the one of
  Windows would be a solid strip above the glass.
- Everything is solid when transparency is off in Windows, with high contrast, with the battery
  saver, and before Windows 11 22H2.
- Home is a tab with the path `\\home:\This PC`. A server name cannot contain a colon, so this can
  never be a real folder. Commands that need a folder are refused there by a list of the
  commands that are allowed, so a new command is refused until somebody allows it.

## Addition: glass that the program makes itself (2026-12-25)

On the owner's desktop Windows shows a plain gray instead of any blur, also in the menus of
Explorer, although the switch for transparency is on. The reason is not known. So "Wallpaper" was
added as a material: the program reads the copy of the desktop picture that Windows keeps in
`%APPDATA%\Microsoft\Windows\Themes`, blurs it, and draws the part that is behind the window. It
follows the window when it moves. Other windows do not shine through. Acrylic stays the default,
because it shows what is really behind the window.

## Addition: clear glass without blur (2026-12-29)

Acrylic is still plain on the owner's desktop: measured with colored stripes behind the window, every stripe gave the same
dark gray. Transparency in Windows is on, energy saver and high contrast are off, and the reason is still not known. So
"Clear" was added. It is the `Transparent` background of GPUI, which asks for no blur, and the same stripes shine through
with it. Other windows can be seen, sharp and not blurred, so text over busy windows is harder to read than on Acrylic. The
contrast test for the usual strength covers it too, because it does not count on any blur. The conditions that make the
window solid are the same.

## Consequences

- The acrylic effect uses `SetWindowCompositionAttribute`, as GPUI does. Microsoft does not
  document this function. The documented acrylic (`DWMSBT_TRANSIENTWINDOW`) becomes solid as soon as
  the window is not active, and its strength cannot be changed. If a future Windows drops the
  function, the window has to go back to Mica.
- Where Windows does not blur, it shows the color that the program gave it, without any alpha. GPUI
  gives black, so the program calls the function itself, with the color of the theme.
- `DwmEnableBlurBehindWindow` was tried and removed. It puts a gray layer over what shines through,
  which was measured at 80 percent (build 26300).
- With "Transparency effects" off, the settings say why the window is solid, and open the right
  page of the Windows settings.
- The blur of Windows could not be seen on the PC where this was built: there, even an empty test
  window stayed gray. The pictures of this change use a blurred picture behind the window instead.
- Blurring costs a little work for the graphics card. Mica and Solid remain for slow computers.
- Above 60 percent, text over bright pictures can be hard to read. The settings say so.
