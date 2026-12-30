// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Draws a pane with its list of files, and moves in it with the keyboard.

use std::ops::Range;
use std::path::Path;

use apilage_core::command::Command;
use apilage_core::marks::Mark;
use apilage_core::settings::{Column, SortKey, ViewMode};
use apilage_fs::entry::{CloudState, Entry};
use apilage_fs::places::DriveKind;
use apilage_fs::shares::{is_server, server_of};
use gpui::{
    AnyElement, App, Context, Div, ExternalPaths, KeyDownEvent, MouseButton, MouseDownEvent, Role,
    Stateful, Window, div, prelude::*, px, relative, transparent_black,
};
use gpui_component::ActiveTheme;
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::v_virtual_list;

use crate::browser::{Browser, Overlay};
use crate::columns::{self, DraggedColumn};
use crate::context::About;
use crate::direction::{self, Directed as _, onward};
use crate::drag::Dragged;
use crate::format;
use crate::group::{Row, Rows};
use crate::home::is_home;
use crate::language::tr;
use crate::marks::{dot, signs};
use crate::remote::is_remote;
use crate::repository::letter_color;
use crate::sizes;
use crate::spring::Target;
use crate::symbols::symbol;
use crate::tab::{LoadState, Pick};
use crate::toolbar::faint;
use crate::trash::is_bin;

use super::{CLOUD, button, command_icon, icon};

const CHECK: &str = "\u{e73e}";
const KEPT: &str = "\u{e930}";
const LATE: &str = "This location is slow to answer. What you see may be out of date.";

/// The title of a column for a screen reader, with its place in the order.
fn spoken_title(text: &str, order: Option<(usize, bool)>, columns: usize) -> String {
    let Some((place, descending)) = order else {
        return text.to_owned();
    };
    let direction = tr(if descending {
        "descending"
    } else {
        "ascending"
    });
    match columns {
        1 => format!("{text}, {direction}"),
        _ => format!("{text}, {}, {direction}", place + 1),
    }
}

impl Browser {
    /// How wide the list of a pane is, inside its border.
    pub fn pane_width(&self, pane: usize, window: &Window) -> f32 {
        const RESIZER: f32 = 5.;
        const GAP: f32 = 4.;
        const BORDERS: f32 = 2.;
        let sidebar = match self.settings.show_sidebar {
            true => self.settings.sidebar_width as f32 + RESIZER,
            false => 0.,
        };
        let preview = match self.settings.show_preview {
            true => self.settings.preview_width as f32 + RESIZER,
            false => 0.,
        };
        let columns = self.pane_place(pane).columns as f32;
        // One gap is at the edge of the window, the others are between the panes.
        let panes = f32::from(window.viewport_size().width) - sidebar - preview - columns * GAP;
        (panes / columns - BORDERS).floor()
    }

