// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Draws questions and the progress of operations.

use bcm_ops::{Job, Kind, Phase};
use gpui::{
    AnyElement, App, Context, Div, Focusable as _, FontWeight, Role, Stateful, Window, div,
    prelude::*, px, relative,
};
use gpui_component::ActiveTheme;
use gpui_component::input::Input;

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::format;
use crate::language::tr;
use crate::naming::Naming;
use crate::operations::{Reply, job_title, limit_text};
use crate::tasks::{Counts, Task};
use crate::ui::button;

const CLOSE: &str = "Close";

fn text_button(id: impl Into<gpui::ElementId>, label: String, cx: &App) -> Stateful<Div> {
    button(id, label.clone(), cx)
        .px_3()
        .py_1()
        .text_sm()
        .border_color(cx.theme().border)
        .child(tr(label))
}

impl Browser {
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        [
            &self.path_input,
            &self.filter_input,
            &self.sidebar_input,
            &self.palette_input,
            &self.name_input,
            &self.finder.input,
        ]
        .into_iter()
        .chain(self.page.inputs())
        .chain(self.form.iter().flat_map(|form| form.inputs()))
        .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn render_name(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = match self.naming {
            Some(Naming::File(_)) => "New file",
            Some(Naming::Item(_)) => "Rename",
            _ => "New folder",
        };
        div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(tr(title)))
            .child(Input::new(&self.name_input))
            .child(match &self.name_problem {
                Some(problem) => div().text_color(cx.theme().danger).child(problem.clone()),
                None => div()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("Enter to confirm, Escape to cancel")),
            })
            .into_any_element()
    }

    pub fn render_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.dialog()?;
        let names = match self.overlay {
            Overlay::Conflicts => self.render_conflicts(cx),
            _ => None,
        };
        let buttons = dialog.buttons.into_iter().zip(&self.dialog_focus);
        let buttons = buttons.enumerate().map(|(index, ((label, reply), focus))| {
            let switch = reply == Reply::ForAll;
            let on = switch && self.for_all;
            let label = if on {
                format!("\u{2713} {}", tr(label))
            } else {
                label.to_owned()
            };
            text_button(("reply", index), label, cx)
                .track_focus(focus)
                .when(switch, |button| {
                    button.role(Role::CheckBox).aria_toggled(on.into())
                })
                .when(on, |button| button.bg(cx.theme().list_active))
                .on_click(cx.listener(move |this, _, window, cx| this.reply(reply, window, cx)))
        });
        let content = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(dialog.title)),
            )
            .children(dialog.lines.into_iter().map(|line| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(line))
            }))
            .when(names.is_some(), |content| {
                content.on_key_down(cx.listener(Self::on_conflict_key))
            })
            .children(names)
            .child(div().pt_2().row().flex_wrap().gap_2().children(buttons));
        Some(content.into_any_element())
    }

    /// One line per operation, above the bottom edge. `None` if there is nothing to show.
    pub fn render_jobs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let jobs = self.queue.jobs();
        let mut rows: Vec<_> = jobs.iter().map(|job| self.render_job(job, cx)).collect();
        let tasks = self.tasks.iter().filter(|task| task.is_shown());
        rows.extend(tasks.map(|task| render_task(task, cx)));
        if rows.is_empty() {
            return None;
        }
        Some(
            div()
                .id("jobs")
                .role(Role::List)
                .aria_label("Operations")
                .flex_none()
                .max_h(px(220.))
                .overflow_y_scroll()
                .m_1()
                .p_2()
                .gap_2()
                .flex()
                .flex_col()
                .rounded(px(6.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .text_sm()
                .children(rows)
                .into_any_element(),
        )
    }

    fn render_job(&self, job: &std::sync::Arc<Job>, cx: &mut Context<Self>) -> AnyElement {
        let id = job.id;
        let muted = cx.theme().muted_foreground;
        let phase = job.phase();
        let (bytes, total) = (job.control.bytes(), job.total_bytes());
        let mut lines = Vec::new();
        let mut time_left = None;
        let status = match &phase {
            Phase::Waiting => "Waits for another operation on this drive".to_owned(),
            Phase::Choosing(_) | Phase::Asking(_) => "Waits for your answer".to_owned(),
            Phase::Planning => "Looks at the files".to_owned(),
            Phase::Running if job.control.is_paused() => "Paused".to_owned(),
            Phase::Running if !matches!(job.operation.kind, Kind::Copy | Kind::Move) => {
                String::new()
            }
            Phase::Running => {
                let done = format::bytes(bytes);
                let rate = self.rates.get(&id);
                let speed = rate.map_or(0., |rate| rate.per_second) as u64;
                match total {
                    Some(total) => {
                        let left = rate.and_then(|rate| {
                            rate.seconds_left(total.checked_sub(bytes).filter(|left| *left > 0)?)
                        });
                        time_left = left.map(|seconds| tr(format::time_left(seconds)));
                        format!(
                            "{done} of {}, {}/s",
                            format::bytes(total),
                            format::bytes(speed)
                        )
                    }
                    None => done,
                }
            }
            Phase::Done(report) => {
                let problems = report.failed.iter().chain(&report.warnings);
                lines = problems
                    .take(20)
                    .map(|problem| format!("{}: {}", problem.path.display(), problem.message))
                    .collect();
                format!(
                    "{} not done, {} with a note",
                    report.failed.len(),
                    report.warnings.len()
                )
            }
            Phase::Failed(message) => format!("Not done: {message}"),
        };
        let share = match total {
            Some(total) if total > 0 && !phase.is_over() => (bytes as f32 / total as f32).min(1.),
            _ => 0.,
        };
        let title = tr(job_title(&job.operation)).to_string();
        let mut status = tr(status).to_string();
        if let Some(left) = time_left {
            status = format!("{status}, {left}");
        }
        let mut buttons = Vec::new();
        if phase.is_over() {
            let close = text_button(("close-job", id as usize), CLOSE.to_owned(), cx);
            buttons.push(close.on_click(cx.listener(move |this, _, _, cx| {
                this.queue.forget(id);
                cx.notify();
            })));
        } else {
            let (paused, limit) = (job.control.is_paused(), job.control.limit());
            let (first, second, third) = (job.clone(), job.clone(), job.clone());
            if job.operation.kind != Kind::DeletePermanently {
                buttons.push(
                    text_button(("limit-job", id as usize), limit_text(limit), cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.next_limit(&first, cx))),
                );
            }
            let label = if paused { "Resume" } else { "Pause" };
            buttons.push(
                text_button(("pause-job", id as usize), label.to_owned(), cx).on_click(
                    cx.listener(move |_, _, _, cx| {
                        second.control.set_paused(!paused);
                        cx.notify();
                    }),
                ),
            );
            buttons.push(
                text_button(("stop-job", id as usize), "Stop".to_owned(), cx).on_click(
                    cx.listener(move |_, _, _, cx| {
                        third.control.cancel();
                        cx.notify();
                    }),
                ),
            );
        }
        div()
            .id(("job", id as usize))
            .role(Role::ListItem)
            .aria_label(format!("{title}. {status}"))
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .row()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(div().flex_none().text_color(muted).child(status))
                    .children(buttons),
            )
            .when(!phase.is_over() && share > 0., |row| {
                row.child(progress_bar(share, cx))
            })
            .children(
                lines
                    .into_iter()
                    .map(|line| div().text_xs().text_color(muted).child(line)),
            )
            .into_any_element()
    }
}

