// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Selects items by drawing a frame around them with the mouse.
//!
//! The frame is kept in the coordinates of the whole list, not of the window, so it also grows
//! while the list scrolls. Which items it touches is worked out from the sizes of the rows, also
//! for those that are not drawn.

use std::collections::BTreeSet;
use std::ops::Range;
use std::time::{Duration, Instant};

use bcm_core::settings::{Settings, ViewMode};
use gpui::{
    AnyElement, BorderStyle, Bounds, ContentMask, Context, DispatchPhase, Modifiers, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, canvas, point, prelude::*, px, quad,
};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, tab_in};
use crate::direction::from_start;
use crate::group::{Row, Rows};
use crate::sizes;
use crate::tab::Tab;

/// A hand is never quite still during a click.
const THRESHOLD: Pixels = px(4.);
/// This close to the edge, the list scrolls.
const EDGE: Pixels = px(16.);
const TICK: Duration = Duration::from_millis(16);

/// What happens to the items that were selected before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mix {
    Replace,
    Add,
    /// What is in the frame changes from selected to not selected, and back.
    Turn,
}

#[derive(Debug)]
pub struct Frame {
    /// Both corners, from the beginning of the whole list.
    start: Point<Pixels>,
    end: Point<Pixels>,
    /// The mouse, in the window. The other corner follows it also while the list scrolls.
    pointer: Point<Pixels>,
    mix: Mix,
    /// What was selected before, as positions in the shown items.
    pub before: BTreeSet<usize>,
    /// Not yet, if it can still become a click.
    pub drawn: bool,
}

/// Rows and columns that a frame touches, as positions.
type Touched = Vec<Range<usize>>;

/// The items between two corners. Both are measured from where the list begins.
fn touched(
    rows: &Rows,
    sizes: &[gpui::Size<Pixels>],
    corners: (Point<Pixels>, Point<Pixels>),
    width: Pixels,
    settings: &Settings,
    mode: ViewMode,
    length: usize,
) -> Touched {
    let (a, b) = corners;
    let (left, right) = (a.x.min(b.x), a.x.max(b.x));
    let (top, bottom) = (a.y.min(b.y), a.y.max(b.y));
    let share = (width - px(2. * sizes::EDGE)) / length as f32;
    let (beside, below) = sizes::gaps(settings, mode);
    let widest = sizes::widest(settings, mode).map_or(share, px);
    let wide = (share - px(beside)).min(widest);
    // An item is in the middle of its share.
    let start_of = |column: usize| px(sizes::EDGE) + share * (column as f32 + 0.5) - wide / 2.;
    let mut columns =
        (0..length).filter(|&at| start_of(at) <= right && start_of(at) + wide >= left);
    let Some(first) = columns.next() else {
        return Vec::new();
    };
    let last = columns.next_back().unwrap_or(first);

    let mut found: Touched = Vec::new();
    let mut y = px(0.);
    for (row, size) in sizes.iter().enumerate() {
        let (from, to) = (y + px(below / 2.), y + size.height - px(below / 2.));
        y += size.height;
        if to < top {
            continue;
        }
        if from > bottom {
            break;
        }
        if let Row::Items(items) = rows.row(row) {
            let range =
                (items.start + first).min(items.end)..(items.start + last + 1).min(items.end);
            match found.last_mut() {
                Some(before) if before.end == range.start => before.end = range.end,
                _ if range.is_empty() => {}
                _ => found.push(range),
            }
        }
    }
    found
}

/// How far the list scrolls in one step. The further out the mouse is, the faster.
fn step(pointer: Pixels, top: Pixels, bottom: Pixels) -> Pixels {
    let out = if pointer < top + EDGE {
        pointer - top - EDGE
    } else if pointer > bottom - EDGE {
        pointer - bottom + EDGE
    } else {
        return px(0.);
    };
    (out * 0.35).clamp(px(-60.), px(60.))
}

impl Tab {
    /// Where a place of the window is in the whole list.
    fn in_list(&self, place: Point<Pixels>) -> Point<Pixels> {
        let bounds = self.scroll.bounds();
        let inside = place - bounds.origin;
        point(
            from_start(inside.x, bounds.size.width).clamp(px(0.), bounds.size.width),
            inside.y - self.scroll.offset().y,
        )
    }

