// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Uses the real SFTP server of OpenSSH, which comes with Git, directly through its pipes.
//! Nothing goes over a network, and it is only asked about temporary folders.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use bcm_ops::Control;
use bcm_remote::{Client, Error, Kind, delete, download, upload};

fn connect() -> Option<Client> {
    let programs = std::env::var_os("ProgramFiles")?;
    let server = PathBuf::from(programs).join(r"Git\usr\lib\ssh\sftp-server.exe");
    if !server.is_file() {
        eprintln!("Git is not installed, so nothing was tested");
        return None;
    }
    Some(Client::start(Command::new(server)).unwrap())
}

/// `C:\a` is `/c/a` for this server.
fn there(path: &Path) -> String {
    let text = path.to_str().unwrap().replace('\\', "/");
    format!("/{}{}", text[..1].to_lowercase(), &text[2..])
}

struct Folders {
    _guard: tempfile::TempDir,
    here: PathBuf,
    remote: PathBuf,
}

fn folders() -> Folders {
    let guard = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(guard.path()).unwrap();
    let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    let (here, remote) = (root.join("here"), root.join("remote"));
    fs::create_dir(&here).unwrap();
    fs::create_dir(&remote).unwrap();
    Folders {
        _guard: guard,
        here,
        remote,
    }
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn lists_renames_and_makes_folders() {
    let Some(mut client) = connect() else { return };
    let folders = folders();
    let root = there(&folders.remote);
    fs::write(folders.remote.join("සිංහල 😀.txt"), "text").unwrap();
    for number in 0..300 {
        fs::write(folders.remote.join(format!("{number}.txt")), "x").unwrap();
    }
    client.make_folder(&format!("{root}/new")).unwrap();
    let (items, unusable) = client.list(&root).unwrap();
    assert_eq!((items.len(), unusable), (302, 0));
    let find = |name: &str| items.iter().find(|item| item.name == name).unwrap();
    assert_eq!(find("සිංහල 😀.txt").size, 4);
    assert_eq!(find("new").kind, Kind::Folder);
    assert!(find("0.txt").modified.unwrap().elapsed().unwrap() < Duration::from_secs(600));

    let (from, to) = (format!("{root}/0.txt"), format!("{root}/1.txt"));
    assert!(matches!(client.rename(&from, &to), Err(Error::Refused(_))));
    client.rename(&from, &format!("{root}/zero.txt")).unwrap();
    assert!(!client.exists(&from).unwrap());
    assert!(matches!(client.list(&from), Err(Error::NotFound)));
    // An error is not the end of the connection.
    assert!(!client.is_broken() && client.exists(&to).unwrap());
    assert!(client.full_path(".").unwrap().starts_with('/'));
}

#[test]
fn files_go_there_and_back_unchanged() {
    let Some(mut client) = connect() else { return };
    let folders = folders();
    let (here, remote) = (&folders.here, &folders.remote);
    let big: Vec<u8> = (0..5_000_017u32).map(|n| (n * 7 / 3) as u8).collect();
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
    fs::create_dir_all(here.join("tree/inner/empty")).unwrap();
    for (name, content) in [
        ("big", &big[..]),
        ("inner/none", b""),
        ("inner/part", &big[..32768]),
    ] {
        let path = here.join("tree").join(name);
        fs::write(&path, content).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }
    let control = Control::default();
    let sources = [here.join("tree")];
    for name in ["tree", "tree (2)"] {
        let done = upload(&mut client, &sources, &there(remote), &control).unwrap();
        assert_eq!((done.files, done.problems.len()), (3, 0), "{done:?}");
        assert_eq!(done.results, [name]);
    }
    assert_eq!(names(remote), ["tree", "tree (2)"]);

    let back = here.join("back");
    fs::create_dir(&back).unwrap();
    fs::write(back.join("tree"), "in the way").unwrap();
    let source = [there(&remote.join("tree"))];
    let done = download(&mut client, &source, &back, &control).unwrap();
    assert_eq!((done.files, done.problems.len()), (3, 0), "{done:?}");
    assert_eq!(fs::read_to_string(back.join("tree")).unwrap(), "in the way");
    let copy = back.join("tree (2)");
    assert_eq!(names(&copy), ["big", "inner"]);
    assert_eq!(names(&copy.join("inner")), ["empty", "none", "part"]);
    assert!(fs::read(copy.join("big")).unwrap() == big);
    assert_eq!(fs::read(copy.join("inner/part")).unwrap(), &big[..32768]);
    assert_eq!(
        fs::metadata(copy.join("big")).unwrap().modified().unwrap(),
        time
    );
    assert_eq!(control.bytes(), 3 * (big.len() as u64 + 32768));
}

#[test]
fn stopping_leaves_no_half_files() {
    let Some(mut client) = connect() else { return };
    let folders = folders();
    let (here, remote) = (&folders.here, &folders.remote);
    fs::write(here.join("up"), vec![1; 3_000_000]).unwrap();
    fs::write(remote.join("down"), vec![1; 3_000_000]).unwrap();
    let control = Control::default();
    control.cancel();
    let result = upload(&mut client, &[here.join("up")], &there(remote), &control);
    assert!(matches!(result, Err(Error::Cancelled)));
    let result = download(&mut client, &[there(&remote.join("down"))], here, &control);
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(
        (names(here), names(remote)),
        (vec!["up".into()], vec!["down".into()])
    );
    // The connection still works.
    assert_eq!(client.list(&there(remote)).unwrap().0.len(), 1);
}

#[test]
fn deleting_never_follows_links() {
    let Some(mut client) = connect() else { return };
    let folders = folders();
    let (here, remote) = (&folders.here, &folders.remote);
    fs::create_dir_all(remote.join("tree/inner")).unwrap();
    fs::write(remote.join("tree/inner/a"), "a").unwrap();
    fs::write(remote.join("stays"), "stays").unwrap();
    fs::write(here.join("precious"), "precious").unwrap();
    // A junction needs no rights, unlike a symbolic link.
    let link = remote.join("tree/link");
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link.to_str().unwrap().replace('/', r"\"))
        .arg(here)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let done = download(
        &mut client,
        &[there(&remote.join("tree"))],
        here,
        &Control::default(),
    );
    let done = done.unwrap();
    assert_eq!(done.problems.len(), 1, "{done:?}");
    assert!(done.problems[0].contains("links are not followed"));
    assert_eq!(names(&here.join("tree")), ["inner"]);

    let paths = [there(&remote.join("tree"))];
    let done = delete(&mut client, &paths, &Control::default()).unwrap();
    assert_eq!(
        fs::read_to_string(here.join("precious")).unwrap(),
        "precious"
    );
    assert!(remote.join("stays").exists());
    assert!(
        !remote.join("tree/inner").exists() || !done.problems.is_empty(),
        "{done:?}"
    );
    if remote.join("tree/link").exists() {
        fs::remove_dir(remote.join("tree/link")).unwrap();
    }
}
