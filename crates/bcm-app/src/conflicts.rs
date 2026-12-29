// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! All names that are taken, in one list, before a copy or move begins.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use bcm_ops::engine::Details;
use bcm_ops::{Choice, Job, Phase, Plan, Question};
use gpui::{
    AnyElement, Context, FontWeight, KeyDownEvent, Role, ScrollStrategy, UniformListScrollHandle,
    div, prelude::*, px, uniform_list,
};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::direction::Directed as _;
use crate::format;
use crate::language::tr;
use crate::operations::{Dialog, Reply};
use crate::tab::name_of;
use crate::ui::button;

const ROW: f32 = 48.;
const DETAILS: f32 = 230.;
const MOST_ROWS: usize = 7;

/// The answers to a plan, while the user still changes them.
pub struct Choosing {
    pub job: u64,
    plan: Arc<Plan>,
    /// In the order of the questions.
    pub answers: Vec<Choice>,
    /// The line that the arrow keys change.
    current: usize,
    scroll: UniformListScrollHandle,
}

impl Choosing {
    /// Begins with answers that lose nothing: files that are there already are left out, and all
    /// others get a new name.
    pub fn new(job: u64, plan: Arc<Plan>) -> Self {
        let first = |question: &Question| match question.looks_equal() {
            true => Choice::Skip,
            false => Choice::KeepBoth,
        };
        Self {
            job,
            answers: plan.questions.iter().map(first).collect(),
            plan,
            current: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Changes all lines for which `choose` has an answer that is possible.
    pub fn set_all(&mut self, choose: impl Fn(&Question) -> Choice) {
        for (question, answer) in self.plan.questions.iter().zip(&mut self.answers) {
            let choice = choose(question);
            if question.can_replace || choice != Choice::Replace {
                *answer = choice;
            }
        }
    }

    /// Replaces only what is older than the new file. The others stay as they are.
    pub fn replace_older(&mut self) {
        self.set_all(|question| {
            let newer = question.source_details.modified > question.existing_details.modified;
            match question.can_replace && newer {
                true => Choice::Replace,
                false => Choice::Skip,
            }
        });
    }

    fn change(&mut self, index: usize, step: isize) {
        let all = [Choice::KeepBoth, Choice::Skip, Choice::Replace];
        let Some(question) = self.plan.questions.get(index) else {
            return;
        };
        let possible = &all[..if question.can_replace { 3 } else { 2 }];
        let now = possible.iter().position(|one| *one == self.answers[index]);
        let next = now.unwrap_or(0) as isize + step;
        self.answers[index] = possible[next.rem_euclid(possible.len() as isize) as usize];
        self.current = index;
    }

    /// `None` if the job does not wait for these answers any more.
    pub fn dialog(&self, job: &Job) -> Option<Dialog> {
        if !matches!(job.phase(), Phase::Choosing(_)) {
            return None;
        }
        let count = self.plan.questions.len();
        let small = self.plan.too_small(&self.answers);
        let fits = small.is_none();
        let mut lines = Vec::new();
        if let Some((drive, needed)) = small {
            let (needed, free) = (
                format::bytes(needed),
                format::bytes(drive.free.unwrap_or(0)),
            );
            lines.push(match &drive.root {
                // Rules can move files to several drives.
                Some(root) if self.plan.drives.len() > 1 => {
                    let root = root.to_string_lossy();
                    format!("{root} needs {needed}, but only {free} are free there.")
                }
                _ => format!("This needs {needed}, but only {free} are free there."),
            });
        }
        if count == 0 {
            return Some(Dialog {
                title: "There is not enough room".to_owned(),
                lines,
                buttons: vec![("Stop", Reply::StopJob), ("Begin anyway", Reply::Begin)],
            });
        }
        lines.push("Left and right change what happens to the marked item.".to_owned());
        let title = match count {
            1 => format!(
                "\"{}\" already exists",
                name_of(&self.plan.questions[0].existing)
            ),
            _ => format!("{count} names already exist"),
        };
        let begin = match fits {
            true => "Begin",
            false => "Begin anyway",
        };
        Some(Dialog {
            title,
            lines,
            buttons: vec![
                (begin, Reply::Begin),
                ("Stop", Reply::StopJob),
                ("Keep both for all", Reply::ForEach(Choice::KeepBoth)),
                ("Skip all", Reply::ForEach(Choice::Skip)),
                ("Replace all", Reply::ForEach(Choice::Replace)),
                ("Replace only older ones", Reply::ReplaceOlder),
            ],
        })
    }
}

fn answer_text(answer: Choice) -> &'static str {
    match answer {
        Choice::KeepBoth => "Keep both",
        Choice::Skip => "Skip",
        Choice::Replace => "Replace",
        Choice::Cancel => "Stop",
    }
}

fn details(details: &Details) -> String {
    let date = format::date(details.modified);
    format!("{date}, {}", format::bytes(details.size))
}

impl Browser {
    pub fn on_conflict_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(choosing) = &mut self.choosing else {
            return;
        };
        let last = choosing.answers.len().saturating_sub(1);
        let current = choosing.current;
        match event.keystroke.key.as_str() {
            "up" => choosing.current = current.saturating_sub(1),
            "down" => choosing.current = (current + 1).min(last),
            "pageup" => choosing.current = current.saturating_sub(MOST_ROWS),
            "pagedown" => choosing.current = (current + MOST_ROWS).min(last),
            "home" => choosing.current = 0,
            "end" => choosing.current = last,
            "left" => choosing.change(current, -1),
            "right" => choosing.change(current, 1),
            _ => return,
        }
        let at = choosing.current;
        choosing.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    /// The lines between the title and the buttons. `None` if there is only something to read.
    pub fn render_conflicts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = self.choosing.as_ref()?.answers.len();
        if count == 0 {
            return None;
        }
        let scroll = &self.choosing.as_ref()?.scroll;
        let rows = uniform_list(
            "conflicts",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let rows = range.filter_map(|index| this.render_conflict(index, count, cx));
                rows.collect::<Vec<_>>()
            }),
        );
        Some(
            div()
                .id("conflict-list")
                .role(Role::ListBox)
                .aria_label(tr("Names that already exist"))
                .h(px(ROW * count.min(MOST_ROWS) as f32))
                .child(rows.track_scroll(scroll).size_full())
                .into_any_element(),
        )
    }

    fn render_conflict(
        &self,
        index: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let choosing = self.choosing.as_ref()?;
        let question = choosing.plan.questions.get(index)?;
        let answer = answer_text(*choosing.answers.get(index)?);
        let current = index == choosing.current;
        let muted = cx.theme().muted_foreground;
        let folder = question.existing.parent().unwrap_or(Path::new(""));
        let (new, old) = (
            details(&question.source_details),
            details(&question.existing_details),
        );
        let name = name_of(&question.existing);
        let line = |text: &str, details: String| {
            div()
                .row()
                .gap_1()
                .text_xs()
                .text_color(muted)
                .child(div().w(px(60.)).truncate().child(tr(text.to_owned())))
                .child(details)
        };
        Some(
            div()
                .id(("conflict", index))
                .role(Role::ListBoxOption)
                .aria_label(format!("{name}. {}", tr(answer)))
                .aria_selected(current)
                .aria_position_in_set(index + 1)
                .aria_size_of_set(count)
                .when(current, |row| row.aria_active_descendant())
                .row()
                .h(px(ROW))
                .w_full()
                .items_center()
                .gap_3()
                .px_2()
                .rounded(px(6.))
                .when(current, |row| row.bg(cx.theme().list_active))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(choosing) = &mut this.choosing {
                        choosing.current = index;
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                        .child(
                            div()
                                .truncate()
                                // The end of a path says the most.
                                .text_ellipsis_start()
                                .text_xs()
                                .text_color(muted)
                                .child(folder.display().to_string()),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        // The same for all rows, so that dates stand below each other.
                        .w(px(DETAILS))
                        .child(line("New", new))
                        .child(line("Existing", old)),
                )
                .child(
                    button(("conflict-answer", index), answer, cx)
                        .debug_selector(move || format!("conflict-answer-{index}"))
                        .flex_none()
                        .w(px(150.))
                        .px_3()
                        .py_1()
                        .text_sm()
                        .border_color(cx.theme().border)
                        .child(tr(answer))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(choosing) = &mut this.choosing {
                                choosing.change(index, 1);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(new: (u64, i64), old: (u64, i64), can_replace: bool) -> Question {
        let details = |(size, modified)| Details { size, modified };
        Question {
            source: r"C:\from\a".into(),
            existing: r"C:\to\a".into(),
            source_details: details(new),
            existing_details: details(old),
            can_replace,
            bytes: new.0,
        }
    }

    #[test]
    fn the_first_answers_lose_nothing_and_folders_are_never_replaced() {
        let questions = vec![
            question((5, 10), (5, 10), true),
            question((5, 20), (6, 10), true),
            question((5, 5), (6, 10), true),
            question((5, 20), (0, 10), false),
        ];
        let plan = Plan {
            questions,
            ..Default::default()
        };
        let mut choosing = Choosing::new(1, Arc::new(plan));
        let (both, skip, replace) = (Choice::KeepBoth, Choice::Skip, Choice::Replace);
        assert_eq!(choosing.answers, [skip, both, both, both]);
        choosing.set_all(|_| replace);
        assert_eq!(choosing.answers, [replace, replace, replace, both]);
        choosing.replace_older();
        assert_eq!(choosing.answers, [skip, replace, skip, skip]);
        // Around the possible answers, and past the one that is not possible.
        choosing.change(3, -1);
        assert_eq!(choosing.answers[3], both);
        choosing.change(3, -1);
        assert_eq!(choosing.answers[3], skip);
        choosing.change(1, 1);
        assert_eq!(choosing.answers[1], both);
        choosing.change(9, 1);
    }
}
