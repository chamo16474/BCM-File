// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The page that shows what uses the space of a drive or a folder: rings or a map of it, a bar
//! with the kinds of files, and a list to go through or to clean up.

use std::cell::Cell;
use std::cmp::Reverse;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use bcm_ops::Control;
use bcm_ops::sizes::{self, File, KINDS, Part, Rect, Sizes, Slice, treemap};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, FontWeight, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, PathBuilder, Pixels, Point, Role, ScrollStrategy, SharedString, Window, canvas,
    div, point, prelude::*, px, relative, rgb,
};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::format;
use crate::language::tr;
use crate::pages::{Page, tool};
use crate::symbols::{name_of_file, symbol};
use crate::tab::name_of;
use crate::ui::{button, icon};

/// Where the rings end, as parts of the whole radius. Inner ones are wider, because they matter
/// more. The first number is the hole in the middle.
const EDGES: [f32; 5] = [0.36, 0.58, 0.76, 0.90, 1.];
const LEVELS: usize = EDGES.len() - 1;
/// About one degree. Thinner pieces cannot be told apart or pointed at.
const NARROWEST: f32 = TAU / 300.;
const LARGEST: usize = 500;
const TILES: usize = 120;
const LINE: f32 = 34.;
const GAP: f32 = 2.;

/// Names and colors of `KINDS`, for light and for dark surfaces. Both rows are chosen so that
/// neighbors also differ for people who are color-blind. Every color stands beside a word.
const LOOKS: [(&str, u32, u32); KINDS.len()] = [
    ("Videos", 0x25_7de0, 0x33_8ced),
    ("Pictures", 0xf4_7230, 0xe7_6624),
    ("Music", 0x00_b894, 0x00_a888),
    ("Documents", 0xf2_a600, 0xd2_8e05),
    ("Archives", 0xee_7fac, 0xe2_4d8b),
    ("Programs", 0x00_8a17, 0x0a_ac23),
    ("Code", 0x6a_4ce2, 0x98_87ef),
    ("Other files", 0x8a_94a6, 0x7c_8698),
];

/// A line of the list.
struct Line {
    part: Part,
    name: String,
    size: u64,
    kind: usize,
}

pub struct Space {
    root: PathBuf,
    /// Only while it is measured.
    work: Option<Arc<Control>>,
    /// How much there is to find, if that is known.
    expected: Option<u64>,
    /// What the drive uses, but was not found in the folders that can be read.
    uncounted: Option<u64>,
    sizes: Sizes,
    at: usize,
    /// Only files of this kind are listed, and only they have their full color.
    kind: Option<usize>,
    /// The largest files of all folders below, instead of what is in this one.
    largest: bool,
    as_map: bool,
    lines: Vec<Line>,
    slices: Vec<Slice>,
    pointed: Option<Part>,
    /// Where the rings were drawn last.
    chart: Rc<Cell<Bounds<Pixels>>>,
}

impl Drop for Space {
    /// Nobody waits for the result of a page that was closed.
    fn drop(&mut self) {
        if let Some(work) = &self.work {
            work.cancel();
        }
    }
}

