// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::*;

const NAMES: [&str; 4] = ["a.zip", "a.7z", "a.tar", "a.tar.gz"];
const SINHALA: &str = "ශ්‍රී ලංකා é.txt";

struct Place(tempfile::TempDir);

impl Place {
    fn new() -> Self {
        let place = Self(tempfile::tempdir().unwrap());
        let photos = place.at("in/Photos");
        fs::create_dir_all(photos.join("empty")).unwrap();
        fs::create_dir_all(photos.join("deep/er")).unwrap();
        fs::write(photos.join("deep/er/big.bin"), sample(700_000)).unwrap();
        fs::write(photos.join(SINHALA), "hello").unwrap();
        fs::write(photos.join("zero.txt"), "").unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
        let file = File::options()
            .write(true)
            .open(photos.join("zero.txt"))
            .unwrap();
        file.set_modified(old).unwrap();
        fs::write(place.at("in/notes.txt"), "notes").unwrap();
        place
    }

    fn at(&self, path: &str) -> PathBuf {
        path.split('/')
            .fold(self.0.path().to_owned(), |p, part| p.join(part))
    }

    fn pack(&self, name: &str, password: Option<&str>) -> PathBuf {
        let sources = [self.at("in/Photos"), self.at("in/notes.txt")];
        let new = create(&sources, self.0.path(), name, password, &Control::default()).unwrap();
        assert_eq!((new.files, new.problems.len()), (4, 0));
        new.path
    }

    fn unpack(&self, archive: &Path, password: Option<&str>) -> Result<Extraction> {
        let to = self.at("out");
        fs::create_dir_all(&to).unwrap();
        extract(archive, password, None, &to, &Control::default())
    }

    /// Everything directly in the root of the test, to find leftovers.
    fn names(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.at(folder))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn sample(size: usize) -> Vec<u8> {
    let mut x = 7_u32;
    let step = |_| {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (x >> 20) as u8
    };
    (0..size).map(step).collect()
}

fn paths(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.path.as_str()).collect()
}

fn check_contents(root: &Path) {
    let photos = root.join("Photos");
    assert_eq!(
        fs::read(photos.join("deep/er/big.bin")).unwrap(),
        sample(700_000)
    );
    assert_eq!(fs::read(photos.join(SINHALA)).unwrap(), b"hello");
    assert_eq!(fs::read(photos.join("zero.txt")).unwrap(), b"");
    assert!(photos.join("empty").is_dir());
    assert_eq!(fs::read(root.join("notes.txt")).unwrap(), b"notes");
}

#[test]
fn every_format_gives_back_what_went_in() {
    for name in NAMES {
        let place = Place::new();
        let archive = place.pack(name, None);
        let none = Control::default();
        let tested = test(&archive, None, &none).unwrap();
        assert_eq!((tested.files, tested.bytes), (4, 700_010), "{name}");

        let done = place.unpack(&archive, None).unwrap();
        // Two items at the top, so they get their own folder.
        assert_eq!(done.results, [place.at("out/a")], "{name}");
        assert!(done.problems.is_empty());
        check_contents(&done.results[0]);
        let time = fs::metadata(place.at("out/a/Photos/zero.txt"))
            .unwrap()
            .modified()
            .unwrap();
        let since = time
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(since, 1_500_000_000, "{name}");

        // A second time it takes a free name.
        let again = place.unpack(&archive, None).unwrap();
        assert_eq!(again.results, [place.at("out/a (2)")]);
        assert_eq!(place.names("out"), ["a", "a (2)"]);
        assert_eq!(
            place
                .pack(name, None)
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            {
                let (stem, end) = name.split_once('.').unwrap();
                if end == "tar.gz" {
                    "a.tar (2).gz".into()
                } else {
                    format!("{stem} (2).{end}")
                }
            }
        );
    }
}

#[test]
fn a_single_item_is_not_put_into_another_folder() {
    let place = Place::new();
    let none = Control::default();
    let sources = [place.at("in/Photos")];
    let new = create(&sources, place.0.path(), "x.zip", None, &none).unwrap();
    let done = place.unpack(&new.path, None).unwrap();
    assert_eq!(done.results, [place.at("out/Photos")]);
}

