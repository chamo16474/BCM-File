// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Logs in to the real OpenSSH server of Windows, with its own user. Runs only on the build
//! server, after `.github/test-server.ps1` has prepared both.

use std::fs;

use apilage_ops::Control;
use apilage_remote::{Kind, Server, delete, download, upload};

#[test]
#[ignore = "needs a server with its own user"]
fn a_real_server_is_used_with_a_password() {
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let address = std::env::var("APILAGE_TEST_SERVER").unwrap();
    let program = std::env::current_exe().unwrap();
    let built = |folder: &std::path::Path| folder.join(r"examples\answer.exe");
    let mut places = program.ancestors().map(built);
    let answer = places.find(|place| place.is_file()).unwrap();

    let (server, _) = Server::parse(&address).unwrap();
    let mut client = server.connect(&answer, "").unwrap();
    let home = client.full_path(".").unwrap();
    // Goes through the form of the path that the window uses.
    let (again, folder) = Server::locate(&server.path(&home)).unwrap();
    assert_eq!((&again, &folder), (&server, &home));

    let here = tempfile::tempdir().unwrap();
    let source = here.path().join("tree");
    fs::create_dir_all(source.join("inner")).unwrap();
    let big: Vec<u8> = (0..30_000_000u32).map(|n| (n * 7 / 3) as u8).collect();
    fs::write(source.join("inner/big"), &big).unwrap();
    fs::write(source.join("සිංහල.txt"), "text").unwrap();
    let control = Control::default();
    let started = std::time::Instant::now();
    let done = upload(&mut client, &[source], &home, &control).unwrap();
    assert_eq!((done.files, done.problems.len()), (2, 0), "{done:?}");
    let tree = format!("{home}/tree");
    let (items, _) = client.list(&tree).unwrap();
    assert_eq!(items.len(), 2, "{items:?}");
    let inner = items.iter().find(|item| item.name == "inner").unwrap();
    assert_eq!(inner.kind, Kind::Folder);
    let back = here.path().join("back");
    fs::create_dir(&back).unwrap();
    let done = download(&mut client, std::slice::from_ref(&tree), &back, &control).unwrap();
    assert_eq!((done.files, done.problems.len()), (2, 0), "{done:?}");
    assert!(fs::read(back.join("tree/inner/big")).unwrap() == big);
    println!("30 MB there and back: {:?}", started.elapsed());
    let done = delete(&mut client, std::slice::from_ref(&tree), &control).unwrap();
    assert_eq!(done.problems.len(), 0, "{done:?}");
    assert!(!client.exists(&tree).unwrap());

    // A user that does not exist gets a clear answer.
    let wrong = Server::parse("nobody-here@localhost").unwrap().0;
    let error = wrong.connect(&answer, "").err().unwrap().to_string();
    assert!(error.contains("Permission denied"), "{error}");
    // And so does a server that does not exist.
    let wrong = Server::parse("x@localhost:9").unwrap().0;
    let error = wrong.connect(&answer, "").err().unwrap().to_string();
    println!("no server: {error}");
    let known = ["connect to host", "does not answer"];
    assert!(known.iter().any(|text| error.contains(text)), "{error}");
}
