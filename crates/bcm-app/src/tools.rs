// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Dialogs of the smaller power tools.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bcm_fs::entry::{Entry, local_time};
use bcm_ops::batch::{self, Letters, Rules};
use bcm_ops::compare::{self, Do};
use bcm_ops::diff::{self, Pair};
use bcm_ops::hash::{self, Algorithm};
use bcm_ops::items::{move_to_free_name, part_name};
use bcm_ops::{Change, Control, duplicates, sizes, split};
use bcm_plugin::Abilities;
use bcm_search::content::read_text;
use gpui::{ClipboardItem, Context, SharedString, Window};

use crate::archives::files_text;
use crate::browser::{Browser, Overlay, Pane};
use crate::form::{Answers, Ask, Tone};
use crate::history::Action;
use crate::images::{self, Turn};
use crate::operations::items_text;
use crate::pages::{Comparison, Diff, Duplicates, Lines, Page, Space, sync_summary};
use crate::tab::name_of;

/// Lines of the live preview of new names.
const SHOWN: usize = 8;

fn rules(answers: &Answers) -> Rules {
    let letters = [
        Letters::Keep,
        Letters::Lower,
        Letters::Upper,
        Letters::Title,
    ];
    Rules {
        pattern: answers.text(0).to_owned(),
        find: answers.text(1).to_owned(),
        replace: answers.text(2).to_owned(),
        letters: letters[answers.choice(3).min(3)],
        regex: answers.on(4),
        ending: answers.on(5),
    }
}

type Answered<T> = Vec<(String, Result<T, String>)>;

/// What every plugin in the folder answers. `None` is for a plugin that does something else.
/// Fails without a reason if there are none.
fn ask_all<T>(
    folder: &Path,
    control: &Control,
    ask: impl Fn(&[u8], Abilities) -> Option<Result<T, String>>,
) -> Result<Answered<T>, Option<std::io::Error>> {
    std::fs::create_dir_all(folder)?;
    let mut answers = Vec::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)?
        .map(|file| file.map(|file| file.path()))
        .collect::<Result<_, _>>()?;
    files.retain(|file| {
        file.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("wasm"))
    });
    if files.is_empty() {
        return Err(None);
    }
    files.sort();
    let any = !files.is_empty();
    for file in files {
        if control.is_cancelled() {
            return Ok(Vec::new());
        }
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        let read = || {
            if std::fs::metadata(&file).map_err(|e| e.to_string())?.len() > bcm_plugin::LARGEST_FILE
            {
                return Err("this file is too large for a plugin".to_owned());
            }
            let plugin = std::fs::read(&file).map_err(|error| error.to_string())?;
            let abilities = bcm_plugin::abilities(&plugin).map_err(|error| error.to_string())?;
            ask(&plugin, abilities).transpose()
        };
        let answer = match read() {
            Ok(Some(answer)) => Ok(answer),
            Ok(None) => continue,
            Err(error) => Err(format!("{name}: {error}")),
        };
        answers.push((name.into_owned(), answer));
    }
    match any && answers.is_empty() {
        true => Err(None),
        false => Ok(answers),
    }
}

/// The contents for a report. Files that are only online are not downloaded for it.
fn contents(folder: &Path, entries: &[Entry]) -> Result<Vec<Vec<u8>>, String> {
    let read = |entry: &Entry| !entry.is_dir() && !entry.is_link();
    let total: u64 = entries.iter().filter(|e| read(e)).map(|e| e.size).sum();
    if total > bcm_plugin::MOST_CONTENT {
        let most = bcm_plugin::MOST_CONTENT >> 20;
        return Err(format!("select files with less than {most} MB together"));
    }
    if entries
        .iter()
        .any(|entry| read(entry) && entry.is_online_only())
    {
        return Err("some of the files are only online".to_owned());
    }
    let mut contents = Vec::new();
    for entry in entries {
        let mut content = Vec::new();
        if read(entry) {
            use std::io::Read;
            let path = folder.join(&entry.name);
            let file = bcm_fs::path::open_without_download(&path).map_err(|e| e.to_string())?;
            // It may have grown since it was listed.
            let most = bcm_plugin::MOST_CONTENT;
            file.take(most)
                .read_to_end(&mut content)
                .map_err(|e| e.to_string())?;
        }
        contents.push(content);
    }
    Ok(contents)
}

