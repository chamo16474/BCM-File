// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Dialogs of the smaller power tools.

use std::collections::HashSet;

use bcm_fs::entry::local_time;
use bcm_ops::batch::{self, Letters, Rules};
use gpui::{Context, Window};

use crate::browser::Browser;
use crate::form::{Answers, Ask, Tone};
use crate::history::Action;
use crate::operations::items_text;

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

impl Browser {
    /// Renames all selected items by a pattern, with a live preview.
    pub fn ask_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab();
        let folder = tab.path.clone();
        let marked: Vec<_> = tab.marked_entries().collect();
        let mut items = Vec::new();
        for entry in &marked {
            let Some(name) = entry.name.to_str() else {
                self.message = Some("A name here cannot be edited as text.".into());
                return;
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
        let shared = std::rc::Rc::new((items, others));
        let seen = shared.clone();
        let choices = ["As they are", "lower case", "UPPER CASE", "Title Case"];
        self.ask(
            format!("Rename {}", items_text(marked.len())),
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
                if plans.iter().any(|plan| plan.problem.is_some()) {
                    return Err("Some names do not work yet. Nothing was renamed.".into());
                }
                let place = folder.clone();
                let work = {
                    let folder = folder.clone();
                    move || batch::apply(&folder, &plans)
                };
                let after = folder.clone();
                this.ask_disk(&place, work, window, cx, move |this, done, _, cx| {
                    let (changes, problems) = done;
                    this.message = Some(match problems.first() {
                        None => format!("Renamed {}.", items_text(changes.len())).into(),
                        Some(first) => {
                            format!("{} not renamed: {first}.", items_text(problems.len())).into()
                        }
                    });
                    this.remember(Action {
                        changes,
                        ..Default::default()
                    });
                    this.refresh(&[after], cx);
                });
                Ok(())
            },
        );
        self.show_outlook(move |answers| outlook(batch::plan(&seen.0, &rules(answers), &seen.1)));
    }
}
