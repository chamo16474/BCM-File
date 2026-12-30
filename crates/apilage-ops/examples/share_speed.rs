// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Copies small and large files to a shared folder in several ways, and counts what the server is
//! asked. The folder must be new and empty: everything goes into new folders inside it.
//! `cargo run --release -p apilage-ops --example share_speed -- \\server\share\new-folder`

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use apilage_fs::disk::Disk;
use apilage_ops::engine::{Options, run};
use apilage_ops::win::{self, Care, Item};
use apilage_ops::{Choice, Control, Kind, Operation};

const SMALL: usize = 500;
const ROUNDS: usize = 3;

/// Straight to the output. GitHub shows the note with the result of the run, and only ten of them.
fn tell(lines: &[String]) {
    let _ = writeln!(std::io::stdout(), "::notice::{}", lines.join("%0A"));
}

/// Questions and data packets to all servers since Windows started.
fn asked() -> Option<(u64, u64)> {
    let script = r"(Get-Counter '\SMB Client Shares(_Total)\Metadata Requests/sec','\SMB Client Shares(_Total)\Data Requests/sec').CounterSamples | ForEach-Object { $_.RawValue }";
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut numbers = text.split_whitespace().filter_map(|text| text.parse().ok());
    Some((numbers.next()?, numbers.next()?))
}

struct Place {
    to: PathBuf,
    next: usize,
    lines: Vec<String>,
}

impl Place {
    fn folder(&mut self) -> PathBuf {
        self.next += 1;
        let folder = self.to.join(format!("{}", self.next));
        fs::create_dir(&folder).unwrap();
        folder
    }

    /// The middle one of some rounds, and what one round asks for each file.
    fn measure(&mut self, name: &str, files: usize, work: impl Fn(&Path)) {
        let mut times = Vec::new();
        let before = asked();
        for _ in 0..ROUNDS {
            let folder = self.folder();
            let started = Instant::now();
            work(&folder);
            times.push(started.elapsed());
        }
        times.sort();
        let each = before.zip(asked()).map(|(before, after)| {
            let per = |from: u64, to: u64| (to - from) as f64 / (ROUNDS * files) as f64;
            format!(
                "{:.1} questions and {:.1} data packets each",
                per(before.0, after.0),
                per(before.1, after.1)
            )
        });
        let each = each.unwrap_or_else(|| "questions not counted".into());
        let line = format!(
            "{name}: {:.0} ms, {each}",
            times[ROUNDS / 2].as_secs_f64() * 1000.
        );
        println!("{line}");
        self.lines.push(line);
    }
}

fn at_once(threads: usize, count: usize, work: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    if at >= count {
                        return;
                    }
                    work(at);
                }
            });
        }
    });
}

fn engine(source: &Path, to: &Path, journal: &Path, disk: Option<Disk>) {
    let operation = Operation::new(Kind::Copy, vec![source.to_owned()], to.to_owned());
    let options = Options {
        disk,
        ..Default::default()
    };
    let report = run(
        &operation,
        journal,
        &Control::default(),
        &mut |_| Choice::Cancel,
        &options,
    );
    assert!(report.unwrap().failed.is_empty());
}

fn robocopy(source: &Path, to: &Path) {
    let mut command = Command::new("robocopy");
    command.arg(source).arg(to.join("copy"));
    command.args(["/E", "/MT:16", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"]);
    assert!(command.output().unwrap().status.code().unwrap() < 8);
}

fn main() {
    let to = PathBuf::from(std::env::args().nth(1).expect("a new, empty shared folder"));
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0, "it is not empty");
    let guard = tempfile::tempdir().unwrap();
    let root = guard.path();
    let journal = root.join("journal");
    let (small, large) = (root.join("small"), root.join("large"));
    fs::create_dir(&small).unwrap();
    fs::create_dir(&large).unwrap();
    for at in 0..SMALL {
        fs::write(small.join(format!("{at}.txt")), vec![b'x'; at * 40 + 1]).unwrap();
    }
    let content: Vec<u8> = (0..64_u32 << 20).map(|at| (at % 251) as u8).collect();
    fs::write(large.join("large.bin"), &content).unwrap();
    let first = format!(
        "the source is on {:?}, the target on {:?}",
        Disk::of(root),
        Disk::of(&to)
    );
    let mut place = Place {
        to,
        next: 0,
        lines: vec![first],
    };

    let source = |at: usize| small.join(format!("{at}.txt"));
    for threads in [1, 8, 16, 32] {
        let old = |folder: &Path| {
            at_once(threads, SMALL, |at| {
                let (from, part) = (source(at), folder.join(format!("{at}.part")));
                let item = Item::look(&from).unwrap();
                win::copy(&from, &part, &Control::default()).unwrap();
                let target = folder.join(format!("{at}.txt"));
                assert!(win::finish_and_name(&part, &item, &target).unwrap());
            });
        };
        place.measure(&format!("CopyFile2, {threads} at once"), SMALL, old);
        for care in [Care::Usual, Care::Through, Care::Again] {
            let new = |folder: &Path| {
                at_once(threads, SMALL, |at| {
                    let (from, part) = (source(at), folder.join(format!("{at}.part")));
                    let item = Item::look(&from).unwrap();
                    let target = folder.join(format!("{at}.txt"));
                    let named = win::copy_small(&from, &item, &part, &target, care, || {});
                    assert_eq!(named.unwrap(), Some(true));
                });
            };
            place.measure(
                &format!("One step, {care:?}, {threads} at once"),
                SMALL,
                new,
            );
        }
    }
    for (name, source, files) in [("small", &small, SMALL), ("large", &large, 1)] {
        for disk in [None, Some(Disk::Network), Some(Disk::Nvme)] {
            place.measure(
                &format!("The program, {name}, as on {disk:?}"),
                files,
                |to| {
                    engine(source, to, &journal, disk);
                },
            );
        }
        place.measure(&format!("robocopy, {name}"), files, |to| {
            robocopy(source, to);
        });
    }
    tell(&place.lines);
}