/// A new file with a free name. Nothing is replaced.
fn save_report(folder: &Path, plugin: &str, text: &str) -> Result<PathBuf, String> {
    let part = folder.join(part_name('t'));
    let problem = |error: std::io::Error| error.to_string();
    let mut file = std::fs::File::create_new(&part).map_err(problem)?;
    let written = std::io::Write::write_all(&mut file, text.replace('\n', "\r\n").as_bytes());
    drop(file);
    let name = OsString::from(format!("Report of {plugin}.txt"));
    let moved = written
        .map_err(problem)
        .and_then(|()| move_to_free_name(&part, folder, &name).map_err(|e| e.to_string()));
    if moved.is_err() {
        // Made above, so it is ours.
        let _ = std::fs::remove_file(&part);
    }
    moved
}

fn outlook(plans: Result<Vec<batch::Planned>, String>) -> Vec<(String, Tone)> {
    let plans = match plans {
        Ok(plans) => plans,
        Err(problem) => return vec![(problem, Tone::Problem)],
    };
    let bad = plans.iter().filter(|plan| plan.problem.is_some()).count();
    // Problems first, because they stop the whole rename.
    let (problems, good): (Vec<_>, Vec<_>) = plans.iter().partition(|plan| plan.problem.is_some());
    let mut lines: Vec<(String, Tone)> = problems
        .into_iter()
        .chain(good)
        .take(SHOWN)
        .map(|plan| match &plan.problem {
            Some(problem) => (
                format!("{} \u{2192} {}  ({problem})", plan.from, plan.to),
                Tone::Problem,
            ),
            None if plan.from == plan.to => (format!("{} stays", plan.from), Tone::Quiet),
            None => (format!("{} \u{2192} {}", plan.from, plan.to), Tone::Normal),
        })
        .collect();
    let changed = plans.iter().filter(|plan| plan.from != plan.to).count();
    lines.push(match bad {
        0 => (
            format!("{} will be renamed.", items_text(changed)),
            Tone::Quiet,
        ),
        bad => (
            format!("{} cannot be renamed.", items_text(bad)),
            Tone::Problem,
        ),
    });
    lines
}

/// The selected items, and the lower-case names of all others in the folder.
type Renamed = (Vec<batch::Item>, HashSet<String>);

impl Browser {
    /// What is selected, for giving new names. `None`, with a message, if that is impossible.
    fn renamed_items(&mut self) -> Option<Renamed> {
        let tab = self.tab();
        let marked: Vec<_> = tab.marked_entries().collect();
        let mut items = Vec::new();
        for entry in &marked {
            let Some(name) = entry.name.to_str() else {
                self.message = Some("A name here cannot be edited as text.".into());
                return None;
            };
            let [year, month, day, ..] = local_time(entry.modified).unwrap_or_default();
            items.push(batch::Item {
                name: name.to_owned(),
                folder: entry.is_dir(),
                date: format!("{year:04}-{month:02}-{day:02}"),
            });
        }
        let chosen: HashSet<_> = marked.iter().map(|entry| &entry.name).collect();
        let others: HashSet<String> = tab
            .entries
            .iter()
            .filter(|entry| !chosen.contains(&entry.name))
            .map(|entry| entry.name.to_string_lossy().to_lowercase())
            .collect();
        Some((items, others))
    }

