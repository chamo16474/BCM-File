# Third-party notices

APILAGEFile uses open source crates that remain the property of their authors.
`Cargo.lock` lists exact versions. `cargo deny check` enforces the allowed licenses.

No third-party source code has been copied into this repository.

The RAR files in `crates/apilage-shell-host/tests/data` come from the tests of
[libarchive](https://github.com/libarchive/libarchive), copyright (c) 2003-2018 Tim Kientzle and
others, under the BSD 2-Clause license. They are used only by tests and are not shipped.
Those with a password (`rar4_*` and `rar5_*password*`) come from the tests of
[rars](https://github.com/bitplane/rars) 0.13.6, under the Apache License 2.0. Its author made them
with RAR for that project.

`cargo xtask package` collects the license texts of all shipped crates into
`Third-party licenses.txt`, which is part of the portable version and the setup program.
