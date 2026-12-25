// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Copies 10,000 small files, in turn with `robocopy /MT:16`. Works only in a new temporary
//! folder. `cargo run --release -p bcm-ops --example copy_speed`

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use bcm_ops::engine::{Options, run};
use bcm_ops::{Choice, Control, Kind, Operation};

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

fn main() -> std::io::Result<()> {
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
        let started = Instant::now();
        if number % 2 == 0 {
            let operation = Operation::new(Kind::Copy, vec![source.clone()], to.clone());
            let report = run(
                &operation,
                &root.join("Journal"),
                &Control::default(),
                &mut |_| Choice::Cancel,
                &Options::default(),
            )?;
            ours.push(started.elapsed());
            assert!(report.failed.is_empty(), "{:?}", report.failed);
        } else {
            let mut command = Command::new("robocopy");
            command.arg(&source).arg(to.join("source"));
            command.args(["/E", "/MT:16", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"]);
            command.output()?;
            theirs.push(started.elapsed());
        }
        assert_eq!(count(&to), 10_000);
        fs::remove_dir_all(&to)?;
    }
    show("BCM Files", ours);
    show("robocopy /MT:16", theirs);
    Ok(())
}
