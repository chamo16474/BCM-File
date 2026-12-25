// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Measures searches in one million invented file names, without touching any file.
//! Run it with `cargo run --release -p bcm-search --example speed`.

use std::path::Path;
use std::time::Instant;

use bcm_fs::entry::Entry;
use bcm_search::index::Index;
use bcm_search::query::Query;

const WORDS: [&str; 16] = [
    "annual", "report", "invoice", "holiday", "photo", "draft", "budget", "meeting", "server",
    "backup", "music", "letter", "project", "design", "contract", "notes",
];
const ENDINGS: [&str; 6] = ["txt", "docx", "jpg", "pdf", "rs", "dll"];

fn entry(name: String, attributes: u32) -> Entry {
    Entry {
        name: name.into(),
        attributes,
        reparse_tag: 0,
        size: 1000,
        modified: 0,
        created: 0,
    }
}

fn main() {
    let mut index = Index::default();
    let root = index.add_root(Path::new(r"C:\"));
    let mut number = 1u64;
    // A simple generator (Lehmer), so that every run has the same names.
    let mut next = |most: usize| {
        number = number * 48_271 % 2_147_483_647;
        number as usize % most
    };
    for folder in 0..10_000 {
        let name = format!("{} {folder}", WORDS[next(16)]);
        let Some(folder) = index.add(root, &entry(name, 0x10)) else {
            return;
        };
        for _ in 0..99 {
            let name = format!(
                "{}-{}_{}.{}",
                WORDS[next(16)],
                WORDS[next(16)],
                next(1_000_000),
                ENDINGS[next(6)]
            );
            index.add(folder, &entry(name, 0x20));
        }
    }
    println!("{} names", index.len());
    for text in [
        "a",
        "report",
        "annual report",
        "98765",
        "*.pdf",
        "anrep",
        "nothing-has-this",
        "size:>1mb",
    ] {
        let Ok(query) = Query::parse(text, 0, 0) else {
            println!("{text}: not a query");
            continue;
        };
        let mut found = 0;
        let mut times: Vec<f64> = (0..15)
            .map(|_| {
                let started = Instant::now();
                found = index.search(&query, 200).total;
                started.elapsed().as_secs_f64() * 1000.
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let (middle, worst) = (times[times.len() / 2], times[times.len() - 1]);
        println!("{text:18} {found:8} found  median {middle:6.1} ms  worst {worst:6.1} ms");
    }
}
