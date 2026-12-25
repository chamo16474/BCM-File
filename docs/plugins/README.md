<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# Plugins for BCM Files

A plugin suggests new names for the selected files, or writes a report about them. It is a WebAssembly file (`.wasm`), so it can
be written in Rust, C, Zig, AssemblyScript and many other languages.

## Use one
1. Run "Rename with a plugin..." from the command palette. The first time, it tells you the folder
   for plugins and creates it.
2. Put the `.wasm` file into that folder. Try `spaces.wasm` from here: it writes a space for
   every `_`.
3. Select files and run the command again. You see all new names before anything is renamed, and
   Undo takes them back.

For a report, use "Report from a plugin...". Try `count.wasm`: it counts the lines of the selected
files. You can copy the report, or save it as a new file.

## What a plugin can do
It gets a text and returns a text. It has no access to files, the network, the clock or other
programs. It is stopped after about a second of work, and can use at most 64 MB of memory. A file
that asks for any function from outside is refused.

## Write one
The module exports:

| Name | Type | Meaning |
|---|---|---|
| `memory` | memory | |
| `allocate` | `(length: i32) -> i32` | Returns a place for the input. Called once. |
| `rename` | `(start: i32, length: i32) -> i64` | Gets the input. Returns `start << 32 \| length` of the answer. |
| `report` | like `rename` | Returns any text. |
| `reads_content` | function | Only for `report`: it wants the contents, too. It is never called. |

A plugin has `rename`, `report` or both.

The input is UTF-8 with one line for each item, and a tab between the parts:

```text
holiday_1.jpg	file	204800	2026-12-25 07:30
old things	folder	0	2026-01-02 10:00
```

The answer is UTF-8 with one line for each item, in the same order: the whole new name. The old
name means "do not rename". An answer that begins with a tab is shown to the user as a message.

For `report`, every line has one more part: the number of bytes of content that this item has below.
Then comes an empty line, and then the contents of all files, one directly after the other. Without
`reads_content` there are none. All selected files together can have 16 MB. Files that are only
online are not downloaded for a plugin.

`spaces.wat` and `count.wat` are complete samples. This builds it:
`cargo run -p bcm-plugin --example build -- docs/plugins/spaces.wat docs/plugins/spaces.wasm`
