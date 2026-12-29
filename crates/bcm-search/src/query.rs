// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The search language:
//!
//! `report 2026` all words, in any order. `"two words"` exactly this text. `-draft` not this.
//! `*.txt` wildcards for the whole name. `re:^a.*z$` a regular expression.
//! `ext:pdf,docx`, `kind:image`, `size:>10mb`, `size:1mb..5mb`, `modified:week`,
//! `modified:2026-01-01..2026-02-01`, `path:projects`, `content:"some text"`.
//! A minus sign excludes with every filter except `content`: `-ext:tmp`, `-path:archive`.

use bcm_core::category::Category;
use memchr::memmem::Finder;
use regex::bytes::{Regex, RegexBuilder};

const DAY: i64 = 24 * 60 * 60 * 10_000_000;

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("{0} is not a size such as 10mb or 1mb..5mb")]
    Size(String),
    #[error("{0} is not a date such as today, week or 2026-01-31")]
    Date(String),
    #[error("{0} is not a kind of file. Try image, video, audio, document, code or archive")]
    Kind(String),
    #[error("{0} cannot be excluded with a minus sign")]
    Excluded(String),
    #[error("this pattern is not valid: {0}")]
    Pattern(#[from] regex::Error),
}

#[derive(Clone, Debug)]
pub(crate) struct Word {
    pub finder: Finder<'static>,
    pub excluded: bool,
}

/// Both ends are included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Between<T> {
    pub low: T,
    pub high: T,
}

impl<T: PartialOrd> Between<T> {
    pub fn contains(&self, value: T) -> bool {
        value >= self.low && value <= self.high
    }
}

/// A filter with a minus sign. An item that fits is not found.
#[derive(Clone, Debug)]
pub(crate) enum Unwanted {
    Extensions(Vec<String>),
    Category(Category),
    Size(Between<u64>),
    Modified(Between<i64>),
    /// A lowercase part of the folder path.
    Folder(String),
}

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub(crate) words: Vec<Word>,
    pub(crate) patterns: Vec<(Regex, bool)>,
    /// Lowercase, without the dot.
    pub(crate) extensions: Vec<String>,
    pub(crate) categories: Vec<Category>,
    pub(crate) size: Option<Between<u64>>,
    pub(crate) modified: Option<Between<i64>>,
    /// Lowercase parts of the folder path.
    pub(crate) folders: Vec<String>,
    pub(crate) unwanted: Vec<Unwanted>,
    /// What the file has to contain.
    pub content: Option<Regex>,
}

impl Query {
    /// `now` and `day_start` (the last midnight of the user) are Windows file times.
    pub fn parse(text: &str, now: i64, day_start: i64) -> Result<Self, QueryError> {
        let mut query = Self::default();
        for (part, quoted) in split(text) {
            let (excluded, word) = match part.strip_prefix('-') {
                Some(rest) if !rest.is_empty() && !quoted => (true, rest),
                _ => (false, part.as_str()),
            };
            let filter = word.split_once(':').filter(|(_, value)| !value.is_empty());
            match filter {
                Some(("ext" | "type", value)) => {
                    let extensions = value
                        .split(',')
                        .map(|e| e.trim_start_matches(['.', '*']).to_lowercase());
                    match excluded {
                        true => {
                            let unwanted = Unwanted::Extensions(extensions.collect());
                            query.unwanted.push(unwanted);
                        }
                        false => query.extensions.extend(extensions),
                    }
                }
                Some(("kind", value)) => {
                    for name in value.split(',') {
                        let kind = Category::from_name(&name.to_lowercase());
                        let kind = kind.ok_or_else(|| QueryError::Kind(name.to_owned()))?;
                        match excluded {
                            true => query.unwanted.push(Unwanted::Category(kind)),
                            false => query.categories.push(kind),
                        }
                    }
                }
                Some(("size", value)) => {
                    let size = parse_size(value);
                    let size = size.ok_or_else(|| QueryError::Size(value.to_owned()))?;
                    match excluded {
                        true => query.unwanted.push(Unwanted::Size(size)),
                        false => query.size = Some(size),
                    }
                }
                Some(("modified" | "date", value)) => {
                    let date = parse_dates(value, now, day_start);
                    let date = date.ok_or_else(|| QueryError::Date(value.to_owned()))?;
                    match excluded {
                        true => query.unwanted.push(Unwanted::Modified(date)),
                        false => query.modified = Some(date),
                    }
                }
                Some(("path" | "in", value)) => {
                    let folder = value.replace('/', "\\").to_lowercase();
                    match excluded {
                        true => query.unwanted.push(Unwanted::Folder(folder)),
                        false => query.folders.push(folder),
                    }
                }
                // Files that cannot be read would have to count as found, or as not found.
                // Both would be a surprise.
                Some((name @ ("content" | "content-re"), _)) if excluded => {
                    return Err(QueryError::Excluded(format!("{name}:")));
                }
                Some(("content", value)) => {
                    query.content = Some(ignoring_case(&regex::escape(value))?);
                }
                Some(("content-re", value)) => query.content = Some(ignoring_case(value)?),
                Some(("re", value)) => query.patterns.push((ignoring_case(value)?, excluded)),
                _ if !quoted && word.contains(['*', '?']) => {
                    query.patterns.push((wildcard(word)?, excluded));
                }
                _ => query.words.push(Word {
                    finder: Finder::new(word.to_lowercase().as_bytes()).into_owned(),
                    excluded,
                }),
            }
        }
        Ok(query)
    }

