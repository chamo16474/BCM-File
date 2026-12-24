// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads archives through the library of Windows in the host process.
//!
//! The RAR files come from the tests of libarchive, see THIRD_PARTY_NOTICES.md.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use bcm_archive::{Control, Error, Kind, create, extract, list, test};

fn sample(name: &str) -> PathBuf {
    bcm_archive::host::set_program(env!("CARGO_BIN_EXE_bcm-shell-host").into());
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

#[test]
fn rar_files_are_listed_and_extracted() {
    let none = Control::default();
    let place = tempfile::tempdir().unwrap();
    for name in ["rar_unicode.rar", "rar5_compressed.rar"] {
        let archive = sample(name);
        let items = list(&archive, None, &none).unwrap();
        let files = items.iter().filter(|item| item.kind == Kind::File).count() as u64;
        assert!(files > 0, "{items:?}");
        assert!(
            !items
                .iter()
                .any(|item| item.path.contains(['?', '\u{fffd}'])),
            "{items:?}"
        );
        let tested = test(&archive, None, &none).unwrap();
        assert_eq!(
            (tested.files, tested.problems.len()),
            (files, 0),
            "{tested:?}"
        );
        let done = extract(&archive, None, None, place.path(), &none).unwrap();
        assert_eq!(done.files, files);
    }
}

#[test]
fn protected_rar_files_are_refused_clearly() {
    let place = tempfile::tempdir().unwrap();
    let archive = sample("rar_encryption_data.rar");
    let done = extract(&archive, None, None, place.path(), &Control::default());
    assert!(matches!(done, Err(Error::Refused(_))), "{done:?}");
    assert_eq!(fs::read_dir(place.path()).unwrap().count(), 0);
}

#[test]
fn unicode_names_large_files_and_discs_work() {
    sample("");
    let none = Control::default();
    let place = tempfile::tempdir().unwrap();
    let root = place.path();
    let name = "ශ්‍රී ලංකා 😀.bin";
    let data: Vec<u8> = (0..900_000_u32)
        .map(|n| (n.wrapping_mul(n) >> 7) as u8)
        .collect();
    fs::create_dir(root.join("in")).unwrap();
    fs::write(root.join("in").join(name), &data).unwrap();
    fs::write(root.join("in/zero"), "").unwrap();
    // The library looks at the contents, so any archive will do for the names.
    let made = create(&[root.join("in")], root, "a.7z", None, &none).unwrap();
    let archive = root.join("a.rar");
    fs::rename(made.path, &archive).unwrap();
    fs::create_dir(root.join("out")).unwrap();
    let done = extract(&archive, None, None, &root.join("out"), &none).unwrap();
    assert_eq!((done.files, done.problems.len()), (2, 0));
    assert_eq!(fs::read(root.join("out/in").join(name)).unwrap(), data);
    // One entry, while the others are skipped.
    let only = ["in/zero".to_owned()];
    let done = extract(&archive, None, Some(("in", &only)), root, &none).unwrap();
    assert_eq!((done.files, done.results), (1, vec![root.join("zero")]));

    fs::create_dir(root.join("disc")).unwrap();
    fs::write(root.join("disc/readme.txt"), "disc").unwrap();
    let system = std::env::var("SystemRoot").unwrap();
    let made = Command::new(Path::new(&system).join("System32/tar.exe"))
        .current_dir(root)
        .args(["--format", "iso9660", "-cf", "disc.iso", "disc"])
        .status()
        .unwrap();
    assert!(made.success());
    let done = extract(&root.join("disc.iso"), None, None, &root.join("out"), &none).unwrap();
    assert_eq!(done.results, [root.join("out/disc")]);
    assert_eq!(fs::read(root.join("out/disc/readme.txt")).unwrap(), b"disc");
}

#[test]
fn other_files_and_cancelling_are_handled() {
    sample("");
    let place = tempfile::tempdir().unwrap();
    let junk = place.path().join("junk.rar");
    fs::write(&junk, "this is not an archive").unwrap();
    let result = list(&junk, None, &Control::default());
    assert!(matches!(result, Err(Error::Damaged(_))), "{result:?}");
    let control = Control::default();
    control.cancel();
    let result = list(&sample("rar_unicode.rar"), None, &control);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
}
