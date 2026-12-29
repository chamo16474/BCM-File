// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Larger and smaller items. Ctrl and the mouse wheel go through the views, in the same order
//! as in File Explorer, and what is under the mouse stays there.

use std::time::{Duration, Instant};

use bcm_core::settings::{Settings, ViewMode};
use gpui::{
    AnyElement, Context, DispatchPhase, HitboxBehavior, Pixels, Point, ScrollDelta, ScrollEvent,
    Size, Window, canvas, point, prelude::*, px,
};

use crate::browser::Browser;
use crate::direction::from_start;
use crate::group::{Row, Rows};
use crate::home::is_page;
use crate::sizes;
use crate::tab::Tab;

/// From small to large.
const LADDER: [ViewMode; 8] = [
    ViewMode::Content,
    ViewMode::Tiles,
    ViewMode::Details,
    ViewMode::List,
    ViewMode::Small,
    ViewMode::Grid,
    ViewMode::Large,
    ViewMode::ExtraLarge,
];

/// The next view, or `None` at the end.
fn next(mode: ViewMode, larger: bool) -> Option<ViewMode> {
    let at = match mode {
        // One large picture is even larger.
        ViewMode::Gallery => LADDER.len(),
        // The list in the middle has the rows of the details.
        ViewMode::Columns => 2,
        _ => LADDER.iter().position(|step| *step == mode)?,
    };
    let next = if larger { at + 1 } else { at.checked_sub(1)? };
    LADDER.get(next).copied()
}

/// Adds up small movements, as fine wheels and touchpads send them.
#[derive(Debug, Default)]
pub struct Wheel {
    turned: f32,
    last: Option<Instant>,
}

impl Wheel {
    /// Returns whether the items become larger, once the wheel has turned far enough. A single
    /// message never means more than one step, whatever Windows is set to scroll.
    fn turn(&mut self, delta: ScrollDelta, now: Instant) -> Option<bool> {
        const PAUSE: Duration = Duration::from_millis(400);
        const PIXELS: f32 = 60.;
        let turned = match delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / PIXELS,
        };
        let rested = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) > PAUSE);
        if rested || turned * self.turned < 0. {
            self.turned = 0.;
        }
        self.last = Some(now);
        self.turned += turned;
        if self.turned.abs() < 1. {
            return None;
        }
        Some(std::mem::take(&mut self.turned) > 0.)
    }
}

/// An item that stays where it is while everything around it changes its size.
#[derive(Clone, Copy, Debug)]
pub struct Held {
    /// A position in the shown items.
    item: usize,
    /// Where its middle is, in the window.
    at: Pixels,
    /// How often the list is still drawn with it. Only the first time shows how high the list
    /// is, because the titles of the details come or go.
    frames: u8,
}

fn top_of(row: usize, heights: &[Size<Pixels>]) -> Pixels {
    let above = heights.iter().take(row);
    above.fold(px(0.), |sum, row| sum + row.height)
}

impl Tab {
    /// The item under the mouse, or the one of the keyboard if it is in sight.
    fn item_to_hold(&self, pointer: Option<Point<Pixels>>, settings: &Settings) -> Option<Held> {
        let bounds = self.scroll.bounds();
        // Neither has the list.
        let elsewhere = matches!(self.view.mode, ViewMode::Gallery | ViewMode::Columns);
        let length = self.row_length.get();
        let heights = self.heights(
            length,
            sizes::title_height(settings),
            sizes::item_height(settings, self.view.mode),
        );
        let rows = Rows::new(&self.shown, length);
        let held = |item, at| Held {
            item,
            at,
            frames: 2,
        };
        let middle = bounds.center().y;
        if elsewhere || bounds.size.height <= px(0.) || rows.count == 0 {
            return self.selected.map(|item| held(item, middle));
        }
        let offset = self.scroll.offset().y;
        if let Some(pointer) = pointer {
            let wanted = pointer.y - bounds.origin.y - offset;
            let mut bottom = px(0.);
            let row = heights.iter().position(|row| {
                bottom += row.height;
                bottom > wanted
            });
            let row = row.unwrap_or(rows.count - 1);
            let items = match rows.row(row) {
                Row::Items(items) => items,
                Row::Title(_) if row + 1 < rows.count => match rows.row(row + 1) {
                    Row::Items(items) => items,
                    Row::Title(_) => return None,
                },
                Row::Title(_) => return None,
            };
            let share = (bounds.size.width - px(2. * sizes::EDGE)) / length as f32;
            let across = from_start(pointer.x - bounds.origin.x, bounds.size.width);
            let column = ((across - px(sizes::EDGE)) / share).max(0.) as usize;
            let item = (items.start + column).min(items.end.checked_sub(1)?);
            return Some(held(item, pointer.y));
        }
        let item = self.selected?;
        let row = rows.row_of(item);
        let at = top_of(row, &heights) + heights[row].height / 2. + offset + bounds.origin.y;
        Some(held(item, at.clamp(bounds.top(), bounds.bottom())))
    }

