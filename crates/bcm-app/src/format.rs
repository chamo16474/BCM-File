// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Turns listing data into the text shown in columns.

use std::path::Path;

use bcm_fs::entry::{Entry, local_time};

pub fn size(entry: &Entry) -> String {
    if entry.is_dir() {
        return String::new();
    }
    bytes(entry.size)
}

pub fn bytes(size: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if size < 1024 {
        return format!("{size} B");
    }
    let mut value = size as f64 / 1024.;
    let mut unit = 0;
    // 999.95 would be shown as 1000.0, so it already moves to the next unit.
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub fn date(file_time: i64) -> String {
    match local_time(file_time) {
        Some([year, month, day, hour, minute]) => {
            format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
        }
        None => String::new(),
    }
}

pub fn kind(entry: &Entry) -> String {
    match (entry.is_link(), entry.is_dir(), entry.extension()) {
        (true, _, _) => "Link".to_owned(),
        (_, true, _) => "Folder".to_owned(),
        (_, _, Some(extension)) => format!("{} file", extension.to_string_lossy().to_uppercase()),
        _ => "File".to_owned(),
    }
}

pub fn name(entry: &Entry, show_extensions: bool) -> String {
    let name = Path::new(&entry.name);
    let shown = match name.file_stem() {
        Some(stem) if !show_extensions && !entry.is_dir() => stem,
        _ => name.as_os_str(),
    };
    shown.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short_and_readable() {
        for (size, text) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KB"),
            (1_048_575, "1.0 MB"),
            (5_368_709_120, "5.0 GB"),
            (u64::MAX, "16384.0 PB"),
        ] {
            assert_eq!(bytes(size), text);
        }
    }

    #[test]
    fn names_hide_only_real_extensions() {
        let entry = |name: &str| Entry {
            name: name.into(),
            attributes: 0,
            reparse_tag: 0,
            size: 0,
            modified: 0,
            created: 0,
        };
        assert_eq!(name(&entry("a.tar.gz"), false), "a.tar");
        assert_eq!(name(&entry(".gitignore"), false), ".gitignore");
        assert_eq!(name(&entry("a.txt"), true), "a.txt");
        assert_eq!(kind(&entry("a.txt")), "TXT file");
        assert_eq!(date(0), "");
    }
}
