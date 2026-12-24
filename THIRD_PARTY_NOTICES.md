# Third-party notices

BCM Files uses open source crates that remain the property of their authors.
`Cargo.lock` lists exact versions. `cargo deny check` enforces the allowed licenses.

No third-party source code has been copied into this repository.

The RAR files in `crates/bcm-shell-host/tests/data` come from the tests of
[libarchive](https://github.com/libarchive/libarchive), copyright (c) 2003-2018 Tim Kientzle and
others, under the BSD 2-Clause license. They are used only by tests and are not shipped.

The full license texts must be generated and shipped with the first installer (Phase 3).
