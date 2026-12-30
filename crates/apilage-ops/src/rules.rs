// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Finds out what the rules of the user would do in a folder. Planning changes nothing. What
//! was agreed to is looked at again just before it starts, and then goes through the queue as
//! one operation, so that one undo takes everything back. See ADR 0026.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use apilage_core::rules::{Action, Rule};
use apilage_fs::entry::{Entry, local_time};
use apilage_fs::path::root;
use regex::{Regex, RegexBuilder};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

use crate::batch;
use crate::engine::{Change, Failure, Kind, Operation, Outcome, Run, is_taken};
use crate::items::check_name;
use crate::win::{self, Item};

const DAY: i64 = 24 * 60 * 60 * 10_000_000;
const MB: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// To this full path.
    Move(PathBuf),
    /// To this full path in the same folder.
    Rename(PathBuf),
    Recycle,
}

/// What would happen to one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub name: OsString,
    pub size: u64,
    modified: i64,
    /// The position of the rule that fits. Only the first one counts.
    pub rule: usize,
    pub does: Does,
    /// Why it cannot be done. Such a step is shown, but never done.
    pub problem: Option<String>,
    /// Something has the new name already, so there will be a question.
    pub asks: bool,
}

/// Where the files are, and what can be said about it without reading the disk.
pub struct Place<'a> {
    pub folder: &'a Path,
    /// The synced folder of a cloud that `folder` is in. Online files may move inside it.
    pub cloud: Option<&'a Path>,
    /// Now, as a Windows file time.
    pub now: i64,
}

/// Compiled conditions of one rule.
struct Test {
    names: Vec<Regex>,
    endings: Vec<String>,
    before: Option<i64>,
    larger: Option<u64>,
    smaller: Option<u64>,
}

impl Test {
    fn new(rule: &Rule, now: i64) -> Self {
        let names = rule.names.split(';').map(str::trim);
        let names = names.filter(|text| !text.is_empty()).filter_map(|text| {
            let text = regex::escape(text).replace(r"\*", ".*").replace(r"\?", ".");
            // Everything special is escaped, so this works, unless the text is huge.
            let whole = RegexBuilder::new(&format!("^{text}$"))
                .case_insensitive(true)
                .dot_matches_new_line(true)
                .build();
            whole.ok()
        });
        Self {
            names: names.collect(),
            endings: rule.ending_list(),
            before: rule.older_than_days.map(|days| now - i64::from(days) * DAY),
            larger: rule.larger_than_mb.map(|mb| u64::from(mb) * MB),
            smaller: rule.smaller_than_mb.map(|mb| u64::from(mb) * MB),
        }
    }

    fn fits(&self, entry: &Entry, rule: &Rule) -> bool {
        let name = entry.name.to_string_lossy();
        let ending = entry
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase());
        let named = rule.names.trim().is_empty() || self.names.iter().any(|n| n.is_match(&name));
        let ends =
            self.endings.is_empty() || ending.is_some_and(|ending| self.endings.contains(&ending));
        named
            && ends
            && self.before.is_none_or(|before| entry.modified < before)
            && self.larger.is_none_or(|size| entry.size > size)
            && self.smaller.is_none_or(|size| entry.size < size)
    }
}

/// Why a rule cannot be used at all.
pub fn check(rule: &Rule) -> Result<(), String> {
    if !rule.has_condition() {
        return Err(
            "Give at least one condition. Without it, the rule would take all files.".into(),
        );
    }
    match &rule.action {
        Action::Recycle => Ok(()),
        Action::Rename(pattern) if pattern.trim().is_empty() => {
            Err("Type a new name, such as {date} {name}.".into())
        }
        Action::Rename(_) => Ok(()),
        Action::Move(to) => {
            if to.as_os_str().is_empty() {
                return Err("Type the folder where the files should go.".into());
            }
            // `C:x` and `\x` mean different folders at different times.
            if !to.is_absolute() && (to.has_root() || to.to_string_lossy().contains(':')) {
                return Err(
                    "Type a full path such as D:\\Old, or only the name of a subfolder.".into(),
                );
            }
            for part in to.components() {
                match part {
                    Component::Normal(name) => {
                        check_name(name).map_err(|error| error.to_string())?;
                    }
                    Component::Prefix(_) | Component::RootDir => {}
                    Component::CurDir | Component::ParentDir => {
                        return Err("The folder cannot contain . or .. as a name.".into());
                    }
                }
            }
            Ok(())
        }
    }
}

