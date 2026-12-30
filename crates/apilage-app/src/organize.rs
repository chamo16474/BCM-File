// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Tidies up a folder by the rules of the user. The page shows the rules, and below them
//! exactly what they would do. Nothing happens before the user agrees, and one undo takes all of
//! it back. See ADR 0026.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use apilage_core::rules::{Action as Act, Rule};
use apilage_fs::entry::{Entry, now_and_midnight};
use apilage_ops::rules::{self, Does, Step, Work};
use apilage_ops::{Control, Phase, Report};
use gpui::{AnyElement, Context, Role, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, Overlay, POLL_LOADING};
use crate::direction::Directed as _;
use crate::form::{Answers, Ask};
use crate::format;
use crate::history::{Action, ask_shell, problem_text};
use crate::language::tr;
use crate::operations::items_text;
use crate::pages::{Page, cell, check, row, tool};
use crate::ui::{button, icon};

/// Only the best way to say what is meant. The rule itself has no example.
const EXAMPLE: &str = "Archives";

pub struct Organize {
    pub folder: PathBuf,
    cloud: Option<PathBuf>,
    /// The folder as it was read last.
    entries: Arc<Vec<Entry>>,
    pub steps: Vec<Step>,
    /// Files that the user takes out of the plan.
    left_out: HashSet<OsString>,
    state: State,
    /// Changes with every new plan, so that an older one is ignored.
    generation: u64,
}

enum State {
    Reading,
    Ready,
    Failed(String),
}

impl Organize {
    /// What would really happen.
    pub fn chosen(&self) -> Vec<Step> {
        let steps = self.steps.iter().filter(|step| self.does(step));
        steps.cloned().collect()
    }

    fn does(&self, step: &Step) -> bool {
        step.problem.is_none() && !self.left_out.contains(&step.name)
    }
}

/// Such as "*.zip, older than 30 days".
fn conditions(rule: &Rule) -> String {
    let mut parts = Vec::new();
    if !rule.names.trim().is_empty() {
        parts.push(rule.names.trim().to_owned());
    }
    let endings = rule.ending_list();
    if !endings.is_empty() {
        let endings: Vec<String> = endings.iter().map(|ending| format!("*.{ending}")).collect();
        parts.push(endings.join(" "));
    }
    let say = |text: String| tr(text).to_string();
    parts.extend(
        rule.older_than_days
            .map(|days| say(format!("older than {days} days"))),
    );
    parts.extend(
        rule.larger_than_mb
            .map(|mb| say(format!("larger than {mb} MB"))),
    );
    parts.extend(
        rule.smaller_than_mb
            .map(|mb| say(format!("smaller than {mb} MB"))),
    );
    parts.join(", ")
}

fn action_text(rule: &Rule) -> String {
    let text = match &rule.action {
        Act::Move(to) => format!("Move to {}", to.display()),
        Act::Rename(pattern) => format!("Rename to {pattern}"),
        Act::Recycle => "Move to the Recycle Bin".to_owned(),
    };
    tr(text).to_string()
}

/// What happens to one file, as the preview says it.
fn step_text(step: &Step, folder: &Path) -> String {
    let text = match &step.does {
        Does::Move(to) => {
            let to = to.parent().unwrap_or(to);
            // Short, if it is below the folder that everybody looks at.
            let short = to.strip_prefix(folder).unwrap_or(to);
            format!("Move to {}", short.display())
        }
        Does::Rename(to) => {
            let name = to.file_name().unwrap_or_default().display();
            format!("Rename to {name}")
        }
        Does::Recycle => "Move to the Recycle Bin".to_owned(),
    };
    tr(text).to_string()
}

/// How many files are moved, renamed and deleted, for the question.
fn counted(steps: &[Step]) -> Vec<String> {
    let count = |fits: fn(&Does) -> bool| steps.iter().filter(|step| fits(&step.does)).count();
    let moved = count(|does| matches!(does, Does::Move(_)));
    let renamed = count(|does| matches!(does, Does::Rename(_)));
    let recycled = count(|does| matches!(does, Does::Recycle));
    let lines = [
        (moved, "Move to another folder"),
        (renamed, "Give a new name"),
        (recycled, "Move to the Recycle Bin"),
    ];
    let lines = lines.iter().filter(|(count, _)| *count > 0);
    lines
        .map(|(count, what)| format!("{}: {}", tr(*what), tr(items_text(*count))))
        .collect()
}

