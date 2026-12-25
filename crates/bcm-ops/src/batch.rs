// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Renames many items of one folder by rules. Planning reads no disk, so it can run while the
//! user types.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;

use regex::{NoExpand, Regex, RegexBuilder};

use crate::Change;
use crate::items::{self, check_name};
use crate::win;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Letters {
    #[default]
    Keep,
    Lower,
    Upper,
    /// The first letter of every word is a capital.
    Title,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    /// The new name. `{name}` is the name after replacing, `{n:01}` a number that starts at 1
    /// with at least two digits, and `{date}` the day of the last change.
    pub pattern: String,
    pub find: String,
    pub replace: String,
    /// `find` is a regular expression, and `$1` in `replace` its first group.
    pub regex: bool,
    pub letters: Letters,
    /// Applies the rules to the ending too. Otherwise `.jpg` stays as it is.
    pub ending: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            pattern: "{name}".into(),
            find: String::new(),
            replace: String::new(),
            regex: false,
            letters: Letters::Keep,
            ending: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub folder: bool,
    /// Such as `2026-12-25`.
    pub date: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub from: String,
    pub to: String,
    pub problem: Option<String>,
}

fn title(text: &str) -> String {
    let mut start = true;
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match (c.is_alphanumeric() || c == '\'', start) {
            (true, true) => result.extend(c.to_uppercase()),
            (true, false) => result.extend(c.to_lowercase()),
            (false, _) => result.push(c),
        }
        start = !(c.is_alphanumeric() || c == '\'');
    }
    result
}

/// Fills in the pattern. Unknown words in braces stay as they are.
fn fill(pattern: &str, name: &str, date: &str, index: usize) -> String {
    let mut result = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        result += &rest[..open];
        rest = &rest[open..];
        let Some(close) = rest.find('}') else {
            break;
        };
        let word = &rest[1..close];
        let number = word.strip_prefix('n').and_then(|start| match start {
            "" => Some((1, 1)),
            start => {
                let digits = start.strip_prefix(':')?;
                let all = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
                Some((all.then(|| digits.parse::<u64>().ok())??, digits.len()))
            }
        });
        match (word, number) {
            ("name", _) => result += name,
            ("date", _) => result += date,
            (_, Some((start, width))) => {
                let number = start.saturating_add(index as u64);
                result += &format!("{number:0width$}");
            }
            _ => result += &rest[..=close],
        }
        rest = &rest[close + 1..];
    }
    result + rest
}

/// The new names in the order of the items. `others` are the lower-case names of all items in
/// the folder that are not renamed.
pub fn plan(
    items: &[Item],
    rules: &Rules,
    others: &HashSet<String>,
) -> Result<Vec<Planned>, String> {
    let find = match rules.find.as_str() {
        "" => None,
        text => {
            let text = match rules.regex {
                true => text.to_owned(),
                false => regex::escape(text),
            };
            let built: Result<Regex, _> = RegexBuilder::new(&text).case_insensitive(true).build();
            Some(built.map_err(|_| "This regular expression is not complete".to_owned())?)
        }
    };
    let mut plans: Vec<Planned> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let (stem, ending) = match item.name.rfind('.') {
                Some(dot) if dot > 0 && !item.folder && !rules.ending => item.name.split_at(dot),
                _ => (item.name.as_str(), ""),
            };
            let replaced = match (&find, rules.regex) {
                (None, _) => stem.into(),
                (Some(find), true) => find.replace_all(stem, rules.replace.as_str()),
                (Some(find), false) => find.replace_all(stem, NoExpand(&rules.replace)),
            };
            let filled = fill(&rules.pattern, &replaced, &item.date, index);
            let to = match rules.letters {
                Letters::Keep => filled,
                Letters::Lower => filled.to_lowercase(),
                Letters::Upper => filled.to_uppercase(),
                Letters::Title => title(&filled),
            } + ending;
            Planned {
                from: item.name.clone(),
                problem: check_name(OsStr::new(&to)).err().map(|e| e.to_string()),
                to,
            }
        })
        .collect();
    find_clashes(&mut plans, others);
    Ok(plans)
}

/// The same for names that come from somewhere else, one for each item.
pub fn plan_names(items: &[Item], names: &[String], others: &HashSet<String>) -> Vec<Planned> {
    let mut plans: Vec<Planned> = items
        .iter()
        .zip(names)
        .map(|(item, to)| Planned {
            from: item.name.clone(),
            to: to.clone(),
            problem: check_name(OsStr::new(to)).err().map(|e| e.to_string()),
        })
        .collect();
    find_clashes(&mut plans, others);
    plans
}

fn find_clashes(plans: &mut [Planned], others: &HashSet<String>) {
    let mut wanted: HashMap<String, usize> = HashMap::new();
    for plan in plans.iter() {
        *wanted.entry(plan.to.to_lowercase()).or_default() += 1;
    }
    for plan in plans.iter_mut() {
        let name = plan.to.to_lowercase();
        if plan.problem.is_none() && wanted.get(&name).is_some_and(|count| *count > 1) {
            plan.problem = Some("Two items would get this name".into());
        } else if plan.problem.is_none() && others.contains(&name) {
            plan.problem = Some("Something else has this name".into());
        }
    }
}