impl Space {
    fn new(root: PathBuf, expected: Option<u64>, work: Option<Arc<Control>>) -> Self {
        Self {
            root,
            work,
            expected,
            uncounted: None,
            sizes: Sizes::default(),
            at: 0,
            kind: None,
            largest: false,
            as_map: false,
            lines: Vec::new(),
            slices: Vec::new(),
            pointed: None,
            chart: Rc::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn fill(&mut self, sizes: Sizes) {
        let found = sizes.folders.first().map_or(0, |folder| folder.size);
        self.uncounted = uncounted(self.expected, found, sizes.unread);
        self.work = None;
        self.sizes = sizes;
        self.arrange();
    }

    /// Finds the list and the rings again after a change.
    fn arrange(&mut self) {
        let Some(folder) = self.sizes.folders.get(self.at) else {
            return;
        };
        self.pointed = None;
        self.slices = sizes::rings(&self.sizes, self.at, LEVELS, NARROWEST);
        if self.largest {
            let files = self.sizes.largest(self.at, self.kind, LARGEST);
            // The place of the file is found again by its name, because it must stay the same
            // part as in the rings.
            let part = |folder: usize, file: &File| {
                let all = &self.sizes.folders[folder].largest;
                Part::File(folder, all.iter().position(|f| f == file).unwrap_or(0))
            };
            self.lines = files
                .into_iter()
                .map(|(folder, file)| Line {
                    part: part(folder, file),
                    name: file.name.clone(),
                    size: file.size,
                    kind: sizes::kind_of(&file.name),
                })
                .collect();
            return;
        }
        let folders = folder.children.iter().map(|&child| {
            let inner = &self.sizes.folders[child];
            Line {
                part: Part::Folder(child),
                name: inner.name.clone(),
                size: inner.size,
                kind: inner.main_kind(),
            }
        });
        let files = folder.largest.iter().enumerate();
        let files = files.map(|(at, file)| Line {
            part: Part::File(self.at, at),
            name: file.name.clone(),
            size: file.size,
            kind: sizes::kind_of(&file.name),
        });
        let mut lines: Vec<Line> = folders.chain(files).filter(|line| line.size > 0).collect();
        lines.sort_by_key(|line| Reverse(line.size));
        let known: u64 = lines.iter().map(|line| line.size).sum();
        if folder.size > known {
            lines.push(Line {
                part: Part::Rest(self.at),
                name: tr("Smaller files").to_string(),
                size: folder.size - known,
                kind: KINDS.len() - 1,
            });
        }
        self.lines = lines;
    }

    fn show(&mut self, index: usize) {
        self.at = index.min(self.sizes.folders.len().saturating_sub(1));
        self.arrange();
    }

    pub fn forget(&mut self, gone: &[PathBuf]) {
        for path in gone {
            self.sizes.forget(path);
        }
        self.arrange();
    }

    fn path(&self, part: Part) -> PathBuf {
        match part {
            Part::Folder(index) | Part::Rest(index) => self.sizes.path(index),
            Part::File(folder, file) => {
                let name = &self.sizes.folders[folder].largest[file].name;
                self.sizes.path(folder).join(name)
            }
        }
    }

    fn name(&self, part: Part) -> String {
        match part {
            Part::Folder(0) => name_of(&self.root),
            Part::Folder(index) => self.sizes.folders[index].name.clone(),
            Part::File(folder, file) => self.sizes.folders[folder].largest[file].name.clone(),
            Part::Rest(_) => tr("Smaller files").to_string(),
        }
    }

    /// The piece of a ring below the mouse. The middle is the folder that is shown.
    fn part_at(&self, place: Point<Pixels>) -> Option<Part> {
        let (center, radius) = circle(self.chart.get());
        let (x, y) = (f32::from(place.x - center.x), f32::from(place.y - center.y));
        let away = x.hypot(y) / radius.max(1.);
        if away < EDGES[0] {
            return None;
        }
        let level = EDGES.iter().skip(1).position(|edge| away <= *edge)?;
        let angle = (y.atan2(x) + FRAC_PI_2).rem_euclid(TAU);
        let slices = self.slices.iter().filter(|slice| slice.level == level);
        let mut hit = slices.filter(|slice| (slice.start..slice.end).contains(&angle));
        hit.next().map(|slice| slice.part)
    }

    /// Whether the folder of `outer` is `part` or in it.
    fn leads_to(&self, part: Part, outer: Part) -> bool {
        let Part::Folder(mut at) = outer else {
            return part == outer;
        };
        loop {
            if part == Part::Folder(at) {
                return true;
            }
            match self.sizes.folders[at].parent {
                Some(parent) => at = parent,
                None => return false,
            }
        }
    }
}

fn circle(bounds: Bounds<Pixels>) -> (Point<Pixels>, f32) {
    let radius = bounds.size.width.min(bounds.size.height) / 2.;
    (bounds.center(), f32::from(radius))
}

fn color(kind: usize, cx: &App) -> Hsla {
    let (_, light, dark) = LOOKS[kind];
    rgb(if cx.theme().mode.is_dark() {
        dark
    } else {
        light
    })
    .into()
}

/// Files of other users and restore points are closed to us. Without a word about them, a full
/// drive would look half empty. Small differences are normal, and say nothing.
fn uncounted(used: Option<u64>, found: u64, unread: u64) -> Option<u64> {
    let used = used.filter(|_| unread > 0)?;
    let rest = used.saturating_sub(found);
    (rest > used / 50).then_some(rest)
}

fn percent(size: u64, of: u64) -> String {
    match size as f64 * 100. / of.max(1) as f64 {
        share if share >= 99.95 => "100 %".into(),
        share if share >= 10. => format!("{share:.0} %"),
        share if share >= 0.1 => format!("{share:.1} %"),
        _ => "< 0.1 %".into(),
    }
}

/// A piece of a ring with a small gap to the pieces beside it.
fn piece(center: Point<Pixels>, inner: f32, outer: f32, start: f32, end: f32) -> PathBuilder {
    let at = |radius: f32, angle: f32| {
        let (sin, cos) = (angle - FRAC_PI_2).sin_cos();
        point(center.x + px(radius * cos), center.y + px(radius * sin))
    };
    let mut path = PathBuilder::fill();
    let mut line = |radius: f32, from: f32, to: f32, first: bool| {
        // Short enough to look round.
        let steps = ((to - from).abs() * radius / 4.).ceil().max(1.) as usize;
        for step in 0..=steps {
            let place = at(radius, from + (to - from) * step as f32 / steps as f32);
            match first && step == 0 {
                true => path.move_to(place),
                false => path.line_to(place),
            }
        }
    };
    // The gap is as wide outside as inside, so it is a smaller angle there.
    let gap = |radius: f32| (GAP / 2. / radius).min((end - start) / 3.);
    let (near, far) = (gap(inner), gap(outer));
    let whole = end - start > TAU - 0.001;
    let (near, far) = if whole { (0., 0.) } else { (near, far) };
    line(outer, start + far, end - far, true);
    line(inner, end - near, start + near, false);
    path.close();
    path
}

/// Folders that Windows or the programs need. The page offers no button to delete them, because
/// one of them is often the largest thing on the drive.
fn is_needed(path: &Path) -> bool {
    let folders = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ];
    let folder = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let path = lower(path);
    let system = folders.iter().filter_map(|name| folder(name));
    let system = system.map(|folder| lower(&folder)).any(|folder| {
        // Both what is in such a folder and what it is in.
        path.starts_with(&folder) || folder.starts_with(&path)
    });
    let own = folder("USERPROFILE").map(|folder| lower(&folder));
    let own = own.is_some_and(|folder| folder.starts_with(&path));
    system || own || path.parent().is_none()
}

impl Browser {
    pub fn measure_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.chosen_folders().swap_remove(0);
        self.measure_space_of(folder, window, cx);
    }

