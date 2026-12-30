# ADR-0006: Archives

**Status:** Accepted
**Date:** 2026-12-25

## Context

P4 asks for ZIP, 7z, RAR, TAR and ISO: browsing like folders, extracting, testing, passwords, and
creating and editing ZIP and 7z. Archives come from strangers, so names in them can be hostile.

## Decision

1. **ZIP, 7z and TAR in Rust**, with `zip`, `sevenz-rust2`, `tar` and `flate2`. They run in the app
   on background threads. Optional compressions whose licenses `deny.toml` does not allow are off.
2. **RAR, ISO, CAB and others through Windows.** `archiveint.dll` is the libarchive that Explorer
   uses. It is written in C, so it runs only in `apilage-shell-host`, which sends entries through a
   pipe and never writes files. `tar.exe`, which is also part of Windows, was tried first. It
   crashes on names outside the system code page, such as Sinhala ones.
   `rarchive` (18,000 downloads, version 0.1) was too young to trust with hostile files.
3. **One way for all names.** Every name passes `names::clean`: `..` is refused, drives and
   absolute paths become normal folders, and characters that Windows does not allow become `_`.
   Links are never extracted.
4. **Extract aside, then rename.** Everything goes into a `.apilage-*.part` folder in the destination
   first. Results always take a free name, so nothing is mixed or replaced, and stopping leaves
   nothing behind.
5. **Bombs.** An entry may not be larger than the archive says, and 64 MB always stay free.
6. **New archives are read back** completely before they get their name. A changed archive replaces
   the old one only after that, and only if no other program changed it.
7. **The internet mark** (`Zone.Identifier`) of an archive is passed on to what comes out of it.
8. **Passwords** stay in memory until the app closes. ZIP uses AES-256, 7z also hides the names.

## Consequences

- Browsing a large solid RAR or an ISO is as fast as Windows can skip through it.
- Microsoft does not document `archiveint.dll`. If it is missing or different, these formats show
  an error and the others still work.
- libarchive cannot open RAR files with a password. ADR 0025 adds another reader for them.
- The authors of `zip` say its encryption had no independent review. For secrets, the folder
  lock is the right tool, not a ZIP password.
- ZIP names in an old code page can look wrong, because the file does not say which one it is.

## Sources

- [libarchive manual pages](https://github.com/libarchive/libarchive/wiki/ManualPages)
- [LoadLibraryExW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw)
- [ReplaceFileW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew)
