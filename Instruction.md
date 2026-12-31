# APILAGEFile: build instructions

Author and owner: Buddhimal Chamod Madagedara
Full feature list: see `FEATURES.md`. Read it before starting each phase.

## 1. Goal
Build a Windows file manager that is faster, safer and more capable than File Explorer.
- Primary target: Windows 11 x64. On Windows 10 22H2, use solid colors instead of Mica.
- Priorities, in order: (1) never lose user data, (2) never freeze, (3) speed, (4) features, (5) looks.

## 2. How to work
- Work on ONE phase at a time. Write a short plan first. Stop for my approval at the end of each phase.
- Tick items in `FEATURES.md` only when they work and are tested.
- Record major decisions in `docs/decisions/`.
- Before adding a crate, check its current version, maintenance status and license.
- Do not guess Windows API behavior. Check the official documentation.
- If something cannot be done as written, say so and propose an alternative. Never fake a feature or leave a silent stub.
- Make small commits. Before each commit run: `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`.

## 3. Safety rules for you, the coding agent
- Run file-operation tests ONLY inside newly created temporary folders.
- NEVER delete, move, rename, encrypt or shred anything in my user folders, OneDrive, `C:` system folders, `D:` or `Z:`.
- Test helpers must refuse any path outside the test's temporary root.
- Do not run the app or its tests as administrator. If the shell is elevated, stop and tell me.
- Ask before installing a service or driver, or changing the registry.

## 4. Tech stack
| Area | Choice |
|---|---|
| Language | Rust, stable toolchain |
| UI | GPUI + gpui-component, pinned to exact versions |
| Windows APIs | `windows` (windows-rs) |
| Folder listing | `GetFileInformationByHandleEx`, on background threads |
| Live updates | `ReadDirectoryChangesW`, plus periodic refresh for network folders |
| Threads | Worker pool for disk work, `tokio` for network protocols only |
| Local search | NTFS MFT + USN journal (evaluate `ntfs-reader`) |
| Fuzzy / content search | `nucleo` / ripgrep `grep` crates |
| Copy | `CopyFile2`, with parallel small files |
| Database | SQLite through `rusqlite` |
| Settings | TOML |
| Archives | `zip`, `sevenz-rust2`; evaluate `rarchive` for RAR |
| Encryption | `age` first; evaluate the Cryptomator vault format + WinFsp later |
| Hashing | `blake3`, `sha2` |
| Remote | `opendal`, `russh` |
| Plugins | `wasmtime` |
| Logging / errors | `tracing`, `thiserror` |

License rules:
- Do not use Zed's GPL `ui` crates. Run `cargo-deny` in CI to block incompatible licenses.
- Check the WinFsp license before any commercial release.
- Keep all third-party copyright notices in `THIRD_PARTY_NOTICES.md`. Never put my name on code I do not own.

## 5. Workspace layout
```text
crates/
  apilage-core/        models, command registry, settings, provenance (no UI)
  apilage-fs/          listing, watching, volumes, OneDrive state, network drives
  apilage-ops/         copy, move, delete, undo, journal (no UI)
  apilage-search/      index and query engine
  apilage-indexer/     small Windows service for NTFS indexing
  apilage-shell-host/  separate process for shell menus, previews, thumbnails
  apilage-archive/     archive support
  apilage-vault/       encryption and shredder
  apilage-app/         GPUI interface
xtask/             developer tools
docs/decisions/
```

## 6. Architecture rules
1. No disk, network, icon or shell call on the UI thread. Ever.
2. Read attributes in the same call that lists the folder, never one file at a time.
3. Virtualize every list. Show the first rows before the listing finishes.
4. Make work cancellable. Leaving a folder cancels its pending jobs.
5. Give each network drive its own worker and timeout. A dead server must not affect other tabs.
6. Run third-party shell extensions only in `apilage-shell-host`. If it hangs or crashes, restart it.
7. The main app never needs administrator rights. Use a small helper for single elevated actions.
8. The indexer service must check the caller's identity and return only files that user may see.
9. Define every action once in the command registry. Toolbar, menus, shortcuts and command palette all use it.
10. Support long paths, UNC paths and all valid Windows file names. Never convert paths lossily.

## 7. File operation rules
1. Copy to a temporary name in the destination, then rename when complete.
2. For moves between drives, delete the source only after the copy is confirmed.
3. Keep a crash-safe journal so interrupted work can be resumed or cleaned up.
4. Never overwrite silently. Re-check for conflicts immediately before writing.
5. Never follow symlinks or junctions when deleting or shredding.
6. Use the Recycle Bin by default. Warn clearly when it is unavailable, such as on network drives.
7. Preserve timestamps, attributes and alternate data streams. Report anything that could not be preserved.