    /// Renames all selected items by a pattern, with a live preview.
    pub fn ask_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.tab().path.clone();
        let Some(items) = self.renamed_items() else {
            return;
        };
        let shared = std::rc::Rc::new(items);
        let seen = shared.clone();
        let choices = ["As they are", "lower case", "UPPER CASE", "Title Case"];
        self.ask(
            format!("Rename {}", items_text(shared.0.len())),
            vec!["In the new name: {name}, {n}, {n:001} and {date}.".into()],
            vec![
                Ask::Text {
                    label: "New name",
                    start: "{name}".into(),
                },
                Ask::Text {
                    label: "Find in the old name",
                    start: String::new(),
                },
                Ask::Text {
                    label: "Replace it with",
                    start: String::new(),
                },
                Ask::Choice {
                    label: "Letters",
                    options: choices.map(str::to_owned).to_vec(),
                    start: 0,
                },
                Ask::Switch {
                    label: "Find with a regular expression",
                    start: false,
                },
                Ask::Switch {
                    label: "Also change the ending, such as .jpg",
                    start: false,
                },
            ],
            "Rename",
            window,
            cx,
            move |this, answers, window, cx| {
                let plans = batch::plan(&shared.0, &rules(answers), &shared.1)?;
                this.rename_all(folder.clone(), plans, window, cx)
            },
        );
        self.show_outlook(move |answers| outlook(batch::plan(&seen.0, &rules(answers), &seen.1)));
    }

    /// Does what the preview has shown. It can be undone.
    fn rename_all(
        &mut self,
        folder: PathBuf,
        plans: Vec<batch::Planned>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if plans.iter().any(|plan| plan.problem.is_some()) {
            return Err("Some names do not work yet. Nothing was renamed.".into());
        }
        let place = folder.clone();
        // A swap of two names needs three steps, so the steps say nothing.
        let count = plans.iter().filter(|plan| plan.from != plan.to).count();
        let work = move || (batch::apply(&folder, &plans), folder);
        self.ask_disk(&place, work, window, cx, move |this, done, _, cx| {
            let ((changes, problems), folder) = done;
            this.message = Some(match problems.first() {
                None => format!("Renamed {}.", items_text(count)).into(),
                Some(first) => {
                    format!("{} not renamed: {first}.", items_text(problems.len())).into()
                }
            });
            this.remember(
                Action {
                    changes,
                    ..Default::default()
                },
                cx,
            );
            this.refresh(&[folder], cx);
        });
        Ok(())
    }

    /// Asks all plugins for new names, and shows what they suggest.
    pub fn ask_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab();
        let folder = tab.path.clone();
        if tab.marked.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        let details: Vec<_> = tab
            .marked_entries()
            .map(|entry| (entry.size, crate::format::date(entry.modified)))
            .collect();
        let Some((items, others)) = self.renamed_items() else {
            return;
        };
        let given: Vec<bcm_plugin::Item> = items
            .iter()
            .zip(details)
            .map(|(item, (size, modified))| bcm_plugin::Item {
                name: item.name.clone(),
                is_folder: item.folder,
                size,
                modified,
            })
            .collect();
        let place = self.data_folder.join("Plugins");
        let title = format!("Rename {} with a plugin", items_text(items.len()));
        self.run_task(
            "Asking the plugins",
            None,
            window,
            cx,
            move |control| {
                let ask = |plugin: &[u8], can: Abilities| {
                    let names = can.renames.then(|| bcm_plugin::suggest(plugin, &given));
                    names.map(|names| names.map_err(|error| error.to_string()))
                };
                ask_all(&place, control, ask).map_err(|error| (place, error))
            },
            move |this, answers, window, cx| {
                let answers = match answers {
                    Ok(answers) if answers.is_empty() => return,
                    Ok(answers) => answers,
                    Err((place, error)) => {
                        this.message = Some(match error {
                            None => format!("Put plugins (.wasm) into {}", place.display()).into(),
                            Some(error) => format!("Cannot read the plugins: {error}").into(),
                        });
                        return;
                    }
                };
                // The user may have opened something else in the meantime.
                if this.overlay != Overlay::None {
                    return;
                }
                let (options, plans): (Vec<String>, Vec<_>) = answers
                    .into_iter()
                    .map(|(name, answer)| {
                        let plan = answer.map(|names| batch::plan_names(&items, &names, &others));
                        (name, plan)
                    })
                    .unzip();
                let plans = std::rc::Rc::new(plans);
                let seen = plans.clone();
                let choice = Ask::Choice {
                    label: "Plugin",
                    options,
                    start: 0,
                };
                this.ask(
                    title,
                    vec!["Plugins only suggest names. Nothing is renamed before you agree.".into()],
                    vec![choice],
                    "Rename",
                    window,
                    cx,
                    move |this, answers, window, cx| {
                        let plans = plans[answers.choice(0)].clone()?;
                        this.rename_all(folder.clone(), plans, window, cx)
                    },
                );
                this.show_outlook(move |answers| outlook(seen[answers.choice(0)].clone()));
            },
        );
    }
}

