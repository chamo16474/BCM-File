// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Everything here happens inside new temporary folders.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bcm_ops::{Choice, Job, Kind, Operation, Phase, Queue};

fn copy(folder: &Path, names: &[&str]) -> Operation {
    assert!(folder.starts_with(std::env::temp_dir()));
    let sources = names.iter().map(|name| folder.join(name)).collect();
    Operation::new(Kind::Copy, sources, folder.join("to"))
}

fn wait(job: &Arc<Job>, wanted: impl Fn(&Phase) -> bool) -> Phase {
    let start = Instant::now();
    loop {
        let phase = job.phase();
        if wanted(&phase) {
            return phase;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "stuck: {phase:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn questions_wait_for_an_answer_that_can_cover_the_rest() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    fs::create_dir(folder.join("to")).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(folder.join(name), "new").unwrap();
        fs::write(folder.join("to").join(name), "old").unwrap();
    }
    let read = |name: &str| fs::read_to_string(folder.join("to").join(name)).unwrap();
    let queue = Queue::new(folder.join("journal"));
    let job = queue.add(copy(folder, &["a", "b", "c"]));
    let Phase::Choosing(plan) = wait(&job, |phase| matches!(phase, Phase::Choosing(_))) else {
        unreachable!();
    };
    let asked: Vec<_> = plan.questions.iter().map(|q| q.source.clone()).collect();
    assert_eq!(asked, ["a", "b", "c"].map(|name| folder.join(name)));
    // A second operation on the same drive has to wait.
    let second = queue.add(copy(folder, &["a"]));
    std::thread::sleep(Duration::from_millis(150));
    assert!(matches!(second.phase(), Phase::Waiting));
    assert_eq!(read("a"), "old");
    second.control.cancel();
    let over = wait(&second, Phase::is_over);
    assert!(matches!(over, Phase::Done(report) if report.cancelled));

    // An answer that does not fit the questions starts nothing.
    job.begin(vec![Choice::Replace]);
    assert!(matches!(job.phase(), Phase::Choosing(_)));
    // Somebody changes a file after the user has decided to replace the one before.
    fs::write(folder.join("to/c"), "newer than the question").unwrap();
    job.begin(vec![Choice::Skip, Choice::Replace, Choice::Replace]);
    wait(
        &job,
        |phase| matches!(phase, Phase::Asking(q) if q.source.ends_with("c")),
    );
    assert_eq!(read("c"), "newer than the question");
    job.answer(Choice::KeepBoth, false);
    let Phase::Done(report) = wait(&job, Phase::is_over) else {
        panic!("failed");
    };
    assert_eq!((report.skipped.len(), report.changes.len()), (1, 3));
    assert_eq!([read("a"), read("b"), read("c (2)")], ["old", "new", "new"]);

    assert!(!queue.is_busy());
    queue.forget(job.id);
    assert_eq!(queue.jobs().len(), 1);
}

#[test]
fn two_windows_wait_for_each_other_only_if_they_must() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    for name in ["to", "elsewhere", "to/below"] {
        fs::create_dir(folder.join(name)).unwrap();
    }
    for name in ["a", "b", "c", "to/a", "to/b"] {
        fs::write(folder.join(name), name).unwrap();
    }
    let first = Queue::new(folder.join("journal"));
    let second = first.beside(folder.join("journal"));
    // It asks, and nobody answers yet.
    let asks = first.add(copy(folder, &["a", "b"]));
    wait(&asks, |phase| matches!(phase, Phase::Choosing(_)));
    let same = second.add(copy(folder, &["a", "b"]));
    let below = Operation {
        destination: folder.join("TO/below"),
        ..copy(folder, &["c"])
    };
    let below = second.add(below);
    let other = Operation {
        destination: folder.join("elsewhere"),
        ..copy(folder, &["c"])
    };
    // The same source as the one before, which waits. So this waits too.
    let waits = second.add(other.clone());
    fs::write(folder.join("d"), "d").unwrap();
    let free = Operation {
        sources: vec![folder.join("d")],
        destination: folder.join("elsewhere/new"),
        ..other
    };
    fs::create_dir(folder.join("elsewhere/new")).unwrap();
    // Nobody is in its way but the one above, which goes into the folder around it.
    waits.control.cancel();
    wait(&waits, Phase::is_over);
    let free = second.add(free);
    wait(&free, Phase::is_over);
    assert_eq!(fs::read(folder.join("elsewhere/new/d")).unwrap(), b"d");
    for job in [&same, &below] {
        assert!(matches!(job.phase(), Phase::Waiting));
    }

    // Every window sees its own, and all have different numbers.
    assert_eq!((first.jobs().len(), second.jobs().len()), (1, 4));
    assert!(first.jobs().iter().all(|job| job.id == asks.id));
    asks.begin(vec![Choice::Skip, Choice::Skip]);
    // Now the second one asks the same.
    wait(&same, |phase| matches!(phase, Phase::Choosing(_)));
    assert!(!first.is_busy() && first.is_any_busy());
    same.control.cancel();
    wait(&below, Phase::is_over);
    assert_eq!(fs::read(folder.join("to/below/c")).unwrap(), b"c");
}

#[test]
fn a_paused_copy_continues_and_a_question_can_be_cancelled() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    fs::create_dir_all(folder.join("to")).unwrap();
    let size = 8 * 1024 * 1024;
    fs::write(folder.join("big"), vec![1u8; size]).unwrap();
    let queue = Queue::new(folder.join("journal"));
    let job = queue.add(copy(folder, &["big"]));
    job.control.set_paused(true);
    let start = Instant::now();
    while job.total_bytes().is_none() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(job.total_bytes(), Some(size as u64));
    std::thread::sleep(Duration::from_millis(100));
    // Fast disks may have finished the last chunk before the pause.
    let paused_at = job.control.bytes();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(job.control.bytes(), paused_at);
    job.control.set_paused(false);
    wait(&job, Phase::is_over);
    assert_eq!(fs::read(folder.join("to/big")).unwrap().len(), size);

    let job = queue.add(copy(folder, &["big"]));
    wait(&job, |phase| matches!(phase, Phase::Asking(_)));
    job.control.cancel();
    let over = wait(&job, Phase::is_over);
    assert!(matches!(over, Phase::Done(report) if report.cancelled));
    assert_eq!(fs::read_dir(folder.join("to")).unwrap().count(), 1);
}
