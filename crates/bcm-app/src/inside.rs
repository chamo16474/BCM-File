// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Looks into a locked file. Names, text and pictures are only in the memory of this program,
//! until the page is closed. Nothing is written, unless the user takes an item out.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bcm_vault::{Error, Opened};
use gpui::{AnyElement, Context, ImageSource, ObjectFit, Window, div, img, prelude::*, px};
use gpui_component::ActiveTheme;
use gpui_component::scroll::ScrollableElement;

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::form::{Ask, Tone};
use crate::format;
use crate::pages::{Lines, Page, row, tool};
use crate::picture::{self, Content};
use crate::symbols::{name_of_file, symbol};
use crate::tab::name_of;
use crate::vault::{is_locked, key_of};

const LARGEST: u32 = 1600;

pub struct Inside {
    pub opened: Arc<Opened>,
    pub chosen: Option<usize>,
    pub content: Content,
}

impl Browser {
    /// Asks for the password, and shows what is in the selected locked file.
    pub fn look_inside(
        &mut self,
        problem: Option<(PathBuf, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (file, problem) = match problem {
            Some((file, problem)) => (file, Some(problem)),
            None => match self.one_target() {
                Some(file) if is_locked(&file) => (file, None),
                Some(_) => {
                    self.message = Some("Select a locked file.".into());
                    return;
                }
                None => return,
            },
        };
        self.ask(
            format!("Look inside {}", name_of(&file)),
            problem.into_iter().collect(),
            vec![Ask::Secret("Password or recovery key")],
            "Look inside",
            window,
            cx,
            move |this, answers, window, cx| {
                let key = key_of(answers.text(0))?;
                let file = file.clone();
                let locked = file.clone();
                this.run_task(
                    format!("Reading {}", name_of(&file)),
                    None,
                    window,
                    cx,
                    move |control| Opened::look(&locked, &key, control),
                    move |this, result, window, cx| match result {
                        Ok(opened) if this.overlay == Overlay::None => {
                            let page = Inside {
                                opened: Arc::new(opened),
                                chosen: None,
                                content: Content::Empty,
                            };
                            this.open_page(Page::Inside(Box::new(page)), window, cx);
                        }
                        // The user does something else now.
                        Ok(_) => {}
                        Err(Error::WrongKey) => {
                            let text = "This password or recovery key is wrong.".to_owned();
                            this.look_inside(Some((file, text)), window, cx);
                        }
                        Err(error) => this.message = Some(format!("Not opened: {error}.").into()),
                    },
                );
                Ok(())
            },
        );
    }

    /// Removes the picture from the memory of the graphics card, too.
    pub fn forget_inside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Page::Inside(page)) = &mut self.results
            && let Content::Picture { image, .. } =
                std::mem::replace(&mut page.content, Content::Empty)
        {
            cx.drop_image(image, Some(window));
        }
    }

    fn show_inside(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_inside(window, cx);
        let Some(Page::Inside(page)) = &mut self.results else {
            return;
        };
        page.chosen = Some(index);
        cx.notify();
        let Some(item) = page.opened.items.get(index).filter(|item| !item.folder) else {
            return;
        };
        let most = picture::needed_in_memory(&item.path);
        if item.size > most && picture::is_picture(&item.path) {
            page.content = Content::Note("This picture is too large to show here.".to_owned());
            return;
        }
        let (opened, path) = (page.opened.clone(), item.path.clone());
        let source = opened.clone();
        self.run_task(
            "Reading a locked item",
            None,
            window,
            cx,
            move |control| match opened.read(&path, most, control) {
                Ok(bytes) => picture::from_memory(&path, bytes, LARGEST),
                Err(error) => Content::Note(format!("This item cannot be read: {error}.")),
            },
            move |this, content, _, _| {
                // Another item may be chosen by now.
                if let Some(Page::Inside(page)) = &mut this.results
                    && page.chosen == Some(index)
                    && Arc::ptr_eq(&page.opened, &source)
                {
                    page.content = content;
                }
            },
        );
    }

    fn take_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Inside(page)) = &self.results else {
            return;
        };
        let item = page.chosen.and_then(|index| page.opened.items.get(index));
        let Some(path) = item.map(|item| item.path.clone()) else {
            return;
        };
        let opened = page.opened.clone();
        let folder = opened.path().parent().unwrap_or(Path::new("")).to_owned();
        self.run_task(
            "Taking an item out",
            None,
            window,
            cx,
            {
                let folder = folder.clone();
                move |control| opened.take_out(&path, &folder, control)
            },
            move |this, result, window, cx| match result {
                Ok(done) => {
                    this.refresh(&[folder], cx);
                    let name = name_of(&done.path);
                    if done.problems.is_empty() {
                        this.message =
                            Some(format!("Took out {name}. This copy is not locked.").into());
                        return;
                    }
                    let lines = done.problems.into_iter();
                    let lines = lines.map(|line| (line, Tone::Problem)).collect();
                    let title = format!("{name} was taken out, but with differences");
                    this.forget_inside(window, cx);
                    this.open_page(Page::Lines(Lines { title, lines }), window, cx);
                }
                Err(error) => this.message = Some(format!("Not taken out: {error}.").into()),
            },
        );
    }

    pub fn render_inside(&self, page: &Inside, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let list = self.page_list(page.opened.items.len(), cx, |this, index, cx| {
            let Some(Page::Inside(page)) = &this.results else {
                return None;
            };
            let item = page.opened.items.get(index)?;
            let depth = item.path.components().count().saturating_sub(1);
            let color = cx.theme().muted_foreground;
            let line = row(("inside", index), cx)
                .pad_start(px(8. + 16. * depth.min(12) as f32))
                .when(page.chosen == Some(index), |line| {
                    line.bg(cx.theme().list_active)
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_inside(index, window, cx);
                }))
                .child(match item.folder {
                    true => symbol("folder", 20.),
                    false => symbol(&name_of_file(&item.path), 20.),
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(name_of(&item.path)),
                );
            let size = (!item.folder).then(|| format::bytes(item.size));
            Some(
                line.children(size.map(|size| div().flex_none().text_color(color).child(size)))
                    .into_any_element(),
            )
        });
        let hint = "Nothing is written to the drive while you look.";
        let bar = self
            .bar()
            .when(page.chosen.is_some(), |bar| {
                bar.child(
                    tool("take-out", "Take out a copy", cx)
                        .on_click(cx.listener(|this, _, window, cx| this.take_out(window, cx))),
                )
            })
            .child(div().text_color(muted).child(crate::language::tr(hint)));
        let shown = match &page.content {
            Content::Picture { image, .. } => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(ImageSource::Render(image.clone()))
                        .debug_selector(|| "inside-picture".to_owned())
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown),
                )
                .into_any_element(),
            // No links and no Markdown: a text from here must not load anything.
            Content::Text(lines) => div()
                .debug_selector(|| "inside-text".to_owned())
                .size_full()
                .font_family("Cascadia Mono")
                .text_sm()
                .child(
                    div().size_full().overflow_y_scrollbar().children(
                        lines
                            .iter()
                            .take(2_000)
                            .cloned()
                            .map(|line| div().child(line)),
                    ),
                )
                .into_any_element(),
            Content::Note(note) => div()
                .text_color(muted)
                .child(note.clone())
                .into_any_element(),
            _ if page.chosen.is_none() => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child(crate::language::tr(
                    "Choose an item from the list to see it here.",
                ))
                .into_any_element(),
            _ => div().into_any_element(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(
                div().row().flex_1().min_h_0().child(list.h_full()).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .p_3()
                        .overflow_hidden()
                        .child(shown),
                ),
            )
            .into_any_element()
    }
}