/// An empty field means that the condition is not used.
fn number(text: &str) -> Result<Option<u32>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let number = text.parse().map(Some);
    number.map_err(|_| format!("\"{text}\" is not a whole number."))
}

/// The rule that the answers of the form describe.
fn rule_of(answers: &Answers, on: bool) -> Result<Rule, String> {
    let rule = Rule {
        on,
        names: answers.text(0).trim().to_owned(),
        endings: answers.text(1).trim().to_owned(),
        older_than_days: number(answers.text(2))?,
        larger_than_mb: number(answers.text(3))?,
        smaller_than_mb: number(answers.text(4))?,
        action: match answers.choice(5) {
            0 => Act::Move(answers.text(6).trim().into()),
            1 => Act::Rename(answers.text(6).trim().to_owned()),
            _ => Act::Recycle,
        },
    };
    rules::check(&rule)?;
    Ok(rule)
}

impl Browser {
    pub fn open_organize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.tab().path.clone();
        if self.tab().archive.is_some() {
            self.message = Some("Extract the files to a folder first.".into());
            return;
        }
        if rules::is_protected(&folder) {
            let text = "Folders of Windows and of programs are left alone.";
            self.message = Some(text.into());
            return;
        }
        let cloud = self.accounts.iter().map(|account| &account.folder);
        let cloud = cloud
            .filter(|place| folder.starts_with(place))
            .max()
            .cloned();
        let page = Organize {
            folder,
            cloud,
            entries: Arc::default(),
            steps: Vec::new(),
            left_out: HashSet::new(),
            state: State::Reading,
            generation: 0,
        };
        self.open_page(Page::Organize(page), window, cx);
        self.plan_again(true, window, cx);
    }

    /// Finds out what the rules would do. `read` looks at the folder again first.
    fn plan_again(&mut self, read: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rules = self.settings.rules.clone();
        let Some(Page::Organize(page)) = &mut self.results else {
            return;
        };
        page.generation += 1;
        let generation = page.generation;
        let (folder, cloud) = (page.folder.clone(), page.cloud.clone());
        // Whoever is quick can make a rule before the folder has been read.
        let known = (!read && matches!(page.state, State::Ready)).then(|| page.entries.clone());
        let place = folder.clone();
        let work = move || {
            let entries = match known {
                Some(entries) => entries,
                None => {
                    let entries = apilage_fs::walk::read(&folder);
                    Arc::new(entries.map_err(|error| error.to_string())?)
                }
            };
            let place = rules::Place {
                folder: &folder,
                cloud: cloud.as_deref(),
                now: now_and_midnight().0,
            };
            let steps = rules::plan(&place, &entries, &rules);
            Ok::<_, String>((entries, steps))
        };
        self.ask_disk(&place, work, window, cx, move |this, result, _, _| {
            let Some(Page::Organize(page)) = &mut this.results else {
                return;
            };
            if page.generation != generation {
                return;
            }
            match result {
                Ok((entries, steps)) => {
                    (page.entries, page.steps) = (entries, steps);
                    page.state = State::Ready;
                }
                Err(error) => {
                    page.steps.clear();
                    page.state = State::Failed(error);
                }
            }
        });
        cx.notify();
    }

    fn change_rules(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Vec<Rule>),
    ) {
        change(&mut self.settings.rules);
        self.save(cx);
        self.plan_again(false, window, cx);
    }

    /// Asks for a new rule, or for changes of the one at `at`.
    pub fn ask_rule(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let old = at.and_then(|at| self.settings.rules.get(at)).cloned();
        let (title, yes) = match old {
            Some(_) => ("Change this rule", "Save"),
            None => ("New rule", "Add"),
        };
        let start = old.clone().unwrap_or_else(|| Rule {
            action: Act::Move(EXAMPLE.into()),
            ..Default::default()
        });
        let number = |value: Option<u32>| value.map(|value| value.to_string()).unwrap_or_default();
        let (action, detail) = match &start.action {
            Act::Move(to) => (0, to.display().to_string()),
            Act::Rename(pattern) => (1, pattern.clone()),
            Act::Recycle => (2, String::new()),
        };
        let text = |label: &'static str, start: String| Ask::Text { label, start };
        let actions = [
            "Move to a folder",
            "Give a new name",
            "Move to the Recycle Bin",
        ];
        let lines = vec!["Empty fields are not used. All others have to fit.".into()];
        let asks = vec![
            text("Name, such as IMG_*", start.names.clone()),
            text("Endings, such as zip rar", start.endings.clone()),
            text("Older than this many days", number(start.older_than_days)),
            text("Larger than this many MB", number(start.larger_than_mb)),
            text("Smaller than this many MB", number(start.smaller_than_mb)),
            Ask::Choice {
                label: "What happens",
                options: actions.map(str::to_owned).to_vec(),
                start: action,
            },
            text(
                "Folder or subfolder, or new name with {name}, {n} and {date}",
                detail,
            ),
        ];
        self.ask(
            title,
            lines,
            asks,
            yes,
            window,
            cx,
            move |this, answers, window, cx| {
                let rule = rule_of(answers, old.as_ref().is_none_or(|old| old.on))?;
                this.back_to_rules(window, cx);
                let old = old.clone();
                this.change_rules(window, cx, move |rules| {
                    // Another window or a click can have changed the list meanwhile.
                    match at
                        .and_then(|at| rules.get_mut(at))
                        .filter(|now| Some(&**now) == old.as_ref())
                    {
                        Some(place) => *place = rule,
                        None => rules.push(rule),
                    }
                });
                Ok(())
            },
        );
    }

    /// Shows the page again after a question above it. False if there is no such page.
    pub fn back_to_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let there = matches!(self.results, Some(Page::Organize(_)));
        if there {
            self.overlay = Overlay::Page;
            self.dialog_focus[0].focus(window, cx);
            cx.notify();
        }
        there
    }

    fn ask_to_organize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Organize(page)) = &self.results else {
            return;
        };
        let steps = page.chosen();
        if steps.is_empty() {
            return;
        }
        let folder = page.folder.clone();
        let mut lines = counted(&steps);
        let asks = steps.iter().filter(|step| step.asks).count();
        if asks > 0 {
            lines.push(format!(
                "Names that exist already: {asks}. You will be asked."
            ));
        }
        lines.push("One undo takes everything back.".into());
        let title = format!("Tidy up {}?", items_text(steps.len()));
        self.confirm(
            title,
            lines,
            "Start",
            window,
            cx,
            move |this, window, cx| {
                this.results = None;
                let place = folder.clone();
                let work = move || (rules::prepare(&folder, &steps), folder);
                this.ask_disk(
                    &place,
                    work,
                    window,
                    cx,
                    |this, (work, folder), window, cx| {
                        this.organize(folder, work, window, cx);
                    },
                );
            },
        );
    }

    /// Does what was agreed to: first the moves through the queue, then the Recycle Bin. All of
    /// it becomes one step for undo.
    fn organize(
        &mut self,
        folder: PathBuf,
        work: Work,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Work {
            operation,
            recycle,
            changed,
        } = work;
        let job = operation.map(|operation| {
            let job = self.add_operation(operation, window, cx);
            // It is remembered here, together with the Recycle Bin.
            self.grouped.insert(job.id);
            job
        });
        let shell = self.shell.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Option<Arc<Report>> = None;
            let mut stopped = false;
            if let Some(job) = &job {
                loop {
                    cx.background_executor().timer(POLL_LOADING).await;
                    match job.phase() {
                        Phase::Done(done) => {
                            stopped = done.cancelled;
                            report = Some(done);
                            break;
                        }
                        // Nothing was started. The line of the job says why.
                        Phase::Failed(_) => {
                            stopped = true;
                            break;
                        }
                        _ => {}
                    }
                }
            }
            let mut action = Action::default();
            let mut problems = Vec::new();
            if let Some(report) = &report {
                action.changes.clone_from(&report.changes);
            }
            if !stopped && !recycle.is_empty() {
                let request = apilage_shell_host::Request::Recycle(recycle);
                let work = async move { ask_shell(&shell, &request, &Control::default()) };
                let outcome = cx.background_executor().spawn(work).await;
                let error = outcome.error.as_ref();
                // Without a Recycle Bin they stay. A rule never deletes for good.
                problems.extend(problem_text("Not deleted", &outcome.refused, error));
                action.recycled = outcome.recycled;
            }
            let _ = this.update(cx, |this, cx| {
                let moves = |change: &&apilage_ops::Change| {
                    matches!(
                        change,
                        apilage_ops::Change::Moved { .. } | apilage_ops::Change::Created(_)
                    )
                };
                let moved = action.changes.iter().filter(moves).count();
                let count = moved + action.recycled.len();
                let mut text = match stopped {
                    true => format!("Stopped after {}.", items_text(count)),
                    false => format!("Tidied up {}.", items_text(count)),
                };
                if let Some(report) = &report {
                    for (list, what) in [
                        (report.skipped.len(), "Skipped"),
                        (report.failed.len(), "Not possible"),
                    ] {
                        if list > 0 {
                            text += &format!(" {}: {}.", tr(what), items_text(list));
                        }
                    }
                }
                if !changed.is_empty() {
                    let what = tr("Changed since the preview, so left alone");
                    text += &format!(" {what}: {}.", items_text(changed.len()));
                }
                for problem in problems {
                    text += &format!(" {problem}");
                }
                this.message = Some(text.into());
                let mut folders = action.folders();
                folders.push(folder);
                this.remember(action, cx);
                this.refresh(&folders, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Drawing ----

    pub fn render_organize(&self, page: &Organize, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let chosen = page.steps.iter().filter(|step| page.does(step)).count();
        let hint = match &page.state {
            State::Reading => "Reading the folder...".to_owned(),
            State::Failed(error) => error.clone(),
            State::Ready if self.settings.rules.is_empty() => {
                "A rule says which files go where. Nothing happens before you agree.".into()
            }
            State::Ready if page.steps.is_empty() => "No file here fits a rule.".into(),
            State::Ready => format!("{} would change", items_text(chosen)),
        };
        let bar = self
            .bar()
            .child(
                tool("new-rule", "New rule...", cx)
                    .debug_selector(|| "new-rule".into())
                    .on_click(cx.listener(|this, _, window, cx| this.ask_rule(None, window, cx))),
            )
            .child(
                tool("organize", "Tidy up...", cx)
                    .debug_selector(|| "organize".into())
                    .when(chosen == 0, |button| button.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| this.ask_to_organize(window, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(tr(hint)),
            );
        let count = self.settings.rules.len();
        let rules: Vec<_> = (0..count)
            .map(|at| self.render_rule(at, count, cx))
            .collect();
        let rules = div()
            .id("rules")
            .flex_none()
            .max_h(px(200.))
            .overflow_y_scroll()
            .px_2()
            .pb_2()
            .children(rules);
        let list = self.page_list(page.steps.len(), cx, |this, index, cx| {
            let Some(Page::Organize(page)) = &this.results else {
                return None;
            };
            Some(this.render_step(page, index, cx))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(rules)
            .child(div().flex_none().mx_4().h(px(1.)).bg(cx.theme().border))
            .child(list)
            .into_any_element()
    }

    fn render_rule(&self, at: usize, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let rule = &self.settings.rules[at];
        let (when, what) = (conditions(rule), action_text(rule));
        let label = format!("{when}: {what}");
        let small =
            |id: &'static str, name: &'static str, sign: &'static str, cx: &Context<Self>| {
                button((id, at), name, cx)
                    .debug_selector(move || format!("{id}-{at}"))
                    .size(px(24.))
                    .child(icon(sign))
            };
        let toggle = button(("rule-on", at), label, cx)
            .debug_selector(move || format!("rule-on-{at}"))
            .role(Role::CheckBox)
            .aria_toggled(rule.on.into())
            .flex_1()
            .min_w_0()
            .anchored_at_start()
            .gap_2()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change_rules(window, cx, |rules| {
                    if let Some(rule) = rules.get_mut(at) {
                        rule.on = !rule.on;
                    }
                });
            }))
            .child(check(rule.on, cx))
            .child(div().flex_1().min_w_0().truncate().child(when))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(what),
            );
        // The first rule that fits counts, so the order matters.
        let up = (at > 0).then(|| {
            small("rule-up", "Move this rule up", "\u{e74a}", cx).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.change_rules(window, cx, |rules| {
                        if at < rules.len() {
                            rules.swap(at - 1, at);
                        }
                    });
                },
            ))
        });
        let edit = small("rule-edit", "Change this rule", "\u{e70f}", cx)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_rule(Some(at), window, cx)));
        let remove = small("rule-remove", "Remove this rule", "\u{e74d}", cx).on_click(
            cx.listener(move |this, _, window, cx| {
                this.change_rules(window, cx, |rules| {
                    if at < rules.len() {
                        rules.remove(at);
                    }
                });
            }),
        );
        row(("rule", at), cx)
            .aria_position_in_set(at + 1)
            .aria_size_of_set(count)
            .child(toggle)
            .child(match up {
                Some(up) => up.into_any_element(),
                // Keeps the columns of all rows below each other.
                None => div().size(px(24.)).into_any_element(),
            })
            .child(edit)
            .child(remove)
            .into_any_element()
    }

    fn render_step(&self, page: &Organize, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let step = &page.steps[index];
        let on = page.does(step);
        let name = step.name.to_string_lossy().into_owned();
        let what = step_text(step, &page.folder);
        let note = match (&step.problem, step.asks) {
            (Some(problem), _) => tr(problem.clone()).to_string(),
            (None, true) => tr("The name exists already").to_string(),
            (None, false) => String::new(),
        };
        let color = match (step.problem.is_some(), on) {
            (true, _) => cx.theme().danger,
            (_, true) => cx.theme().foreground,
            (_, false) => cx.theme().muted_foreground,
        };
        let possible = step.problem.is_none();
        let key = step.name.clone();
        let label = format!("{name}: {what} {note}");
        let line = button(("step-on", index), label, cx)
            .debug_selector(move || format!("step-on-{index}"))
            .role(Role::CheckBox)
            .aria_toggled(on.into())
            .flex_1()
            .min_w_0()
            .anchored_at_start()
            .gap_2()
            .text_color(color)
            .when(possible, |line| {
                line.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Page::Organize(page)) = &mut this.results
                        && !page.left_out.remove(&key)
                    {
                        page.left_out.insert(key.clone());
                    }
                    cx.notify();
                }))
            })
            .child(check(on, cx))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(div().flex_1().min_w_0().truncate().child(what))
            .child(div().flex_none().max_w(px(260.)).truncate().child(note))
            .child(cell(format::bytes(step.size), px(80.), cx));
        row(("step", index), cx).child(line).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_described_in_one_line() {
        let rule = Rule {
            names: "IMG_*".into(),
            endings: "zip, .rar".into(),
            older_than_days: Some(30),
            larger_than_mb: Some(5),
            action: Act::Move("Archives".into()),
            ..Default::default()
        };
        let text = "IMG_*, *.zip *.rar, older than 30 days, larger than 5 MB";
        assert_eq!(conditions(&rule), text);
        assert_eq!(action_text(&rule), "Move to Archives");
    }

    #[test]
    fn numbers_are_whole_or_nothing() {
        assert_eq!(number(" "), Ok(None));
        assert_eq!(number(" 30 "), Ok(Some(30)));
        for bad in ["-1", "1.5", "30 days", "99999999999"] {
            assert!(number(bad).is_err(), "{bad}");
        }
    }
}
