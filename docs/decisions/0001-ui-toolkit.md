# ADR-0001: UI toolkit

**Status:** Proposed (accepted or rejected at the end of Phase 0)
**Date:** 2026-12-24
**Decider:** Buddhimal Chamod Madagedara

## Context
APILAGEFile needs smooth 100,000-row lists, IME text input, Mica, drag and drop with
Explorer, and screen reader support. GPUI is distributed by more than one project.

## Decision
Pin `gpui =0.3.0`, `gpui_platform =0.3.0` and `gpui-component =1.1.0` from crates.io.

## Options considered
| Option | For | Against |
|---|---|---|
| Zed `gpui` 0.3.0 | Apache-2.0, very active, exact version required by `gpui-component` 1.1.0 | No published stability promise. Windows drag-out is missing from this release |
| `gpui-ce` 0.3 | Active community fork, Apache-2.0 | Latest crates.io release is from October 2026. `gpui-component` does not target it |
| `windows-reactor` 0.101 | Native WinUI 3, from Microsoft | Its README calls it a preview with changing APIs. Needs the Windows App Runtime |

## Consequences
- Drag-out needs our own OLE code. Unreleased GPUI code adds it, but copy only.
- All GPUI code stays inside `apilage-app`, so replacing the toolkit does not touch other crates.
- GPUI and `gpui-component` must be upgraded together.
- If a prototype fails on an essential item, stop and compare with `windows-reactor`.
