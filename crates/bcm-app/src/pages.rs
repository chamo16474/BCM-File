// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The large pages that show what a tool has found.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bcm_ops::compare::{self, Do, Mode, Row, State};
use bcm_ops::diff::Pair;
use bcm_ops::duplicates::Group;
use bcm_ops::sizes::{Rect, Sizes, treemap};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, FontWeight, Hsla, Pixels, Role, ScrollStrategy,
    SharedString, Stateful, UniformListScrollHandle, Window, div, prelude::*, px, relative,
    uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::scroll::ScrollableElement;

use crate::browser::{Browser, Overlay};
use crate::details::Hidden;
use crate::direction::Directed as _;
use crate::form::Tone;
use crate::format;
use crate::inside::Inside;
use crate::language::tr;
use crate::marks::Marked;
use crate::operations::items_text;
use crate::organize::Organize;
use crate::repository::Changes;
use crate::tab::name_of;
use crate::ui::{button, icon};
use crate::vault::Recovery;

const LINE: f32 = 28.;
const FONT: &str = "Cascadia Mono";

pub enum Page {
    /// Lines of text, such as checksums or problems.
    Lines(Lines),
    Duplicates(Duplicates),
    Compare(Comparison),
    Diff(Diff),
    Space(Space),
    Marked(Marked),
    /// Changed files of a Git repository.
    Changes(Changes),
    /// Extra streams and permissions.
    Hidden(Hidden),
    /// Saved panes and tabs. They are in the settings.
    Workspaces,
    /// The recovery key after locking.
    Recovery(Box<Recovery>),
    /// The contents of a locked file.
    Inside(Box<Inside>),
    /// Rules, and what they would do in a folder.
    Organize(Organize),
}

pub struct Lines {
    pub title: String,
    pub lines: Vec<(String, Tone)>,
}

pub struct Duplicates {
    groups: Vec<Group>,
    /// Every line of the list: a group, and a file of it or its heading.
    rows: Vec<(usize, Option<usize>)>,
    chosen: HashSet<(usize, usize)>,
    note: String,
}

pub struct Comparison {
    pub left: PathBuf,
    pub right: PathBuf,
    pub contents: bool,
    rows: Vec<Row>,
    /// Rows that are shown, by position.
    shown: Vec<usize>,
    /// Rows that the user takes out.
    left_out: HashSet<usize>,
    pub mode: Mode,
    show_same: bool,
}

pub struct Diff {
    pub names: [String; 2],
    pub texts: [Arc<Vec<SharedString>>; 2],
    pub pairs: Vec<Pair>,
    /// The difference that the button shows next.
    pub next: usize,
}

pub struct Space {
    pub sizes: Sizes,
    /// The folder that is shown.
    at: usize,
}

impl Duplicates {
    pub fn new(groups: Vec<Group>, note: String) -> Self {
        let mut this = Self {
            groups,
            rows: Vec::new(),
            chosen: HashSet::new(),
            note,
        };
        this.arrange();
        this
    }

    fn arrange(&mut self) {
        self.rows = self
            .groups
            .iter()
            .enumerate()
            .flat_map(|(index, group)| {
                let files = (0..group.files.len()).map(move |file| (index, Some(file)));
                std::iter::once((index, None)).chain(files)
            })
            .collect();
    }

    /// Chooses all files but the oldest or newest of every group.
    fn choose_all_but(&mut self, oldest: bool) {
        self.chosen.clear();
        for (index, group) in self.groups.iter().enumerate() {
            let last = group.files.len() - 1;
            let keep = if oldest { 0 } else { last };
            let others = (0..=last).filter(|file| *file != keep);
            self.chosen.extend(others.map(|file| (index, file)));
        }
    }

