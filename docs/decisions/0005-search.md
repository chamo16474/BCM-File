# ADR 0005: Search

**Status:** accepted for now. To be reviewed by the owner.
**Date:** 2026-12-25

## Context

`Instruction.md` names the NTFS master file table (MFT), the USN journal and a Windows service
for the index, and the `nucleo` and `grep` crates for matching. Reading the MFT needs
administrator rights, so it needs the service. Installing a service needs the owner's consent.

## Decision

1. **Index without a service.** The app lists all folders of the local drives itself, with four
   threads at background priority, and keeps names, sizes, dates and attributes packed in memory.
   `ReadDirectoryChangesW` reports later changes. Only what this user may see is ever read, so
   no access check between users is needed.
2. **Saved index.** It is written with the project's file header and loaded at the start. Searching
   works at once while the drives are read again.
3. **Own fuzzy matching.** `nucleo-matcher` has the MPL-2.0 license, which `deny.toml` does not
   allow, and its last release is from 2024. Our scorer covers what file names need.
4. **Own content search** with `regex` and `memchr`. The `grep` crates bring a printer and
   encodings that are not needed. Text is read as UTF-8 or UTF-16.
5. **Never downloads.** Content search skips files that are only online.
6. **Network folders** and folders outside the index are searched directly, on their own threads.

## Consequences

- The first scan takes longer than reading the MFT would. The search window shows its progress.
- While the app is closed no changes are seen. The scan at the next start finds them.
- If the first scan proves too slow, a service can fill the same index later.

## Sources

- [ReadDirectoryChangesW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-readdirectorychangesw)
- [SetThreadPriority, background mode](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-setthreadpriority)
