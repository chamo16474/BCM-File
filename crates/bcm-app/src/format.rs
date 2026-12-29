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

/// A shortcut as people write it: "ctrl-shift-p" becomes "Ctrl+Shift+P".
pub fn keys(keys: &str) -> String {
    let mut text = String::new();
    let mut rest = keys;
    // The last key can itself be a "-".
    while let Some((modifier, more)) = rest
        .split_once('-')
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
    {
        text += &capital(modifier);
        text.push('+');
        rest = more;
    }
    let key = match rest {
        "pageup" => "Page Up".to_owned(),
        "pagedown" => "Page Down".to_owned(),
        "delete" => "Del".to_owned(),
        "escape" => "Esc".to_owned(),
        key => capital(key),
    };
    text + &key
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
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

/// In steps that do not jump back and forth at every look.
pub fn time_left(seconds: u64) -> String {
    match seconds {
        0..50 => format!("about {} s left", (seconds / 10 + 1) * 10),
        50..3570 => format!("about {} min left", (seconds + 30) / 60),
        _ => {
            let minutes = (seconds + 30) / 60;
            format!("about {} h {} min left", minutes / 60, minutes % 60)
        }
    }
}

/// With commas, such as 1,234,567.
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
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
    if show_extensions || entry.is_dir() {
        return entry.name.to_string_lossy().into_owned();
    }
    // The flat view has names with folders, which stay.
    name.with_extension("").to_string_lossy().into_owned()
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
        for (number, text) in [
            (7, "7"),
            (999, "999"),
            (1000, "1,000"),
            (1_234_567, "1,234,567"),
        ] {
            assert_eq!(grouped(number), text);
        }
    }

    #[test]
    fn the_time_left_is_rounded() {
        for (seconds, text) in [
            (0, "about 10 s left"),
            (49, "about 50 s left"),
            (50, "about 1 min left"),
            (3569, "about 59 min left"),
            (3570, "about 1 h 0 min left"),
            (9000, "about 2 h 30 min left"),
        ] {
            assert_eq!(time_left(seconds), text);
        }
    }

    #[test]
    fn shortcuts_are_readable() {
        for (keys_, text) in [
            ("ctrl-shift-p", "Ctrl+Shift+P"),
            ("ctrl-,", "Ctrl+,"),
            ("ctrl--", "Ctrl+-"),
            ("f5", "F5"),
            ("-", "-"),
            ("shift-delete", "Shift+Del"),
        ] {
            assert_eq!(keys(keys_), text);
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
        assert_eq!(name(&entry(r"one.d\a.txt"), false), r"one.d\a");
        assert_eq!(kind(&entry("a.txt")), "TXT file");
        assert_eq!(date(0), "");
    }
}