#[test]
fn folders_can_be_browsed_and_parts_extracted() {
    for name in NAMES {
        let place = Place::new();
        let archive = place.pack(name, None);
        let none = Control::default();
        let items = list(&archive, None, &none).unwrap();
        assert_eq!(
            paths(&children(&items, "")),
            ["Photos", "notes.txt"],
            "{name}"
        );
        assert_eq!(
            paths(&children(&items, "Photos")),
            [
                "Photos/deep",
                "Photos/empty",
                "Photos/zero.txt",
                &*format!("Photos/{SINHALA}")
            ]
        );
        let only = ["Photos/deep".to_owned(), format!("Photos/{SINHALA}")];
        fs::create_dir(place.at("out")).unwrap();
        let some = Some(("Photos", &only[..]));
        let done = extract(&archive, None, some, &place.at("out"), &none).unwrap();
        assert_eq!((done.files, done.results.len()), (2, 2), "{name}");
        assert_eq!(
            fs::read(place.at("out/deep/er/big.bin")).unwrap().len(),
            700_000
        );
        assert_eq!(place.names("out"), ["deep", SINHALA]);
    }
}

#[test]
fn passwords_protect_and_wrong_ones_are_refused() {
    for name in ["a.zip", "a.7z"] {
        let place = Place::new();
        let archive = place.pack(name, Some("correct ශ්‍රී"));
        let bytes = fs::read(&archive).unwrap();
        assert!(!bytes.windows(5).any(|part| part == b"hello"));
        fs::create_dir(place.at("out")).unwrap();
        let none = place.unpack(&archive, None).unwrap_err();
        assert!(matches!(none, Error::PasswordNeeded), "{name}: {none}");
        let wrong = place.unpack(&archive, Some("wrong")).unwrap_err();
        assert!(matches!(wrong, Error::WrongPassword), "{name}: {wrong}");
        assert!(place.names("out").is_empty(), "{name}");
        let done = place.unpack(&archive, Some("correct ශ්‍රී")).unwrap();
        check_contents(&done.results[0]);
    }
    let place = Place::new();
    let to = place.0.path();
    let refused = create(
        &[place.at("in")],
        to,
        "a.tar",
        Some("x"),
        &Control::default(),
    );
    assert!(matches!(refused, Err(Error::Refused(_))));
}

fn zip_of(path: &Path, entries: &[(&str, &[u8])]) {
    let mut writer = ZipWriter::new(File::create(path).unwrap());
    for (name, data) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn nothing_is_written_outside_the_destination() {
    let place = Place::new();
    let archive = place.at("evil.zip");
    zip_of(
        &archive,
        &[
            ("../../outside.txt", b"x"),
            ("ok/../../outside.txt", b"x"),
            (r"..\outside.txt", b"x"),
            (r"C:\Windows\outside.txt", b"drive"),
            ("/root.txt", b"root"),
            ("stream.txt:hidden", b"stream"),
            ("CON", b"device"),
            ("dots. . ", b"dots"),
            ("Same.txt", b"first"),
            ("same.TXT", b"second"),
        ],
    );
    let done = place.unpack(&archive, None).unwrap();
    assert_eq!(done.results, [place.at("out/evil")]);
    assert_eq!(
        place.names("out/evil"),
        [
            "C_",
            "Same.txt",
            "_CON",
            "dots. ._",
            "root.txt",
            "stream.txt_hidden"
        ]
    );
    assert_eq!(fs::read(place.at("out/evil/Same.txt")).unwrap(), b"first");
    assert!(place.at("out/evil/C_/Windows/outside.txt").is_file());
    assert_eq!(done.problems.len(), 4, "{:?}", done.problems);
    assert!(!place.names("").contains(&"outside.txt".to_owned()));
}

#[test]
fn links_in_archives_are_not_extracted() {
    let place = Place::new();
    let archive = place.at("links.tar");
    let mut builder = tar::Builder::new(File::create(&archive).unwrap());
    for kind in [tar::EntryType::Symlink, tar::EntryType::Link] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(0);
        builder
            .append_link(&mut header, "way/out", place.at("in"))
            .unwrap();
    }
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o644);
    builder
        .append_data(&mut header, "way/out/file.txt", &b"x"[..])
        .unwrap();
    builder.finish().unwrap();
    drop(builder);
    let done = place.unpack(&archive, None).unwrap();
    assert_eq!((done.files, done.problems.len()), (1, 2));
    assert!(place.at("out/way/out/file.txt").is_file());
    assert_eq!(place.names("in"), ["Photos", "notes.txt"]);
}

