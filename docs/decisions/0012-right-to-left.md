<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0012: The layout can be mirrored by a setting

**Status:** Accepted (made during unattended work, for review by the owner)

## Context
GPUI has no direction for its layout. Neither Sinhala nor Tamil is read from right to left, so no
language of the app needs it today.

## Decision
- The setting "Read from right to left" mirrors the app at once. It is off by default.
- One module, `direction.rs`, has the words for it: `row`, `pad_start`, `at_end`, and so on. Code of
  the window uses these instead of left and right.
- The left and right arrow keys change places, so they follow what the eyes see.

## Consequences
- The path, the tabs and the toolbar keep their order inside their strips, because the scrolling of
  GPUI starts at the left.
- Controls of gpui-component, such as text fields, are not mirrored inside.
- Nobody who reads Arabic or Hebrew has tried it. Those languages have no translation yet.
