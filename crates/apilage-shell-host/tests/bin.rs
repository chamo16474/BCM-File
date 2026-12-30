// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Lists the real Recycle Bin and deletes from it, but only files that were made here.
//! Emptying it is never tested for real, because that would delete the files of the user.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use apilage_shell_host::{BinItem, Request, Response, ShellClient};

fn call(client: &mut ShellClient, request: &Request) -> Vec<Response> {
    let mut answers = Vec::new();
    client.call(request, |answer| answers.push(answer)).unwrap();
    answers
}

#[test]
#[ignore = "uses the real Recycle Bin, so it runs only in CI"]
fn the_recycle_bin_lists_a_file_and_deletes_only_that_one_for_good() {
    let folder = tempfile::tempdir().unwrap();
    // GitHub gives the temporary folder as a short name, such as RUNNER~1.
    let root = fs::canonicalize(folder.path()).unwrap();
    let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    let ours = [root.join("සිංහල 😀.txt"), root.join("stays.txt")];
    for path in &ours {
        fs::write(path, "12345").unwrap();
    }
    let exe = env!("CARGO_BIN_EXE_apilage-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    let recycled = call(&mut client, &Request::Recycle(ours.to_vec()));
    let place = |original: &PathBuf| {
        let found = recycled.iter().find_map(|answer| match answer {
            Response::Recycled {
                original: from,
                bin,
            } if from == original => Some(bin.clone()),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("{recycled:?}"))
    };
    let bins = [place(&ours[0]), place(&ours[1])];

    let listed = |client: &mut ShellClient| -> Vec<BinItem> {
        let answers = call(client, &Request::Bin);
        let items = answers.into_iter().filter_map(|answer| match answer {
            Response::InBin(item) => Some(item),
            _ => None,
        });
        items.filter(|item| bins.contains(&item.bin)).collect()
    };
    let items = listed(&mut client);
    assert_eq!(items.len(), 2, "{items:?}");
    for item in &items {
        assert!(ours.contains(&item.original), "{item:?}");
        assert_eq!((item.size, item.folder), (5, false));
        assert!(item.deleted > 0);
    }

    // Only a path that this test put there itself is ever handed over.
    assert!(bins[0].exists());
    let answers = call(&mut client, &Request::RemoveFromBin(vec![bins[0].clone()]));
    assert!(
        !answers
            .iter()
            .any(|answer| matches!(answer, Response::Refused(_))),
        "{answers:?}"
    );
    assert!(!bins[0].exists() && bins[1].exists());
    let left = listed(&mut client);
    assert_eq!(left.len(), 1, "{left:?}");

    let back = vec![(bins[1].clone(), ours[1].clone())];
    let answers = call(&mut client, &Request::Restore(back));
    assert!(
        matches!(&answers[..], [Response::Restored(_)]),
        "{answers:?}"
    );
    assert_eq!(fs::read_to_string(&ours[1]).unwrap(), "12345");
}
