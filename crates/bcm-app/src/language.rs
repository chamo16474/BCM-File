// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Translates the texts of the interface when they are drawn. The code has them in English. A
//! text without a translation stays English, so nothing is ever missing or invented.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

use bcm_core::settings::Language;
use gpui::SharedString;

thread_local! {
    /// Only the thread of the window draws texts.
    static CURRENT: Cell<Language> = const { Cell::new(Language::English) };
}

/// Lines like `English = translation`. `{}` stands for any text in the English part, and
/// `{1}`, `{2}` and so on for these texts in the translation.
const SINHALA: &str = include_str!("../languages/si.txt");
const TAMIL: &str = include_str!("../languages/ta.txt");

struct Table {
    whole: HashMap<&'static str, &'static str>,
    /// Texts with gaps: the fixed parts, and the translation.
    patterns: Vec<(Vec<&'static str>, &'static str)>,
}

fn lines(text: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let lines = text.lines().filter(|line| !line.starts_with('#'));
    lines.filter_map(|line| line.split_once(" = "))
}

fn read(text: &'static str) -> Table {
    let (patterns, whole): (Vec<_>, Vec<_>) =
        lines(text).partition(|(english, _)| english.contains("{}"));
    let parts = |(english, other): (&'static str, _)| (english.split("{}").collect(), other);
    Table {
        whole: whole.into_iter().collect(),
        patterns: patterns.into_iter().map(parts).collect(),
    }
}

fn table(language: Language) -> Option<&'static Table> {
    static TABLES: [OnceLock<Table>; 2] = [const { OnceLock::new() }; 2];
    match language {
        Language::English => None,
        Language::Sinhala => Some(TABLES[0].get_or_init(|| read(SINHALA))),
        Language::Tamil => Some(TABLES[1].get_or_init(|| read(TAMIL))),
    }
}

/// For this thread, which must be the one that draws.
pub fn set(language: Language) {
    CURRENT.set(language);
}

/// What stood in the gaps of the pattern. `None` if the text is a different one.
fn gaps<'a>(text: &'a str, parts: &[&str]) -> Option<Vec<&'a str>> {
    let (first, rest) = parts.split_first()?;
    let mut text = text.strip_prefix(first)?;
    let mut found = Vec::new();
    for (index, part) in rest.iter().enumerate() {
        let at = match index + 1 == rest.len() {
            true => text.strip_suffix(part)?.len(),
            false => text.find(part)?,
        };
        found.push(&text[..at]);
        text = &text[at + part.len()..];
    }
    // A text that begins with a gap begins with an amount or a type, such as "3 items" or
    // "JPG file". Without this, "Cannot open the file" would be a type, too.
    let sentence = first.is_empty() && found.first()?.contains(|c: char| c.is_ascii_lowercase());
    (!sentence).then_some(found)
}

fn look_up(table: &Table, text: &str) -> Option<SharedString> {
    let whole = table.whole.get(text).map(|&t| SharedString::new_static(t));
    whole.or_else(|| fill(table, text).map(Into::into))
}

fn fill(table: &Table, text: &str) -> Option<String> {
    let (gaps, other) = table
        .patterns
        .iter()
        .find_map(|(parts, other)| Some((gaps(text, parts)?, other)))?;
    let mut result = String::new();
    let mut rest: &str = other;
    while let Some((before, after)) = rest.split_once('{') {
        result.push_str(before);
        let Some((number, after)) = after.split_once('}') else {
            break;
        };
        rest = after;
        let index = number.parse::<usize>().ok()?.checked_sub(1)?;
        let gap = *gaps.get(index)?;
        // Such as "3 items". Everything else in a gap can be a name, which never changes.
        let counted = gap.starts_with(|c: char| c.is_ascii_digit());
        let other = counted.then(|| look_up(table, gap)).flatten();
        result.push_str(other.as_deref().unwrap_or(gap));
    }
    result.push_str(rest);
    Some(result)
}

pub fn tr(text: impl Into<SharedString>) -> SharedString {
    let text = text.into();
    let Some(table) = table(CURRENT.get()) else {
        return text;
    };
    look_up(table, &text).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use bcm_core::command::Command;

    use super::*;

    const ALL: [(Language, &str); 2] = [(Language::Sinhala, SINHALA), (Language::Tamil, TAMIL)];

    #[test]
    fn every_command_is_translated_and_no_line_is_wrong() {
        for (language, text) in ALL {
            let used = text
                .lines()
                .filter(|line| !line.is_empty() && !line.starts_with('#'));
            let mut seen = std::collections::HashSet::new();
            for line in used {
                let (english, other) = line.split_once(" = ").unwrap_or_else(|| panic!("{line}"));
                assert!(!other.trim().is_empty() && seen.insert(english), "{line}");
                let gaps = english.matches("{}").count();
                for number in 1..=gaps {
                    assert_eq!(other.matches(&format!("{{{number}}}")).count(), 1, "{line}");
                }
                assert_eq!(
                    other.matches('{').count(),
                    english.matches('{').count(),
                    "{line}"
                );
                // Letters of the language itself, not a copied English text.
                assert!(other.chars().any(|c| c as u32 > 0x0b00), "{line}");
            }
            for command in Command::ALL {
                for title in [command.title(), command.short_title()] {
                    assert!(seen.contains(title), "{language:?}: {title}");
                }
            }
        }
    }

    #[test]
    fn both_languages_have_the_same_texts() {
        let texts = |text| lines(text).map(|(english, _)| english).collect::<Vec<_>>();
        assert_eq!(texts(SINHALA), texts(TAMIL));
    }

    #[test]
    fn names_stay_as_they_are() {
        assert_eq!(tr("Copy"), "Copy");
        for (language, _) in ALL {
            set(language);
            assert_ne!(tr("Copy"), "Copy");
            assert_eq!(tr("No such text"), "No such text");
            assert_eq!(tr("Cannot open a file"), "Cannot open a file");
            assert!(!tr("JPG file").contains("file"));
            // "Cut" and "{1}" are names here.
            for name in ["Cut", "{1} {2}", "a } b"] {
                let text = tr(format!("Rename {name}"));
                assert!(text.contains(name) && !text.contains("Rename"), "{text}");
            }
            let counted = tr("Moved 3 items to the Recycle Bin.");
            assert!(counted.contains('3') && !counted.contains("items"));
        }
        set(Language::English);
    }
}