## 8. OneDrive and network rules
- Find OneDrive accounts automatically. Use the existing sync folder, not the online API.
- Check recall/offline attributes before reading. NEVER download online-only files for thumbnails, search, hashing, previews or duplicate detection. Download only when the user opens or copies the file.
- Show sync status. Support "Always keep on this device" and "Free up space".
- Show offline mapped drives with a Reconnect button. Store credentials only in Windows Credential Manager.

## 9. Security rules
- Never invent cryptography. Use the password-hashing method built into the chosen format.
- Verify encrypted output before removing originals. Offer a recovery key and warn about lost passwords.
- Keep vault contents out of the index, thumbnail cache, recent files and logs.
- Label shredding on SSD, USB flash, network and cloud storage as "best effort".
- Prevent archive extraction from writing outside the destination folder.
- Imported toolbars, themes and scripts must never run anything without confirmation.
- No telemetry unless the user opts in.

## 10. Design
- Native Windows 11 look with the user's accent color, and light, dark and system themes.
- Mica on the sidebar and tab bar, Acrylic on menus and command palette, SOLID file list and preview.
- Corner radius: 8 px window, 6 px rows and buttons, 4 px small items.
- Animations 100-150 ms. Never animate opening a folder. Respect reduced motion.
- Use solid colors when transparency is off, high contrast is on or battery saver is active.
- Command palette is the signature feature: large, fast, opened by one shortcut.
- Everything must work by keyboard. Add screen reader labels wherever GPUI supports them.

## 11. Author signature
Add my authorship to the project openly, as follows.

1. Create `crates/apilage-core/src/provenance.rs`:
```rust
// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

pub const AUTHOR: &str = "Buddhimal Chamod Madagedara";
pub const AUTHOR_INITIALS: &str = "BCM";
/// Author's birthday (YYYYMMDD), used as a project signature number.
pub const AUTHOR_MARK: u32 = 20_001_102;
/// SHA-256 ownership fingerprint. Generated by the author.
pub const FINGERPRINT: &str = "REPLACE_WITH_FINGERPRINT";

#[used]
static SIGNATURE: &str =
    "APILAGEFile | Buddhimal Chamod Madagedara | 20001102";
```
2. Put the copyright line at the top of every source file written for this project.
3. Set `authors` in the workspace `Cargo.toml`.
4. Set CompanyName and LegalCopyright in the Windows version info of every executable. They say "APILAGEFile developer", not my name.
5. Show my name once in the About window and once in the `--about` command, as the developer. Everywhere else in the app and the setup, say "developer". Only the license text has my name there, because MIT needs it. Do not show my birthday.
6. Begin our own index and journal files with the bytes `APLF`, then `AUTHOR_MARK`, then a format version.
7. Create `AUTHORS.md` and a `LICENSE` with the MIT License, which I chose on 2026-12-31.
8. Add `cargo xtask fingerprint`. It asks for a secret phrase with hidden input and prints the SHA-256 of `name|2000-11-02|phrase`. Never save, log or commit the phrase. I will run this command myself.
9. Add `cargo xtask verify-signature`, run in CI. It fails if any signature is missing, or if a release build still contains the placeholder fingerprint.

Never use my name or birthday as a password, encryption key or random seed.

## 12. Performance targets
Measure in release mode and keep results in `docs/benchmarks.md`.
| Test | Target |
|---|---|
| App start to usable window | under 500 ms |
| First rows of a 100,000-file folder, cached | under 100 ms |
| Full listing of that folder, cached | under 300 ms |
| Scrolling | 60 fps or better |
| Local file name search | results under 50 ms |
| Copying 10,000 small files | close to `robocopy /MT:16` |
| UI response while a network drive is offline | no visible delay |

## 13. Phases
**Phase 0: prove the risky parts.** Create the workspace, CI and signature. Then build small prototypes for: a 100,000-row virtual list, text input with IME, Mica, dragging files to and from Explorer, and the shell menu in a separate process. Check which GPUI distribution is best maintained today and pin it. If GPUI fails on an essential item, stop and compare it with `windows-reactor`.

**Phase 1: browsing.** All P1 features. Done when an offline `Z:` never freezes the app and browsing OneDrive downloads nothing.

**Phase 2: safe file operations.** All P2 features. Done when killing the app at any point during a move never loses a file. Test: disk full, drive unplugged, network lost, locked files, no permission, long paths, Unicode names, folder copied into itself.

**Phase 3: search, preview, customization.** All P3 features. Done when the search targets are met and a crashing preview handler cannot crash the app.

**Phase 4: power tools and security.** All P4 features. Done when the vault and shredder pass their tests. Mark the vault "beta" until an independent security review.

**Phase 5: expansion.** All P5 features. Agree the order with me first.

## 14. Start here
Read `FEATURES.md`, then give me a plan for Phase 0 only. Do not write code until I approve it.