    /// Finds folders by their path: "projects src" finds "src" somewhere below "projects".
    pub fn folder(text: &str) -> Self {
        let mut parts: Vec<String> = text
            .split(['\\', '/', ' '])
            .filter(|part| !part.is_empty())
            .map(str::to_lowercase)
            .collect();
        let Some(name) = parts.pop() else {
            return Self::default();
        };
        Self {
            words: vec![Word {
                finder: Finder::new(name.as_bytes()).into_owned(),
                excluded: false,
            }],
            categories: vec![Category::Folder],
            folders: parts,
            ..Self::default()
        }
    }

    /// Finds only what is below this folder.
    pub fn within(&mut self, folder: &std::path::Path) {
        let folder = folder.to_string_lossy().to_lowercase();
        self.folders
            .push(format!("{}\\", folder.trim_end_matches('\\')));
    }

    /// Nothing was asked, so nothing should be found.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
            && self.patterns.is_empty()
            && self.extensions.is_empty()
            && self.categories.is_empty()
            && self.size.is_none()
            && self.modified.is_none()
            && self.folders.is_empty()
            && self.unwanted.is_empty()
            && self.content.is_none()
    }
}

/// Splits at spaces that are not inside quotes. The flag tells whether the part starts with a
/// quote, so that its characters have no special meaning.
fn split(text: &str) -> Vec<(String, bool)> {
    let mut parts = Vec::new();
    let (mut part, mut inside, mut quoted) = (String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => {
                quoted |= part.is_empty() && !inside;
                inside = !inside;
            }
            c if c.is_whitespace() && !inside => {
                if !part.is_empty() {
                    parts.push((std::mem::take(&mut part), quoted));
                }
                quoted = false;
            }
            c => part.push(c),
        }
    }
    if !part.is_empty() {
        parts.push((part, quoted));
    }
    parts
}

fn ignoring_case(pattern: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .multi_line(true)
        .build()
}

fn wildcard(text: &str) -> Result<Regex, regex::Error> {
    let pattern = regex::escape(text).replace(r"\*", ".*").replace(r"\?", ".");
    RegexBuilder::new(&format!("^(?:{pattern})$"))
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
}

/// "10mb", ">10mb", "<1gb" or "1mb..5mb".
fn parse_size(text: &str) -> Option<Between<u64>> {
    fn number(text: &str) -> Option<u64> {
        const UNITS: [(&str, u32); 8] = [
            ("tb", 40),
            ("gb", 30),
            ("mb", 20),
            ("kb", 10),
            ("t", 40),
            ("g", 30),
            ("m", 20),
            ("k", 10),
        ];
        let text = text.trim().to_lowercase();
        let unit = UNITS.iter().find(|(unit, _)| text.ends_with(unit));
        let (digits, shift) = match unit {
            Some((unit, shift)) => (&text[..text.len() - unit.len()], *shift),
            None => (text.trim_end_matches('b'), 0),
        };
        let value: f64 = digits.trim().parse().ok()?;
        (value >= 0. && value.is_finite()).then(|| (value * (1u64 << shift) as f64) as u64)
    }
    let between = |low, high| Some(Between { low, high });
    if let Some((low, high)) = text.split_once("..") {
        return between(number(low)?, number(high)?);
    }
    if let Some(text) = text.strip_prefix('>') {
        return between(number(text.trim_start_matches('='))?, u64::MAX);
    }
    if let Some(text) = text.strip_prefix('<') {
        return between(0, number(text.trim_start_matches('='))?);
    }
    let size = number(text)?;
    between(size, size)
}

