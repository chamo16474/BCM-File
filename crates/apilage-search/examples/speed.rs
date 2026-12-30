// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Measures the memory of the index and the time of searches in one million invented file names,
//! without touching any file.
//! Run it with `cargo run --release -p apilage-search --example speed`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use apilage_fs::entry::Entry;
use apilage_search::index::Index;
use apilage_search::query::Query;

/// Counts how much memory is in use.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: everything is passed on to the allocator of the system.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_USE.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, place: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: `place` came from `System` with this layout.
        unsafe { System.dealloc(place, layout) }
    }

    unsafe fn realloc(&self, place: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        IN_USE.fetch_add(size, Ordering::Relaxed);
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: `place` came from `System` with this layout.
        unsafe { System.realloc(place, layout, size) }
    }
}

#[global_allocator]
static MEMORY: Counting = Counting;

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

/// `repeated` of 100 files have one of 5,000 names, as the many `index.js` and `__init__.py` on
/// the drive of a developer. The others have a name of their own.
fn build(repeated: usize) -> Option<Index> {
    let mut index = Index::default();
    let root = index.add_root(Path::new(r"C:\"), 0);
    let mut number = 1u64;
    // A simple generator (Lehmer), so that every run has the same names.
    let mut next = |most: usize| {
        number = number * 48_271 % 2_147_483_647;
        number as usize % most
    };
    for folder in 0..10_000 {
        let name = format!("{} {folder}", WORDS[next(16)]);
        let folder = index.add(root, &entry(name, 0x10))?;
        for file in 0..99 {
            let name = match file < repeated {
                true => format!("Common-{}.{}", next(5000), ENDINGS[next(6)]),
                false => format!(
                    "{}-{}_{}.{}",
                    WORDS[next(16)],
                    WORDS[next(16)],
                    next(1_000_000),
                    ENDINGS[next(6)]
                ),
            };
            index.add(folder, &entry(name, 0x20));
        }
    }
    Some(index)
}

fn main() {
    for repeated in [0, 70] {
        let before = IN_USE.load(Ordering::Relaxed);
        let started = Instant::now();
        let Some(mut index) = build(repeated) else {
            return;
        };
        index.shrink();
        let took = started.elapsed().as_millis();
        let bytes = IN_USE.load(Ordering::Relaxed) - before;
        let count = index.len();
        let each = bytes as f64 / count as f64;
        println!("\n{count} names, {repeated} of 100 are repeated, added in {took} ms");
        println!("{bytes} bytes in memory, {each:.1} for each item");
        measure(&index);
    }
}

fn measure(index: &Index) {
    for text in [
        "a",
        "report",
        "annual report",
        "98765",
        "*.pdf",
        "anrep",
        "nothing-has-this",
        "size:>1mb",
        "kind:document -report",
        "report path:budget",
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
        println!("{text:22} {found:8} found  median {middle:6.1} ms  worst {worst:6.1} ms");
    }
}