#[test]
fn damaged_entries_are_reported_and_left_out() {
    let place = Place::new();
    let archive = place.at("bad.zip");
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = ZipWriter::new(File::create(&archive).unwrap());
    for name in ["one.txt", "two.txt"] {
        writer.start_file(name, stored).unwrap();
        writer
            .write_all(format!("contents of {name}").as_bytes())
            .unwrap();
    }
    writer.finish().unwrap();
    let mut bytes = fs::read(&archive).unwrap();
    let at = bytes
        .windows(15)
        .position(|part| part == b"contents of one")
        .unwrap();
    bytes[at] = b'X';
    fs::write(&archive, bytes).unwrap();

    let tested = test(&archive, None, &Control::default()).unwrap();
    assert_eq!((tested.files, tested.problems.len()), (1, 1));
    let done = place.unpack(&archive, None).unwrap();
    assert_eq!(done.results, [place.at("out/two.txt")]);
    assert!(done.problems[0].starts_with("one.txt"));

    fs::write(
        place.at("junk.7z"),
        "this is not an archive at all, but long enough",
    )
    .unwrap();
    for name in ["junk.7z", "junk.zip", "junk.tar.gz"] {
        let _ = fs::copy(place.at("junk.7z"), place.at(name));
        let result = place.unpack(&place.at(name), None);
        assert!(
            matches!(result, Err(Error::Damaged(_))),
            "{name}: {result:?}"
        );
    }
    assert_eq!(place.names("out"), ["two.txt"]);
}

#[test]
fn cancelling_leaves_nothing_behind() {
    for name in NAMES {
        let place = Place::new();
        let archive = place.pack(name, None);
        fs::create_dir(place.at("out")).unwrap();
        let before = place.names("");
        let control = Control::default();
        control.cancel();
        let stopped = extract(&archive, None, None, &place.at("out"), &control);
        assert!(
            matches!(stopped, Err(Error::Cancelled)),
            "{name}: {stopped:?}"
        );
        let stopped = create(&[place.at("in")], place.0.path(), name, None, &control);
        assert!(
            matches!(stopped, Err(Error::Cancelled)),
            "{name}: {stopped:?}"
        );
        assert_eq!(place.names(""), before);
        assert!(place.names("out").is_empty());
    }
}

#[test]
fn archives_can_be_changed() {
    for (name, password) in [
        ("a.zip", None),
        ("a.7z", None),
        ("a.zip", Some("secret")),
        ("a.7z", Some("secret")),
    ] {
        let place = Place::new();
        let archive = place.pack(name, password);
        let none = Control::default();
        fs::write(place.at("new.txt"), "new").unwrap();
        let add = [place.at("new.txt")];
        let remove = ["Photos/deep".to_owned()];
        let new = change(&archive, password, &add, "Photos", &remove, &none).unwrap();
        assert_eq!((new.path.as_path(), new.files), (archive.as_path(), 4));
        let items = list(&archive, password, &none).unwrap();
        assert_eq!(
            paths(&children(&items, "Photos")),
            [
                "Photos/empty",
                "Photos/new.txt",
                "Photos/zero.txt",
                &*format!("Photos/{SINHALA}")
            ]
        );
        let done = place.unpack(&archive, password).unwrap();
        assert_eq!(
            fs::read(done.results[0].join("Photos/new.txt")).unwrap(),
            b"new"
        );
        if password.is_some() {
            assert!(matches!(
                place.unpack(&archive, None),
                Err(Error::PasswordNeeded)
            ));
        }

        // Never replaces what is in the archive, whatever the case of the letters.
        fs::rename(place.at("new.txt"), place.at("NEW.txt")).unwrap();
        let before = fs::read(&archive).unwrap();
        let taken = change(
            &archive,
            password,
            &[place.at("NEW.txt")],
            "Photos",
            &[],
            &none,
        );
        assert!(matches!(taken, Err(Error::Refused(_))), "{taken:?}");
        assert_eq!(fs::read(&archive).unwrap(), before);
        assert_eq!(place.names(""), ["NEW.txt", name, "in", "out"]);
    }
}

#[test]
fn the_internet_mark_is_passed_on() {
    let place = Place::new();
    let archive = place.pack("a.zip", None);
    let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
    let stream = |path: &Path| PathBuf::from(format!("{}:Zone.Identifier", path.display()));
    fs::write(stream(&archive), mark).unwrap();
    place.unpack(&archive, None).unwrap();
    let file = place.at("out/a/notes.txt");
    assert_eq!(fs::read_to_string(stream(&file)).unwrap(), mark);
}

#[test]
fn names_tell_the_format() {
    let of = |name: &str| Format::of(Path::new(name));
    assert_eq!(of("A.ZIP"), Some(Format::Zip));
    assert_eq!(of("a.tar.gz"), Some(Format::TarGz));
    assert_eq!(of("a.rar"), Some(Format::Windows));
    assert_eq!(of("report.docx"), None);
    let stem = |name: &str| stem(Path::new(name));
    assert_eq!(
        [stem("a.tar.gz"), stem("ශ්‍රී.zip"), stem(".zip")],
        ["a", "ශ්‍රී", "Archive"]
    );
}
