// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Draws the sidebar: favorites, folders, drives and marks.

use std::path::PathBuf;

use bcm_core::command::Command;
use bcm_fs::places::LINUX;
use gpui::{
    AnyElement, App, Context, ExternalPaths, KeyDownEvent, MouseButton, MouseDownEvent, Role,
    SharedString, Transformation, Window, div, prelude::*, px, radians, svg, transparent_black,
};
use gpui_component::ActiveTheme;
use gpui_component::input::Input;
use gpui_component::tooltip::Tooltip;

use crate::assets::ARROW;
use crate::browser::{Browser, PlaceMark};
use crate::context::About;
use crate::direction::{self, Directed as _};
use crate::drag::Dragged;
use crate::format;
use crate::home::{bar, drive_symbol, fullness, home, is_home};
use crate::language::tr;
use crate::remote::is_remote;
use crate::sizes;
use crate::spring::Target;
use crate::symbols::{of_known, symbol};
use crate::tab::name_of;
use crate::trash::{bin, is_bin};

use super::icon;

const RECENT_SHOWN: usize = 5;
/// Its number in the section, which no folder of the tree reaches.
const RECYCLE_BIN: usize = 1 << 20;

/// One line of the sidebar.
struct Place {
    section: &'static str,
    /// Position in its section, before filtering.
    index: usize,
    /// The name of its picture in `symbols`.
    symbol: &'static str,
    label: String,
    path: PathBuf,
    depth: usize,
    /// `None` for places that are not in the tree.
    expanded: Option<bool>,
    /// The used part of a drive from zero to one, whether it is almost full, and the free
    /// space in words: short, and with the size of the drive.
    used: Option<(f32, bool, String, String)>,
}

impl Place {
    fn mark(&self, position: usize) -> PlaceMark {
        PlaceMark {
            position,
            section: self.section,
            depth: self.depth,
            path: self.path.clone(),
        }
    }

    fn is_marked(&self, mark: &PlaceMark) -> bool {
        (self.section, self.depth, &self.path) == (mark.section, mark.depth, &mark.path)
    }
}

impl Browser {
    /// Every line of the sidebar, from top to bottom, that matches its filter.
    fn places(&self, cx: &App) -> Vec<Place> {
        let filter = self.sidebar_input.read(cx).value().to_lowercase();
        let recent = &self.settings.recent[..self.settings.recent.len().min(RECENT_SHOWN)];
        let folders = |section, symbol, paths: &[PathBuf]| -> Vec<Place> {
            let paths = paths.iter().enumerate();
            paths
                .map(|(index, path)| Place {
                    section,
                    index,
                    symbol: self.special_look(path).unwrap_or(symbol),
                    label: name_of(path),
                    path: path.clone(),
                    depth: 0,
                    expanded: None,
                    used: None,
                })
                .collect()
        };
        // Without a heading, above everything else.
        let mut places = vec![Place {
            section: "",
            index: 0,
            symbol: "home",
            label: name_of(&home()),
            path: home(),
            depth: 0,
            expanded: None,
            used: None,
        }];
        places.extend(
            self.known
                .iter()
                .enumerate()
                .map(|(index, (kind, path))| Place {
                    section: "Your folders",
                    index,
                    symbol: of_known(*kind),
                    label: name_of(path),
                    path: path.clone(),
                    depth: 0,
                    expanded: None,
                    used: None,
                }),
        );
        places.extend(folders("Favorites", "star", &self.settings.favorites));
        for (index, row) in self.tree_rows().into_iter().enumerate() {
            let drive = self.drives.iter().find(|drive| drive.root == row.path);
            let symbol = match drive {
                Some(drive) => drive_symbol(drive),
                None if row.depth == 0 && row.path.starts_with(LINUX) => "linux",
                None if row.depth == 0 && is_remote(&row.path) => "phone",
                None if row.depth == 0 => "cloud",
                None => self.special_look(&row.path).unwrap_or("folder"),
            };
            places.push(Place {
                section: "This PC",
                index,
                symbol,
                label: row.label,
                path: row.path,
                depth: row.depth,
                expanded: Some(row.expanded),
                used: drive.and_then(|drive| {
                    let (space, (used, full)) = (drive.space?, fullness(drive)?);
                    let (free, total) = (format::bytes(space.free), format::bytes(space.total));
                    let short = tr(format!("{free} free")).to_string();
                    Some((
                        used,
                        full,
                        short,
                        tr(format!("{free} free of {total}")).to_string(),
                    ))
                }),
            });
        }
        places.push(Place {
            section: "This PC",
            index: self.drives.len() + self.accounts.len() + RECYCLE_BIN,
            symbol: "recycle-bin",
            label: name_of(&bin()),
            path: bin(),
            depth: 0,
            expanded: None,
            used: None,
        });
        places.extend(folders("Recent", "clock", recent));
        places.retain(|place| filter.is_empty() || place.label.to_lowercase().contains(&filter));
        places
    }

