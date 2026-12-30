// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Copies 10,000 small files, in turn with `robocopy /MT:16`. Works only in a new temporary
//! folder. `cargo run --release -p apilage-ops --example copy_speed`
//!
//! With `-- large`: 8 files of 128 MB, one, two and four at the same time.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use apilage_fs::disk::Disk;
use apilage_ops::engine::{Options, run};
use apilage_ops::{Choice, Control, Kind, Operation};

const RUNS: usize = 7;

fn count(folder: &Path) -> usize {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.path() {
            path if path.is_dir() => count(&path),
            _ => 1,
        })
        .sum()
}

fn show(name: &str, mut times: Vec<Duration>) {
    times.sort();
    let (first, last) = (times[0], times[times.len() - 1]);
    println!(
        "{name}: median {:.0?}, {first:.0?} to {last:.0?}",
        times[times.len() / 2]
    );
}

fn copy(source: &Path, to: &Path, root: &Path, disk: Option<Disk>) -> std::io::Result<Duration> {
    let started = Instant::now();
    let operation = Operation::new(Kind::Copy, vec![source.to_owned()], to.to_owned());
    let options = Options {
        disk,
        ..Default::default()
    };
    let control = Control::default();
    let journal = root.join("Journal");
    let report = run(
        &operation,
        &journal,
        &control,
        &mut |_| Choice::Cancel,
        &options,
    )?;
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    Ok(started.elapsed())
}

fn robocopy(source: &Path, to: &Path, threads: &str) -> std::io::Result<Duration> {
    let started = Instant::now();
    let mut command = Command::new("robocopy");
    command.arg(source).arg(to.join("source"));
    command.args(["/E", threads, "/NFL", "/NDL", "/NJH", "/NJS", "/NP"]);
    command.output()?;
    Ok(started.elapsed())
}

/// The kinds of disk stand for how many large files are copied at once on them.
fn large(root: &Path) -> std::io::Result<()> {
    const FILES: usize = 8;
    let source = root.join("source");
    fs::create_dir(&source)?;
    println!("the disk: {:?}", Disk::of(root));
    let content: Vec<u8> = (0..128_u32 << 20).map(|at| (at % 251) as u8).collect();
    for file in 0..FILES {
        fs::write(source.join(format!("{file}.bin")), &content)?;
    }
    let ways = [
        ("one", Some(Disk::Unknown)),
        ("two", Some(Disk::Network)),
        ("four", Some(Disk::Nvme)),
        ("robocopy /MT:4", None),
    ];
    let mut times = ways.map(|_| Vec::new());
    for number in 0..RUNS {
        for (at, (_, disk)) in ways.iter().enumerate() {
            let to = root.join(format!("to{number}-{at}"));
            fs::create_dir(&to)?;
            times[at].push(match disk {
                Some(disk) => copy(&source, &to, root, Some(*disk))?,
                None => robocopy(&source, &to, "/MT:4")?,
            });
            assert_eq!(count(&to), FILES);
            fs::remove_dir_all(&to)?;
        }
    }
    for ((name, _), times) in ways.iter().zip(times) {
        show(name, times);
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("large") {
        return large(tempfile::tempdir()?.path());
    }
    let guard = tempfile::tempdir()?;
    let root = guard.path();
    let source = root.join("source");
    for folder in 0..100 {
        let folder = source.join(format!("{folder}"));
        fs::create_dir_all(&folder)?;
        for file in 0..100 {
            fs::write(folder.join(format!("{file}.txt")), vec![b'x'; 4096])?;
        }
    }
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for number in 0..RUNS * 2 {
        let to = root.join(format!("to{number}"));
        fs::create_dir(&to)?;
        match number % 2 {
            0 => ours.push(copy(&source, &to, root, None)?),
            _ => theirs.push(robocopy(&source, &to, "/MT:16")?),
        }
        assert_eq!(count(&to), 10_000);
        fs::remove_dir_all(&to)?;
    }
    show("APILAGEFile", ours);
    show("robocopy /MT:16", theirs);
    Ok(())
}
