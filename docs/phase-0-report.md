# Phase 0 report

**Status:** waiting for the manual tests below.

| Prototype | Automated result | Manual test |
|---|---|---|
| 100,000-row list | Pass: 132 to 136 fps average, see `benchmarks.md` | Not needed |
| Text input and IME | Sinhala and Tamil text is drawn correctly | **Open:** typing with Sinhala and Tamil keyboards |
| Mica | Enabled in light mode. Solid colors on old builds, with transparency off, in high contrast and in battery saver | **Open:** look in light and dark |
| Drag out | Pass: Explorer's drop handler copies and moves the files | **Open:** with the mouse |
| Drag in | Provided by GPUI | **Open:** with the mouse |
| Shell menu process | Pass: real menu read, recovery after a crash and a hang | **Open:** run Properties |

## Findings
1. GPUI 0.3.0 has no drag-out on Windows. Our own code provides it.
2. GPUI always reports "copy" for files dropped into the window. Moving files in needs our own
   drop target in Phase 2.
3. GPUI matches Mica to the Windows theme only. An app theme needs one extra call.
4. The component library paints an opaque background that hides Mica. We override it.
5. Conditions for Mica are read at start and when it is toggled. Reacting to live changes is
   Phase 1 work.
