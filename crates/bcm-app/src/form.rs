// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! A dialog with text fields, choices and switches. All tools ask with it.

use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, Role, Subscription, Window, div,
    prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputEvent, InputState};

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::language::tr;
use crate::ui::button;

/// What the user is asked for.
pub enum Ask {
    Text {
        label: &'static str,
        start: String,
    },
    /// Shown as dots.
    Secret(&'static str),
    Choice {
        label: &'static str,
        options: Vec<String>,
        start: usize,
    },
    Switch {
        label: &'static str,
        start: bool,
    },
}

enum Field {
    Text(&'static str, Entity<InputState>),
    Choice(&'static str, Vec<String>, usize),
    Switch(&'static str, bool),
}

/// The answers, by position of the question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answers(Vec<Answer>);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    Text(String),
    Choice(usize),
    Switch(bool),
}

impl Answers {
    pub fn text(&self, index: usize) -> &str {
        match self.0.get(index) {
            Some(Answer::Text(text)) => text,
            _ => "",
        }
    }

    pub fn choice(&self, index: usize) -> usize {
        match self.0.get(index) {
            Some(Answer::Choice(choice)) => *choice,
            _ => 0,
        }
    }

    pub fn on(&self, index: usize) -> bool {
        self.0.get(index) == Some(&Answer::Switch(true))
    }
}

/// Starts the work. An error keeps the form open and is shown in it.
type Then =
    Rc<dyn Fn(&mut Browser, &Answers, &mut Window, &mut Context<Browser>) -> Result<(), String>>;
/// Lines that show what would happen with these answers. Must be quick.
type Outlook = Rc<dyn Fn(&Answers) -> Vec<(String, Tone)>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Quiet,
    Problem,
}

pub struct Form {
    pub title: String,
    lines: Vec<String>,
    fields: Vec<Field>,
    yes: &'static str,
    problem: Option<String>,
    then: Then,
    outlook: Option<Outlook>,
    _changes: Vec<Subscription>,
}

impl Form {
    fn answers(&self, cx: &gpui::App) -> Answers {
        let answer = |field: &Field| match field {
            Field::Text(_, input) => Answer::Text(input.read(cx).value().to_string()),
            Field::Choice(_, _, chosen) => Answer::Choice(*chosen),
            Field::Switch(_, on) => Answer::Switch(*on),
        };
        Answers(self.fields.iter().map(answer).collect())
    }

    /// Whether the answers are explained beside the fields, which needs more room.
    pub fn is_wide(&self) -> bool {
        self.outlook.is_some()
    }