    /// Selects what the frame touches. Returns false if that changes nothing.
    fn select_framed(&mut self, settings: &Settings) -> bool {
        let Some(frame) = &self.frame else {
            return false;
        };
        let mode = self.view.mode;
        let length = self.row_length.get();
        let heights = self.heights(
            length,
            sizes::title_height(settings),
            sizes::item_height(settings, mode),
        );
        let found = touched(
            &Rows::new(&self.shown, length),
            &heights,
            (frame.start, frame.end),
            self.scroll.bounds().size.width,
            settings,
            mode,
            length,
        );
        let inside = found.iter().cloned().flatten();
        let marked: BTreeSet<usize> = match frame.mix {
            Mix::Replace => inside.collect(),
            Mix::Add => inside.chain(frame.before.iter().copied()).collect(),
            Mix::Turn => {
                let inside: BTreeSet<usize> = inside.collect();
                &inside ^ &frame.before
            }
        };
        // The keyboard goes on where the frame began, also with Shift.
        let down = frame.end.y >= frame.start.y;
        let nearest = match down {
            true => found.first().map(|range| range.start),
            false => found.last().map(|range| range.end - 1),
        };
        let current = nearest.or(marked.first().copied());
        if marked == self.marked && current == self.selected {
            return false;
        }
        self.marked = marked;
        self.set_current(current);
        true
    }
}

impl Browser {
    /// The mouse was pressed where a frame can begin. It is seen once the mouse has moved.
    pub fn begin_frame(
        &mut self,
        pane: usize,
        place: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let shown = &mut self.panes[pane];
        let tab = &mut shown.tabs[shown.active];
        // The gallery has no list. And the columns beside the list belong to other folders.
        if tab.view.mode == ViewMode::Gallery || !tab.scroll.bounds().contains(&place) {
            return;
        }
        let mix = match (modifiers.control, modifiers.shift) {
            (true, _) => Mix::Turn,
            (false, true) => Mix::Add,
            (false, false) => Mix::Replace,
        };
        let start = tab.in_list(place);
        tab.frame = Some(Frame {
            start,
            end: start,
            pointer: place,
            mix,
            before: tab.marked.clone(),
            drawn: false,
        });
        cx.notify();
    }

    fn move_frame(&mut self, id: u64, place: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(tab) = tab_in(&mut self.panes, id) else {
            return;
        };
        let end = tab.in_list(place);
        let Some(frame) = &mut tab.frame else {
            return;
        };
        frame.pointer = place;
        frame.end = end;
        let far = (end.x - frame.start.x)
            .abs()
            .max((end.y - frame.start.y).abs())
            > THRESHOLD;
        let begins = far && !frame.drawn;
        frame.drawn |= far;
        if frame.drawn {
            tab.select_framed(&self.settings);
            cx.notify();
        }
        if begins {
            Self::scroll_with_frame(id, cx);
        }
    }