    /// Returns false if the last file of its group would be chosen. One always stays.
    fn toggle(&mut self, group: usize, file: usize) -> bool {
        if self.chosen.remove(&(group, file)) {
            return true;
        }
        let taken = self.chosen.iter().filter(|(other, _)| *other == group);
        if taken.count() + 1 == self.groups[group].files.len() {
            return false;
        }
        self.chosen.insert((group, file));
        true
    }

    fn chosen_paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self
            .chosen
            .iter()
            .map(|(group, file)| self.groups[*group].files[*file].path.clone())
            .collect();
        paths.sort();
        paths
    }

    fn chosen_bytes(&self) -> u64 {
        self.chosen
            .iter()
            .map(|(group, _)| self.groups[*group].size)
            .sum()
    }

    /// Takes deleted files out. Groups with one file left are no duplicates any more.
    fn forget(&mut self, gone: &HashSet<PathBuf>) {
        for group in &mut self.groups {
            group.files.retain(|file| !gone.contains(&file.path));
        }
        self.groups.retain(|group| group.files.len() > 1);
        self.chosen.clear();
        self.arrange();
    }
}

impl Comparison {
    pub fn new(left: PathBuf, right: PathBuf, contents: bool, rows: Vec<Row>) -> Self {
        let mut this = Self {
            left,
            right,
            contents,
            rows,
            shown: Vec::new(),
            left_out: HashSet::new(),
            mode: Mode::Both,
            show_same: false,
        };
        this.arrange();
        this
    }

    fn arrange(&mut self) {
        self.shown = (0..self.rows.len())
            .filter(|index| self.show_same || self.rows[*index].state != State::Same)
            .collect();
    }

    fn action(&self, index: usize) -> Option<Do> {
        let action = compare::action(&self.rows[index], self.mode);
        action.filter(|_| !self.left_out.contains(&index))
    }

    pub fn actions(&self) -> Vec<(Row, Do)> {
        (0..self.rows.len())
            .filter_map(|index| Some((self.rows[index].clone(), self.action(index)?)))
            .collect()
    }
}

impl Space {
    pub fn new(sizes: Sizes) -> Self {
        Self { sizes, at: 0 }
    }
}

pub fn check(on: bool, cx: &App) -> Div {
    div()
        .flex_none()
        .size(px(16.))
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().border)
        .row()
        .items_center()
        .justify_center()
        .text_xs()
        .when(on, |mark| {
            mark.bg(cx.theme().primary)
                .text_color(cx.theme().primary_foreground)
                .child("\u{2713}")
        })
}

pub fn tool(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let label = label.into();
    button(id, label.clone(), cx)
        .px_3()
        .py_1()
        .text_sm()
        .border_color(cx.theme().border)
        .child(tr(label))
}

pub fn row(id: (&'static str, usize), cx: &App) -> Stateful<Div> {
    let hover = cx.theme().list_hover;
    div()
        .id(id)
        .debug_selector(move || format!("{}-{}", id.0, id.1))
        .role(Role::ListItem)
        .row()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(LINE))
        .w_full()
        .px_2()
        .text_sm()
        .rounded(px(4.))
        .hover(move |style| style.bg(hover))
}