/// Folders of Windows and of programs, where moved files break something.
pub fn is_protected(folder: &Path) -> bool {
    [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ]
    .iter()
    .filter_map(std::env::var_os)
    .any(|place| is_below(folder, Path::new(&place)))
}

/// In the eyes of Windows, where letters are equal in both sizes.
fn is_below(path: &Path, folder: &Path) -> bool {
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    lower(path).starts_with(lower(folder))
}

/// What the rules would do with these entries of the folder, in the order of the rules. Only
/// files are looked at: no folders, no links, nothing hidden and nothing of the system. Reads
/// only whether the new places are free.
pub fn plan(place: &Place, entries: &[Entry], rules: &[Rule]) -> Vec<Step> {
    let never = FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0;
    let files = entries
        .iter()
        .filter(|entry| !entry.is_dir() && !entry.is_link() && entry.attributes & never == 0);
    let active: Vec<(usize, &Rule, Test)> = rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.on && check(rule).is_ok())
        .map(|(at, rule)| (at, rule, Test::new(rule, place.now)))
        .collect();
    let mut found: Vec<Vec<&Entry>> = vec![Vec::new(); active.len()];
    for entry in files {
        let first = active
            .iter()
            .position(|(_, rule, test)| test.fits(entry, rule));
        if let Some(first) = first {
            found[first].push(entry);
        }
    }
    let mut steps = Vec::new();
    for ((at, rule, _), entries) in active.iter().zip(&found) {
        let step = |entry: &Entry, does: Does| Step {
            name: entry.name.clone(),
            size: entry.size,
            modified: entry.modified,
            rule: *at,
            does,
            problem: None,
            asks: false,
        };
        match &rule.action {
            Action::Recycle => {
                steps.extend(entries.iter().map(|entry| step(entry, Does::Recycle)));
            }
            Action::Move(to) => {
                let to = place.folder.join(to);
                steps.extend(entries.iter().map(|entry| {
                    let mut step = step(entry, Does::Move(to.join(&entry.name)));
                    step.problem = moving_problem(place, entry, &to);
                    step
                }));
            }
            Action::Rename(pattern) => {
                let renamed = new_names(entries, pattern);
                steps.extend(entries.iter().zip(renamed).filter_map(|(entry, new)| {
                    let (to, problem) = new;
                    // It has this name already.
                    if entry.name.to_str() == Some(&to) {
                        return None;
                    }
                    let mut step = step(entry, Does::Rename(place.folder.join(to)));
                    step.problem = problem;
                    Some(step)
                }));
            }
        }
    }
    find_clashes(place, entries, &mut steps);
    steps
}

fn moving_problem(place: &Place, entry: &Entry, to: &Path) -> Option<String> {
    if is_below(to, place.folder) && is_below(place.folder, to) {
        return Some("It is in this folder already".into());
    }
    if is_protected(to) {
        return Some("Folders of Windows and of programs are left alone".into());
    }
    // Leaving the synced folder would download the file first.
    let stays = is_below(to, place.folder) || place.cloud.is_some_and(|cloud| is_below(to, cloud));
    let same_drive = root(to).is_some() && root(to) == root(place.folder);
    if entry.is_online_only() && !(stays && same_drive) {
        return Some("It is only online, and would be downloaded".into());
    }
    None
}

