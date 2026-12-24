# ADR 0004: Safe file operations

**Status:** Accepted for the first step of Phase 2
**Date:** 2026-12-25
**Deciders:** Buddhimal Chamod Madagedara (asked for development without approval stops)

## Context

Rule 1 of the project is never to lose user data. The app may be killed, the disk may fill up,
and a drive may disappear at any moment of a copy or move.

## Decision

The crate `bcm-ops` does all copying, moving, renaming and deleting. It has no interface code.

1. **Copy:** `CopyFile2` writes to a new name in the destination folder, `.bcm-<id>-<n>.part`.
   The file is flushed, its size is checked, and the source must not have changed meanwhile.
   Only then is it renamed. The rename refuses to replace anything. Comparing the content with
   a checksum is a separate, optional feature.
2. **Move on one drive:** one rename by Windows, without `MOVEFILE_COPY_ALLOWED`. Windows
   would otherwise turn it into a copy and delete that this crate does not control.
3. **Move between drives:** copy as above. The source is deleted only after the rename, and
   only if its size, time and file ID are still those from before the copy.
4. **Conflicts:** the caller decides between skip, keep both and replace. "Replace" first moves
   the old file to a backup name in the same folder, and puts it back if anything fails.
5. **Links:** never followed. A link is deleted as a link. Copying a link is reported as not
   done, until it can be copied faithfully.
6. **Journal:** one file per operation, opened with the `BCMF` header. Before the
   first temporary file in a folder, the folder is written and flushed. All temporary names
   contain the ID of the journal, so recovery finds them there. Each backup name is written and
   flushed before the rename. After a crash, recovery deletes unfinished temporary files and
   puts back backups that have no replacement. Finished files are never touched.
7. **Deleting** uses a handle, so the item that was checked is the item that is deleted.
   Permanent deletion needs an explicit choice. The Recycle Bin follows through the shell host,
   because it can load third-party extensions.

## Options considered

| Option | For | Against |
|---|---|---|
| Own engine on `CopyFile2` (chosen) | Full control of order, journal and conflicts | More code to test |
| `IFileOperation` for everything | Same behavior as Explorer | No journal, loads extensions, cannot prove the order of steps |
| `MoveFileExW` with `COPY_ALLOWED` | Little code | Can report success while leaving the source; cannot move folders between drives |

## Consequences

- A crash can leave a duplicate or a temporary file, but never a missing file. The tests end the
  process at each of the 27 steps of a move, recover, and check every file. They do not simulate
  a power failure, and they imitate the move between drives on a single drive.
- Flushing every file costs speed for many small files. This will be measured against
  `robocopy /MT:16` before parallel copying is added.
- `CopyFile2` does not copy security settings, and its documentation does not mention
  timestamps, so creation and change times are set again after the copy.

## Sources

- [CopyFile2](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-copyfile2)
- [MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)
- [FlushFileBuffers](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers)