    pub fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        self.fields.iter().filter_map(|field| match field {
            Field::Text(_, input) => Some(input),
            _ => None,
        })
    }
}

impl Browser {
    #[allow(clippy::too_many_arguments, reason = "each is used once by name")]
    pub fn ask(
        &mut self,
        title: impl Into<String>,
        lines: Vec<String>,
        asks: Vec<Ask>,
        yes: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, &Answers, &mut Window, &mut Context<Self>) -> Result<(), String>
        + 'static,
    ) {
        let mut changes = Vec::new();
        let mut text =
            |start: String, masked: bool, cx: &mut Context<Self>| {
                let input = cx.new(|cx| InputState::new(window, cx).masked(masked));
                input.update(cx, |input, cx| input.set_value(start, window, cx));
                changes.push(
                    cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                        InputEvent::Change => {
                            if let Some(form) = &mut this.form {
                                form.problem = None;
                            }
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.send_form(window, cx),
                        _ => {}
                    }),
                );
                input
            };
        let fields: Vec<Field> = asks
            .into_iter()
            .map(|ask| match ask {
                Ask::Text { label, start } => Field::Text(label, text(start, false, cx)),
                Ask::Secret(label) => Field::Text(label, text(String::new(), true, cx)),
                Ask::Choice {
                    label,
                    options,
                    start,
                } => Field::Choice(label, options, start),
                Ask::Switch { label, start } => Field::Switch(label, start),
            })
            .collect();
        let form = Form {
            title: title.into(),
            lines,
            fields,
            yes,
            problem: None,
            then: Rc::new(then),
            outlook: None,
            _changes: changes,
        };
        let first = form.inputs().next().cloned();
        self.form = Some(form);
        self.overlay = Overlay::Form;
        match first {
            Some(input) => input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            }),
            None => self.dialog_focus[0].focus(window, cx),
        }
        cx.notify();
    }

    /// Shows live what the answers mean, below the fields.
    pub fn show_outlook(&mut self, outlook: impl Fn(&Answers) -> Vec<(String, Tone)> + 'static) {
        if let Some(form) = &mut self.form {
            form.outlook = Some(Rc::new(outlook));
        }
    }

    pub fn send_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.take() else {
            return;
        };
        let answers = form.answers(cx);
        self.overlay = Overlay::None;
        self.focus_list(window, cx);
        let then = form.then.clone();
        if let Err(problem) = then(self, &answers, window, cx) {
            let first = form.inputs().next().cloned();
            self.form = Some(Form {
                problem: Some(problem),
                ..form
            });
            self.overlay = Overlay::Form;
            if let Some(input) = first {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
        }
        cx.notify();
    }

    pub fn change_field(&mut self, index: usize, choice: usize, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.form {
            form.problem = None;
            match form.fields.get_mut(index) {
                Some(Field::Choice(_, _, chosen)) => *chosen = choice,
                Some(Field::Switch(_, on)) => *on = !*on,
                _ => {}
            }
        }
        cx.notify();
    }

    /// Moves the focus through the fields and buttons.
    pub fn focus_in_form(&self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let _ = &self.form;
        if step > 0 {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
    }

    pub fn render_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let fields = form.fields.iter().enumerate().map(|(index, field)| {
            let row = div().flex().flex_col().gap_1().text_sm();
            let label = |text: &'static str| div().text_color(muted).child(tr(text));
            match field {
                Field::Text(name, input) => row.child(label(name)).child(Input::new(input)),
                Field::Choice(name, options, chosen) => {
                    // Many choices stand in even columns, so that none is left alone in a line.
                    let choices = match options.len() > 4 {
                        true => div().grid().grid_cols(3).gap_1(),
                        false => div().row().flex_wrap().gap_1(),
                    };
                    row.child(label(name))
                        .child(
                            choices.children(options.iter().enumerate().map(|(at, option)| {
                                let on = at == *chosen;
                                button(("form-choice", index * 100 + at), option.clone(), cx)
                                    .role(Role::RadioButton)
                                    .aria_selected(on)
                                    .px_2()
                                    .py_1()
                                    .border_color(cx.theme().border)
                                    .when(on, |b| {
                                        b.bg(cx.theme().list_active)
                                            .border_color(cx.theme().primary)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.change_field(index, at, cx);
                                    }))
                                    .child(tr(option.clone()))
                            })),
                        )
                }
                Field::Switch(name, on) => row.child(
                    button(("form-switch", index), *name, cx)
                        .role(Role::CheckBox)
                        .aria_toggled((*on).into())
                        .anchored_at_start()
                        .gap_2()
                        .px_1()
                        .py_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_field(index, 0, cx);
                        }))
                        .child(
                            div()
                                .size(px(16.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(cx.theme().border)
                                .row()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .when(*on, |mark| {
                                    mark.bg(cx.theme().primary)
                                        .text_color(cx.theme().primary_foreground)
                                        .child("\u{2713}")
                                }),
                        )
                        .child(tr(*name)),
                ),
            }
        });
        let outlook = form.outlook.as_ref().map(|show| {
            let lines = show(&form.answers(cx)).into_iter().map(|(line, tone)| {
                div()
                    .truncate()
                    .text_color(match tone {
                        Tone::Normal => cx.theme().foreground,
                        Tone::Quiet => muted,
                        Tone::Problem => cx.theme().danger,
                    })
                    .child(line)
            });
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded(px(6.))
                .bg(cx.theme().secondary)
                .text_sm()
                .children(lines)
        });
        let action = |id: &'static str, label: &'static str, cx: &Context<Self>| {
            button(id, label, cx)
                .px_4()
                .py_1()
                .text_sm()
                .border_color(cx.theme().border)
                .child(tr(label))
        };
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .children(
                form.lines
                    .iter()
                    .map(|line| div().text_sm().text_color(muted).child(tr(line.clone()))),
            )
            .children(fields);
        let content = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .min_h_0()
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(form.title.clone())),
            )
            .child(
                div()
                    .id("form-fields")
                    .min_h_0()
                    .overflow_y_scroll()
                    .row()
                    .gap_4()
                    // Room for the focus ring of the fields.
                    .p_1()
                    .child(body)
                    .children(outlook),
            )
            .children(form.problem.as_ref().map(|problem| {
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(problem.clone())
            }))
            .child(
                div()
                    .flex_none()
                    .row()
                    .gap_2()
                    .child(
                        action("form-yes", form.yes, cx)
                            .track_focus(&self.dialog_focus[0])
                            .bg(cx.theme().primary)
                            .text_color(cx.theme().primary_foreground)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_form(window, cx);
                            })),
                    )
                    .child(
                        action("form-no", "Cancel", cx)
                            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                    ),
            );
        Some(content.into_any_element())
    }
}
