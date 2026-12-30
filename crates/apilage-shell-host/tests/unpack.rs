// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Reads archives through the library of Windows in the host process.
//!
//! The RAR files come from the tests of libarchive and of rars, see THIRD_PARTY_NOTICES.md.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use apilage_archive::{Control, Error, Kind, create, extract, list, test};

fn sample(name: &str) -> PathBuf {
    apilage_archive::host::set_program(env!("CARGO_BIN_EXE_apilage-shell-host").into());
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

/// RAR files with the right password, and whether their names are protected too.
const PROTECTED: [(&str, &str, bool); 6] = [
    ("rar5_password.rar", "password", false),
    ("rar5_names_password.rar", "password", true),
    ("rar4_password.rar", "password", false),
    ("rar4_header_encrypted.rar", "password", true),
    ("rar4_encrypted_files_and_dirs.rar", "test", false),
    ("rar4_mixed_visible_names_password.rar", "known-pass", false),
];

#[test]
fn protected_rar_files_open_with_their_password_only() {
    let none = Control::default();
    for (name, password, hides_names) in PROTECTED {
        let place = tempfile::tempdir().unwrap();
        let archive = sample(name);
        let empty = || fs::read_dir(place.path()).unwrap().count() == 0;

        // The names can be seen without a password, unless they are protected too.
        let listed = list(&archive, None, &none);
        match hides_names {
            true => assert!(matches!(listed, Err(Error::PasswordNeeded)), "{listed:?}"),
            false => assert!(!listed.unwrap().is_empty(), "{name}"),
        }
        let done = extract(&archive, None, None, place.path(), &none);
        assert!(
            matches!(done, Err(Error::PasswordNeeded)),
            "{name}: {done:?}"
        );
        assert!(empty(), "{name}");
        for wrong in ["wrong", "Password", "ඉරිදා"] {
            let done = extract(&archive, Some(wrong), None, place.path(), &none);
            let right = match name.starts_with("rar5") {
                true => matches!(done, Err(Error::WrongPassword)),
                false => matches!(done, Err(Error::WrongOrDamaged)),
            };
            assert!(right, "{name} with {wrong}: {done:?}");
            assert!(empty(), "{name}: something is left behind");
            let tested = test(&archive, Some(wrong), &none);
            assert!(
                tested.as_ref().is_err_and(Error::is_about_password),
                "{name}: {tested:?}"
            );
        }

        let items = list(&archive, Some(password), &none).unwrap();
        let files = items.iter().filter(|item| item.kind == Kind::File).count() as u64;
        assert!(files > 0, "{name}: {items:?}");
        let tested = test(&archive, Some(password), &none).unwrap();
        assert_eq!((tested.files, &tested.problems[..]), (files, &[][..]));
        let done = extract(&archive, Some(password), None, place.path(), &none).unwrap();
        assert_eq!((done.files, &done.problems[..]), (files, &[][..]), "{name}");
        assert_eq!(done.bytes, tested.bytes);
    }
}

#[test]
fn protected_rar_files_have_the_right_contents_and_names() {
    let none = Control::default();
    let place = tempfile::tempdir().unwrap();
    for (name, file, text) in [
        (
            "rar5_password.rar",
            "hello.txt",
            "Hello, RAR 5.0 fixture world.\n",
        ),
        ("rar4_password.rar", "file1.txt", "file1\n"),
        ("rar4_header_encrypted.rar", "file1.txt", "file1\n"),
    ] {
        let archive = sample(name);
        let to = place.path().join(name);
        fs::create_dir(&to).unwrap();
        extract(&archive, Some("password"), None, &to, &none).unwrap();
        assert_eq!(fs::read_to_string(to.join(file)).unwrap(), text, "{name}");
    }
    // One entry out of many, and folders without contents.
    let many = sample("rar4_encrypted_files_and_dirs.rar");
    let only = ["тест.txt".to_owned()];
    let done = extract(&many, Some("test"), Some(("", &only)), place.path(), &none).unwrap();
    assert_eq!(done.results, [place.path().join("тест.txt")]);
    let names: Vec<String> = list(&many, Some("test"), &none)
        .unwrap()
        .into_iter()
        .map(|item| item.path)
        .collect();
    assert!(names.contains(&"Empty".to_owned()), "{names:?}");
    assert!(names.contains(&"exe/test.exe".to_owned()), "{names:?}");
    // Another one, made by another version of RAR.
    let done = extract(
        &sample("rar_encryption_data.rar"),
        None,
        None,
        place.path(),
        &none,
    );
    assert!(matches!(done, Err(Error::PasswordNeeded)), "{done:?}");
    // The two readers agree about everything that can be seen without a password.
    assert_eq!(
        list(&many, Some("test"), &none).unwrap(),
        list(&many, None, &none).unwrap()
    );
}

#[test]
fn a_damaged_protected_rar_file_leaves_nothing_behind() {
    let place = tempfile::tempdir().unwrap();
    let mut data = fs::read(sample("rar4_encrypted_files_and_dirs.rar")).unwrap();
    data.truncate(data.len() / 2);
    let archive = place.path().join("half.rar");
    fs::write(&archive, data).unwrap();
    let to = place.path().join("out");
    fs::create_dir(&to).unwrap();
    let done = extract(&archive, Some("test"), None, &to, &Control::default());
    if let Ok(done) = &done {
        assert!(!done.problems.is_empty(), "{done:?}");
    }
    let hidden = fs::read_dir(&to).unwrap().flatten();
    assert_eq!(
        hidden
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            .count(),
        0
    );
}

#[test]
fn a_password_for_another_format_is_refused_clearly() {
    sample("");
    let none = Control::default();
    let place = tempfile::tempdir().unwrap();
    fs::write(place.path().join("a.txt"), "text").unwrap();
    let source = [place.path().join("a.txt")];
    let made = create(&source, place.path(), "a.zip", Some("secret"), &none).unwrap();
    let archive = place.path().join("zip.rar");
    fs::rename(made.path, &archive).unwrap();
    let done = extract(&archive, Some("secret"), None, place.path(), &none);
    assert!(matches!(done, Err(Error::Refused(_))), "{done:?}");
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