/// New names from the pattern, each with what is wrong with it.
fn new_names(entries: &[&Entry], pattern: &str) -> Vec<(String, Option<String>)> {
    let items: Vec<batch::Item> = entries
        .iter()
        .map(|entry| {
            let [year, month, day, ..] = local_time(entry.modified).unwrap_or_default();
            batch::Item {
                name: entry.name.to_string_lossy().into_owned(),
                folder: false,
                date: format!("{year:04}-{month:02}-{day:02}"),
            }
        })
        .collect();
    let rules = batch::Rules {
        pattern: pattern.trim().to_owned(),
        ..Default::default()
    };
    // Clashes are looked for later, among the steps of all rules.
    let planned = batch::plan(&items, &rules, &HashSet::new()).unwrap_or_default();
    entries
        .iter()
        .zip(planned)
        .map(|(entry, plan)| match entry.name.to_str() {
            Some(_) => (plan.to, plan.problem),
            None => (plan.to, Some("This name cannot be written as text".into())),
        })
        .collect()
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn find_clashes(place: &Place, entries: &[Entry], steps: &mut [Step]) {
    let here: HashSet<String> = entries
        .iter()
        .map(|entry| key(&place.folder.join(&entry.name)))
        .collect();
    let mut wanted: HashMap<String, usize> = HashMap::new();
    for step in steps.iter() {
        if let Does::Move(to) | Does::Rename(to) = &step.does {
            *wanted.entry(key(to)).or_default() += 1;
        }
    }
    for step in steps.iter_mut().filter(|step| step.problem.is_none()) {
        let from = key(&place.folder.join(&step.name));
        match &step.does {
            Does::Move(to) | Does::Rename(to) if wanted[&key(to)] > 1 => {
                step.problem = Some("Two items would get this name".into());
            }
            // Only the letters change between large and small.
            Does::Rename(to) if key(to) == from => {}
            Does::Rename(to) if here.contains(&key(to)) => {
                step.problem = Some("Something else has this name".into());
            }
            Does::Move(to) => step.asks = to.symlink_metadata().is_ok(),
            Does::Rename(_) | Does::Recycle => {}
        }
    }
}

/// What is really done, from steps that the user has agreed to.
#[derive(Debug, Default)]
pub struct Work {
    /// Moves and new names, as one operation.
    pub operation: Option<Operation>,
    /// For the Recycle Bin, after the operation.
    pub recycle: Vec<PathBuf>,
    /// Files that are not as they were in the preview any more. Nothing happens to them.
    pub changed: Vec<PathBuf>,
}

/// Looks at every file again. Only what is exactly as in the preview is touched.
pub fn prepare(folder: &Path, steps: &[Step]) -> Work {
    let mut work = Work::default();
    let (mut sources, mut targets) = (Vec::new(), Vec::new());
    for step in steps.iter().filter(|step| step.problem.is_none()) {
        let path = folder.join(&step.name);
        let same = Item::look(&path).is_ok_and(|item| {
            let (size, modified) = (item.identity.size, item.identity.modified);
            !item.is_dir() && !item.link && (size, modified) == (step.size, step.modified)
        });
        match &step.does {
            _ if !same => work.changed.push(path),
            Does::Recycle => work.recycle.push(path),
            Does::Move(to) | Does::Rename(to) => {
                sources.push(path);
                targets.push(to.clone());
            }
        }
    }
    if !sources.is_empty() {
        work.operation = Some(Operation {
            targets,
            ..Operation::new(Kind::Move, sources, folder.to_owned())
        });
    }
    work
}

impl Run<'_> {
    /// Moves a file to a full path. Its folder is made if it is not there yet.
    pub(crate) fn transfer_to(&mut self, source: &Path, target: &Path) -> Outcome<()> {
        if Item::look(source)?.is_dir() {
            return Err(Failure::Item("rules move only files".into()));
        }
        let folder = target.parent().unwrap_or(target);
        // Links in the way are followed, as they are when the user opens them.
        let missing = folder.ancestors().take_while(|folder| !folder.is_dir());
        let missing: Vec<PathBuf> = missing.map(Path::to_owned).collect();
        for folder in missing.into_iter().rev() {
            match win::create_folder(&folder) {
                Ok(()) => self.report.changes.push(Change::CreatedFolder(folder)),
                // Another program was faster. A file in the way is noticed by the move.
                Err(error) if is_taken(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.transfer(source, target)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use apilage_fs::entry::now_and_midnight;
    use apilage_fs::walk::read;

    use super::*;
    use crate::control::Control;
    use crate::engine::{Choice, Options, Report, run};

    const FOLDER: &str = r"C:\Users\x\Downloads";
    const NOW: i64 = 1000 * DAY;
    const RECALL: u32 = 0x0040_0000;

    fn file(name: &str, days: i64, size: u64) -> Entry {
        Entry {
            name: name.into(),
            attributes: 0x20,
            reparse_tag: 0,
            size,
            modified: NOW - days * DAY,
            created: 0,
        }
    }

    fn at(folder: &Path) -> Place<'_> {
        Place {
            folder,
            cloud: None,
            now: NOW,
        }
    }

    fn to(folder: &str) -> Action {
        Action::Move(folder.into())
    }

    fn names(steps: &[Step]) -> Vec<&str> {
        steps
            .iter()
            .map(|step| step.name.to_str().unwrap())
            .collect()
    }

    fn found(entries: &[Entry], rule: Rule) -> Vec<String> {
        let steps = plan(&at(Path::new(FOLDER)), entries, &[rule]);
        names(&steps).into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn every_condition_has_to_fit() {
        let entries = [
            file("old.zip", 31, 5 * MB),
            file("new.ZIP", 29, 5 * MB),
            file("old.txt", 31, 0),
            file("IMG_1 (2).jpg", 400, 2 * MB + 1),
            file("img_20.jpeg", 1, 2 * MB),
            file("zip", 99, 1),
        ];
        let rule = |change: &dyn Fn(&mut Rule)| {
            let mut rule = Rule {
                action: to("Archives"),
                ..Default::default()
            };
            change(&mut rule);
            found(&entries, rule)
        };
        assert_eq!(
            rule(&|rule| rule.endings = ".zip".into()),
            ["old.zip", "new.ZIP"]
        );
        let both = rule(&|rule| {
            rule.endings = "zip".into();
            rule.older_than_days = Some(30);
        });
        assert_eq!(both, ["old.zip"]);
        assert_eq!(
            rule(&|rule| rule.names = "img_*".into()),
            ["IMG_1 (2).jpg", "img_20.jpeg"]
        );
        assert_eq!(
            rule(&|rule| rule.names = "img_?.jpg; old.t*".into()),
            ["old.txt"]
        );
        assert_eq!(
            rule(&|rule| rule.names = "IMG_1 (2).jpg".into()),
            ["IMG_1 (2).jpg"]
        );
        assert_eq!(
            rule(&|rule| rule.larger_than_mb = Some(2)),
            ["old.zip", "new.ZIP", "IMG_1 (2).jpg"]
        );
        assert_eq!(
            rule(&|rule| rule.smaller_than_mb = Some(1)),
            ["old.txt", "zip"]
        );
        // A dot is a dot, and without a condition nothing happens.
        assert!(rule(&|rule| rule.names = "old?zi.".into()).is_empty());
        assert!(rule(&|_| {}).is_empty());
        assert!(rule(&|rule| (rule.names, rule.on) = ("*".into(), false)).is_empty());
    }

    #[test]
    fn only_usual_files_are_touched_and_the_first_rule_wins() {
        let odd = |attributes: u32, tag: u32| Entry {
            attributes,
            reparse_tag: tag,
            ..file("odd.zip", 99, 1)
        };
        let entries = [
            file("a.zip", 99, 1),
            // A folder, a link, something hidden and something of the system.
            odd(0x10, 0),
            odd(0x400, 0xa000_000c),
            odd(0x22, 0),
            odd(0x24, 0),
        ];
        let rules = [
            Rule {
                endings: "txt".into(),
                action: Action::Recycle,
                ..Default::default()
            },
            Rule {
                endings: "zip".into(),
                action: to("First"),
                ..Default::default()
            },
            Rule {
                names: "*".into(),
                action: Action::Recycle,
                ..Default::default()
            },
        ];
        let steps = plan(&at(Path::new(FOLDER)), &entries, &rules);
        assert_eq!((names(&steps), steps[0].rule), (vec!["a.zip"], 1));
        let target = Path::new(FOLDER).join(r"First\a.zip");
        assert_eq!(steps[0].does, Does::Move(target));
    }

    #[test]
    fn online_files_are_never_downloaded() {
        let online = Entry {
            attributes: RECALL,
            ..file("a.zip", 1, 9)
        };
        let cloud = Path::new(r"C:\Users\x\OneDrive");
        let folder = cloud.join("Downloads");
        let place = Place {
            cloud: Some(cloud),
            ..at(&folder)
        };
        let problem = |action: Action| {
            let rule = Rule {
                endings: "zip".into(),
                action,
                ..Default::default()
            };
            let steps = plan(&place, std::slice::from_ref(&online), &[rule]);
            steps[0].problem.is_some()
        };
        assert!(!problem(to("Archives")));
        assert!(!problem(to(r"c:\users\X\OneDrive\Old")));
        assert!(problem(to(r"C:\Users\x\Old")));
        assert!(problem(to(r"Q:\Old")));
        assert!(!problem(Action::Rename("{name} old".into())));
    }

    #[test]
    fn what_cannot_work_is_said_before() {
        let rule = |action: Action| Rule {
            names: "*".into(),
            action,
            ..Default::default()
        };
        for bad in [
            "",
            "..",
            r"a\..\..\b",
            "C:x",
            r"\x",
            "a|b",
            "NUL",
            r"C:\a\b?",
        ] {
            assert!(check(&rule(to(bad))).is_err(), "{bad}");
        }
        for good in ["Archives", r"Old\2026", r"D:\Old", r"\\server\share\Old"] {
            assert!(check(&rule(to(good))).is_ok(), "{good}");
        }
        assert!(check(&rule(Action::Rename(" ".into()))).is_err());
        assert!(check(&Rule::default()).is_err());

        let entries = [file("a.txt", 1, 1), file("b.txt", 1, 1), file("c.md", 1, 1)];
        let place = at(Path::new(FOLDER));
        let steps = |rule| plan(&place, &entries, &[rule]);
        // Both would be "same.txt". A name that is taken here is a problem, too.
        let same = steps(rule(Action::Rename("same".into())));
        let problems: Vec<bool> = same.iter().map(|step| step.problem.is_some()).collect();
        assert_eq!(problems, [true, true, false]);
        let taken = Rule {
            names: "a*".into(),
            ..rule(Action::Rename("b".into()))
        };
        assert!(steps(taken)[0].problem.is_some());
        // Nothing changes, so there is no step. Other letters are a change.
        assert!(steps(rule(Action::Rename("{name}".into()))).is_empty());
        let upper = Rule {
            names: "a*".into(),
            ..rule(Action::Rename("A".into()))
        };
        assert_eq!(steps(upper)[0].problem, None);
        assert!(steps(rule(to(FOLDER)))[0].problem.is_some());
        let windows = std::env::var("SystemRoot").unwrap();
        assert!(steps(rule(to(&windows)))[0].problem.is_some());
        assert!(is_protected(&Path::new(&windows).join("System32")));
        assert!(!is_protected(Path::new(FOLDER)));
    }

    /// Runs the work in a temporary folder, and answers every question in the same way.
    fn done(work: &Work, journals: &Path, choice: Choice) -> Report {
        let operation = work.operation.as_ref().unwrap();
        let guard = std::env::temp_dir();
        assert!(
            operation
                .sources
                .iter()
                .all(|path| path.starts_with(&guard))
        );
        let mut ask = |_: &crate::Conflict| choice;
        run(
            operation,
            journals,
            &Control::default(),
            &mut ask,
            &Options::default(),
        )
        .unwrap()
    }

    fn tree(folder: &Path) -> Vec<(String, String)> {
        let mut all = Vec::new();
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            if entry.path().is_dir() {
                let inside = tree(&entry.path()).into_iter();
                all.extend(inside.map(|(path, text)| (format!("{name}/{path}"), text)));
            } else {
                all.push((name, fs::read_to_string(entry.path()).unwrap()));
            }
        }
        all.sort();
        all
    }

    #[test]
    fn a_run_moves_and_renames_and_one_undo_takes_it_back() {
        let guard = tempfile::tempdir().unwrap();
        let folder = guard.path().join("from");
        let journals = guard.path().join("journals");
        fs::create_dir_all(folder.join("Old")).unwrap();
        for name in ["a.zip", "b.zip", "සිංහල.log", "keep.txt", "x.tmp"] {
            fs::write(folder.join(name), name).unwrap();
        }
        fs::write(folder.join("Old/b.zip"), "older").unwrap();
        let before = tree(&folder);
        let rules = [
            Rule {
                endings: "zip".into(),
                action: to("Old"),
                ..Default::default()
            },
            Rule {
                endings: "log".into(),
                action: to(r"Logs\2026"),
                ..Default::default()
            },
            Rule {
                names: "keep*".into(),
                action: Action::Rename("{name} {n:01}".into()),
                ..Default::default()
            },
            Rule {
                endings: "tmp".into(),
                action: Action::Recycle,
                ..Default::default()
            },
        ];
        let place = Place {
            now: now_and_midnight().0,
            ..at(&folder)
        };
        let steps = plan(&place, &read(&folder).unwrap(), &rules);
        assert_eq!(steps.len(), 5);
        let asks: Vec<&Step> = steps.iter().filter(|step| step.asks).collect();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].name, "b.zip");
        // Looking and planning has changed nothing.
        assert_eq!(tree(&folder), before);

        let work = prepare(&folder, &steps);
        assert_eq!(work.recycle, [folder.join("x.tmp")]);
        assert!(work.changed.is_empty());
        let report = done(&work, &journals, Choice::KeepBoth);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        let after: Vec<String> = tree(&folder).into_iter().map(|(name, _)| name).collect();
        let expected = [
            "Logs/2026/සිංහල.log",
            "Old/a.zip",
            "Old/b (2).zip",
            "Old/b.zip",
            "keep 01.txt",
            "x.tmp",
        ];
        assert_eq!(after, expected);
        let older = fs::read_to_string(folder.join("Old/b.zip")).unwrap();
        assert_eq!(older, "older");

        let mut nobody = |_: &crate::Conflict| Choice::Cancel;
        let undo = Operation::undoing(report.changes);
        let back = run(
            &undo,
            &journals,
            &Control::default(),
            &mut nobody,
            &Options::default(),
        );
        let back = back.unwrap();
        assert!(
            back.failed.is_empty() && back.remaining.is_empty(),
            "{back:?}"
        );
        // The folders that were made are empty now, and go to the Recycle Bin as a whole.
        assert_eq!(back.unwanted, [folder.join("Logs")]);
        assert_eq!(tree(&folder), before);
        assert_eq!(fs::read_dir(&journals).unwrap().count(), 0);
    }

    #[test]
    fn a_file_that_changed_since_the_preview_is_left_alone() {
        let guard = tempfile::tempdir().unwrap();
        let folder = guard.path();
        for name in ["a.zip", "b.zip", "c.zip"] {
            fs::write(folder.join(name), name).unwrap();
        }
        let rules = [Rule {
            endings: "zip".into(),
            action: to("Old"),
            ..Default::default()
        }];
        let place = Place {
            now: now_and_midnight().0,
            ..at(folder)
        };
        let steps = plan(&place, &read(folder).unwrap(), &rules);
        fs::write(folder.join("a.zip"), "still being downloaded").unwrap();
        fs::remove_file(folder.join("b.zip")).unwrap();
        let work = prepare(folder, &steps);
        assert_eq!(work.changed, [folder.join("a.zip"), folder.join("b.zip")]);
        assert_eq!(work.operation.unwrap().sources, [folder.join("c.zip")]);
    }

    #[test]
    fn a_skipped_file_and_a_file_in_the_way_of_a_folder_lose_nothing() {
        let guard = tempfile::tempdir().unwrap();
        let folder = guard.path().join("from");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.zip"), "a").unwrap();
        // A file has the name of the folder.
        fs::write(folder.join("Old"), "in the way").unwrap();
        let rules = [Rule {
            endings: "zip".into(),
            action: to("Old"),
            ..Default::default()
        }];
        let before = tree(&folder);
        let steps = plan(&at(&folder), &read(&folder).unwrap(), &rules);
        let work = prepare(&folder, &steps);
        let report = done(&work, &guard.path().join("journals"), Choice::Skip);
        assert_eq!((report.failed.len(), report.changes.len()), (1, 0));
        assert_eq!(tree(&folder), before);
    }
}