impl Browser {
    /// Asks all plugins for a report about the selected items, and shows it.
    pub fn ask_reports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const LINES: usize = 14;
        let tab = self.tab();
        let folder = tab.path.clone();
        let entries: Vec<Entry> = tab.marked_entries().cloned().collect();
        if entries.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        let place = self.data_folder.join("Plugins");
        let title = format!("Report about {}", items_text(entries.len()));
        let from = folder.clone();
        let work = move |control: &Control| {
            let given: Vec<bcm_plugin::Item> = entries
                .iter()
                .map(|entry| bcm_plugin::Item {
                    name: entry.name.to_string_lossy().into_owned(),
                    is_folder: entry.is_dir(),
                    size: entry.size,
                    modified: crate::format::date(entry.modified),
                })
                .collect();
            let ask = |plugin: &[u8], can: Abilities| {
                can.reports.then(|| {
                    let contents = match can.reads_content {
                        true => contents(&from, &entries)?,
                        false => Vec::new(),
                    };
                    let report = bcm_plugin::report(plugin, &given, &contents);
                    report.map_err(|error| error.to_string())
                })
            };
            ask_all(&place, control, ask).map_err(|error| (place, error))
        };
        let then = move |this: &mut Self, answers, window: &mut Window, cx: &mut Context<Self>| {
            let answers: Answered<String> = match answers {
                Ok(answers) => answers,
                Err((place, error)) => {
                    let place: PathBuf = place;
                    this.message = Some(match error {
                        None => format!("Put plugins that report into {}", place.display()).into(),
                        Some(error) => format!("Cannot read the plugins: {error}").into(),
                    });
                    return;
                }
            };
            if answers.is_empty() || this.overlay != Overlay::None {
                return;
            }
            let options = answers.iter().map(|(name, _)| name.clone()).collect();
            let answers = std::rc::Rc::new(answers);
            let seen = answers.clone();
            let choices = [
                ("Plugin", options),
                (
                    "Then",
                    vec!["Copy the text".to_owned(), "Save it as a file".to_owned()],
                ),
            ];
            let choices = choices.map(|(label, options)| Ask::Choice {
                label,
                options,
                start: 0,
            });
            this.ask(
                title,
                Vec::new(),
                choices.into(),
                "OK",
                window,
                cx,
                move |this, given, window, cx| {
                    let (name, text) = &answers[given.choice(0)];
                    let text = text.clone()?;
                    if given.choice(1) == 0 {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.message = Some("The report was copied.".into());
                        return Ok(());
                    }
                    let (folder, name) = (folder.clone(), name.clone());
                    let shown = folder.clone();
                    let work = move || save_report(&folder, &name, &text);
                    this.ask_disk(
                        &shown.clone(),
                        work,
                        window,
                        cx,
                        move |this, saved, _, cx| {
                            this.message = Some(match saved {
                                Ok(path) => {
                                    format!("Saved as {}", crate::tab::name_of(&path)).into()
                                }
                                Err(error) => format!("Not saved: {error}").into(),
                            });
                            this.refresh(&[shown], cx);
                        },
                    );
                    Ok(())
                },
            );
            this.show_outlook(move |given| match &seen[given.choice(0)].1 {
                Ok(text) => {
                    let mut lines: Vec<(String, Tone)> = text
                        .lines()
                        .take(LINES)
                        .map(|line| (line.replace('\t', "    "), Tone::Normal))
                        .collect();
                    let more = text.lines().count().saturating_sub(LINES);
                    if more > 0 {
                        lines.push((format!("and {more} more lines"), Tone::Quiet));
                    }
                    lines
                }
                Err(problem) => vec![(problem.clone(), Tone::Problem)],
            });
        };
        self.run_task("Asking the plugins", None, window, cx, work, then);
    }

    /// The selected folders, or the shown one.
    fn chosen_folders(&self) -> Vec<PathBuf> {
        let tab = self.tab();
        let folders: Vec<PathBuf> = match &self.acting_on {
            Some(paths) if self.acting_elsewhere => paths.clone(),
            _ => tab
                .marked_entries()
                .filter(|entry| entry.is_dir())
                .map(|entry| tab.path.join(&entry.name))
                .collect(),
        };
        if folders.is_empty() {
            vec![tab.path.clone()]
        } else {
            folders
        }
    }

    /// The selected files. Shows a message if there are none.
    fn chosen_files(&mut self) -> Vec<PathBuf> {
        let files: Vec<PathBuf> = if self.acting_elsewhere {
            self.targets()
        } else {
            let tab = self.tab();
            tab.marked_entries()
                .filter(|entry| !entry.is_dir())
                .map(|entry| tab.path.join(&entry.name))
                .collect()
        };
        if files.is_empty() {
            self.message = Some("Select a file first.".into());
        }
        files
    }

    fn chosen_bytes(&self) -> u64 {
        self.tab().marked_entries().map(|entry| entry.size).sum()
    }

    // ---- Checksums, splitting and joining ----

    pub fn ask_checksums(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.chosen_files();
        if files.is_empty() {
            return;
        }
        let total = self.chosen_bytes();
        self.ask(
            format!("Checksums of {}", items_text(files.len())),
            Vec::new(),
            vec![
                Ask::Choice {
                    label: "Method",
                    options: Algorithm::ALL.iter().map(|a| a.name().to_owned()).collect(),
                    start: 0,
                },
                Ask::Text {
                    label: "Compare with this checksum (may stay empty)",
                    start: String::new(),
                },
            ],
            "Calculate",
            window,
            cx,
            move |this, answers, window, cx| {
                let algorithm = Algorithm::ALL[answers.choice(0).min(Algorithm::ALL.len() - 1)];
                let expected = answers.text(1).trim().to_owned();
                let files = files.clone();
                this.run_task(
                    format!("{} of {}", algorithm.name(), items_text(files.len())),
                    Some(total),
                    window,
                    cx,
                    move |control| {
                        let mut lines = Vec::new();
                        for file in &files {
                            match hash::hash(file, algorithm, control) {
                                Ok(Some(sum)) => {
                                    let good = hash::matches(&expected, &sum);
                                    lines.push((format!("{sum}  {}", name_of(file)), Tone::Normal));
                                    if good {
                                        lines.push((
                                            "This is the expected checksum.".into(),
                                            Tone::Quiet,
                                        ));
                                    } else if !expected.is_empty() {
                                        let text = "This is NOT the expected checksum.";
                                        lines.push((text.into(), Tone::Problem));
                                    }
                                }
                                Ok(None) => return None,
                                Err(error) => {
                                    let text = format!("{}: {error}", name_of(file));
                                    lines.push((text, Tone::Problem));
                                }
                            }
                        }
                        Some(lines)
                    },
                    move |this, lines, window, cx| {
                        if let Some(lines) = lines {
                            let title = format!("{} checksums", algorithm.name());
                            this.open_page(Page::Lines(Lines { title, lines }), window, cx);
                        }
                    },
                );
                Ok(())
            },
        );
    }

    pub fn ask_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const MEGABYTE: u64 = 1 << 20;
        const SIZES: [(&str, u64); 4] = [
            ("10 MB", 10),
            ("100 MB", 100),
            ("700 MB (CD)", 700),
            ("4 GB (FAT32)", 4095),
        ];
        let Some(file) = self.chosen_files().pop() else {
            return;
        };
        self.ask(
            format!("Split {}", name_of(&file)),
            vec![
                "The file itself stays. To join the parts, select the one ending with .001.".into(),
            ],
            vec![
                Ask::Choice {
                    label: "Size of a part",
                    options: SIZES.iter().map(|(name, _)| (*name).to_owned()).collect(),
                    start: 1,
                },
                Ask::Text {
                    label: "Or another size in MB",
                    start: String::new(),
                },
            ],
            "Split",
            window,
            cx,
            move |this, answers, window, cx| {
                let megabytes = match answers.text(1).trim() {
                    "" => SIZES[answers.choice(0).min(SIZES.len() - 1)].1,
                    text => text
                        .parse()
                        .map_err(|_| "Type a number of megabytes".to_owned())?,
                };
                let path = file.clone();
                let folder = file.parent().unwrap_or(&file).to_owned();
                this.run_task(
                    format!("Splitting {}", name_of(&file)),
                    None,
                    window,
                    cx,
                    move |control| split::split(&path, megabytes.saturating_mul(MEGABYTE), control),
                    move |this, result, _, cx| {
                        this.message = Some(match result {
                            Ok(Some(count)) => {
                                format!("Written and checked: {count} parts.").into()
                            }
                            Ok(None) => "Stopped. No parts were left behind.".into(),
                            Err(error) => format!("Not split: {error}.").into(),
                        });
                        this.refresh(&[folder], cx);
                    },
                );
                Ok(())
            },
        );
    }

    pub fn join_parts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.chosen_files().pop() else {
            return;
        };
        let folder = first.parent().unwrap_or(&first).to_owned();
        self.run_task(
            format!("Joining {}", name_of(&first)),
            None,
            window,
            cx,
            move |control| split::join(&first, control),
            move |this, result, _, cx| {
                this.message = Some(match result {
                    Ok(Some(path)) => format!("Joined as {}.", name_of(&path)).into(),
                    Ok(None) => "Stopped. Nothing was changed.".into(),
                    Err(error) => format!("Not joined: {error}.").into(),
                });
                this.refresh(&[folder], cx);
            },
        );
    }

    // ---- Duplicates and used space ----

    pub fn ask_duplicates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const SIZES: [(&str, u64); 4] = [
            ("Any size", 0),
            ("1 MB", 1 << 20),
            ("10 MB", 10 << 20),
            ("100 MB", 100 << 20),
        ];
        let folders = self.chosen_folders();
        let places = folders
            .iter()
            .map(|folder| folder.display().to_string())
            .collect();
        self.ask(
            "Find duplicate files in",
            places,
            vec![Ask::Choice {
                label: "Smallest file",
                options: SIZES.iter().map(|(name, _)| (*name).to_owned()).collect(),
                start: 1,
            }],
            "Find",
            window,
            cx,
            move |this, answers, window, cx| {
                let smallest = SIZES[answers.choice(0).min(SIZES.len() - 1)].1;
                let folders = folders.clone();
                this.run_task(
                    "Looking for duplicate files",
                    None,
                    window,
                    cx,
                    move |control| duplicates::find(&folders, smallest, control),
                    |this, found, window, cx| {
                        let Some(found) = found else {
                            return;
                        };
                        let mut note = format!("Compared {}.", files_text(found.looked_at));
                        if found.unread > 0 {
                            note += &format!(
                                " {} could not be read.",
                                items_text(found.unread as usize)
                            );
                        }
                        let page = Duplicates::new(found.groups, note);
                        this.open_page(Page::Duplicates(page), window, cx);
                    },
                );
                Ok(())
            },
        );
    }

    pub fn measure_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.chosen_folders().swap_remove(0);
        self.run_task(
            format!("Measuring {}", name_of(&folder)),
            None,
            window,
            cx,
            move |control| sizes::measure(&folder, control),
            |this, sizes, window, cx| {
                if let Some(sizes) = sizes {
                    this.open_page(Page::Space(Space::new(sizes)), window, cx);
                }
            },
        );
    }

    // ---- Comparing ----

    pub fn ask_compare_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.chosen_folders();
        let (left, right) = match (&chosen[..], self.two_panes()) {
            ([a, b], _) => (a.clone(), b.clone()),
            (_, Some([a, b])) => {
                let path = |pane: &Pane| pane.tabs[pane.active].path.clone();
                (path(a), path(b))
            }
            _ => {
                let text = "Select two folders, or open one in each of two panes.";
                self.message = Some(text.into());
                return;
            }
        };
        if left.starts_with(&right) || right.starts_with(&left) {
            self.message = Some("One of these folders is inside the other.".into());
            return;
        }
        self.ask(
            "Compare folders",
            vec![
                format!("Left: {}", left.display()),
                format!("Right: {}", right.display()),
            ],
            vec![Ask::Switch {
                label: "Also compare the contents of files that look the same (slower)",
                start: false,
            }],
            "Compare",
            window,
            cx,
            move |this, answers, window, cx| {
                this.compare_folders(left.clone(), right.clone(), answers.on(0), window, cx);
                Ok(())
            },
        );
    }

    fn compare_folders(
        &mut self,
        left: PathBuf,
        right: PathBuf,
        contents: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (a, b) = (left.clone(), right.clone());
        self.run_task(
            format!("Comparing {} with {}", name_of(&left), name_of(&right)),
            None,
            window,
            cx,
            move |control| compare::compare(&a, &b, contents, control),
            move |this, rows, window, cx| {
                if let Some(rows) = rows {
                    let page = Comparison::new(left, right, contents, rows);
                    this.open_page(Page::Compare(page), window, cx);
                }
            },
        );
    }

    pub fn start_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Compare(page)) = &self.results else {
            return;
        };
        let actions = page.actions();
        let (left, right, contents) = (page.left.clone(), page.right.clone(), page.contents);
        let lines = sync_summary(&actions, &left, &right);
        let journals = self.data_folder.join("Journal");
        self.confirm(
            "Make the folders equal?".into(),
            lines,
            "Start",
            window,
            cx,
            move |this, window, cx| {
                let (a, b) = (left.clone(), right.clone());
                let total = actions.iter().filter_map(|(row, what)| match what {
                    Do::CopyToRight => row.left,
                    Do::CopyToLeft => row.right,
                    Do::Remove => None,
                });
                let total = total.map(|details| details.size).sum();
                let remove: Vec<PathBuf> = actions
                    .iter()
                    .filter(|(_, what)| *what == Do::Remove)
                    .map(|(row, _)| right.join(&row.path))
                    .collect();
                this.run_task(
                    format!("Making {} and {} equal", name_of(&left), name_of(&right)),
                    Some(total),
                    window,
                    cx,
                    move |control| compare::copy(&actions, &a, &b, &journals, control),
                    move |this, result, window, cx| {
                        let report = match result {
                            Ok(report) => report,
                            Err(error) => {
                                this.message = Some(format!("Not started: {error}.").into());
                                return;
                            }
                        };
                        this.refresh(&[left.clone(), right.clone()], cx);
                        let copied = files_text(compare::copied(&report) as u64);
                        let whole = !report.cancelled && report.failed.is_empty();
                        // Removing only follows a complete copy.
                        if whole && !remove.is_empty() {
                            this.recycle(remove, window, cx);
                        }
                        let problems = report.failed.iter().chain(&report.warnings);
                        let mut lines = vec![(format!("Copied {copied}."), Tone::Quiet)];
                        lines.extend(problems.map(|problem| {
                            let text = format!("{}: {}", problem.path.display(), problem.message);
                            (text, Tone::Problem)
                        }));
                        this.remember(
                            Action {
                                changes: report.changes,
                                ..Default::default()
                            },
                            cx,
                        );
                        if lines.len() > 1 {
                            let title = "Not everything could be copied".to_owned();
                            this.open_page(Page::Lines(Lines { title, lines }), window, cx);
                        } else {
                            this.message = Some(format!("Copied {copied}.").into());
                            this.compare_folders(left, right, contents, window, cx);
                        }
                    },
                );
            },
        );
    }

    /// Compares two selected files, or the selected files of both panes.
    pub fn compare_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = |pane: &Pane| {
            let tab = &pane.tabs[pane.active];
            let files = tab.marked_entries().filter(|entry| !entry.is_dir());
            files
                .map(|entry| tab.path.join(&entry.name))
                .collect::<Vec<_>>()
        };
        let own = chosen(&self.panes[self.active_pane]);
        let (left, right) = match (&own[..], self.two_panes()) {
            ([a, b], _) => (a.clone(), b.clone()),
            (_, Some([first, second])) => match (&chosen(first)[..], &chosen(second)[..]) {
                ([a], [b]) => (a.clone(), b.clone()),
                _ => (PathBuf::new(), PathBuf::new()),
            },
            _ => (PathBuf::new(), PathBuf::new()),
        };
        if left.as_os_str().is_empty() {
            self.message = Some("Select two files, or one in each pane.".into());
            return;
        }
        let names = [&left, &right].map(|path| path.display().to_string());
        self.run_task(
            format!("Comparing {} with {}", name_of(&left), name_of(&right)),
            None,
            window,
            cx,
            move |control| difference(&left, &right, control),
            move |this, result, window, cx| match result {
                Ok(Difference::Texts(texts, pairs)) => {
                    let page = Diff {
                        names,
                        texts: *texts,
                        pairs,
                        next: 0,
                    };
                    this.open_page(Page::Diff(page), window, cx);
                }
                Ok(Difference::Same) => {
                    this.message = Some("Both files have the same content.".into());
                }
                Ok(Difference::From(position)) => {
                    let text = format!("The files differ from byte {} on.", position + 1);
                    this.message = Some(text.into());
                }
                Err(error) => this.message = Some(format!("Not compared: {error}.").into()),
            },
        );
    }

    // ---- Pictures ----

    pub fn ask_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const SIDES: [(&str, Option<u32>); 5] = [
            ("As it is", None),
            ("3840", Some(3840)),
            ("1920", Some(1920)),
            ("1280", Some(1280)),
            ("640", Some(640)),
        ];
        let files = self.chosen_files();
        let Some(folder) = files
            .first()
            .and_then(|file| file.parent())
            .map(Path::to_owned)
        else {
            return;
        };
        self.ask(
            format!("Convert, resize or rotate {}", items_text(files.len())),
            vec![
                "New files are written, and the originals stay. The new files have no camera data."
                    .into(),
            ],
            vec![
                Ask::Choice {
                    label: "Format",
                    options: images::FORMATS
                        .iter()
                        .map(|(name, _)| (*name).to_owned())
                        .collect(),
                    start: 0,
                },
                Ask::Choice {
                    label: "Longer side in pixels, at most",
                    options: SIDES.iter().map(|(name, _)| (*name).to_owned()).collect(),
                    start: 0,
                },
                Ask::Text {
                    label: "Or another number of pixels",
                    start: String::new(),
                },
                Ask::Choice {
                    label: "Turn",
                    options: Turn::ALL
                        .iter()
                        .map(|(name, _)| (*name).to_owned())
                        .collect(),
                    start: 0,
                },
                Ask::Text {
                    label: "Quality of JPEG, from 1 to 100",
                    start: "90".into(),
                },
            ],
            "Write copies",
            window,
            cx,
            move |this, answers, window, cx| {
                let number = |text: &str| text.trim().parse::<u32>().ok().filter(|n| *n > 0);
                let longest = match answers.text(2).trim() {
                    "" => SIDES[answers.choice(1).min(SIDES.len() - 1)].1,
                    text => Some(number(text).ok_or("Type a number of pixels")?),
                };
                let quality = number(answers.text(4)).filter(|quality| *quality <= 100);
                let change = images::Change {
                    format: images::FORMATS[answers.choice(0).min(images::FORMATS.len() - 1)].1,
                    longest,
                    turn: Turn::ALL[answers.choice(3).min(3)].1,
                    quality: quality.ok_or("The quality is a number from 1 to 100")? as u8,
                };
                if change.format.is_none() && change.longest.is_none() && change.turn == Turn::No {
                    return Err("Choose what to change".into());
                }
                let (files, folder) = (files.clone(), folder.clone());
                this.run_task(
                    format!("Writing {}", items_text(files.len())),
                    None,
                    window,
                    cx,
                    move |control| {
                        let mut done = (Vec::new(), Vec::new());
                        for file in &files {
                            match images::copy_changed(file, change, control) {
                                Ok(Some(made)) => done.0.push(made),
                                Ok(None) => break,
                                Err(error) => done.1.push(format!("{}: {error}", name_of(file))),
                            }
                        }
                        done
                    },
                    move |this, (made, problems), _, cx| {
                        let mut text = format!("Wrote {}.", items_text(made.len()));
                        if let Some(first) = problems.first() {
                            let count = items_text(problems.len());
                            text += &format!(" Not possible for {count}: {first}.");
                        }
                        this.message = Some(text.into());
                        this.remember(
                            Action {
                                changes: made.into_iter().map(Change::Created).collect(),
                                ..Default::default()
                            },
                            cx,
                        );
                        this.refresh(&[folder], cx);
                    },
                );
                Ok(())
            },
        );
    }
}

