// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Mirrors the window for people who read from right to left. Rows and one-sided distances are
//! written with "start" and "end", and only this file knows which side that is.

use std::cell::Cell;

use gpui::{App, JustifyContent, Length, Pixels, Styled, px};
use gpui_base::LayoutDirection;

thread_local! {
    /// Only the thread of the window draws.
    static RIGHT_TO_LEFT: Cell<bool> = const { Cell::new(false) };
}

/// Also for the parts of the interface library, such as text fields.
pub fn set(right_to_left: bool, cx: &mut App) {
    RIGHT_TO_LEFT.set(right_to_left);
    let direction = match right_to_left {
        true => LayoutDirection::Rtl,
        false => LayoutDirection::Ltr,
    };
    direction.set_global(cx);
}

pub fn is_right_to_left() -> bool {
    RIGHT_TO_LEFT.get()
}

/// The key that goes forward in reading direction is "right" for the rest of the program.
pub fn key(key: &str) -> &str {
    match key {
        "left" if is_right_to_left() => "right",
        "right" if is_right_to_left() => "left",
        key => key,
    }
}

/// An arrow that points to where the reading goes on.
pub fn onward() -> &'static str {
    match is_right_to_left() {
        true => "\u{e76b}",
        false => "\u{e76c}",
    }
}

/// How far a point is from the side where the reading begins.
pub fn from_start(x: Pixels, width: Pixels) -> Pixels {
    if is_right_to_left() { width - x } else { x }
}

pub trait Directed: Styled + Sized {
    /// Children side by side, in reading direction.
    fn row(self) -> Self {
        let row = self.flex();
        match is_right_to_left() {
            true => row.flex_row_reverse(),
            false => row,
        }
    }

    /// The children stand where the reading begins.
    fn anchored_at_start(mut self) -> Self {
        self.style().justify_content = Some(JustifyContent::FlexStart);
        self
    }

    fn pad_start(self, length: Pixels) -> Self {
        match is_right_to_left() {
            true => self.pr(length),
            false => self.pl(length),
        }
    }

    fn pad_end(self, length: Pixels) -> Self {
        match is_right_to_left() {
            true => self.pl(length),
            false => self.pr(length),
        }
    }

    /// The distance from the side where the reading begins, for something with a fixed place.
    fn at_start(self, length: impl Into<Length>) -> Self {
        match is_right_to_left() {
            true => self.right(length.into()),
            false => self.left(length.into()),
        }
    }

    fn at_end(self, length: impl Into<Length>) -> Self {
        match is_right_to_left() {
            true => self.left(length.into()),
            false => self.right(length.into()),
        }
    }

    /// Text at the side where the reading ends, such as numbers in a column.
    fn text_end(self) -> Self {
        match is_right_to_left() {
            true => self.text_left(),
            false => self.text_right(),
        }
    }

    fn line_at_start(self) -> Self {
        match is_right_to_left() {
            true => self.border_r(px(1.)),
            false => self.border_l(px(1.)),
        }
    }

    fn line_at_end(self) -> Self {
        match is_right_to_left() {
            true => self.border_l(px(1.)),
            false => self.border_r(px(1.)),
        }
    }
}

impl<T: Styled> Directed for T {}
