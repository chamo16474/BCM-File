// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Tags, colors, ratings and comments: the dialog, the signs in the lists, and the page with
//! everything that is marked.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use apilage_core::marks::{Color, MOST_STARS, Mark, Marks, tags_of};
use apilage_ops::Change;
use apilage_ops::win;
use gpui::{AnyElement, App, Context, Div, Hsla, Role, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, lock};
use crate::direction::Directed as _;
use crate::form::Ask;
use crate::operations::items_text;
use crate::pages::{Page, cell, row, tool};
use crate::tab::name_of;

/// All marked items, or those with one tag.
#[derive(Default)]
pub struct Marked {
    tag: Option<String>,
}

fn color_of(color: Color, cx: &App) -> Hsla {
    let theme = cx.theme();
    match color {
        Color::Red => theme.red,
        Color::Orange => gpui::rgb(0x00f0_8c2e).into(),
        Color::Yellow => theme.yellow,
        Color::Green => theme.green,
        Color::Blue => theme.blue,
        Color::Purple => theme.magenta,
        Color::Gray => theme.muted_foreground,
    }
}

pub fn dot(color: Color, cx: &App) -> Div {
    div()
        .flex_none()
        .size(px(10.))
        .rounded_full()
        .bg(color_of(color, cx))
}

/// The signs after a name: color, stars, tags, and whether there is a comment.
pub fn signs(mark: &Mark, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .row()
        .flex_none()
        .max_w(px(260.))
        .overflow_hidden()
        .items_center()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .when(mark.stars > 0, |view| {
            view.child(
                div()
                    .text_color(gpui::rgb(0x00d9_8e04))
                    .child("\u{2605}".repeat(mark.stars.into())),
            )
        })
        .children(mark.tags.iter().map(|tag| {
            div()
                .flex_none()
                .px_1()
                .rounded(px(4.))
                .bg(theme.secondary)
                .child(tag.clone())
        }))
        .when(!mark.comment.is_empty(), |view| {
            view.child(crate::ui::icon("\u{e90a}").text_size(px(12.)))
        })
        .children(mark.color.map(|color| dot(color, cx)))
}

