# Phase 0 report

**Status:** waiting for the open manual tests and the owner's approval.

The prototypes were removed on 2026-12-28. Their code is in the Git history, last in commit 95d654d.

"Window messages" means input sent straight to the prototype's window by a script, not a
person using a keyboard or mouse.

| Prototype | Tested automatically | Still open |
|---|---|---|
| 100,000-row list | 132 to 136 fps average, see `benchmarks.md` | None |
| Text input and IME | Sinhala and Tamil characters sent as window messages appear correctly | Typing with real keyboards, and an IME that shows a candidate list |
| Mica | On in light and dark; title bar and sidebar follow the app theme. Rules for the solid fallback are unit tested | How it looks to a person |
| Drag out | Explorer's drop handler copies and moves the files | With the mouse |
| Drag in | None. GPUI provides it | With the mouse |
| Shell menu process | Real menu shown (22 entries, about 0.4 s for the first one). Recovers from a crash and a hang. Closes when the app is killed | Running a command such as Properties |

## Findings
1. GPUI 0.3.0 has no drag-out on Windows. Our own code provides it.
2. GPUI always reports "copy" for files dropped into the window. Moving files in needs our own
   drop target in Phase 2.
3. GPUI matches Mica to the Windows theme only. An app theme needs one extra call.
4. The component library paints an opaque background that hides Mica. We override it.
5. Conditions for Mica are read at start and when it is toggled. Reacting to live changes is
   Phase 1 work.
6. **Known bug:** the "Send to" submenu is listed without its entries. Fix it with the real shell
   menu in Phase 2.
7. If the prototype is killed, its small sample folder stays in the temporary folder.