    /// Where the marked line is now. Folders that open and new drives move the lines below them.
    fn marked_place(&self, places: &[Place]) -> usize {
        let was = self.place.position;
        (0..places.len())
            .filter(|&at| places[at].is_marked(&self.place))
            // One folder can be two of the known folders.
            .min_by_key(|at| at.abs_diff(was))
            .unwrap_or(was.min(places.len().saturating_sub(1)))
    }

    fn on_tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let places = self.places(cx);
        let at = self.marked_place(&places);
        let Some(place) = places.get(at) else {
            return;
        };
        let target = match direction::key(&event.keystroke.key) {
            "down" => at + 1,
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => places.len() - 1,
            "right" => match place.expanded {
                Some(false) => {
                    self.toggle_tree(place.path.clone(), cx);
                    at
                }
                Some(true) => at + 1,
                None => at,
            },
            "left" => match place.expanded {
                Some(true) => {
                    self.toggle_tree(place.path.clone(), cx);
                    at
                }
                // The parent is the nearest line above that is less indented.
                _ => places[..at]
                    .iter()
                    .rposition(|above| above.depth < place.depth)
                    .unwrap_or(at),
            },
            "enter" | "space" => {
                self.navigate(place.path.clone(), window, cx);
                self.focus_list(window, cx);
                at
            }
            _ => return,
        };
        let target = target.min(places.len() - 1);
        self.place = places[target].mark(target);
        // Headings take a place in the scrolled column too.
        let headings = places[..=target]
            .chunk_by(|a, b| a.section == b.section)
            .filter(|group| !group[0].section.is_empty())
            .count();
        self.tree_scroll.scroll_to_item(target + headings);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn render_sidebar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.tree_focus.is_focused(window);
        let places = self.places(cx);
        let current = self.marked_place(&places);
        let mut items: Vec<AnyElement> = Vec::new();
        let mut section = "";
        for (position, place) in places.into_iter().enumerate() {
            if place.section != section {
                section = place.section;
                items.push(heading(section, cx));
            }
            let focused = focused && position == current;
            items.push(self.render_place(place, position, focused, window, cx));
        }

