# ADR-0007: Encryption and shredding

**Status:** Accepted, beta until an independent review
**Date:** 2026-12-25

## Context

P4 asks for a folder lock with real encryption, a recovery key and a shredder that is honest about
SSDs. The rules: never invent cryptography, verify before removing originals, keep contents out of
the index, thumbnails, recent files and logs.

## Decision

1. **`age`** (crate 0.13, MIT or Apache-2.0) does all encryption. It has a public specification and
   several independent implementations. We only choose what goes in.
2. **One locked file per item**, `Name.apilagelock`:

   | Part | Content |
   |---|---|
   | 12 bytes | `APLF`, author mark, format version 1 |
   | 4 bytes | length of the next part, little-endian |
   | `age` file 1 | the secret key, encrypted with the password (scrypt, 2^18, 256 MB per guess) |
   | `age` file 2 | the packed items, encrypted for that key |

   Each locked file has its own random key of the post-quantum kind (`AGE-SECRET-KEY-PQ-1...`).
3. **The recovery key is that secret key.** Any `age` program that knows this kind of key opens the
   second part without APILAGEFile. It is shown once and stored nowhere. A new password keeps it valid.
4. **Own packing format** (described in `apilage-vault/src/pack.rs`) instead of ZIP or TAR, because the
   originals are removed afterwards: exact names, times, attributes and extra data streams must
   survive. Permissions are not stored. Links and online-only files are refused before anything is written.
5. **Order of locking:** write to a temporary name, open it again with the password and with the
   recovery key, compare a BLAKE3 fingerprint of all contents, rename. Then the recovery key is shown.
   Originals are deleted only after the user says that the key is kept, and only those that did not change.
6. **Unlocking** goes into a temporary folder first. Paths are accepted only if they are plain names
   below a folder that came before. Damage anywhere stops it, and nothing is left behind.
7. **Shredding** overwrites once with random data, cuts the file to zero, renames it and deletes it.
   Content with other names (hard links) is not overwritten, links are never followed, and drives, the user
   folder and folders of Windows are refused. The drive is asked whether it is an SSD, and SSD, USB, network,
   unknown and OneDrive locations are called "best effort" in the question.
8. **No opening in place.** A locked folder must be unlocked to be used. A virtual drive needs
   WinFsp, which is a driver, and drivers are installed only with the owner's agreement.

## Consequences

- Contents exist unlocked on the drive before locking and after unlocking. On an SSD, traces can stay.
- The password is in the memory of the app while a dialog is open. It is not written anywhere.
- Copied recovery keys are kept out of the clipboard history and the cloud clipboard.
- `age` protects against reading and changing, but does not prove who made a file.

## Sources

- [age specification](https://age-encryption.org/v1)
- [Clipboard formats that keep secrets out of the history](https://learn.microsoft.com/en-us/windows/win32/dataxchg/clipboard-formats#cloud-clipboard-and-clipboard-history-formats)
- [DEVICE_SEEK_PENALTY_DESCRIPTOR](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ns-winioctl-device_seek_penalty_descriptor)
