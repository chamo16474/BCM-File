// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Uses the real Recycle Bin, but only for files made here, and takes them out again.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bcm_shell_host::{HostError, Request, Response, ShellClient};

fn client() -> ShellClient {
    let exe = env!("CARGO_BIN_EXE_bcm-shell-host").into();
    ShellClient::new(exe, Duration::from_secs(30))
}

fn call(client: &mut ShellClient, request: &Request) -> Vec<Response> {
    let mut answers = Vec::new();
    client.call(request, |answer| answers.push(answer)).unwrap();
    answers
}

fn recycle(client: &mut ShellClient, root: &Path, names: &[&str]) -> Vec<Response> {
    // GitHub gives the temporary folder as a short name, such as RUNNER~1.
    let temporary = fs::canonicalize(std::env::temp_dir()).unwrap();
    let place = fs::canonicalize(root).unwrap();
    assert!(place.starts_with(&temporary) && place != temporary);
    let paths = names.iter().map(|name| root.join(name)).collect();
    call(client, &Request::Recycle(paths))
}

/// The long form, so that the shell does not have to change the path.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(folder.path()).unwrap();
    let path = path.to_str().unwrap().trim_start_matches(r"\\?\").into();
    (folder, path)
}

#[test]
#[ignore = "uses the real Recycle Bin, so it runs only in CI"]
fn items_go_to_the_recycle_bin_and_come_back() {
    let (_guard, root) = folder();
    fs::write(root.join("සිංහල 😀.txt"), "text").unwrap();
    fs::create_dir(root.join("tree")).unwrap();
    fs::write(root.join("tree/inside.txt"), "inside").unwrap();
    let mut client = client();
    let answers = recycle(&mut client, &root, &["සිංහල 😀.txt", "tree", "missing"]);
    let recycled: Vec<(PathBuf, PathBuf)> = answers
        .iter()
        .filter_map(|answer| match answer {
            Response::Recycled { original, bin } => Some((bin.clone(), original.clone())),
            _ => None,
        })
        .collect();
    assert_eq!((answers.len(), recycled.len()), (3, 2), "{answers:?}");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

    // An item that Windows can only delete permanently, here one in the bin, must stay.
    // The other items of the same request still go to the bin.
    fs::write(root.join("other"), "other").unwrap();
    let mixed = vec![recycled[0].0.clone(), root.join("other")];
    let again = call(&mut client, &Request::Recycle(mixed));
    let [
        Response::Refused(refusal),
        Response::Recycled { original, bin },
    ] = &again[..]
    else {
        panic!("{again:?}, {recycled:?}");
    };
    assert!(refusal.no_bin && refusal.path.exists());
    let other = vec![(bin.clone(), original.clone())];
    let answers = call(&mut client, &Request::Restore(other));
    assert!(
        matches!(&answers[..], [Response::Restored(_)]),
        "{answers:?}"
    );
    fs::remove_file(root.join("other")).unwrap();

    // Something else took the name of one.
    fs::write(root.join("tree"), "in the way").unwrap();
    let answers = call(&mut client, &Request::Restore(recycled.clone()));
    assert!(
        matches!(&answers[..], [Response::Restored(_), Response::Refused(_)]),
        "{answers:?}"
    );
    assert_eq!(fs::read_to_string(root.join("tree")).unwrap(), "in the way");
    fs::remove_file(root.join("tree")).unwrap();
    let answers = call(&mut client, &Request::Restore(vec![recycled[1].clone()]));
    assert!(
        matches!(&answers[..], [Response::Restored(_)]),
        "{answers:?}"
    );

    let read = |name: &str| fs::read_to_string(root.join(name)).unwrap();
    assert_eq!(read("සිංහල 😀.txt"), "text");
    assert_eq!(read("tree/inside.txt"), "inside");
    // Nothing of it is left in the bin.
    for (bin, _) in recycled {
        assert!(!bin.exists(), "{bin:?}");
        let record = bin.to_str().unwrap().replace(r"\$R", r"\$I");
        assert!(record.contains(r"\$I") && !Path::new(&record).exists());
    }
}

#[test]
#[ignore = "uses the real Recycle Bin, so it runs only in CI"]
fn a_stop_leaves_the_other_items_where_they_are() {
    let (_guard, root) = folder();
    let paths: Vec<PathBuf> = (0..60).map(|n| root.join(format!("{n}.txt"))).collect();
    for path in &paths {
        fs::write(path, "x").unwrap();
    }
    let mut client = client();
    let seen = std::cell::RefCell::new(Vec::new());
    let request = Request::Recycle(paths);
    let result = client.call_until(
        &request,
        |answer| match answer {
            Response::Recycled { original, bin } => seen.borrow_mut().push((bin, original)),
            other => panic!("{other:?}"),
        },
        || !seen.borrow().is_empty(),
    );
    assert_eq!(result, Ok(()));
    // Windows can be faster than the word to stop. But every item is in one of both places.
    let recycled = seen.take();
    assert!(recycled.iter().all(|(_, original)| !original.exists()));
    assert_eq!(fs::read_dir(&root).unwrap().count() + recycled.len(), 60);
    // The same host goes on, and the stop does not count for the next request.
    let answers = call(&mut client, &Request::Restore(recycled));
    assert!(answers.iter().all(|a| matches!(a, Response::Restored(_))));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 60);
}

#[test]
#[ignore = "uses the real Recycle Bin, so it runs only in CI"]
fn a_name_that_the_shell_changes_never_hits_another_file() {
    let (_guard, root) = folder();
    fs::write(root.join("a"), "other file").unwrap();
    let long = PathBuf::from(format!(r"\\?\{}", root.display()));
    fs::write(long.join("a."), "dot").unwrap();
    let answers = recycle(&mut client(), &root, &["a."]);
    assert!(
        matches!(&answers[..], [Response::Refused(_)]),
        "{answers:?}"
    );
    assert_eq!(fs::read(root.join("a")).unwrap(), b"other file");
    assert_eq!(fs::read(long.join("a.")).unwrap(), b"dot");
    fs::remove_file(long.join("a.")).unwrap();
}

#[test]
fn a_host_that_is_missing_or_ends_is_reported() {
    let nothing = Request::Recycle(Vec::new());
    let mut missing = ShellClient::new("no-such-host.exe".into(), Duration::from_secs(1));
    let result = missing.call(&nothing, |_| {});
    assert!(matches!(result, Err(HostError::CannotStart(_))));
    // This program ends at once, because its input is not a command that it knows.
    let mut wrong = ShellClient::new("whoami.exe".into(), Duration::from_secs(30));
    assert_eq!(wrong.call(&nothing, |_| {}), Err(HostError::Crashed));
}
