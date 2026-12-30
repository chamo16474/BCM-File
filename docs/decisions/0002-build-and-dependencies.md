# ADR-0002: Build and dependency policy

**Status:** Accepted
**Date:** 2026-12-24
**Decider:** Buddhimal Chamod Madagedara

## Decision
- Pin the Rust toolchain in `rust-toolchain.toml` and commit `Cargo.lock`.
- Link the C runtime statically, so executables run in a clean Windows Sandbox.
- Allow only the permissive licenses in `deny.toml`. Copyleft licenses need the owner's approval.
- Pin GitHub Actions by commit, because tags can be moved.
- Avoid releases that are only a few days old for security-sensitive crates.
  `rpassword` stays on 7.x for this reason: 8.0.0 was published on 2026-12-24.

## Debt to prevent
Priority = (impact + risk) x (6 - effort), each scored 1 to 5.

| Risk | Impact | Risk | Effort | Priority | Prevention |
|---|---|---|---|---|---|
| Prototype code becomes product code | 4 | 4 | 1 | 40 | Kept apart in `prototypes/`, and removed on 2026-12-28 (last in commit 95d654d) |
| Unsafe Windows calls spread | 4 | 5 | 2 | 36 | Small wrappers; `undocumented_unsafe_blocks` is denied |
| GPUI breaking changes | 5 | 4 | 2 | 36 | Exact pins; GPUI only in `apilage-app` |
| Duplicate `windows` crate versions | 2 | 2 | 2 | 16 | Use the version GPUI uses unless a newer API is needed |