    /// Opens the page at once. It shows how far the measuring is, and then what was found.
    pub fn measure_space_of(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drive = self.drives.iter().find(|drive| drive.root == folder);
        let expected = drive.and_then(|drive| drive.space);
        let expected = expected.map(|space| space.total.saturating_sub(space.free));
        let root = folder.clone();
        self.run_task(
            format!("Measuring {}", name_of(&folder)),
            expected,
            window,
            cx,
            move |control| sizes::measure(&root, control),
            Self::measured,
        );
        let work = self.tasks.last().map(|task| task.control.clone());
        self.open_page(Page::Space(Space::new(folder, expected, work)), window, cx);
    }

    /// `None` if it was stopped, also from outside the page.
    fn measured(&mut self, sizes: Option<Sizes>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sizes) = sizes else {
            let stopped = match &self.results {
                Some(Page::Space(page)) => page.work.as_ref().is_some_and(|w| w.is_cancelled()),
                _ => false,
            };
            if stopped && self.overlay == Overlay::Page {
                self.close_page(window, cx);
            }
            return;
        };
        let pages = self.results.iter_mut().chain(&mut self.waiting_pages);
        let mut pages = pages.filter_map(|page| match page {
            Page::Space(page) => Some(page),
            _ => None,
        });
        if let Some(page) = pages.find(|page| page.work.is_some() && page.root == sizes.root) {
            page.fill(sizes);
        }
        cx.notify();
    }

    fn change_space(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Space)) {
        if let Some(Page::Space(page)) = &mut self.results {
            change(page);
            page.arrange();
            self.results_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Goes into a folder, or shows a file where it is.
    fn open_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Space(page)) = &self.results else {
            return;
        };
        match part {
            Part::Folder(index) | Part::Rest(index) => {
                self.change_space(cx, |page| page.show(index));
            }
            Part::File(..) => {
                let path = page.path(part);
                self.dismiss(window, cx);
                self.show_item(&path, window, cx);
            }
        }
    }

    fn point_at(&mut self, part: Option<Part>, cx: &mut Context<Self>) {
        if let Some(Page::Space(page)) = &mut self.results
            && page.pointed != part
        {
            page.pointed = part;
            cx.notify();
        }
    }

    pub fn render_space(&self, page: &Space, cx: &mut Context<Self>) -> AnyElement {
        if let Some(work) = &page.work {
            return self.render_measuring(page, work.bytes(), cx);
        }
        let Some(shown) = page.sizes.folders.get(page.at) else {
            return div().into_any_element();
        };
        let muted = cx.theme().muted_foreground;
        let mut facts = vec![tr(format!(
            "{} in {} files",
            format::bytes(shown.size),
            format::grouped(shown.files)
        ))];
        let drive = self.drives.iter();
        let mut drive = drive.filter(|drive| page.root.starts_with(&drive.root));
        if let Some(space) = drive.next().and_then(|drive| drive.space) {
            facts.push(tr(format!(
                "{} free of {}",
                format::bytes(space.free),
                format::bytes(space.total)
            )));
        }
        if page.sizes.unread > 0 {
            let unread = format::grouped(page.sizes.unread);
            facts.push(tr(match page.uncounted {
                Some(size) => format!(
                    "{} not counted, {unread} folders could not be read",
                    format::bytes(size)
                ),
                None => format!("{unread} folders could not be read"),
            }));
        }
        let again = page.root.clone();
        let bar = self
            .bar()
            .child(self.space_crumbs(page, cx))
            .children(facts.into_iter().map(|fact| {
                div()
                    .flex_none()
                    .pad_start(px(12.))
                    .text_color(muted)
                    .child(fact)
            }))
            .child(
                button("measure-again", "Measure again", cx)
                    .size(px(28.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.measure_space_of(again.clone(), window, cx);
                    }))
                    .child(icon("\u{e72c}")),
            );
        let chart = match page.as_map {
            true => self.render_map(page, cx),
            false => self.render_rings(page, cx),
        };
        let shapes = [("rings", "Rings", false), ("map", "Map", true)].map(|(id, label, map)| {
            self.choice_of_space(id, label, page.as_map == map, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_space(cx, |page| page.as_map = map);
                }))
        });
        let lists = [
            ("here", "In this folder", false),
            ("largest", "Largest files", true),
        ];
        let lists = lists.map(|(id, label, largest)| {
            self.choice_of_space(id, label, page.largest == largest, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_space(cx, |page| (page.largest, page.kind) = (largest, None));
                }))
        });
        let list = self.page_list(page.lines.len(), cx, |this, index, cx| {
            match &this.results {
                Some(Page::Space(page)) => this.space_line(page, index, cx),
                _ => None,
            }
        });
        let empty = page.lines.is_empty();
        let list = match empty {
            false => list.px_0(),
            true => div()
                .flex_1()
                .p_4()
                .text_sm()
                .text_color(muted)
                .child(tr("Nothing here uses space.")),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(self.space_kinds(page, cx))
            .child(
                div()
                    .row()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .px_4()
                    .pb_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().row().flex_none().gap_1().children(shapes))
                            .child(div().flex_1().min_h_0().child(chart)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(relative(0.46))
                            .h_full()
                            .gap_2()
                            .child(div().row().flex_none().gap_1().children(lists))
                            .child(list)
                            .child(self.space_helpers(cx)),
                    ),
            )
            .into_any_element()
    }

    /// Other ways to get space back.
    fn space_helpers(&self, cx: &mut Context<Self>) -> gpui::Div {
        let duplicates = tool("find-duplicates-here", "Find duplicate files", cx).on_click(
            cx.listener(|this, _, window, cx| {
                let Some(Page::Space(page)) = &this.results else {
                    return;
                };
                let folder = page.path(Part::Folder(page.at));
                this.dismiss(window, cx);
                this.ask_duplicates_in(vec![folder], window, cx);
            }),
        );
        let windows = tool("windows-cleanup", "Windows clean-up settings", cx).on_click(
            cx.listener(|this, _, window, cx| {
                this.dismiss(window, cx);
                this.start("Cannot open the settings", cx, || {
                    crate::launch::storage_settings()
                });
            }),
        );
        let helpers = div().row().flex_none().flex_wrap().gap_1();
        helpers.child(duplicates).child(windows)
    }

    fn choice_of_space(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        tool(id, label, cx)
            .role(Role::RadioButton)
            .aria_selected(on)
            .when(on, |choice| {
                choice
                    .bg(cx.theme().list_active)
                    .border_color(cx.theme().primary)
            })
    }

    /// While it is measured: how much was found. The ring closes if the end is known.
    fn render_measuring(&self, page: &Space, found: u64, cx: &mut Context<Self>) -> AnyElement {
        const SIZE: f32 = 240.;
        let theme = cx.theme();
        let (track, full, muted) = (theme.border, theme.primary, theme.muted_foreground);
        let share = page.expected.map(|all| {
            // The rest is what nobody can read, so the ring must not promise to close.
            (found as f32 / all.max(1) as f32).clamp(0., 1.)
        });
        let below = match page.expected {
            Some(all) => tr(format!("of about {}", format::bytes(all))),
            None => tr("found so far"),
        };
        let ring = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let (center, radius) = circle(bounds);
                for (to, color) in [(TAU, track), (TAU * share.unwrap_or(0.), full)] {
                    if to > 0.01
                        && let Ok(path) = piece(center, radius * 0.9, radius, 0., to).build()
                    {
                        window.paint_path(path, color);
                    }
                }
            },
        );
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_6()
            .child(
                div()
                    .id("measuring")
                    .role(Role::ProgressIndicator)
                    .aria_label(format!("{} {below}", format::bytes(found)))
                    .relative()
                    .size(px(SIZE))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(ring.absolute().size_full())
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format::bytes(found)),
                    )
                    .child(div().text_sm().text_color(muted).child(below)),
            )
            .child(
                tool("stop-measuring", "Stop", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
            )
            .into_any_element()
    }

    /// The way from the measured folder to the one that is shown.
    fn space_crumbs(&self, page: &Space, cx: &mut Context<Self>) -> gpui::Div {
        let mut way = vec![page.at];
        while let Some(parent) = page.sizes.folders[way[way.len() - 1]].parent {
            way.push(parent);
        }
        let crumbs = way.into_iter().rev().map(|index| {
            let name = page.name(Part::Folder(index));
            let here = index == page.at;
            let crumb = button(("space-crumb", index), name.clone(), cx)
                .px_2()
                .py_1()
                .max_w(px(220.))
                .when(here, |crumb| crumb.font_weight(FontWeight::SEMIBOLD))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_space(cx, |page| page.show(index));
                }))
                .child(div().truncate().child(name));
            div()
                .row()
                .items_center()
                .min_w_0()
                .child(crumb)
                .when(!here, |part| {
                    part.child(icon(crate::direction::onward()).text_size(px(9.)))
                })
        });
        div()
            .row()
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .children(crumbs)
    }

    /// One bar for the folder that is shown, divided by the kinds of files. A click on a kind
    /// lists the largest files of it.
    fn space_kinds(&self, page: &Space, cx: &mut Context<Self>) -> gpui::Div {
        let folder = &page.sizes.folders[page.at];
        let used: Vec<(usize, u64)> = folder.kinds.iter().copied().enumerate().collect();
        let used = used.into_iter().filter(|(_, size)| *size > 0);
        let used: Vec<_> = used.collect();
        let pale = |kind: usize| match page.kind {
            Some(chosen) if chosen != kind => 0.25,
            _ => 1.,
        };
        let parts = used.iter().map(|&(kind, size)| {
            let share = size as f32 / folder.size.max(1) as f32;
            div()
                .h_full()
                .min_w(px(3.))
                .w(relative(share))
                .rounded(px(3.))
                .bg(color(kind, cx).opacity(pale(kind)))
        });
        let parts: Vec<_> = parts.collect();
        let muted = cx.theme().muted_foreground;
        let names = used.iter().map(|&(kind, size)| {
            let on = page.kind == Some(kind);
            let label = LOOKS[kind].0;
            button(("space-kind", kind), label, cx)
                .aria_selected(on)
                .px_2()
                .py_1()
                .gap_2()
                .text_sm()
                .when(on, |name| {
                    name.bg(cx.theme().list_active)
                        .border_color(cx.theme().primary)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_space(cx, |page| {
                        page.kind = (!on).then_some(kind);
                        page.largest = !on;
                    });
                }))
                .child(div().size(px(10.)).rounded(px(3.)).bg(color(kind, cx)))
                .child(tr(label))
                .child(div().text_color(muted).child(format::bytes(size)))
        });
        let names: Vec<_> = names.collect();
        div()
            .flex_none()
            .px_4()
            .pb_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().row().w_full().h(px(12.)).gap(px(GAP)).children(parts))
            .child(div().row().flex_wrap().gap_1().children(names))
    }

    fn render_rings(&self, page: &Space, cx: &mut Context<Self>) -> AnyElement {
        // Outer rings are paler, so that the eye starts in the middle.
        const PALER: [f32; LEVELS] = [1., 0.8, 0.62, 0.46];
        let muted = cx.theme().muted_foreground;
        let look = |slice: &Slice| {
            let base = match slice.part {
                Part::Rest(_) => muted.opacity(0.3),
                _ => color(slice.kind, cx).opacity(PALER[slice.level]),
            };
            let beside = match page.pointed {
                Some(part) => !page.leads_to(slice.part, part),
                None => page.kind.is_some_and(|kind| kind != slice.kind),
            };
            if beside { base.opacity(0.4) } else { base }
        };
        let pieces: Vec<(Slice, Hsla)> = page.slices.iter().map(|s| (*s, look(s))).collect();
        let chart = page.chart.clone();
        let picture = canvas(
            move |bounds, window, _| {
                if chart.replace(bounds) != bounds {
                    // The words in the middle need the new size.
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            move |bounds, (), window, _| {
                let (center, radius) = circle(bounds);
                for (slice, color) in pieces {
                    let inner = radius * EDGES[slice.level] + GAP / 2.;
                    let outer = radius * EDGES[slice.level + 1] - GAP / 2.;
                    // A window can be too small for any ring.
                    if outer > inner
                        && let Ok(path) =
                            piece(center, inner, outer, slice.start, slice.end).build()
                    {
                        window.paint_path(path, color);
                    }
                }
            },
        );
        let folder = &page.sizes.folders[page.at];
        let part = page.pointed.unwrap_or(Part::Folder(page.at));
        let size = match part {
            Part::Folder(index) => page.sizes.folders[index].size,
            Part::File(folder, file) => page.sizes.folders[folder].largest[file].size,
            Part::Rest(_) => {
                let mut slices = page.slices.iter().filter(|slice| slice.part == part);
                slices.next().map_or(0, |slice| slice.size)
            }
        };
        let below = match page.pointed {
            Some(_) => percent(size, folder.size),
            None => tr(format!("{} files", format::grouped(folder.files))).to_string(),
        };
        let (_, radius) = circle(page.chart.get());
        let hole = (radius * EDGES[0] * 2.).max(80.);
        let parent = folder.parent;
        let words = div()
            .w(px(hole * 0.8))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_sm()
                    .text_color(muted)
                    .child(page.name(part)),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format::bytes(size)),
            )
            .child(div().text_xs().text_color(muted).child(below));
        let middle = match parent {
            None => words.into_any_element(),
            Some(parent) => button("space-up", "Up", cx)
                .size(px(hole * 0.94))
                .rounded_full()
                .flex_col()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.change_space(cx, |page| page.show(parent));
                }))
                .child(icon("\u{e74a}").text_color(muted))
                .child(words)
                .into_any_element(),
        };
        div()
            .id("rings")
            .debug_selector(|| "rings".to_owned())
            // The list beside it says the same in words.
            .role(Role::Image)
            .aria_label(tr(
                "Rings around the folder: the wider a piece, the more space it uses",
            ))
            .relative()
            .size_full()
            .when(page.pointed.is_some(), |rings| rings.cursor_pointer())
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(Page::Space(page)) = &this.results {
                    this.point_at(page.part_at(event.position), cx);
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over {
                    this.point_at(None, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if let Some(Page::Space(page)) = &this.results
                        && let Some(part) = page.part_at(event.position)
                    {
                        cx.stop_propagation();
                        this.open_part(part, window, cx);
                    }
                }),
            )
            .child(picture.absolute().size_full())
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(middle),
            )
            .into_any_element()
    }

    /// The lines of the list as areas.
    fn render_map(&self, page: &Space, cx: &mut Context<Self>) -> AnyElement {
        let bounds = page.chart.get();
        // The first time, the size is not known yet.
        let width = f32::from(bounds.size.width).max(100.);
        let height = f32::from(bounds.size.height).max(100.);
        let lines = &page.lines[..page.lines.len().min(TILES)];
        let areas: Vec<u64> = lines.iter().map(|line| line.size).collect();
        let area = Rect {
            x: 0.,
            y: 0.,
            width,
            height,
        };
        let muted = cx.theme().muted_foreground;
        let tiles = lines.iter().zip(treemap(&areas, area)).enumerate();
        let tiles = tiles.map(|(at, (line, rect))| {
            let part = line.part;
            let look = match part {
                Part::Rest(_) => muted.opacity(0.18),
                Part::Folder(_) => color(line.kind, cx).opacity(0.32),
                Part::File(..) => color(line.kind, cx).opacity(0.18),
            };
            let label = format!("{}, {}", line.name, format::bytes(line.size));
            let has_room = rect.width > 56. && rect.height > 38.;
            div()
                .absolute()
                .left(relative(rect.x / width))
                .top(relative(rect.y / height))
                .w(relative(rect.width / width))
                .h(relative(rect.height / height))
                .p(px(GAP / 2.))
                .child(
                    button(("space-tile", at), label, cx)
                        .size_full()
                        .rounded(px(4.))
                        .bg(look)
                        .overflow_hidden()
                        .items_start()
                        .justify_start()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_part(part, window, cx);
                        }))
                        .when(has_room, |tile| {
                            tile.child(
                                div()
                                    .size_full()
                                    .p_1()
                                    .overflow_hidden()
                                    .text_xs()
                                    .child(div().truncate().child(line.name.clone()))
                                    .child(div().truncate().child(format::bytes(line.size))),
                            )
                        }),
                )
        });
        let tiles: Vec<_> = tiles.collect();
        let chart = page.chart.clone();
        let measure = canvas(
            move |bounds, window, _| {
                if chart.replace(bounds) != bounds {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, (), _, _| {},
        );
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(measure.absolute().size_full())
            .children(tiles)
            .into_any_element()
    }

    fn space_line(&self, page: &Space, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = page.lines.get(index)?;
        let part = line.part;
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let all = page.sizes.folders[page.at].size;
        let size = format::bytes(line.size);
        // Beside the largest one, so that the bars also tell small things apart.
        let widest = page.lines.iter().map(|line| line.size).max().unwrap_or(1);
        let share = line.size as f32 / widest.max(1) as f32;
        let picture = match part {
            Part::Folder(_) => symbol("folder", 20.),
            Part::File(..) => symbol(&name_of_file(Path::new(&line.name)), 20.),
            Part::Rest(_) => symbol("file.", 20.),
        };
        let path = page.path(part);
        let can_delete = !matches!(part, Part::Rest(_)) && !is_needed(&path);
        let group = SharedString::from(format!("space-line-{index}"));
        let quiet = |id: &'static str, label: &'static str, sign: &'static str| {
            let ring = cx.theme().ring;
            button((id, index), label, cx)
                .size(px(26.))
                .opacity(0.)
                .group_hover(group.clone(), |style| style.opacity(1.))
                .focus_visible(move |style| style.opacity(1.).border_color(ring))
                .child(icon(sign).text_color(muted))
        };
        let open = path.clone();
        let is_folder = matches!(part, Part::Folder(_));
        let open = is_folder.then(|| {
            quiet("space-open", "Open this folder", "\u{e838}").on_click(cx.listener(
                move |this, _, window, cx| {
                    this.dismiss(window, cx);
                    this.navigate(open.clone(), window, cx);
                },
            ))
        });
        let delete = can_delete.then(|| {
            quiet("space-delete", "Move to the Recycle Bin", "\u{e74d}").on_click(cx.listener(
                move |this, _, window, cx| {
                    this.recycle(vec![path.clone()], window, cx);
                },
            ))
        });
        let main = button(("space", index), format!("{}, {size}", line.name), cx)
            .flex_1()
            .min_w_0()
            .h_full()
            .px_2()
            .gap_2()
            .anchored_at_start()
            .on_click(cx.listener(move |this, _, window, cx| this.open_part(part, window, cx)))
            .child(picture)
            .child(div().flex_1().min_w_0().truncate().child(line.name.clone()))
            .child(
                div().flex_none().w(px(72.)).h(px(5.)).row().child(
                    div()
                        .h_full()
                        .min_w(px(2.))
                        .w(relative(share))
                        .rounded(px(2.))
                        .bg(color(line.kind, cx)),
                ),
            )
            .child(number(percent(line.size, all), 52., muted))
            .child(number(size, 68., cx.theme().foreground));
        Some(
            div()
                .id(("space-line", index))
                .role(Role::ListItem)
                .group(group.clone())
                .row()
                .w_full()
                .h(px(LINE))
                .items_center()
                .text_sm()
                .rounded(px(6.))
                .when(page.pointed == Some(part), |line| line.bg(hover))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.point_at(over.then_some(part), cx);
                }))
                .child(main)
                .child(
                    // Always as wide, so that the numbers stand below each other.
                    div()
                        .row()
                        .flex_none()
                        .w(px(56.))
                        .justify_end()
                        .children(open)
                        .children(delete),
                )
                .into_any_element(),
        )
    }
}