pub fn cell(text: String, width: Pixels, cx: &App) -> Div {
    div()
        .flex_none()
        .w(width)
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

impl Browser {
    pub fn open_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows_key() {
            // The key exists only on that page, so everything else waits until it is closed.
            self.waiting_pages.push(page);
            return;
        }
        self.results = Some(page);
        self.results_scroll = UniformListScrollHandle::new();
        self.overlay = Overlay::Page;
        self.dialog_focus[0].focus(window, cx);
        cx.notify();
    }

    /// A recovery key that the user may not have written down yet.
    pub fn shows_key(&self) -> bool {
        matches!(self.results, Some(Page::Recovery(_)))
    }

    /// Asks whether the recovery key is saved, and runs `then` only if it is. Any other answer
    /// shows the key again.
    pub fn ask_about_key(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let lines = vec![
            "The recovery key is shown only this once. BCM Files keeps no copy of it.".into(),
            "If you forget the password and do not have the key, nobody can open the locked file."
                .into(),
        ];
        let yes = "I saved the key";
        self.confirm("Did you save the key?".into(), lines, yes, window, cx, then);
    }

    /// Closes the page, and shows the next one that was waiting for it.
    pub fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_inside(window, cx);
        self.results = None;
        self.close_overlay(window, cx);
        if !self.waiting_pages.is_empty() {
            let page = self.waiting_pages.remove(0);
            self.open_page(page, window, cx);
        }
    }

    /// Closes what is on top. A recovery key that was below it is on top again.
    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.shows_key() {
            true => {
                self.overlay = Overlay::Page;
                self.dialog_focus[0].focus(window, cx);
            }
            false => {
                self.overlay = Overlay::None;
                self.focus_list(window, cx);
            }
        }
        cx.notify();
    }

    pub fn page_title(&self) -> String {
        match &self.results {
            Some(Page::Lines(page)) => page.title.clone(),
            Some(Page::Duplicates(_)) => "Duplicate files".into(),
            Some(Page::Compare(_)) => "Compare folders".into(),
            Some(Page::Diff(_)) => "Compare files".into(),
            Some(Page::Space(page)) => format!("Space used by {}", name_of(&page.sizes.root)),
            Some(Page::Marked(_)) => "Marked items".into(),
            Some(Page::Changes(_)) => "Git".into(),
            Some(Page::Hidden(page)) => Self::hidden_title(page),
            Some(Page::Workspaces) => "Workspaces".into(),
            Some(Page::Recovery(_)) => "Locked".into(),
            Some(Page::Inside(page)) => format!("Inside {}", name_of(page.opened.path())),
            Some(Page::Organize(page)) => format!("Tidy up {}", name_of(&page.folder)),
            None => String::new(),
        }
    }

    pub fn render_page(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = self.results.as_ref()?;
        let content = match page {
            Page::Lines(page) => self.render_lines(page, cx),
            Page::Duplicates(page) => self.render_duplicates(page, cx),
            Page::Compare(page) => self.render_comparison(page, cx),
            Page::Diff(page) => self.render_diff(page, cx),
            Page::Space(page) => self.render_space(page, cx),
            Page::Marked(page) => self.render_marked(page, cx),
            Page::Changes(page) => self.render_changes(page, cx),
            Page::Hidden(page) => self.render_hidden(page, cx),
            Page::Workspaces => self.render_workspaces(cx),
            Page::Recovery(page) => self.render_recovery(page, cx),
            Page::Inside(page) => self.render_inside(page, cx),
            Page::Organize(page) => self.render_organize(page, cx),
        };
        let head = div()
            .row()
            .flex_none()
            .items_center()
            .gap_2()
            .px_4()
            .pt_3()
            .pb_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(self.page_title())),
            )
            .child(
                button("close-page", "Close", cx)
                    .track_focus(&self.dialog_focus[0])
                    .size(px(30.))
                    .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)))
                    .child(icon("\u{e711}")),
            );
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(content);
        Some(column.into_any_element())
    }

    /// A list that fills the page.
    pub fn page_list(
        &self,
        count: usize,
        cx: &mut Context<Self>,
        line: impl Fn(&Self, usize, &mut Context<Self>) -> Option<AnyElement> + 'static,
    ) -> Div {
        let rows = uniform_list(
            "page-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|index| line(this, index, cx))
                    .collect::<Vec<_>>()
            }),
        );
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .px_2()
            .child(rows.track_scroll(&self.results_scroll).size_full())
            .vertical_scrollbar(&self.results_scroll)
    }

    pub fn bar(&self) -> Div {
        div()
            .row()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .pb_2()
            .text_sm()
    }

    // ---- Lines ----

    fn render_lines(&self, page: &Lines, cx: &mut Context<Self>) -> AnyElement {
        let list = self.page_list(page.lines.len(), cx, |this, index, cx| {
            let Some(Page::Lines(page)) = &this.results else {
                return None;
            };
            let (text, tone) = page.lines.get(index)?;
            let color = match tone {
                Tone::Normal => cx.theme().foreground,
                Tone::Quiet => cx.theme().muted_foreground,
                Tone::Problem => cx.theme().danger,
            };
            let line = row(("line", index), cx)
                .text_color(color)
                .when(*tone == Tone::Normal, |line| line.font_family(FONT));
            Some(
                line.child(div().truncate().child(text.clone()))
                    .into_any_element(),
            )
        });
        let copy = tool("copy-lines", "Copy all", cx).on_click(cx.listener(|this, _, _, cx| {
            if let Some(Page::Lines(page)) = &this.results {
                let lines: Vec<&str> = page.lines.iter().map(|(line, _)| line.as_str()).collect();
                cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\r\n")));
            }
        }));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.bar().child(copy))
            .child(list)
            .into_any_element()
    }

    // ---- Duplicates ----

    fn render_duplicates(&self, page: &Duplicates, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let count = page.chosen.len();
        let wasted: u64 = page.groups.iter().map(Group::wasted).sum();
        let status = match page.groups.len() {
            0 => format!("No duplicates. {}", page.note),
            groups => format!(
                "{groups} groups, {} could be free. {}",
                format::bytes(wasted),
                page.note
            ),
        };
        let choose = |id, label: &'static str, oldest: bool, cx: &mut Context<Self>| {
            tool(id, label, cx).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Page::Duplicates(page)) = &mut this.results {
                    page.choose_all_but(oldest);
                }
                cx.notify();
            }))
        };
        let bar = self
            .bar()
            .when(!page.groups.is_empty(), |bar| {
                bar.child(choose("keep-oldest", "Choose all but the oldest", true, cx))
                    .child(choose(
                        "keep-newest",
                        "Choose all but the newest",
                        false,
                        cx,
                    ))
            })
            .when(count > 0, |bar| {
                let label = format!(
                    "Move {} ({}) to the Recycle Bin",
                    items_text(count),
                    format::bytes(page.chosen_bytes())
                );
                bar.child(
                    tool("delete-duplicates", label, cx)
                        .bg(cx.theme().primary)
                        .text_color(cx.theme().primary_foreground)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.delete_duplicates(window, cx);
                        })),
                )
            })
            .child(div().text_color(muted).child(status));
        let list = self.page_list(page.rows.len(), cx, |this, index, cx| {
            let Some(Page::Duplicates(page)) = &this.results else {
                return None;
            };
            let (group, file) = *page.rows.get(index)?;
            let files = page.groups.get(group)?;
            let Some(at) = file else {
                let text = format!(
                    "{} files with {}",
                    files.files.len(),
                    format::bytes(files.size)
                );
                let line = row(("duplicate", index), cx)
                    .text_color(cx.theme().muted_foreground)
                    .font_weight(FontWeight::SEMIBOLD);
                return Some(line.child(text).into_any_element());
            };
            let file = files.files.get(at)?;
            let on = page.chosen.contains(&(group, at));
            let path = file.path.clone();
            Some(
                row(("duplicate", index), cx)
                    .cursor_pointer()
                    .when(on, |line| line.bg(cx.theme().list_active))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Page::Duplicates(page)) = &mut this.results
                            && !page.toggle(group, at)
                        {
                            page.note = "One file of every group always stays.".into();
                        }
                        cx.notify();
                    }))
                    .child(check(on, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(file.path.to_string_lossy().into_owned()),
                    )
                    .child(cell(format::date(file.modified), px(130.), cx))
                    .child(
                        button(("show-duplicate", index), "Show in its folder", cx)
                            .size(px(24.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.dismiss(window, cx);
                                this.show_item(&path, window, cx);
                            }))
                            .child(icon("\u{e838}")),
                    )
                    .into_any_element(),
            )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(list)
            .into_any_element()
    }

    fn delete_duplicates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Duplicates(page)) = &self.results else {
            return;
        };
        let paths = page.chosen_paths();
        // The page stays, so that more can be chosen. Only files that are gone leave it.
        self.recycle(paths, window, cx);
    }

    /// Takes files that went to the Recycle Bin out of an open page.
    pub fn forget_in_page(&mut self, gone: &[PathBuf]) {
        if let Some(Page::Duplicates(page)) = &mut self.results {
            page.forget(&gone.iter().cloned().collect());
        }
    }

    // ---- Comparing ----

    fn render_comparison(&self, page: &Comparison, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let modes = [
            ("mode-both", "Update both sides", Mode::Both),
            ("mode-right", "Update the right side", Mode::ToRight),
            ("mode-mirror", "Make the right side equal", Mode::Mirror),
        ];
        let modes = modes.map(|(id, label, mode)| {
            let on = page.mode == mode;
            tool(id, label, cx)
                .role(Role::RadioButton)
                .aria_selected(on)
                .when(on, |b| {
                    b.bg(cx.theme().list_active)
                        .border_color(cx.theme().primary)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Page::Compare(page)) = &mut this.results {
                        page.mode = mode;
                    }
                    cx.notify();
                }))
        });
        let actions = page.actions().len();
        let differences = page
            .rows
            .iter()
            .filter(|row| row.state != State::Same)
            .count();
        let status = match differences {
            0 => format!(
                "Both folders are the same: {}.",
                items_text(page.rows.len())
            ),
            count => format!("{} differ.", items_text(count)),
        };
        let same = page.show_same;
        let bar = self
            .bar()
            .children(modes)
            .when(actions > 0, |bar| {
                bar.child(
                    tool(
                        "start-sync",
                        format!("Start with {}", items_text(actions)),
                        cx,
                    )
                    .bg(cx.theme().primary)
                    .text_color(cx.theme().primary_foreground)
                    .on_click(cx.listener(|this, _, window, cx| this.start_sync(window, cx))),
                )
            })
            .child(
                tool("show-same", "Show equal files", cx)
                    .role(Role::CheckBox)
                    .aria_toggled(same.into())
                    .when(same, |b| b.bg(cx.theme().list_active))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(Page::Compare(page)) = &mut this.results {
                            page.show_same = !page.show_same;
                            page.arrange();
                        }
                        cx.notify();
                    })),
            )
            .child(div().text_color(muted).child(status));
        let names = div()
            .row()
            .flex_none()
            .gap_2()
            .px_4()
            .pb_1()
            .text_sm()
            .text_color(muted)
            .child(div().flex_1().min_w_0().truncate().child(format!(
                "Left: {}    Right: {}",
                page.left.display(),
                page.right.display()
            )));
        let list = self.page_list(page.shown.len(), cx, |this, at, cx| {
            let Some(Page::Compare(page)) = &this.results else {
                return None;
            };
            let index = *page.shown.get(at)?;
            let item = page.rows.get(index)?;
            let action = page.action(index);
            let could = compare::action(item, page.mode).is_some();
            let (sign, meaning, color) = describe(item.state, action, cx);
            let side = |details: &Option<bcm_ops::engine::Details>| match details {
                Some(_) if item.folder => "Folder".to_owned(),
                Some(details) => format!(
                    "{}, {}",
                    format::date(details.modified),
                    format::bytes(details.size)
                ),
                None => String::new(),
            };
            Some(
                row(("compared", at), cx)
                    .when(could, |line| {
                        line.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Page::Compare(page)) = &mut this.results
                                    && !page.left_out.remove(&index)
                                {
                                    page.left_out.insert(index);
                                }
                                cx.notify();
                            }))
                    })
                    .child(check(action.is_some(), cx).when(!could, |mark| mark.opacity(0.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(item.path.to_string_lossy().into_owned()),
                    )
                    .child(cell(side(&item.left), px(200.), cx))
                    .child(
                        div()
                            .flex_none()
                            .w(px(24.))
                            .text_color(color)
                            .child(icon(sign)),
                    )
                    .child(cell(side(&item.right), px(200.), cx))
                    .child(cell(meaning.to_owned(), px(150.), cx))
                    .into_any_element(),
            )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(names)
            .child(list)
            .into_any_element()
    }

    // ---- Two texts ----

    fn render_diff(&self, page: &Diff, cx: &mut Context<Self>) -> AnyElement {
        let changes: Vec<usize> = (0..page.pairs.len())
            .filter(|at| !page.pairs[*at].same && (*at == 0 || page.pairs[*at - 1].same))
            .collect();
        let status = match changes.len() {
            0 => "The texts are the same.".to_owned(),
            1 => "1 place differs.".to_owned(),
            count => format!("{count} places differ."),
        };
        let bar = self
            .bar()
            .when(!changes.is_empty(), |bar| {
                bar.child(
                    tool("next-change", "Next difference", cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(Page::Diff(page)) = &mut this.results
                                && let Some(next) = changes.get(page.next % changes.len())
                            {
                                page.next += 1;
                                this.results_scroll
                                    .scroll_to_item(next.saturating_sub(2), ScrollStrategy::Top);
                            }
                            cx.notify();
                        },
                    )),
                )
            })
            .child(div().text_color(cx.theme().muted_foreground).child(status));
        let names = page.names.clone().map(|name| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .child(name)
        });
        let list = self.page_list(page.pairs.len(), cx, |this, at, cx| {
            let Some(Page::Diff(page)) = &this.results else {
                return None;
            };
            let pair = page.pairs.get(at)?;
            let side = |line: Option<usize>, text: &[SharedString], color: Hsla| {
                let content = line.and_then(|line| text.get(line)).cloned();
                div()
                    .row()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .when(!pair.same && line.is_some(), |side| {
                        side.bg(color.opacity(0.18))
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(px(44.))
                            .text_color(cx.theme().muted_foreground)
                            .child(line.map_or(String::new(), |line| (line + 1).to_string())),
                    )
                    .child(div().truncate().children(content))
            };
            Some(
                row(("diff", at), cx)
                    .h(px(22.))
                    .font_family(FONT)
                    .text_xs()
                    .child(side(pair.left, &page.texts[0], cx.theme().red))
                    .child(side(pair.right, &page.texts[1], cx.theme().green))
                    .into_any_element(),
            )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(
                div()
                    .row()
                    .flex_none()
                    .gap_2()
                    .px_4()
                    .pb_1()
                    .text_sm()
                    .children(names),
            )
            .child(list)
            .into_any_element()
    }

    // ---- Used space ----

    fn render_space(&self, page: &Space, cx: &mut Context<Self>) -> AnyElement {
        const LARGEST: usize = 100;
        let sizes = &page.sizes;
        let shown = &sizes.folders[page.at];
        let muted = cx.theme().muted_foreground;
        let mut parents = vec![page.at];
        while let Some(parent) = sizes.folders[parents[parents.len() - 1]].parent {
            parents.push(parent);
        }
        let crumbs = parents.iter().rev().map(|&index| {
            let name = match index {
                0 => name_of(&sizes.root),
                _ => sizes.folders[index].name.clone(),
            };
            button(("space-crumb", index), name.clone(), cx)
                .px_2()
                .py_1()
                .when(index != page.at, |crumb| {
                    crumb.text_color(cx.theme().primary)
                })
                .on_click(cx.listener(move |this, _, _, cx| this.show_space(index, cx)))
                .child(name)
        });
        let drive = self
            .drives
            .iter()
            .find(|drive| sizes.root.starts_with(&drive.root));
        let mut facts = vec![format!(
            "{} in {} files",
            format::bytes(shown.size),
            shown.files
        )];
        if let Some(space) = drive.and_then(|drive| drive.space) {
            let (free, total) = (format::bytes(space.free), format::bytes(space.total));
            facts.push(format!("{free} of {total} free on this drive"));
        }
        if sizes.unread > 0 {
            facts.push(format!("{} folders could not be read", sizes.unread));
        }

        // Folders and large files together, largest first.
        let mut parts: Vec<(u64, String, Option<usize>)> = shown
            .children
            .iter()
            .map(|&child| {
                let folder = &sizes.folders[child];
                (folder.size, folder.name.clone(), Some(child))
            })
            .chain(
                shown
                    .largest
                    .iter()
                    .map(|file| (file.size, file.name.clone(), None)),
            )
            .filter(|(size, ..)| *size > 0)
            .collect();
        parts.sort_by_key(|(size, ..)| std::cmp::Reverse(*size));
        parts.truncate(120);
        let areas: Vec<u64> = parts.iter().map(|(size, ..)| *size).collect();
        // In hundredths of the area. The page is about one and a half times as wide as high.
        let map = treemap(
            &areas,
            Rect {
                x: 0.,
                y: 0.,
                width: 150.,
                height: 100.,
            },
        );
        let theme = cx.theme();
        let colors = [
            theme.blue,
            theme.green,
            theme.yellow,
            theme.magenta,
            theme.cyan,
            theme.red,
        ];
        let folder_path = sizes.path(page.at);
        let tiles =
            parts
                .into_iter()
                .zip(map)
                .enumerate()
                .map(|(at, ((size, name, child), rect))| {
                    let color = match child {
                        Some(_) => colors[at % colors.len()].opacity(0.35),
                        None => theme.muted_foreground.opacity(0.25),
                    };
                    let label = format!("{name}, {}", format::bytes(size));
                    let path = folder_path.join(&name);
                    let has_room = rect.width > 9. && rect.height > 6.;
                    div()
                        .absolute()
                        .left(relative(rect.x / 150.))
                        .top(relative(rect.y / 100.))
                        .w(relative(rect.width / 150.))
                        .h(relative(rect.height / 100.))
                        .p(px(1.))
                        .child(
                            button(("space", at), label, cx)
                                .size_full()
                                .rounded(px(4.))
                                .bg(color)
                                .overflow_hidden()
                                .items_start()
                                .justify_start()
                                .on_click(cx.listener(move |this, _, window, cx| match child {
                                    Some(child) => this.show_space(child, cx),
                                    None => {
                                        this.dismiss(window, cx);
                                        this.show_item(&path, window, cx);
                                    }
                                }))
                                .when(has_room, |tile| {
                                    tile.child(
                                        div()
                                            .size_full()
                                            .p_1()
                                            .overflow_hidden()
                                            .text_xs()
                                            .child(div().truncate().child(name))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_color(muted)
                                                    .child(format::bytes(size)),
                                            ),
                                    )
                                }),
                        )
                });
        let largest = sizes
            .largest(LARGEST)
            .into_iter()
            .enumerate()
            .map(|(at, (folder, file))| {
                let path = sizes.path(folder).join(&file.name);
                row(("largest", at), cx)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.dismiss(window, cx);
                        this.show_item(&path, window, cx);
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(file.name.clone()))
                    .child(cell(format::bytes(file.size), px(76.), cx))
            });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                self.bar()
                    .children(crumbs)
                    .child(div().text_color(muted).child(facts.join("   \u{2022}   "))),
            )
            .child(
                div()
                    .row()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .px_4()
                    .pb_4()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .rounded(px(6.))
                            .overflow_hidden()
                            .children(tiles),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(280.))
                            .h_full()
                            .gap_1()
                            .child(
                                div()
                                    .flex_none()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Largest files"),
                            )
                            .child(
                                div()
                                    .id("largest-files")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .children(largest),
                            )
                            .child(
                                tool("find-duplicates-here", "Find duplicate files", cx).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.dismiss(window, cx);
                                        this.ask_duplicates(window, cx);
                                    }),
                                ),
                            )
                            .child(
                                tool("windows-cleanup", "Windows clean-up settings", cx).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.dismiss(window, cx);
                                        this.start("Cannot open the settings", cx, || {
                                            crate::launch::storage_settings()
                                        });
                                    }),
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn show_space(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(Page::Space(page)) = &mut self.results {
            page.at = index.min(page.sizes.folders.len() - 1);
        }
        cx.notify();
    }
}

