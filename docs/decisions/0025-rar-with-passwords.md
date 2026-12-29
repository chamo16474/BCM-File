<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0025: RAR files with a password

**Status:** Accepted
**Date:** 2026-12-29
**Deciders:** Buddhimal Chamod Madagedara (asked for the feature), coding agent (choice of the component)

## Context
- ADR 0006 reads RAR through `archiveint.dll`, the libarchive of Windows. It cannot decrypt RAR: neither the
  contents, nor lists of names that are encrypted too. The owner wants both, with the same question for the password that
  ZIP and 7z have.
- We may not write our own cryptography, and archives come from strangers.

## Decision
1. **`rars` 0.13.6 decrypts, but only when it has to.** RAR files without a password still go through libarchive. The
   crate is used only when a password was typed and the file really is a RAR file.
2. **It runs in the shell host**, like libarchive, and sends entries through the same pipe. It writes no files. A crash
   or endless work ends the host, not the app. Names, sizes and free space are checked by the app, as before.
3. **The password goes through the pipe**, never on a command line, into a log or onto the disk. The app keeps it in
   memory until it closes, as for ZIP and 7z.
4. **Wrong passwords.** RAR 5 stores a check value, so a wrong password is known for sure. RAR 4 has none, so the message
   is "The password is wrong, or the archive is damaged". Both ask again. Everything is extracted into a hidden folder
   first, which is removed, so nothing half finished stays.
5. **Limits.** A dictionary may use up to 1 GB of memory. RAR files that are split into volumes and have a password are
   refused with a clear text.

## Options considered
| Component | License | Why, or why not |
|---|---|---|
| **`rars` 0.13.6** | Apache-2.0 | RAR 1.5 to 7, contents and names, limits, own errors for passwords. 307,000 downloads, active. First version in April 2026, mostly written with AI. |
| `unrar`, `unrar-ng` | UnRAR license | The code of the RAR authors in C++. The license is not permissive: it forbids use for making a RAR packer. |
| `unrar-rs` 0.16 | non-standard | License not allowed by `deny.toml`, 396 `unsafe` blocks, needs a newer Rust. |
| `rar-rs` 0.25 | BSD-2 | Contains parts of `rars`, much less used. |
| `rar-reader` 0.1 | BSD-2 | From libarchive, so also without decryption. |
| `rarchive` 0.1 | | Already refused in ADR 0006. |

## Trade-offs
- `rars` is young. That is why it never sees files that libarchive can read, and why it has no access to the app.
- Two readers for one format can disagree about a name. A test compares both on the same file.

## Consequences
- RAR 4 uses old cryptography (AES-128 with a weak derivation of the key). We only read it.
- More crates are built into `bcm-shell-host.exe`. All of them have licenses that `deny.toml` allows.

## Action items
- Look at `rars` again before a release: open security reports, and whether it is still maintained.
- Volumes with a password, if somebody needs them.

## Sources
- [rars](https://crates.io/crates/rars), also the source of the test files, see `THIRD_PARTY_NOTICES.md`
- [libarchive: supported formats](https://github.com/libarchive/libarchive/wiki/LibarchiveFormats)
