<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# BCM Files

A file manager for Windows 11, written in Rust. Its goals, in this order: never lose a file,
never freeze, be fast.

**Status: 0.1.0, not released.** The vault (encryption) is a beta until somebody independent has
reviewed it.

## Try it
- **Portable:** unpack `BCM-Files-0.1.0-portable.zip` and start `bcm-files.exe`. Settings stay in
  the folder beside the program.
- **Setup:** `BCM-Files-0.1.0-setup.exe` leads through the installation with a few pages: license, folder,
  shortcuts, and start. It installs for the current user, without administrator rights, and needs no
  other downloads. For 64-bit Windows 11, or Windows 10 22H2. `/silent` installs without questions.

- **ARM64:** the files with `-arm64` in their names are for computers with an ARM processor. The others run there
  too, but slower. Entries of other programs in the menu of Windows need extensions for ARM64 there. This version has
  not been tried on such a computer yet.

Both are made by `cargo xtask package`, and are attached to every successful run of the CI. The
programs are not signed yet, so Windows shows a warning.

## Good to know
| Key | |
|---|---|
| `Ctrl+Shift+P` | Command palette: every function of the program, by name |
| `Ctrl+P` | Search files on all drives |
| `Space` | Quick preview |
| `Ctrl+Z` | Undo, also for moves, renames and the Recycle Bin |

- Up to four panes, tabs, five views, tags and stars, and workspaces that remember all of it.
- Archives open like folders. Servers do, too: SFTP, FTP, FTPS, WebDAV and S3, through "Connect to a server..."
  or an address such as `sftp://user@server/folder`. Phones appear in the sidebar.
  Copy and paste work with all of them.
- `\\server` in the path field lists the folders that a computer in the network shares.
- Right-click a shared folder, and "Map a network drive..." makes it a drive with a letter on Home.
- `Ctrl+N` opens another window. Operations of all windows wait for each other where they must.
- Lock files and folders with a password, look inside without unpacking, and shred for good.
- Plugins in a sandbox suggest names or write reports.
- Tools: batch rename, checksums, duplicates, disk space, comparing files and folders, pictures.
- English, Sinhala and Tamil.
- Nothing is sent anywhere. The check for updates is off until you switch it on.

## Build
Needs the Rust version in `rust-toolchain.toml` and the Visual Studio Build Tools for C++.
For ARM64 on another computer: `rustup target add aarch64-pc-windows-msvc`, the C++ build tools for ARM64, and then
`cargo xtask package --arm64`.

```text
cargo run --release --bin bcm-files     start it
cargo test --workspace                  all tests that touch only temporary folders
cargo xtask package                     portable version and setup in target/package
cargo xtask fingerprint                 the owner's signature, needed once before a release
cargo xtask update-key              the key for signed updates, needed once before a release
```

Tests that need the Recycle Bin, the registry, a network share or a server are marked `#[ignore]`
and run only on the build server.

## Read more
- [FEATURES.md](FEATURES.md): what works. Only tested features are ticked.
- [progress.md](progress.md): what was done, and what is open.
- [docs/decisions](docs/decisions): why it is built this way.
- [docs/benchmarks.md](docs/benchmarks.md): measured speed.
- [docs/plugins](docs/plugins/README.md): how to write a plugin.

(c) 2026 Buddhimal Chamod Madagedara. All rights reserved. See [LICENSE](LICENSE) and
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