impl Browser {
    pub fn ask_marks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.targets();
        let Some(first) = targets.first() else {
            self.message = Some("Select something first.".into());
            return;
        };
        let known = |path: &PathBuf| self.marks.get(path).cloned().unwrap_or_default();
        // What all of them have is shown, and only what is changed here changes.
        let mut start = known(first);
        for mark in targets.iter().skip(1).map(known) {
            start.tags.retain(|tag| mark.tags.contains(tag));
            start.color = start.color.filter(|_| start.color == mark.color);
            start.stars = if start.stars == mark.stars {
                mark.stars
            } else {
                0
            };
            if start.comment != mark.comment {
                start.comment.clear();
            }
        }
        let title = match targets.len() {
            1 => name_of(first),
            count => items_text(count),
        };
        let mut colors = vec!["None".to_owned()];
        colors.extend(Color::ALL.iter().map(|(name, _)| (*name).to_owned()));
        let mut stars = vec!["None".to_owned()];
        stars.extend((1..=MOST_STARS).map(|count| "\u{2605}".repeat(count.into())));
        let known_tags: Vec<String> = self.known_tags().into_keys().take(12).collect();
        let mut lines = Vec::new();
        if !known_tags.is_empty() {
            lines.push(format!("Used before: {}", known_tags.join(", ")));
        }
        self.ask(
            format!("Mark {title}"),
            lines,
            vec![
                Ask::Text {
                    label: "Tags, with commas between them",
                    start: start.tags.join(", "),
                },
                Ask::Choice {
                    label: "Color",
                    options: colors,
                    start: start.color.map_or(0, |color| {
                        let at = Color::ALL.iter().position(|(_, known)| *known == color);
                        at.map_or(0, |at| at + 1)
                    }),
                },
                Ask::Choice {
                    label: "Rating",
                    options: stars,
                    start: start.stars.into(),
                },
                Ask::Text {
                    label: "Comment",
                    start: start.comment.clone(),
                },
            ],
            "Save",
            window,
            cx,
            move |this, answers, _, cx| {
                let tags = tags_of(answers.text(0));
                let color = answers
                    .choice(1)
                    .checked_sub(1)
                    .and_then(|at| Color::ALL.get(at));
                let color = color.map(|(_, color)| *color);
                let stars = (answers.choice(2) as u8).min(MOST_STARS);
                let comment = answers.text(3).trim().to_owned();
                for path in &targets {
                    let mut mark = this.marks.get(path).cloned().unwrap_or_default();
                    mark.tags
                        .retain(|tag| tags.contains(tag) || !start.tags.contains(tag));
                    for tag in &tags {
                        if !mark.tags.contains(tag) {
                            mark.tags.push(tag.clone());
                        }
                    }
                    if color != start.color {
                        mark.color = color;
                    }
                    if stars != start.stars {
                        mark.stars = stars;
                    }
                    if comment != start.comment {
                        mark.comment.clone_from(&comment);
                    }
                    if !this.marks.set(path, mark) {
                        return Err(format!("The name of {} cannot be stored", name_of(path)));
                    }
                }
                this.save_marks(cx);
                this.note_ids(targets.clone(), cx);
                Ok(())
            },
        );
    }

    /// All tags with how often they are used.
    fn known_tags(&self) -> BTreeMap<String, usize> {
        let mut tags = BTreeMap::new();
        for tag in self.marks.all().flat_map(|(_, mark)| &mark.tags) {
            *tags.entry(tag.clone()).or_default() += 1;
        }
        tags
    }

    pub fn save_marks(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.marks_protected {
            self.message = Some("Tags are not saved, because their file could not be read.".into());
            return;
        }
        *lock(&self.latest_marks) = self.marks.clone();
        let (latest, saved) = (self.latest_marks.clone(), self.saved_marks.clone());
        let file = self.data_folder.join("marks.toml");
        let work = cx.background_executor().spawn(async move {
            // The last state wins, whatever the order of the threads is.
            let mut saved = lock(&saved);
            let marks = lock(&latest).clone();
            marks.save_changes(&file, &mut saved)
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = work.await {
                let _ = this.update(cx, |this, cx| {
                    this.message = Some(format!("Tags not saved. {error}").into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Reads the marks, and looks for items that other programs have moved.
    pub fn load_marks(&mut self, cx: &mut Context<Self>) {
        let file = self.data_folder.join("marks.toml");
        let saved = self.saved_marks.clone();
        cx.spawn(async move |this, cx| {
            let work = cx.background_executor().spawn(async move {
                let mut saved = lock(&saved);
                let marks = Marks::load(&file)?;
                saved.clone_from(&marks);
                Ok::<_, apilage_core::settings::SettingsError>(marks)
            });
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(marks) => {
                    this.marks = marks;
                    this.find_moved(cx);
                    cx.notify();
                }
                Err(error) => {
                    this.marks_protected = true;
                    this.message = Some(format!("Tags could not be read. {error}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Remembers the file numbers, which stay the same when an item is moved on its drive.
    fn note_ids(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let work = cx.background_executor().spawn(async move {
                let ids = paths.into_iter().map(|path| (win::id_text(&path), path));
                ids.filter_map(|(id, path)| Some((id?, path)))
                    .collect::<Vec<_>>()
            });
            let ids = work.await;
            let _ = this.update(cx, |this, cx| {
                for (id, path) in ids {
                    if let Some(mut mark) = this.marks.get(&path).cloned() {
                        mark.id = Some(id);
                        this.marks.set(&path, mark);
                    }
                }
                this.save_marks(cx);
            });
        })
        .detach();
    }

    fn find_moved(&mut self, cx: &mut Context<Self>) {
        let marked: Vec<(PathBuf, String)> = self
            .marks
            .all()
            .filter_map(|(path, mark)| Some((path.clone(), mark.id.clone()?)))
            .collect();
        if marked.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let work = cx.background_executor().spawn(async move {
                let gone = marked.into_iter().filter(|(path, _)| win::is_gone(path));
                gone.filter_map(|(path, id)| Some((win::find_id(&path, &id)?, path)))
                    .collect::<Vec<_>>()
            });
            let found = work.await;
            if !found.is_empty() {
                let _ = this.update(cx, |this, cx| {
                    for (to, from) in found {
                        this.marks.moved(&from, &to);
                    }
                    this.save_marks(cx);
                });
            }
        })
        .detach();
    }

    /// Keeps the marks with their items when we move, rename or delete them.
    pub fn move_marks(&mut self, changes: &[Change], cx: &mut Context<Self>) {
        if self.marks.is_empty() {
            return;
        }
        let mut changed = false;
        for change in changes {
            changed |= match change {
                Change::Moved { from, to } | Change::RemovedFolder { from, to } => {
                    self.marks.moved(from, to)
                }
                Change::Deleted(path) => self.marks.forget(path),
                _ => false,
            };
        }
        if changed {
            self.save_marks(cx);
        }
    }

    /// Names of locked and shredded items must not stay behind in our own files.
    pub fn forget_places(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut changed = false;
        for path in paths {
            changed |= self.marks.forget(path);
            let settings = &mut self.settings;
            settings.recent.retain(|recent| !recent.starts_with(path));
            settings
                .favorites
                .retain(|favorite| !favorite.starts_with(path));
            settings
                .git_folders
                .retain(|folder| !folder.starts_with(path));
            let stays = |folder: &String| !Path::new(folder).starts_with(path);
            settings.folder_views.retain(|folder, _| stays(folder));
        }
        if changed {
            self.save_marks(cx);
        }
        self.save(cx);
    }

    pub fn show_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_moved(cx);
        self.open_page(Page::Marked(Marked::default()), window, cx);
    }

    fn marked_with(&self, tag: Option<&String>) -> Vec<&(PathBuf, Mark)> {
        let has = |mark: &Mark| tag.is_none_or(|tag| mark.tags.contains(tag));
        let mut items: Vec<_> = self.marks.all().filter(|(_, mark)| has(mark)).collect();
        items.sort_by(|(a, one), (b, other)| other.stars.cmp(&one.stars).then_with(|| a.cmp(b)));
        items
    }

    pub fn render_marked(&self, page: &Marked, cx: &mut Context<Self>) -> AnyElement {
        let mut choices = vec![(None, format!("All ({})", self.marks.all().count()))];
        for (tag, count) in self.known_tags() {
            let label = format!("{tag} ({count})");
            choices.push((Some(tag), label));
        }
        let bar = self
            .bar()
            .children(choices.into_iter().enumerate().map(|(at, (tag, label))| {
                let on = page.tag == tag;
                tool(("tag", at), label, cx)
                    .role(Role::RadioButton)
                    .aria_selected(on)
                    .when(on, |b| b.bg(cx.theme().list_active))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.results = Some(Page::Marked(Marked { tag: tag.clone() }));
                        cx.notify();
                    }))
            }));
        let count = self.marked_with(page.tag.as_ref()).len();
        let hint = "Nothing is marked yet. Select files and press Ctrl+Shift+M.";
        let list = self.page_list(count, cx, |this, at, cx| {
            let Some(Page::Marked(page)) = &this.results else {
                return None;
            };
            let (path, mark) = *this.marked_with(page.tag.as_ref()).get(at)?;
            let folder = path.parent().unwrap_or(Path::new("")).display().to_string();
            let (target, name) = (path.clone(), name_of(path));
            Some(
                row(("marked", at), cx)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.dismiss(window, cx);
                        this.show_item(&target, window, cx);
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(signs(mark, cx))
                    .child(cell(mark.comment.clone(), px(220.), cx))
                    .child(cell(folder, px(320.), cx))
                    .into_any_element(),
            )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .when(count == 0, |view| {
                view.child(
                    div()
                        .px_4()
                        .text_color(cx.theme().muted_foreground)
                        .child(hint),
                )
            })
            .child(list)
            .into_any_element()
    }
}