fn number(text: String, width: f32, color: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .w(px(width))
        .text_right()
        .text_color(color)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_windows_get_no_delete_button() {
        let folder = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let windows = folder("SystemRoot");
        assert!(is_needed(&windows));
        assert!(is_needed(&windows.join("System32")));
        assert!(is_needed(&folder("ProgramFiles").join("Anything")));
        assert!(is_needed(&folder("USERPROFILE")));
        assert!(is_needed(folder("USERPROFILE").parent().unwrap()));
        assert!(is_needed(Path::new(r"D:\")));
        assert!(!is_needed(
            &folder("USERPROFILE").join("Downloads/film.mp4")
        ));
        assert!(!is_needed(Path::new(r"D:\Films")));
    }

    #[test]
    fn what_a_drive_hides_is_told_only_if_it_matters() {
        assert_eq!(uncounted(Some(439), 187, 681), Some(252));
        assert_eq!(uncounted(Some(1000), 990, 3), None);
        // Hard links can make more of it than there is.
        assert_eq!(uncounted(Some(100), 120, 3), None);
        // Everything was read, or it is not a whole drive.
        assert_eq!(uncounted(Some(439), 187, 0), None);
        assert_eq!(uncounted(None, 187, 681), None);
    }

    #[test]
    fn shares_are_short_and_never_zero() {
        assert_eq!(percent(1, 1), "100 %");
        assert_eq!(percent(1, 3), "33 %");
        assert_eq!(percent(1, 64), "1.6 %");
        assert_eq!(percent(1, 1_000_000), "< 0.1 %");
        assert_eq!(percent(0, 0), "< 0.1 %");
    }
}