        div()
            .debug_selector(|| "sidebar".to_owned())
            .flex()
            .flex_none()
            .flex_col()
            .w(px(self.settings.sidebar_width as f32))
            .h_full()
            .child(
                div()
                    .p_2()
                    .child(Input::new(&self.sidebar_input).cleanable(true)),
            )
            .child(
                div()
                    .id("places")
                    .role(Role::Tree)
                    .aria_label("Places")
                    .track_focus(&self.tree_focus)
                    .on_key_down(cx.listener(Self::on_tree_key))
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pb_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.tree_scroll)
                    .children(items),
            )
    }

    /// One line in the sidebar. The full path appears on hover.
    fn render_place(
        &self,
        place: Place,
        position: usize,
        focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (hover, active, ring) = (theme.list_hover, theme.list_active, theme.ring);
        let mark = place.mark(position);
        let mut full_path = place.path.to_string_lossy().into_owned();
        if is_home(&place.path) {
            full_path = tr(Command::GoHome.title()).to_string();
        }
        if is_bin(&place.path) {
            full_path = tr(Command::ShowBin.title()).to_string();
        }
        if let Some((_, _, _, free)) = &place.used {
            full_path += &format!("  ({free})");
        }
        let full_path = SharedString::from(full_path);
        let (muted, danger, text) = (theme.muted_foreground, theme.danger, theme.foreground);
        let line = place.used.as_ref().map(|(used, full, ..)| {
            bar(*used, *full, cx)
                .absolute()
                .bottom(px(1.))
                .at_start(px(28.))
                .at_end(px(8.))
                .h(px(3.))
        });
        // In words too, because not everybody sees the color.
        let free = place.used.map(|(_, full, free, _)| {
            div()
                .row()
                .flex_none()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(muted)
                .when(full, |line| line.child(icon("\u{e7ba}").text_color(danger)))
                .child(free)
        });
        let here = self.tab().path == place.path;
        let (open, toggle, menu) = (place.path.clone(), place.path.clone(), place.path.clone());
        let target = Target::Folder(None, place.path.clone());
        let (inside, outside) = (place.path.clone(), place.path);
        let arrow = place.expanded.map(|expanded| {
            let turned = self.motion.arrow(&toggle, window, cx);
            let open = if expanded { turned } else { 1. - turned };
            // An open branch points down, and a closed one to where the reading goes on.
            let angle = match direction::is_right_to_left() {
                true => 180. - 90. * open,
                false => 90. * open,
            };
            div()
                .id("arrow")
                .flex_none()
                .size(px(24.))
                .rounded(px(4.))
                .hover(move |style| style.bg(hover))
                .row()
                .items_center()
                .justify_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_tree(toggle.clone(), cx);
                }))
                .child(
                    svg()
                        .path(ARROW)
                        .size(px(13.))
                        .text_color(text)
                        .with_transformation(Transformation::rotate(radians(angle.to_radians()))),
                )
        });
        div()
            .id((place.section, place.index))
            .debug_selector(|| format!("place-{}-{}", place.section, place.label))
            .role(Role::TreeItem)
            .aria_label(place.label.clone())
            .aria_description(full_path.clone())
            .aria_level(place.depth + 1)
            .aria_selected(here)
            .when_some(place.expanded, |row, expanded| row.aria_expanded(expanded))
            .when(focused, |row| row.aria_active_descendant())
            .row()
            .items_center()
            .gap_1()
            .h(sizes::sidebar_row(&self.settings))
            .pad_start(px(match place.expanded {
                Some(_) => 14. * place.depth as f32,
                None => 6.,
            }))
            .pad_end(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(if focused { ring } else { transparent_black() })
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .when(here, |row| row.bg(active))
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(active).border_color(ring))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(active).border_color(ring))
            .on_drop(cx.listener(move |this, _: &Dragged, window, cx| {
                this.dropped_inside(&inside, window, cx);
            }))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                this.dropped_from_outside(paths.paths(), &outside, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(About::Place, Some(&menu), event.position, window, cx);
                }),
            )
            .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.place = mark.clone();
                this.navigate(open.clone(), window, cx);
                this.focus_list(window, cx);
            }))
            .relative()
            .child(self.spring_over(target, cx))
            .children(line)
            .children(arrow)
            .child(symbol(place.symbol, sizes::sidebar_icon(&self.settings)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pad_start(px(4.))
                    .truncate()
                    .text_size(px(self.settings.sidebar_text as f32))
                    .child(place.label),
            )
            .children(free)
            .into_any_element()
    }
}

fn heading(title: &'static str, cx: &App) -> AnyElement {
    div()
        .pt_2()
        .pb_1()
        .px_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(tr(title))
        .into_any_element()
}