    /// The number of items side by side in a pane.
    pub fn row_length(&self, pane: usize, window: &Window) -> usize {
        let shown = &self.panes[pane];
        let mode = shown.tabs[shown.active].view.mode;
        sizes::row_length(&self.settings, mode, self.pane_width(pane, window))
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        const PAGE: usize = 15;
        if self.is_typing(window, cx) {
            // The text field of a name is inside the list.
            return;
        }
        if is_home(&self.tab().path) {
            self.on_home_key(event, window, cx);
            return;
        }
        if is_bin(&self.tab().path) {
            self.on_bin_key(event, window, cx);
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let key = direction::key(&event.keystroke.key);
        let turn = match key {
            "left" => -1,
            "right" => 1,
            _ => 0,
        };
        if turn != 0 && self.overlay == Overlay::Preview && self.turn_page(turn, cx) {
            cx.stop_propagation();
            return;
        }
        if modifiers.alt || modifiers.platform {
            return;
        }
        let pick = match (modifiers.control, modifiers.shift) {
            (_, true) => Pick::Range,
            (true, false) => Pick::Keep,
            (false, false) => Pick::Only,
        };
        let length = self.row_length(self.active_pane, window);
        let (current, count) = (self.tab().selected, self.tab().shown.order.len());
        let mode = self.tab().view.mode;
        // The gallery has one endless row.
        let row = if mode == ViewMode::Gallery {
            count
        } else {
            length
        };
        let rows = Rows::new(&self.tab().shown, row);
        let at = current.unwrap_or(0);
        // The first arrow key selects the first item instead of skipping it.
        let forward = |step: usize| if current.is_some() { at + step } else { 0 };
        let target = match key {
            "down" | "up" => match current {
                Some(at) => rows.neighbor(at, event.keystroke.key == "down"),
                None => 0,
            },
            "left" if mode == ViewMode::Columns => {
                self.run(Command::Up, window, cx);
                cx.stop_propagation();
                return;
            }
            "right" if mode == ViewMode::Columns => {
                let entry = current.and_then(|at| self.tab().entry(at));
                if let (Some(at), Some(true)) = (current, entry.map(Entry::is_dir)) {
                    self.open_item(at, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "right" if length > 1 || mode == ViewMode::Gallery => forward(1),
            "left" if length > 1 || mode == ViewMode::Gallery => at.saturating_sub(1),
            "pagedown" => forward(PAGE * length),
            "pageup" => at.saturating_sub(PAGE * length),
            "home" => 0,
            "end" => count.saturating_sub(1),
            "space" if modifiers.control => {
                self.select(at, Pick::Toggle, cx);
                cx.stop_propagation();
                return;
            }
            _ if modifiers.control => return,
            // Names can have spaces in the middle.
            "space" if self.typed.text.is_empty() => {
                self.toggle_quick_preview(window, cx);
                cx.stop_propagation();
                return;
            }
            "enter" => {
                if self.overlay == Overlay::Preview {
                    self.dismiss(window, cx);
                }
                if let Some(selected) = current {
                    self.open_item(selected, window, cx);
                }
                return;
            }
            "backspace" => {
                self.run(Command::Up, window, cx);
                return;
            }
            _ => {
                let typed = event.keystroke.key_char.as_deref().unwrap_or_default();
                if self.type_to_find(typed, cx) {
                    cx.stop_propagation();
                }
                return;
            }
        };
        self.select_and_show(target, pick, cx);
        cx.stop_propagation();
    }

    pub(super) fn render_pane(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let active = pane == self.active_pane;
        let ring = cx.theme().ring;
        let border = if active && self.panes.len() > 1 {
            cx.theme().primary
        } else {
            cx.theme().border
        };
        let (at_home, in_bin) = (is_home(&tab.path), is_bin(&tab.path));
        let empty = tab.state == LoadState::Ready
            && tab.shown.order.is_empty()
            && tab.filter.is_empty()
            && tab.archive.is_none()
            && !is_server(&tab.path);
        let message = match &tab.state {
            _ if at_home || in_bin => None,
            LoadState::Failed(error) => Some(error.clone()),
            LoadState::Slow => Some("This location is not responding yet.".to_owned()),
            LoadState::Loading if tab.entries.is_empty() => None,
            _ if tab.shown.order.is_empty() && !tab.filter.is_empty() => {
                Some("No item matches the filter.".to_owned())
            }
            LoadState::Ready if tab.shown.order.is_empty() && is_server(&tab.path) => {
                Some("This computer shows no shared folders.".to_owned())
            }
            LoadState::Ready if tab.shown.order.is_empty() => {
                Some("This folder is empty.".to_owned())
            }
            _ => None,
        };
        let failed = matches!(tab.state, LoadState::Failed(_) | LoadState::Slow);
        let mapped = self
            .drives
            .iter()
            .any(|drive| drive.kind == DriveKind::Network && tab.path.starts_with(&drive.root));
        let on_server = server_of(&tab.path).is_some();
        let content = match message {
            Some(message) => div()
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(cx.theme().muted_foreground)
                .when(empty, |content| content.child(symbol("folder", 72.)))
                .child(tr(message))
                .when(empty, |content| {
                    let action = |(command, text): (Command, &'static str),
                                  cx: &mut Context<Self>| {
                        self.tool_button(("empty", command as usize), tr(text).to_string(), cx)
                            .when(!self.is_enabled(command), faint)
                            .children(command_icon(command).map(icon))
                            .child(div().text_sm().child(tr(text)))
                            .debug_selector(move || format!("empty-{}", command.id()))
                            .px_3()
                            .border_color(cx.theme().border)
                            .text_color(cx.theme().foreground)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_pane(pane, window, cx);
                                this.run(command, window, cx);
                            }))
                    };
                    let actions = [
                        (Command::NewFolder, "New folder"),
                        (Command::Paste, "Paste"),
                    ];
                    let actions = actions.map(|command| action(command, cx));
                    content.child(div().row().gap_2().children(actions))
                })
                .when(failed, |content| {
                    let ways = [
                        (true, "Try again", Command::Refresh),
                        (mapped, "Reconnect", Command::ReconnectDrive),
                        (on_server, "Sign in...", Command::SignIn),
                    ];
                    let ways = ways.into_iter().filter(|(fits, ..)| *fits);
                    content.children(ways.map(|(_, text, command)| {
                        button((command.id(), pane), text, cx)
                            .px_3()
                            .py_1()
                            .border_1()
                            .border_color(cx.theme().border)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_pane(pane, window, cx);
                                this.run(command, window, cx);
                            }))
                            .child(tr(text))
                    }))
                })
                .into_any_element(),
            None if at_home => self.render_home(pane, window, cx),
            None if in_bin => self.render_bin(pane, window, cx),
            // The gallery and the columns have other parts too, so they mark their empty space.
            None => match tab.view.mode {
                ViewMode::Gallery => self.render_gallery(pane, window, cx),
                ViewMode::Columns
                    if tab.archive.is_none() && !is_remote(&tab.path) && !is_server(&tab.path) =>
                {
                    self.render_columns(pane, window, cx)
                }
                _ => {
                    let items = self.render_items(pane, window, cx);
                    let space = div().flex().flex_1().flex_col().min_h_0();
                    empty_space(space, pane, cx).child(items).into_any_element()
                }
            },
        };
        let content = self.enter(tab, content, window, cx);
        let (inside, outside) = (tab.path.clone(), tab.path.clone());
        div()
            .id(("pane", pane))
            .flex()
            .flex_1()
            .flex_col()
            .min_w_0()
            .h_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.activate_pane(pane, window, cx)),
            )
            .child(self.render_tabs(pane, window, cx))
            .child(
                div()
                    .id(("list", pane))
                    .role(Role::ListBox)
                    .aria_label(format!("Files in {}", tab.title()))
                    .track_focus(&self.panes[pane].focus)
                    .on_key_down(cx.listener(Self::on_list_key))
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_h_0()
                    .bg(self.sheet(cx))
                    .border_1()
                    .border_color(border)
                    .focus_visible(move |style| style.border_color(ring))
                    .rounded(px(6.))
                    .drag_over::<Dragged>(move |style, _, _, _| style.border_color(ring))
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(ring))
                    .on_drop(cx.listener(move |this, _: &Dragged, window, cx| {
                        this.dropped_inside(&inside, window, cx);
                    }))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                        this.dropped_from_outside(paths.paths(), &outside, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.activate_pane(pane, window, cx);
                            this.open_menu(About::Folder, None, event.position, window, cx);
                        }),
                    )
                    .when(
                        tab.view.mode == ViewMode::Details && !at_home && !in_bin,
                        |list| list.child(self.render_header(pane, window, cx)),
                    )
                    .children(tab.late.then(|| self.render_late(pane, mapped, cx)))
                    .child(content)
                    .relative()
                    .child(self.catch_wheel(pane, cx)),
            )
            .child(self.render_status(pane, cx))
    }

    /// Above the items of the last time, while their location does not answer.
    fn render_late(&self, pane: usize, mapped: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let ways = [
            (true, "Try again", Command::Refresh),
            (mapped, "Reconnect", Command::ReconnectDrive),
        ];
        let ways = ways.into_iter().filter(|(fits, ..)| *fits);
        div()
            .debug_selector(|| "late".to_owned())
            .row()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(icon("\u{e823}"))
            .child(div().flex_1().min_w_0().truncate().child(tr(LATE)))
            .children(ways.map(|(_, text, command)| {
                button((command.id(), pane), text, cx)
                    .px_2()
                    .border_1()
                    .border_color(cx.theme().border)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_pane(pane, window, cx);
                        this.run(command, window, cx);
                    }))
                    .child(tr(text))
            }))
    }

    fn render_header(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let title = |id: usize, text: &'static str, key: Option<SortKey>| {
            let text = tr(text);
            let order = key.and_then(|key| tab.view.order_of(key));
            let arrow = order.map(|(place, descending)| {
                let arrow = if descending { "\u{e70d}" } else { "\u{e70e}" };
                div()
                    .row()
                    .flex_none()
                    .items_center()
                    .gap(px(1.))
                    .child(icon(arrow).text_size(px(9.)))
                    // One column alone needs no number.
                    .when(!tab.view.then.is_empty(), |arrow| {
                        arrow.child(div().text_xs().child(format!("{}", place + 1)))
                    })
            });
            let spoken = spoken_title(&text, order, tab.view.then.len() + 1);
            div()
                .id(("header", id))
                .role(Role::ColumnHeader)
                .aria_label(spoken)
                .row()
                .items_center()
                .gap_1()
                .text_sm()
                .child(text)
                .children(arrow)
                .when_some(key, |header, key| {
                    header.cursor_pointer().on_click(cx.listener(
                        move |this, event: &gpui::ClickEvent, window, cx| {
                            this.activate_pane(pane, window, cx);
                            match event.modifiers().shift {
                                true => this.sort_also_by(key, cx),
                                false => this.sort_by(key, cx),
                            }
                        },
                    ))
                })
        };
        let over = cx.theme().list_active;
        let shown = self.shown_columns(pane, window);
        let before = std::iter::once(None).chain(shown.iter().copied().map(Some));
        let borders: Vec<_> = shown
            .iter()
            .zip(before)
            .map(|(&column, before)| self.render_border(pane, column, before, cx))
            .collect();
        let columns = shown
            .iter()
            .zip(borders)
            .enumerate()
            .map(|(index, (&column, border))| {
                let key = match column {
                    Column::Modified => Some(SortKey::Modified),
                    Column::Type => Some(SortKey::Type),
                    Column::Size => Some(SortKey::Size),
                    Column::Created | Column::Status => None,
                };
                title(index + 1, columns::title(column), key)
                    .debug_selector(move || format!("header-{}", columns::title(column)))
                    .flex_none()
                    .relative()
                    .h_full()
                    .w(columns::width(&self.settings, column))
                    .on_drag(DraggedColumn(column), move |_, _, _, cx| {
                        columns::ghost(column, cx)
                    })
                    .drag_over::<DraggedColumn>(move |style, _, _, _| style.bg(over))
                    .on_drop(cx.listener(move |this, dragged: &DraggedColumn, _, cx| {
                        this.move_column(dragged.0, column, cx);
                    }))
                    .child(border)
                    .when(column == Column::Size, |title| {
                        title.justify_end().pad_end(px(columns::AFTER_SIZE))
                    })
            });
        div()
            .row()
            .flex_none()
            .h(px(32.))
            .px_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_color(cx.theme().muted_foreground)
            .child(
                title(0, "Name", Some(SortKey::Name))
                    .debug_selector(|| "header-Name".into())
                    .flex_1(),
            )
            .children(columns)
    }

    pub fn render_items(&self, pane: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let length = self.row_length(pane, window);
        tab.row_length.set(length);
        tab.follow_reveal();
        let title = sizes::title_height(&self.settings);
        let heights = tab.heights(
            length,
            title,
            sizes::item_height(&self.settings, tab.view.mode),
        );
        tab.follow_held(&heights, window);
        let scroll = tab.scroll.clone();
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                v_virtual_list(
                    cx.entity(),
                    ("files", tab.id as usize),
                    heights,
                    move |this, range: Range<usize>, window, cx| {
                        let tab = &this.panes[pane].tabs[this.panes[pane].active];
                        let rows = Rows::new(&tab.shown, length);
                        let columns = this.shown_columns(pane, window);
                        let drawn = range
                            .filter(|&row| row < rows.count)
                            .map(|row| match rows.row(row) {
                                Row::Title(group) => this.render_group(pane, group, cx),
                                Row::Items(items) => {
                                    this.render_row(pane, items, &columns, window, cx)
                                }
                            })
                            .collect::<Vec<_>>();
                        this.follow_thumbnails(cx);
                        drawn
                    },
                )
                .track_scroll(&scroll)
                .size_full(),
            )
            .children(self.render_frame(pane, cx))
            .vertical_scrollbar(&scroll)
            .into_any_element()
    }

    /// The status is only known in folders that OneDrive or Dropbox keeps in sync.
    fn shown_columns(&self, pane: usize, window: &Window) -> Vec<Column> {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let mut columns = tab.view.columns.clone();
        if !self.in_onedrive(&tab.path) {
            columns.retain(|column| *column != Column::Status);
        }
        // Without the edges and the gap beside the name.
        let width = self.pane_width(pane, window) - 16.;
        columns::fitting(&columns, width, &self.settings)
    }

    /// The title of a group. The free space is above it, because it belongs to what is below.
    fn render_group(&self, pane: usize, group: usize, cx: &mut Context<Self>) -> Div {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let groups = &tab.shown.groups;
        let end = groups.get(group + 1);
        let end = end.map_or(tab.shown.order.len(), |next| next.start);
        let title = groups[group].title.clone();
        let count = end - groups[group].start;
        div()
            .row()
            .w_full()
            .h(sizes::title_height(&self.settings))
            .debug_selector(|| format!("title-{title}"))
            // Above the pictures of the items.
            .px(px(10.))
            .pb(px(5.))
            .gap_2()
            .items_end()
            .text_size(sizes::file_text(&self.settings))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().foreground)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr(title)),
            )
            .child(format!("{count}"))
    }

    pub fn render_row(
        &self,
        pane: usize,
        items: Range<usize>,
        columns: &[Column],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let mode = tab.view.mode;
        // Every item has the same share of the row, also if the last row is not full.
        let share = match mode {
            ViewMode::Gallery => px(sizes::cell(&self.settings, mode).width).into(),
            _ => relative(1. / tab.row_length.get() as f32),
        };
        let (beside, below) = sizes::gaps(&self.settings, mode);
        let widest = sizes::widest(&self.settings, mode);
        let row = div().row().w_full().px(px(sizes::EDGE));
        row.children(items.filter_map(|position| {
            let entry = tab.entry(position)?;
            let item = self.render_item(pane, position, entry, columns, window, cx);
            let place = div()
                .row()
                .flex_none()
                .w(share)
                .h(sizes::item_height(&self.settings, mode))
                .justify_center()
                .px(px(beside / 2.))
                .py(px(below / 2.));
            let item = item
                .size_full()
                .when_some(widest, |item, w| item.max_w(px(w)));
            Some(place.child(item))
        }))
    }

    fn render_item(
        &self,
        pane: usize,
        position: usize,
        entry: &Entry,
        columns: &[Column],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let theme = cx.theme();
        let (hover, active, muted) = (theme.list_hover, theme.list_active, theme.muted_foreground);
        let name = format::name(entry, self.settings.show_extensions);
        let selected = tab.marked.contains(&position);
        // The accent color can be anything, so gray text on it could be hard to read.
        let quiet = if selected {
            theme.foreground.opacity(0.85)
        } else {
            muted
        };
        // Shows where the keyboard is, if that is not obvious.
        let current = tab.selected == Some(position);
        let outlined = current && (!selected || tab.marked.len() > 1);
        let ring = theme.ring;
        let browser = cx.entity();
        let naming = self.named_in_list(&tab.path) == Some(&*entry.name)
            // The same folder can be open twice.
            && pane == self.active_pane;
        let item = div()
            .id(position)
            .debug_selector(|| format!("item-{}", entry.name.to_string_lossy()))
            .role(Role::ListBoxOption)
            .aria_label(name.clone())
            .aria_selected(selected)
            .aria_position_in_set(position + 1)
            .aria_size_of_set(tab.shown.order.len())
            .when(current, |item| item.aria_active_descendant())
            .row()
            .items_center()
            .px_1()
            .rounded(px(6.))
            .text_size(sizes::file_text(&self.settings))
            .border_1()
            .border_color(if outlined { ring } else { transparent_black() })
            .when(entry.is_hidden(), |item| item.opacity(0.6))
            .when(selected, |item| item.bg(active))
            .when(!selected, |item| item.hover(move |style| style.bg(hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The space around it would select nothing.
                    cx.stop_propagation();
                    this.activate_pane(pane, window, cx);
                    this.focus_list(window, cx);
                    let pick = if event.modifiers.shift {
                        Pick::Range
                    } else if event.modifiers.control {
                        Pick::Toggle
                    } else if this.tab().marked.contains(&position) {
                        // The other selected items stay until the button is released.
                        Pick::Keep
                    } else {
                        Pick::Only
                    };
                    this.select(position, pick, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.activate_pane(pane, window, cx);
                    let pick = match this.tab().marked.contains(&position) {
                        true => Pick::Keep,
                        false => Pick::Only,
                    };
                    this.select(position, pick, cx);
                    this.open_menu(About::Items, None, event.position, window, cx);
                }),
            )
            // The mouse draws a frame, or drags the files, but never both.
            .when(tab.frame.is_none(), |item| {
                item.on_drag(Dragged, move |_, _, _, cx| {
                    browser.update(cx, |this, cx| this.start_drag(cx))
                })
            })
            .when(entry.is_dir(), |item| {
                let (inside, outside) = (tab.path.join(&entry.name), tab.path.join(&entry.name));
                let target = Target::Folder(Some(pane), inside.clone());
                let item = item.relative().child(self.spring_over(target, cx));
                item.drag_over::<Dragged>(move |style, _, _, _| style.bg(active))
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(active))
                    .on_drop(cx.listener(move |this, _: &Dragged, window, cx| {
                        cx.stop_propagation();
                        this.dropped_inside(&inside, window, cx);
                    }))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                        cx.stop_propagation();
                        this.dropped_from_outside(paths.paths(), &outside, window, cx);
                    }))
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    let modifiers = event.modifiers();
                    this.slow_click += 1;
                    if event.click_count() == 2 {
                        this.open_item(position, window, cx);
                    } else if !modifiers.shift && !modifiers.control {
                        this.select(position, Pick::Only, cx);
                        if this.pressed_name.take() == Some(position) {
                            this.clicked_name_again(position, window, cx);
                        }
                    }
                }),
            );
        let mark = self.mark_of(&tab.path, entry);
        // Pressed before the item itself, so the selection is still the one of before.
        let press = cx.listener(move |this, event: &MouseDownEvent, window, _| {
            let tab = this.tab();
            let only = tab.marked.len() == 1 && tab.selected == Some(position);
            let plain = !event.modifiers.shift && !event.modifiers.control;
            let ours = pane == this.active_pane && this.panes[pane].focus.is_focused(window);
            let again = only && plain && ours && event.click_count == 1;
            this.pressed_name = again.then_some(position);
        });
        let press = std::rc::Rc::new(press);
        let clickable = |text: Div| {
            let press = press.clone();
            text.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                press(event, window, cx);
            })
        };
        let label = || {
            if naming {
                return self.render_name_field(cx);
            }
            let label = clickable(div().flex_1().min_w_0().truncate().child(name.clone()));
            let row = div()
                .row()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(label);
            let letter = self.git_letter(&tab.path, &entry.name.to_string_lossy());
            row.children(mark.map(|mark| signs(mark, cx)))
                .children(letter.map(|letter| {
                    div()
                        .flex_none()
                        .w(px(14.))
                        .text_size(sizes::column_text(&self.settings))
                        .text_color(letter_color(letter, cx))
                        .child(letter.to_string())
                }))
                .into_any_element()
        };
        let mode = tab.view.mode;
        let size = sizes::picture(&self.settings, mode);
        let small = || self.item_symbol(&tab.path, entry, size);
        // Beside a text, it is centered.
        let on_name = !matches!(mode, ViewMode::Tiles | ViewMode::Content);
        let picture = || {
            div()
                .row()
                .flex_none()
                .size(px(size))
                .items_center()
                .justify_center()
                .child(self.grid_picture(&tab.path, entry, size, on_name, window, cx))
        };
        let detail = |text: gpui::SharedString| {
            div()
                .w_full()
                .truncate()
                .text_size(sizes::column_text(&self.settings))
                .text_color(quiet)
                .child(text)
        };
        let bytes = || columns::text(tab, entry, Column::Size);
        // As in File Explorer, a frame can begin beside the name of an item that is not selected.
        // Otherwise a long list would have no place for it.
        let begin = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            this.begin_frame(pane, event.position, event.modifiers, cx);
        });
        let begin = std::rc::Rc::new(begin);
        let beside = || {
            let begin = begin.clone();
            div().when(!selected, |cells| {
                cells.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    begin(event, window, cx);
                })
            })
        };
        match mode {
            ViewMode::Grid | ViewMode::Large | ViewMode::ExtraLarge | ViewMode::Gallery => {
                let cell = sizes::cell(&self.settings, mode);
                item.flex_col()
                    // The border counts too.
                    .py(px(sizes::AROUND - 1.))
                    .gap(px(sizes::AROUND))
                    // A low picture stands on its name, like all others.
                    .child(picture().items_end())
                    .child(
                        div()
                            .row()
                            .flex_none()
                            .w_full()
                            // Names begin at the same height, also if some need more lines.
                            .h(px(cell.lines as f32 * cell.line_height))
                            .line_height(px(cell.line_height))
                            .items_start()
                            .justify_center()
                            .gap_1()
                            .children(mark.and_then(|mark| mark.color).map(|color| dot(color, cx)))
                            .child(match naming {
                                true => self.render_name_field(cx),
                                false => clickable(div())
                                    .min_w_0()
                                    .text_center()
                                    .text_ellipsis()
                                    .line_clamp(cell.lines)
                                    .child(name.clone())
                                    .into_any_element(),
                            }),
                    )
            }
            ViewMode::List | ViewMode::Small => item.gap_2().child(small()).child(label()),
            ViewMode::Tiles => item.gap_2().child(picture()).child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().row().w_full().child(label()))
                    .child(detail(tr(format::kind(entry))))
                    // Folders usually have none, and are centered without it.
                    .children(
                        Some(bytes())
                            .filter(|text| !text.is_empty())
                            .map(|text| detail(text.into())),
                    ),
            ),
            ViewMode::Content => item
                .gap_3()
                .child(picture())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().row().w_full().child(label()))
                        .child(detail(tr(format::kind(entry)))),
                )
                .child(
                    beside()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(columns::width(&self.settings, Column::Modified))
                        // Ends where the last column of the details ends.
                        .pad_end(px(columns::AFTER_SIZE))
                        .child(detail(format::date(entry.modified).into()).text_end())
                        .child(detail(bytes().into()).text_end()),
                ),
            ViewMode::Columns => item.gap_2().child(small()).child(label()).children(
                entry
                    .is_dir()
                    .then(|| icon(onward()).text_size(px(9.)).text_color(muted)),
            ),
            ViewMode::Details => {
                item.gap_2()
                    .child(small())
                    .child(label())
                    .children(columns.iter().map(|&column| {
                        let cell = beside()
                            .flex_none()
                            .w(columns::width(&self.settings, column))
                            .truncate()
                            .text_size(sizes::column_text(&self.settings))
                            .text_color(quiet)
                            .when(column == Column::Size, |cell| {
                                cell.text_end().pad_end(px(columns::AFTER_SIZE))
                            });
                        match column {
                            Column::Status => cell.child(cloud_status(position, entry, cx)),
                            _ => cell.child(columns::text(tab, entry, column)),
                        }
                    }))
            }
        }
    }

    /// Tags and so on of one item. Folders without marks cost one look into a table.
    fn mark_of(&self, folder: &Path, entry: &Entry) -> Option<&Mark> {
        let marks = self.marks.in_folder(folder)?;
        let name = entry.name.to_str()?.to_lowercase();
        marks.get(&name).map(|(_, mark)| mark)
    }

    fn render_status(&self, pane: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let count = tab.shown.order.len();
        let mut text = match tab.state {
            LoadState::Slow | LoadState::Failed(_) => String::new(),
            _ if is_home(&tab.path) => String::new(),
            _ if is_bin(&tab.path) => self.bin_status(),
            // A refresh behind a complete list says nothing.
            LoadState::Loading if !tab.complete => tr("Loading...").to_string(),
            _ if count == 1 => tr("1 item").to_string(),
            _ => tr(format!("{count} items")).to_string(),
        };
        if tab.flat {
            text += &format!("  |  {}", tr("All subfolders"));
        }
        if tab.marked.len() > 1 {
            let bytes = tab.marked_entries().map(|entry| entry.size).sum();
            let folders = tab.marked_entries().any(Entry::is_dir);
            text += "  |  ";
            text += &tr(format!("{} selected", tab.marked.len()));
            // Folder sizes are not known, so a sum would be wrong.
            if !folders {
                text += &format!("  {}", format::bytes(bytes));
            }
        } else if let Some(entry) = tab.marked_entries().next() {
            text += &format!(
                "  |  {}  {}",
                entry.name.to_string_lossy(),
                format::size(entry)
            );
        }
        let typed = Some(&self.typed.text).filter(|text| !text.is_empty());
        let message = match typed {
            Some(text) => Some(format!("{}: {text}", tr("Find")).into()),
            None => self.message.clone(),
        };
        let message = message.filter(|_| pane == self.active_pane);
        div()
            .row()
            .flex_none()
            .h(px(24.))
            .px_2()
            .gap_4()
            .items_center()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_none().child(text))
            .children(self.render_branch(&tab.path, cx))
            .children(message.map(|message| {
                div()
                    .id("message")
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().foreground)
                    .child(tr(message))
            }))
    }
}

/// Selects nothing when it is pressed where no item is. Items keep the press for themselves.
pub fn empty_space(space: Div, pane: usize, cx: &mut Context<Browser>) -> Div {
    // With the right button, the menu of the folder opens after this.
    let buttons = [MouseButton::Left, MouseButton::Right];
    buttons.into_iter().fold(space, |space, button| {
        let press = move |this: &mut Browser,
                          event: &MouseDownEvent,
                          window: &mut Window,
                          cx: &mut Context<Browser>| {
            this.press_empty(pane, event, window, cx);
        };
        space.on_mouse_down(button, cx.listener(press))
    })
}

fn cloud_status(position: usize, entry: &Entry, cx: &App) -> impl IntoElement {
    let (glyph, label) = match entry.cloud_state() {
        CloudState::OnlineOnly => (CLOUD, "Available when online"),
        CloudState::AlwaysKept => (KEPT, "Always kept on this device"),
        CloudState::OnThisDevice => (CHECK, "Available on this device"),
    };
    div()
        .id(("cloud", position))
        .role(Role::Image)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .child(icon(glyph).text_color(cx.theme().primary))
}