fn progress_bar(share: f32, cx: &App) -> Div {
    div()
        .h(px(4.))
        .w_full()
        .rounded(px(2.))
        .bg(cx.theme().border)
        .child(
            div()
                .h_full()
                .w(relative(share))
                .rounded(px(2.))
                .bg(cx.theme().primary),
        )
}

fn render_task(task: &Task, cx: &mut Context<Browser>) -> AnyElement {
    let bytes = task.control.bytes();
    let paused = task.control.is_paused();
    let share = task.total.filter(|total| *total > 0);
    let share = share.map(|total| (bytes as f32 / total as f32).min(1.));
    let status = match (paused, task.total) {
        (true, _) => "Paused".to_owned(),
        (_, Some(total)) if task.counts == Counts::Items => format!("{bytes} of {total}"),
        (_, Some(total)) if total > 0 => {
            format!("{} of {}", format::bytes(bytes), format::bytes(total))
        }
        _ if bytes > 0 => format::bytes(bytes),
        _ => "Working".to_owned(),
    };
    let id = task.id as usize;
    let (first, second) = (task.control.clone(), task.control.clone());
    let pause = if paused { "Resume" } else { "Pause" };
    div()
        .id(("task", id))
        .role(Role::ListItem)
        .aria_label(format!("{}. {status}", task.title))
        .flex()
        .flex_none()
        .flex_col()
        .gap_1()
        .child(
            div()
                .row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(task.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(cx.theme().muted_foreground)
                        .child(status),
                )
                .children((task.counts == Counts::Bytes).then(|| {
                    text_button(("pause-task", id), pause.to_owned(), cx).on_click(cx.listener(
                        move |_, _, _, cx| {
                            first.set_paused(!paused);
                            cx.notify();
                        },
                    ))
                }))
                .child(
                    text_button(("stop-task", id), "Stop".to_owned(), cx).on_click(cx.listener(
                        move |_, _, _, cx| {
                            second.cancel();
                            cx.notify();
                        },
                    )),
                ),
        )
        .children(share.map(|share| progress_bar(share, cx)))
        .into_any_element()
}