/// The sign between the sides, what it means, and its color.
fn describe(state: State, action: Option<Do>, cx: &App) -> (&'static str, &'static str, Hsla) {
    let theme = cx.theme();
    match action {
        Some(Do::CopyToRight) => return ("\u{e72a}", "Copy to the right", theme.green),
        Some(Do::CopyToLeft) => return ("\u{e72b}", "Copy to the left", theme.green),
        Some(Do::Remove) => return ("\u{e74d}", "Remove on the right", theme.danger),
        None => {}
    }
    let text = match state {
        State::Same => "Equal",
        State::OnlyLeft => "Only on the left",
        State::OnlyRight => "Only on the right",
        State::NewerLeft => "Newer on the left",
        State::NewerRight => "Newer on the right",
        State::Different => "Different, you decide",
        State::Blocked => "Cannot be compared",
    };
    let sign = if state == State::Same {
        "\u{e73e}"
    } else {
        "\u{e738}"
    };
    (sign, text, theme.muted_foreground)
}

/// What the user agrees to before folders are made equal.
pub fn sync_summary(actions: &[(Row, Do)], left: &Path, right: &Path) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (row, what) in actions {
        let replaces = match what {
            Do::CopyToRight => row.right.is_some(),
            Do::CopyToLeft => row.left.is_some(),
            Do::Remove => false,
        };
        *counts
            .entry(match what {
                Do::CopyToRight => "right",
                Do::CopyToLeft => "left",
                Do::Remove => "remove",
            })
            .or_default() += 1;
        *counts.entry("replace").or_default() += usize::from(replaces);
    }
    let count = |key| counts.get(key).copied().unwrap_or(0);
    let mut lines = Vec::new();
    for (key, folder) in [("right", right), ("left", left)] {
        if count(key) > 0 {
            lines.push(format!(
                "Copy {} to {}.",
                items_text(count(key)),
                folder.display()
            ));
        }
    }
    if count("replace") > 0 {
        let text = items_text(count("replace"));
        lines.push(format!(
            "{text} there will be replaced. This cannot be undone."
        ));
    }
    if count("remove") > 0 {
        let text = items_text(count("remove"));
        lines.push(format!(
            "Move {text} from {} to the Recycle Bin.",
            right.display()
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use bcm_ops::duplicates::Same;

    use super::*;

    #[test]
    fn one_file_of_every_group_always_stays() {
        let file = |name: &str| Same {
            path: name.into(),
            modified: 0,
        };
        let group = |names: &[&str]| Group {
            size: 10,
            files: names.iter().map(|name| file(name)).collect(),
        };
        let mut page = Duplicates::new(
            vec![group(&["a", "b", "c"]), group(&["x", "y"])],
            String::new(),
        );
        assert_eq!(page.rows.len(), 7);
        page.choose_all_but(true);
        assert_eq!(page.chosen_paths(), ["b", "c", "y"].map(PathBuf::from));
        assert_eq!(page.chosen_bytes(), 30);
        assert!(!page.toggle(0, 0) && !page.toggle(1, 0));
        assert!(page.toggle(0, 1) && page.toggle(0, 0));
        page.forget(&["b".into(), "y".into()].into());
        assert_eq!((page.groups.len(), page.rows.len()), (1, 3));
    }
}