    /// Scrolls for as long as the frame is there and the mouse is at the edge or outside.
    fn scroll_with_frame(id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(TICK).await;
                // A busy computer comes late, and the list is as fast as ever. But it never jumps
                // so far that nobody can follow.
                let late = last.elapsed().as_secs_f32() / TICK.as_secs_f32();
                last = Instant::now();
                let goes_on = this.update(cx, |this, cx| {
                    let tab = this.tab_by_id(id).map(|tab| &*tab);
                    let Some((tab, frame)) = tab.and_then(|tab| Some((tab, tab.frame.as_ref()?)))
                    else {
                        return false;
                    };
                    let (bounds, offset) = (tab.scroll.bounds(), tab.scroll.offset());
                    let step = step(frame.pointer.y, bounds.top(), bounds.bottom());
                    let step = step * late.clamp(1., 4.);
                    let y = (offset.y - step).clamp(-tab.scroll.max_offset().y.abs(), px(0.));
                    if y != offset.y {
                        let pointer = frame.pointer;
                        tab.scroll.set_offset(point(offset.x, y));
                        this.move_frame(id, pointer, cx);
                    }
                    true
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The selection stays as it is.
    fn end_frame(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_by_id(id) {
            tab.frame = None;
            cx.notify();
        }
    }

    /// Selects again what was selected before the frame. Returns false if there is none.
    pub fn cancel_frame(&mut self, cx: &mut Context<Self>) -> bool {
        let tab = self.tab_mut();
        let Some(frame) = tab.frame.take_if(|frame| frame.drawn) else {
            return false;
        };
        let current = frame.before.first().copied();
        tab.marked = frame.before;
        tab.set_current(current);
        cx.notify();
        true
    }

    /// Follows the mouse, also outside the window, and draws the frame above the list.
    pub fn render_frame(&self, pane: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = &self.panes[pane];
        let tab = &shown.tabs[shown.active];
        let frame = tab.frame.as_ref()?;
        let (id, scroll) = (tab.id, tab.scroll.clone());
        let corners = frame.drawn.then_some((frame.start, frame.end));
        let color = cx.theme().primary;
        let browser = cx.entity();
        let layer = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let bounds = scroll.bounds();
                if let Some((a, b)) = corners {
                    let in_window = |corner: Point<Pixels>| {
                        let x = from_start(corner.x, bounds.size.width);
                        bounds.origin + point(x, corner.y + scroll.offset().y)
                    };
                    let (a, b) = (in_window(a), in_window(b));
                    let frame = Bounds::from_corners(a.min(&b), a.max(&b));
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        let fill = color.opacity(0.16);
                        window.paint_quad(quad(
                            frame,
                            px(2.),
                            fill,
                            px(1.),
                            color,
                            BorderStyle::Solid,
                        ));
                    });
                }
                let moving = browser.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moving.update(cx, |this, cx| match event.pressed_button {
                            Some(MouseButton::Left) => this.move_frame(id, event.position, cx),
                            // The button was released where nobody could tell us.
                            _ => this.end_frame(id, cx),
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        browser.update(cx, |this, cx| this.end_frame(id, cx));
                    }
                });
            },
        );
        Some(layer.absolute().inset_0().into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::{Group, Shown};

    fn shown(items: usize, starts: &[usize]) -> Shown {
        let groups = starts.iter().map(|&start| Group {
            title: String::new(),
            start,
        });
        Shown {
            order: vec![0; items],
            groups: groups.collect(),
        }
    }

    fn found(shown: &Shown, mode: ViewMode, length: usize, corners: [(f32, f32); 2]) -> Vec<usize> {
        let settings = Settings::default();
        let rows = Rows::new(shown, length);
        let title = sizes::title_height(&settings);
        let heights = rows.heights(title, sizes::item_height(&settings, mode));
        let [a, b] = corners.map(|(x, y)| point(px(x), px(y)));
        let found = touched(&rows, &heights, (a, b), px(800.), &settings, mode, length);
        found.into_iter().flatten().collect()
    }

    #[test]
    fn a_frame_touches_rows_in_every_direction() {
        let list = shown(10, &[]);
        let row = f32::from(sizes::row_height(&Settings::default()));
        let of = |a, b| found(&list, ViewMode::Details, 1, [a, b]);
        let (above, below) = ((300., 1.5 * row), (20., 3.5 * row));
        assert_eq!(of(above, below), [1, 2, 3]);
        assert_eq!(of(below, above), [1, 2, 3]);
        assert_eq!(of((20., 9.5 * row), (30., 90. * row)), [9]);
        assert!(of((20., 11. * row), (30., 90. * row)).is_empty());
    }

    #[test]
    fn titles_are_not_items() {
        let list = shown(4, &[0, 1]);
        let of = |from, to| found(&list, ViewMode::Details, 1, [(5., from), (9., to)]);
        assert_eq!(of(0., 5000.), [0, 1, 2, 3]);
        assert!(of(1., 9.).is_empty());
    }

    #[test]
    fn a_frame_in_a_grid_takes_only_its_columns() {
        // Four side by side, each with 198 pixels.
        let list = shown(11, &[]);
        let height = f32::from(sizes::item_height(&Settings::default(), ViewMode::Grid));
        let of = |a, b| found(&list, ViewMode::Grid, 4, [a, b]);
        assert_eq!(of((250., 10.), (500., 1.5 * height)), [1, 2, 5, 6]);
        // The last row has three.
        assert_eq!(of((500., 1.5 * height), (799., 9000.)), [6, 7, 10]);
        // Between two items is nothing.
        assert!(of((201., 10.), (203., 30.)).is_empty());
    }

    #[test]
    fn the_list_scrolls_only_at_its_edges() {
        let of = |y: f32| f32::from(step(px(y), px(100.), px(500.)));
        assert_eq!(of(300.), 0.);
        assert!(of(90.) < 0. && of(20.) < of(90.));
        assert!(of(520.) > 0. && of(9000.) == 60.);
    }
}