fn parse_dates(text: &str, now: i64, day_start: i64) -> Option<Between<i64>> {
    let since = |low| {
        Some(Between {
            low,
            high: i64::MAX,
        })
    };
    match text.to_lowercase().as_str() {
        "today" => return since(day_start),
        "yesterday" => {
            return Some(Between {
                low: day_start - DAY,
                high: day_start - 1,
            });
        }
        "week" => return since(now - 7 * DAY),
        "month" => return since(now - 30 * DAY),
        "year" => return since(now - 365 * DAY),
        _ => {}
    }
    if let Some((low, high)) = text.split_once("..") {
        return Some(Between {
            low: date(low, day_start)?,
            high: date(high, day_start)? + DAY - 1,
        });
    }
    if let Some(text) = text.strip_prefix('>') {
        return since(date(text.trim_start_matches('='), day_start)?);
    }
    if let Some(text) = text.strip_prefix('<') {
        return Some(Between {
            low: i64::MIN,
            high: date(text.trim_start_matches('='), day_start)? - 1,
        });
    }
    let low = date(text, day_start)?;
    Some(Between {
        low,
        high: low + DAY - 1,
    })
}

/// The start of a day like "2026-01-31" as a Windows file time. The time zone is taken from
/// today, so days in the other half of the year can be off by the daylight saving hour.
fn date(text: &str, day_start: i64) -> Option<i64> {
    let mut parts = text.trim().split('-');
    let mut next = || parts.next()?.parse::<i64>().ok();
    let (year, month, day) = (next()?, next()?, next()?);
    if parts.next().is_some() || !(1601..=9999).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let lengths = [
        31,
        28 + i64::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=lengths[month as usize - 1]).contains(&day) {
        return None;
    }
    let before: i64 = lengths[..month as usize - 1].iter().sum();
    let years = year - 1601;
    let days = years * 365 + years / 4 - years / 100 + years / 400 + before + day - 1;
    // How far the local midnight is from midnight in UTC, from half a day behind to ahead.
    let offset = (day_start + DAY / 2).rem_euclid(DAY) - DAY / 2;
    Some(days * DAY + offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-01-01 00:00 UTC.
    const NEW_YEAR: i64 = 134_116_992_000_000_000;

    fn parse(text: &str) -> Query {
        Query::parse(text, NEW_YEAR + DAY / 2, NEW_YEAR).unwrap()
    }

    #[test]
    fn quotes_and_exclusions() {
        let parts = split(r#"one "two three" -four content:"a b" "-five" "#);
        let parts: Vec<_> = parts.iter().map(|(text, q)| (text.as_str(), *q)).collect();
        assert_eq!(
            parts,
            [
                ("one", false),
                ("two three", true),
                ("-four", false),
                ("content:a b", false),
                ("-five", true),
            ]
        );
        let query = parse(r#"one -four "-five""#);
        let excluded: Vec<bool> = query.words.iter().map(|word| word.excluded).collect();
        assert_eq!(excluded, [false, true, false]);
        assert!(parse("  ").is_empty() && !parse("a").is_empty());
    }

    #[test]
    fn sizes() {
        let mb = 1 << 20;
        let size = |text: &str| parse_size(text).map(|size| (size.low, size.high));
        assert_eq!(size(">10mb"), Some((10 * mb, u64::MAX)));
        assert_eq!(size("<1.5m"), Some((0, 3 * mb / 2)));
        assert_eq!(size("1mb..5MB"), Some((mb, 5 * mb)));
        assert_eq!(size("0"), Some((0, 0)));
        assert_eq!(size("big"), None);
        assert_eq!(size("-1"), None);
    }

    #[test]
    fn dates() {
        assert_eq!(date("2026-01-01", NEW_YEAR), Some(NEW_YEAR));
        assert_eq!(date("2025-12-31", NEW_YEAR), Some(NEW_YEAR - DAY));
        assert_eq!(date("1601-01-01", 0), Some(0));
        assert_eq!(date("2025-02-29", 0), None);
        assert!(date("2024-02-29", 0).is_some());
        // Midnight in Sri Lanka is 18:30 of the day before in UTC.
        let local = NEW_YEAR - DAY * 11 / 48;
        assert_eq!(date("2026-01-01", local), Some(local));
        let day = parse("modified:2026-01-01").modified.unwrap();
        assert_eq!((day.low, day.high), (NEW_YEAR, NEW_YEAR + DAY - 1));
        assert!(Query::parse("modified:soon", 0, 0).is_err());
    }

    #[test]
    fn patterns() {
        let query = parse("*.t?t re:^a");
        assert!(query.patterns[0].0.is_match(b"x.TXT"));
        assert!(!query.patterns[0].0.is_match(b"x.txt.bak"));
        assert!(query.patterns[1].0.is_match(b"Abc"));
        assert!(Query::parse("re:(", 0, 0).is_err());
        assert_eq!(parse("ext:.PDF,docx").extensions, ["pdf", "docx"]);
        assert!(Query::parse("kind:nonsense", 0, 0).is_err());
        assert!(Query::parse("-content:secret", 0, 0).is_err());
        let excluding = parse("-ext:tmp");
        assert!(excluding.extensions.is_empty() && !excluding.is_empty());
        let content = parse(r#"content:"a.b""#).content.unwrap();
        assert!(content.is_match(b"x A.B") && !content.is_match(b"axb"));
    }
}
