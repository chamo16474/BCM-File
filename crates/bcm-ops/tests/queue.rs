// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Everything here happens inside new temporary folders.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bcm_ops::{Choice, Job, Kind, Operation, Phase, Queue};

fn copy(folder: &Path, names: &[&str]) -> Operation {
    assert!(folder.starts_with(std::env::temp_dir()));
    Operation {
        kind: Kind::Copy,
        sources: names.iter().map(|name| folder.join(name)).collect(),
        destination: folder.join("to"),
    }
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
    let asks_about = |name: &'static str| move |phase: &Phase| matches!(phase, Phase::Asking(q) if q.source.ends_with(name));
    wait(&job, asks_about("a"));
    // A second operation on the same drive has to wait.
    let second = queue.add(copy(folder, &["a"]));
    std::thread::sleep(Duration::from_millis(150));
    assert!(matches!(second.phase(), Phase::Waiting));
    assert_eq!(read("a"), "old");
    second.control.cancel();
    let over = wait(&second, Phase::is_over);
    assert!(matches!(over, Phase::Done(report) if report.cancelled));

    job.answer(Choice::Skip, false);
    wait(&job, asks_about("b"));
    job.answer(Choice::Replace, true);
    let Phase::Done(report) = wait(&job, Phase::is_over) else {
        panic!("failed");
    };
    assert_eq!((report.skipped.len(), report.changes.len()), (1, 2));
    assert_eq!([read("a"), read("b"), read("c")], ["old", "new", "new"]);

    assert!(!queue.is_busy());
    queue.forget(job.id);
    assert_eq!(queue.jobs().len(), 1);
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