    /// Scrolls so that the held item is where it was. Only for drawing.
    pub fn follow_held(&self, heights: &[Size<Pixels>], window: &Window) {
        let Some(mut held) = self.held.take() else {
            return;
        };
        let bounds = self.scroll.bounds();
        if held.item >= self.shown.order.len() {
            return;
        }
        let row = Rows::new(&self.shown, self.row_length.get()).row_of(held.item);
        let (top, height) = (top_of(row, heights), heights[row].height);
        let room = bounds.size.height;
        // Whole in sight, if it fits.
        let at = (held.at - bounds.origin.y - height / 2.)
            .min(room - height)
            .max(px(0.));
        let last = (top_of(heights.len(), heights) - room).max(px(0.));
        let offset = (top - at).clamp(px(0.), last);
        self.scroll
            .set_offset(point(self.scroll.offset().x, -offset));
        held.frames -= 1;
        if held.frames > 0 {
            self.held.set(Some(held));
            window.request_animation_frame();
        }
    }
}

impl Browser {
    pub fn zoom(&mut self, larger: bool, pointer: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let tab = self.tab();
        if is_page(&tab.path) {
            return;
        }
        let Some(mode) = next(tab.view.mode, larger) else {
            return;
        };
        let held = tab.item_to_hold(pointer, &self.settings);
        self.change_view(cx, |view| view.mode = mode);
        self.tab().held.set(held);
    }

    /// Lies above the list and only listens to the wheel, before the list does.
    pub fn catch_wheel(&self, pane: usize, cx: &Context<Self>) -> AnyElement {
        let browser = cx.entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture
                        || !event.modifiers.control
                        || !hitbox.should_handle_scroll(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    browser.update(cx, |this, cx| {
                        let now = cx.background_executor().now();
                        if let Some(larger) = this.wheel.turn(event.delta, now) {
                            this.activate_pane(pane, window, cx);
                            this.zoom(larger, Some(event.position), cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_views_follow_each_other_as_in_explorer() {
        let mut mode = ViewMode::Content;
        for step in &LADDER[1..] {
            mode = next(mode, true).unwrap();
            assert_eq!(mode, *step);
        }
        assert_eq!(next(mode, true), None);
        assert_eq!(next(ViewMode::Content, false), None);
        assert_eq!(next(ViewMode::Gallery, true), None);
        assert_eq!(next(ViewMode::Gallery, false), Some(ViewMode::ExtraLarge));
        assert_eq!(next(ViewMode::Columns, true), Some(ViewMode::List));
        assert_eq!(next(ViewMode::Columns, false), Some(ViewMode::Tiles));
    }

    #[test]
    fn small_movements_of_the_wheel_add_up() {
        let mut wheel = Wheel::default();
        let start = Instant::now();
        let lines = |y| ScrollDelta::Lines(point(0., y));
        // Windows can be set to scroll any number of lines.
        assert_eq!(wheel.turn(lines(3.), start), Some(true));
        assert_eq!(wheel.turn(lines(-1.), start), Some(false));
        assert_eq!(wheel.turn(lines(90.), start), Some(true));
        assert_eq!(wheel.turn(lines(0.6), start), None);
        assert_eq!(wheel.turn(lines(0.6), start), Some(true));
        // The other direction, and a pause, begin again.
        assert_eq!(wheel.turn(lines(0.6), start), None);
        assert_eq!(wheel.turn(lines(-0.6), start), None);
        assert_eq!(
            wheel.turn(lines(-0.6), start + Duration::from_secs(1)),
            None
        );
        let pixels = |y| ScrollDelta::Pixels(point(px(0.), px(y)));
        let later = start + Duration::from_secs(9);
        assert_eq!(wheel.turn(pixels(-30.), later), None);
        assert_eq!(wheel.turn(pixels(-30.), later), Some(false));
    }
}
