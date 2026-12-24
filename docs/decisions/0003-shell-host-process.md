# ADR-0003: Shell extensions run in a separate process

**Status:** Proposed (reviewed at the end of Phase 0)
**Date:** 2026-12-24
**Decider:** Buddhimal Chamod Madagedara

## Context
Explorer's menu loads third-party code into the process that opens it. That code can hang or
crash, and neither may affect the main app.

## Decision
- A separate host process owns all shell extensions. The app talks to it over pipes.
- Every request has a deadline. After a timeout or crash the app kills the host, and the next
  request starts a new one.
- File names travel as UTF-16 hex, so no valid Windows name is changed.
- A Windows job object ends the host when the app ends, even if the host is hung.
- The job uses `JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK`. Without it, programs opened from the
  menu would be ended with the host, and unsaved work in them would be lost.

## Known limits, to solve in Phase 2
- The menu is drawn by us from text. Icons and owner-drawn entries are not shown yet.
- The menu is built again before a command runs, so command numbers could differ if an
  extension changes its menu in between. The product must keep the first menu open instead.
- Fault injection (`hang`, `crash`) exists only in the prototype and must not ship.