enum Difference {
    Same,
    /// The first byte that differs, for files that are not text.
    From(u64),
    Texts(Box<[Arc<Vec<SharedString>>; 2]>, Vec<Pair>),
}

/// Compares two files as text if both are, and otherwise by their bytes.
fn difference(left: &Path, right: &Path, control: &Control) -> std::io::Result<Difference> {
    const LARGEST_TEXT: u64 = 16 << 20;
    let is_small = |path: &Path| std::fs::metadata(path).map(|data| data.len() <= LARGEST_TEXT);
    if is_small(left)? && is_small(right)? {
        let texts = [left, right].map(|path| read_text(path, LARGEST_TEXT));
        if let [Ok(Some(a)), Ok(Some(b))] = &texts {
            let lines = [a, b].map(|text| text.lines().collect::<Vec<_>>());
            let pairs = diff::lines(&lines[0], &lines[1]);
            let shown = lines.map(|lines| {
                let lines = lines
                    .into_iter()
                    .map(|line| line.replace('\t', "    ").into());
                Arc::new(lines.collect())
            });
            return Ok(Difference::Texts(Box::new(shown), pairs));
        }
    }
    let open = |path| std::fs::File::open(path).map(|file| BufReader::with_capacity(1 << 20, file));
    let (mut a, mut b) = (open(left)?, open(right)?);
    let mut position = 0;
    loop {
        let (x, y) = (a.fill_buf()?, b.fill_buf()?);
        let length = x.len().min(y.len());
        if let Some(at) = (0..length).find(|at| x[*at] != y[*at]) {
            return Ok(Difference::From(position + at as u64));
        }
        if length == 0 {
            return Ok(match x.is_empty() && y.is_empty() {
                true => Difference::Same,
                false => Difference::From(position),
            });
        }
        position += length as u64;
        a.consume(length);
        b.consume(length);
        if !control.advance(length as u64) {
            return Err(std::io::Error::other("stopped"));
        }
    }
}
