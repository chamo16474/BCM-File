// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Every test works only inside its own new temporary folder.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use apilage_fs::arrange::{Arrangement, arrange};
use apilage_fs::entry::{CloudState, Entry, system_time};
use apilage_fs::listing::{Cancel, ListError, list};
use apilage_fs::path::verbatim;
use apilage_fs::watch::Watcher;

fn read(path: &Path) -> BTreeMap<OsString, Entry> {
    let mut all = BTreeMap::new();
    list(path, &Cancel::default(), |batch| {
        all.extend(batch.into_iter().map(|entry| (entry.name.clone(), entry)));
    })
    .unwrap();
    all
}

fn long(path: &Path) -> PathBuf {
    verbatim(path).unwrap().to_os_string().into()
}

#[test]
fn lists_every_valid_name_with_its_details() {
    let dir = tempfile::tempdir().unwrap();
    let base = long(dir.path());
    let names: Vec<OsString> = vec![
        "සිංහල தமிழ் 😀.txt".into(),
        "ends with dot.".into(),
        "ends with space ".into(),
        "x".repeat(250).into(),
        // An unpaired surrogate: valid for Windows, not valid Unicode.
        OsString::from_wide(&[0x61, 0xd800, 0x62]),
    ];
    for (size, name) in names.iter().enumerate() {
        std::fs::write(base.join(name), vec![0; size]).unwrap();
    }
    std::fs::create_dir(base.join("folder")).unwrap();

    let found = read(dir.path());
    assert_eq!(found.len(), names.len() + 1);
    for (size, name) in names.iter().enumerate() {
        let entry = &found[name];
        assert_eq!(entry.size, size as u64);
        assert!(!entry.is_dir() && !entry.is_link());
        assert_eq!(entry.cloud_state(), CloudState::OnThisDevice);
        let age = system_time(entry.modified).unwrap().elapsed();
        assert!(age.unwrap_or_default() < Duration::from_secs(60));
    }
    assert!(found[&OsString::from("folder")].is_dir());
}

#[test]
fn a_folder_is_described_like_in_the_listing_above_it() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["plain", "ends with dot."] {
        std::fs::create_dir(long(dir.path()).join(name)).unwrap();
        let folder = Entry::of_folder(&dir.path().join(name)).unwrap();
        assert!(folder.is_dir());
        assert_eq!(folder, read(dir.path())[&OsString::from(name)]);
    }
    assert!(Entry::of_folder(&dir.path().join("missing")).is_err());
}

#[test]
fn lists_paths_longer_than_260_characters() {
    let dir = tempfile::tempdir().unwrap();
    let mut plain = dir.path().to_owned();
    for _ in 0..5 {
        plain.push("d".repeat(100));
    }
    assert!(plain.as_os_str().len() > 260);
    std::fs::create_dir_all(long(&plain)).unwrap();
    std::fs::write(long(&plain).join("deep.txt"), "").unwrap();
    assert_eq!(read(&plain).len(), 1);
}

#[test]
fn recognizes_junctions() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("target")).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J", "link", "target"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(made.status.success());
    let found = read(dir.path());
    assert!(found[&OsString::from("link")].is_link());
    assert!(!found[&OsString::from("target")].is_link());
}

#[test]
fn reports_empty_missing_and_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read(dir.path()).is_empty());
    let missing = list(&dir.path().join("no"), &Cancel::default(), |_| {});
    assert!(matches!(missing, Err(ListError::Windows(_))));
    let cancel = Cancel::default();
    cancel.cancel();
    let cancelled = list(dir.path(), &cancel, |_| {});
    assert!(matches!(cancelled, Err(ListError::Cancelled)));
}

#[test]
fn watcher_reports_changes_and_stops() {
    let dir = tempfile::tempdir().unwrap();
    let (sender, changes) = channel();
    let watcher = Watcher::new(dir.path(), move || {
        let _ = sender.send(());
    })
    .unwrap();
    // Watching may begin a moment after the call returns, so keep changing things.
    let seen = (0..50).any(|i| {
        std::fs::write(dir.path().join(i.to_string()), "").unwrap();
        changes.recv_timeout(Duration::from_millis(200)).is_ok()
    });
    assert!(seen);

    drop(watcher);
    // The channel closes only when the thread has ended.
    let end = loop {
        if let Err(end) = changes.recv_timeout(Duration::from_secs(5)) {
            break end;
        }
    };
    assert_eq!(end, RecvTimeoutError::Disconnected);
}

/// Otherwise a large copy to a server would have the server list the folder all the time.
#[test]
fn a_file_that_is_still_written_is_no_change_until_it_has_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let (sender, changes) = channel();
    let _watcher = Watcher::new(dir.path(), move || {
        let _ = sender.send(());
    })
    .unwrap();
    std::fs::write(dir.path().join("ready"), "").unwrap();
    changes.recv_timeout(Duration::from_secs(10)).unwrap();
    // What is left of the first change.
    while changes.recv_timeout(Duration::from_millis(500)).is_ok() {}

    let part = dir.path().join(".apilage-1.part");
    for size in 1..5 {
        std::fs::write(&part, "x".repeat(size * 1000)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
    let early = changes.recv_timeout(Duration::from_millis(500));
    assert_eq!(early, Err(RecvTimeoutError::Timeout));
    std::fs::rename(&part, dir.path().join("large.iso")).unwrap();
    changes.recv_timeout(Duration::from_secs(10)).unwrap();
}

/// Run with: `cargo test --release -p apilage-fs --test folders -- --ignored --nocapture`
#[test]
#[ignore = "benchmark: creates 100,000 files"]
fn benchmark_100_000_files() {
    const FILES: usize = 100_000;
    let dir = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let dir = dir.path();
            scope.spawn(move || {
                for i in (worker..FILES).step_by(8) {
                    std::fs::File::create(dir.join(format!("Document {i}.txt"))).unwrap();
                }
            });
        }
    });
    for run in 1..=5 {
        let start = Instant::now();
        let (mut first, mut all) = (None, Vec::with_capacity(FILES));
        list(dir.path(), &Cancel::default(), |batch| {
            first.get_or_insert_with(|| start.elapsed());
            all.extend(batch);
        })
        .unwrap();
        let listed = start.elapsed();
        assert_eq!(arrange(&all, &Arrangement::default()).len(), FILES);
        let sorted = start.elapsed();
        println!("run {run}: first {first:?}, listed {listed:?}, listed and sorted {sorted:?}");
    }
}

#[test]
fn a_change_right_after_the_start_is_noticed() {
    let watch = || {
        let folder = tempfile::tempdir().unwrap();
        for round in 0..20 {
            let (changed, notice) = channel();
            let _watcher = Watcher::new(folder.path(), move || {
                let _ = changed.send(());
            });
            std::fs::write(folder.path().join(format!("{round}")), "x").unwrap();
            let seen = notice.recv_timeout(Duration::from_secs(10));
            assert!(seen.is_ok(), "round {round}");
        }
    };
    // Threads start late only while the computer is busy.
    let busy = AtomicBool::new(true);
    std::thread::scope(|scope| {
        for _ in 0..48 {
            scope.spawn(|| {
                while busy.load(Relaxed) {
                    std::hint::spin_loop();
                }
            });
        }
        let result = scope.spawn(watch).join();
        busy.store(false, Relaxed);
        result.unwrap();
    });
}