/// Renames in an order in which every name is free when it is needed. Names that go in a circle
/// need one more step. Returns the changes, which can be undone, and what did not work.
pub fn apply(folder: &Path, plans: &[Planned]) -> (Vec<Change>, Vec<String>) {
    let mut changes = Vec::new();
    let mut problems = Vec::new();
    let mut left: Vec<(String, String)> = plans
        .iter()
        .filter(|plan| plan.from != plan.to && plan.problem.is_none())
        .map(|plan| (plan.from.clone(), plan.to.clone()))
        .collect();
    let mut rename = |from: &str, to: &str| {
        let (from, to) = (folder.join(from), folder.join(to));
        win::rename(&from, &to).map_err(items::ItemError::from)?;
        changes.push(Change::Moved { from, to });
        Ok::<_, items::ItemError>(())
    };
    while !left.is_empty() {
        let taken: HashSet<String> = left.iter().map(|(from, _)| from.to_lowercase()).collect();
        let (free, blocked): (Vec<_>, Vec<_>) = left.into_iter().partition(|(from, to)| {
            let to = to.to_lowercase();
            to == from.to_lowercase() || !taken.contains(&to)
        });
        left = blocked;
        if free.is_empty() {
            // Only circles are left. One item steps aside.
            let (from, to) = left.remove(0);
            let aside = format!(".bcm-r{:x}-{}.part", std::process::id(), left.len());
            match rename(&from, &aside) {
                Ok(()) => left.push((aside, to)),
                Err(error) => problems.push(format!("{from}: {error}")),
            }
            continue;
        }
        for (from, to) in free {
            if let Err(error) = rename(&from, &to) {
                problems.push(format!("{from}: {error}"));
            }
        }
    }
    (changes, problems)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn items(names: &[&str]) -> Vec<Item> {
        let item = |name: &&str| Item {
            name: (*name).into(),
            folder: false,
            date: "2026-12-25".into(),
        };
        names.iter().map(item).collect()
    }

    fn names(given: &[&str], rules: &Rules) -> Vec<String> {
        let plans = plan(&items(given), rules, &HashSet::new()).unwrap();
        plans.into_iter().map(|plan| plan.to).collect()
    }

    #[test]
    fn rules_change_names_but_keep_endings() {
        let rules = Rules {
            pattern: "{date} {name} {n:08}".into(),
            find: "img_".into(),
            replace: "$1 ".into(),
            letters: Letters::Title,
            ..Default::default()
        };
        assert_eq!(
            names(&["IMG_beach day.JPG", "a.tar.gz"], &rules),
            ["2026-12-25 $1 Beach Day 08.JPG", "2026-12-25 A.Tar 09.gz"]
        );
        let rules = Rules {
            find: r"(\d+)-(\d+)".into(),
            replace: "$2.$1".into(),
            regex: true,
            ending: true,
            letters: Letters::Upper,
            ..Default::default()
        };
        assert_eq!(names(&["x 10-20.txt"], &rules), ["X 20.10.TXT"]);
        let odd = Rules {
            pattern: "{x} {n:} {name".into(),
            ..Default::default()
        };
        assert_eq!(names(&["a"], &odd), ["{x} {n:} {name"]);
        let broken = Rules {
            find: "(".into(),
            regex: true,
            ..Default::default()
        };
        assert!(plan(&items(&["a"]), &broken, &HashSet::new()).is_err());
    }

    #[test]
    fn problems_are_found_before_anything_is_renamed() {
        let same = Rules {
            pattern: "same".into(),
            ..Default::default()
        };
        let plans = plan(
            &items(&["a.txt", "b.TXT", "c.md"]),
            &same,
            &["same.md".into()].into(),
        );
        let problems: Vec<bool> = plans.unwrap().iter().map(|p| p.problem.is_some()).collect();
        assert_eq!(problems, [true, true, true]);
        let bad = Rules {
            pattern: "a:b".into(),
            ..Default::default()
        };
        assert!(
            plan(&items(&["a"]), &bad, &HashSet::new()).unwrap()[0]
                .problem
                .is_some()
        );
    }

    #[test]
    fn chains_circles_and_letters_are_renamed_without_loss() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let moves = [
            ("1", "2"),
            ("2", "3"),
            ("a", "b"),
            ("b", "a"),
            ("x", "X"),
            ("missing", "other"),
        ];
        for (from, _) in &moves[..5] {
            fs::write(folder.join(from), from).unwrap();
        }
        let plans: Vec<Planned> = moves
            .iter()
            .map(|(from, to)| Planned {
                from: (*from).into(),
                to: (*to).into(),
                problem: None,
            })
            .collect();
        let (changes, problems) = apply(folder, &plans);
        assert_eq!((changes.len(), problems.len()), (6, 1));
        let mut found: Vec<(String, String)> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                (name, fs::read_to_string(path).unwrap())
            })
            .collect();
        found.sort();
        let expected = [("2", "1"), ("3", "2"), ("X", "x"), ("a", "b"), ("b", "a")];
        let expected = expected.map(|(name, text)| (name.to_owned(), text.to_owned()));
        assert_eq!(found, expected);
    }
}
