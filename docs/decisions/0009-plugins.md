<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0009: Plugins are WebAssembly files that only suggest names

**Status:** Accepted (made during unattended work, for review by the owner)

## Context
The plan named `wasmtime` for plugins. It compiles to machine code, which is fast, but it is a
large dependency. A plugin that handles some thousand names does not need that speed.

## Decision
- `wasmi` 2.0.6, an interpreter (MIT or Apache-2.0, maintained, few dependencies), in the crate
  `bcm-plugin`.
- A plugin has one or both of two abilities: new names, and a report.
- For new names, a plugin gets the names, sizes and dates of the selected items, and suggests new
  names. The app shows them, checks them like any other rename, and renames only after the user
  agrees. Undo works.
- For a report, a plugin gets the same list, returns text, and can ask for the contents of the selected
  files (16 MB together). The app shows the text and can save it as a new file. Files that are only
  online are never read for this.
- Plugins get no function from outside. Work is limited to one billion steps and memory to 64 MB.
- The feature `portable-dispatch` is on. The faster way of `wasmi` relies on an optimization of the
  compiler to save the stack. A sandbox must not depend on that.

## Consequences
- Plugins cannot add menus or file systems, and cannot change files. Each of these needs its own decision about
  what a plugin may see.
- Scripts of the user run through their own toolbar buttons, with a question the first time.
  They are normal programs and are not in a sandbox.
