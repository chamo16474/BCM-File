// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Short, calm movements that show where something comes from. Nothing ever waits for one, and
//! while nothing moves, no frame is drawn. The one switch for all of them, also for those of the
//! interface library, is `App::set_reduce_motion`. `Browser::apply_theme` sets it.

use std::cell::Cell;
use std::mem::discriminant;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, Pixels, Point, Position, Style, Styled, Window, fill, point,
    prelude::*, px, relative,
};

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::tab::{LoadState, Tab};

/// Buttons, tabs and arrows.
pub const QUICK: Duration = Duration::from_millis(100);
/// Folders, dialogs, menus and pictures.
pub const CALM: Duration = Duration::from_millis(140);
/// The first frame already shows this much of a movement, instead of nothing.
const FRAME: Duration = Duration::from_millis(16);
/// How far a folder comes from.
const FOLDER: f32 = 8.;
const DIALOG: f32 = 6.;

/// Fast at first, then slower, and never beyond the end.
fn ease(part: f32) -> f32 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

fn part(since: Instant, lasts: Duration, now: Instant) -> f32 {
    let passed = now.saturating_duration_since(since) + FRAME;
    ease(passed.as_secs_f32() / lasts.as_secs_f32())
}

/// How much of a movement is done, up to 1. Until then, it asks for another frame.
pub fn progress(since: Option<Instant>, lasts: Duration, window: &Window, cx: &App) -> f32 {
    let Some(since) = since.filter(|_| !cx.reduce_motion()) else {
        return 1.;
    };
    let done = part(since, lasts, cx.background_executor().now());
    if done < 1. {
        window.request_animation_frame();
    }
    done
}

/// How a tab came to what it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Onward,
    Back,
    Up,
    /// Another tab is shown.
    Beside,
}

/// Begins when there is something to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entrance {
    way: Way,
    since: Option<Instant>,
}

impl Entrance {
    pub fn new(way: Way) -> Self {
        Self { way, since: None }
    }
}

/// The room of a closed tab, which the tabs behind it take over.
struct Gap {
    pane: usize,
    index: usize,
    width: Pixels,
    since: Instant,
}

/// What moves in the window, apart from the content of the tabs.
#[derive(Default)]
pub struct Motion {
    /// What is open above the window, and since when it comes in.
    overlay: Option<(Overlay, Option<Instant>)>,
    /// The branch of the sidebar that was opened or closed last.
    turned: Option<(PathBuf, Instant)>,
    opened: Option<(u64, Instant)>,
    switched: Option<(u64, Instant)>,
    gap: Option<Gap>,
}

impl Motion {
    pub fn turn(&mut self, branch: &Path, cx: &App) {
        self.turned = Some((branch.to_owned(), cx.background_executor().now()));
    }

    pub fn open_tab(&mut self, id: u64, cx: &App) {
        self.opened = Some((id, cx.background_executor().now()));
    }

    pub fn switch_tab(&mut self, id: u64, cx: &App) {
        self.switched = Some((id, cx.background_executor().now()));
    }

    pub fn close_tab(&mut self, pane: usize, index: usize, width: Pixels, cx: &App) {
        let since = cx.background_executor().now();
        self.gap = Some(Gap {
            pane,
            index,
            width,
            since,
        });
    }

    /// Panes have other numbers now.
    pub fn close_pane(&mut self) {
        self.gap = None;
    }

    /// Called for every frame, before anything is drawn.
    pub fn follow_overlay(&mut self, shown: Overlay, cx: &App) {
        let before = self.overlay.map(|(overlay, _)| overlay);
        let same = before.is_some_and(|before| discriminant(&before) == discriminant(&shown));
        if shown == Overlay::None {
            self.overlay = None;
        } else if !same {
            self.overlay = Some((shown, Some(cx.background_executor().now())));
        }
    }

    pub fn overlay(&self, window: &Window, cx: &App) -> f32 {
        progress(self.overlay.and_then(|(_, since)| since), CALM, window, cx)
    }

    pub fn arrow(&self, branch: &Path, window: &Window, cx: &App) -> f32 {
        let turned = self.turned.as_ref().filter(|(path, _)| path == branch);
        progress(turned.map(|(_, since)| *since), QUICK, window, cx)
    }

    pub fn opened(&self, id: u64, window: &Window, cx: &App) -> f32 {
        let opened = self.opened.filter(|(tab, _)| *tab == id);
        progress(opened.map(|(_, since)| since), CALM, window, cx)
    }

    pub fn switched(&self, id: u64, window: &Window, cx: &App) -> f32 {
        let switched = self.switched.filter(|(tab, _)| *tab == id);
        progress(switched.map(|(_, since)| since), QUICK, window, cx)
    }

    /// What is left of the room of a closed tab, and before which tab.
    pub fn gap(&self, pane: usize, window: &Window, cx: &App) -> Option<(usize, Pixels)> {
        let gap = self.gap.as_ref().filter(|gap| gap.pane == pane)?;
        let done = progress(Some(gap.since), CALM, window, cx);
        (done < 1.).then(|| (gap.index, gap.width * (1. - done)))
    }

    /// Everything is where it belongs.
    fn settle(&mut self) {
        // What is open stays known, so that it does not come in again.
        let overlay = self.overlay.map(|(overlay, _)| (overlay, None));
        *self = Self {
            overlay,
            ..Self::default()
        };
    }
}

impl Browser {
    /// Ends every movement. A key means that the user is already further.
    pub fn settle(&mut self) {
        self.motion.settle();
        for pane in &self.panes {
            pane.tabs[pane.active].entrance.set(None);
        }
    }

    /// Lets the content of a tab come in, the first time that there is some.
    pub fn enter(&self, tab: &Tab, content: AnyElement, window: &Window, cx: &App) -> AnyElement {
        let Some(entrance) = tab.entrance.get() else {
            return content;
        };
        if tab.state == LoadState::Loading && tab.entries.is_empty() {
            return content;
        }
        let since = entrance
            .since
            .unwrap_or_else(|| cx.background_executor().now());
        let lasts = match entrance.way {
            Way::Beside => QUICK,
            _ => CALM,
        };
        let done = progress(Some(since), lasts, window, cx);
        if done == 1. {
            tab.entrance.set(None);
            return content;
        }
        tab.entrance.set(Some(Entrance {
            since: Some(since),
            ..entrance
        }));
        let left = px(FOLDER * (1. - done));
        let moving = gpui::div()
            .flex()
            .flex_1()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .relative()
            // Readable from the first frame.
            .opacity(0.4 + 0.6 * done)
            .map(|moving| match entrance.way {
                Way::Onward => moving.at_start(left),
                Way::Back => moving.at_start(-left),
                Way::Up => moving.top(-left / 2.),
                Way::Beside => moving,
            });
        gpui::div()
            .flex()
            .flex_1()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(moving.child(content))
            .into_any_element()
    }
}

pub trait Appearing: Styled + Sized {
    /// Something above the window. It comes from a little below or above its place.
    fn appearing(self, done: f32, from_below: bool) -> Self {
        if done == 1. {
            return self;
        }
        let left = DIALOG * (1. - done);
        let left = if from_below { left } else { -left };
        self.opacity(done).mt(px(left))
    }
}

impl<T: Styled> Appearing for T {}

/// How much the mouse is felt by a button, from 0 to 1.
#[derive(Clone, Default)]
pub struct Felt(Rc<Cell<f32>>);

#[derive(Clone, Copy)]
struct Hover {
    inside: bool,
    /// Where it was when the mouse came or went.
    from: f32,
    since: Option<Instant>,
}

impl Hover {
    fn now(&self, cx: &App) -> f32 {
        let to = if self.inside { 1. } else { 0. };
        let Some(since) = self.since.filter(|_| !cx.reduce_motion()) else {
            return to;
        };
        let done = part(since, QUICK, cx.background_executor().now());
        self.from + (to - self.from) * done
    }

    fn moves(&self, cx: &App) -> bool {
        self.now(cx) != if self.inside { 1. } else { 0. }
    }
}

/// The background of a button, which comes and goes softly with the mouse. The button itself
/// has to have a hover style, because that asks for the frame.
pub struct Glow {
    color: Hsla,
    round: Pixels,
    felt: Felt,
}

impl Glow {
    pub fn new(color: Hsla, round: Pixels, felt: Felt) -> Self {
        Self { color, round, felt }
    }
}

impl Element for Glow {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some("glow".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style {
            position: Position::Absolute,
            ..Style::default()
        };
        style.inset = gpui::Edges::all(px(0.).into());
        style.size = gpui::size(relative(1.).into(), relative(1.).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        if let Some(id) = id {
            let felt = window.with_element_state(id, |hover: Option<Hover>, _| {
                let hover = hover.unwrap_or(Hover {
                    inside: false,
                    from: 0.,
                    since: None,
                });
                (hover.now(cx), hover)
            });
            self.felt.0.set(felt);
        }
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else {
            return;
        };
        let inside = hitbox.is_hovered(window);
        let (glow, moves) = window.with_element_state(id, |hover: Option<Hover>, _| {
            let mut hover = hover.unwrap_or(Hover {
                inside,
                from: 0.,
                since: None,
            });
            if hover.inside != inside {
                hover = Hover {
                    inside,
                    from: hover.now(cx),
                    since: Some(cx.background_executor().now()),
                };
            }
            ((hover.now(cx), hover.moves(cx)), hover)
        });
        if moves {
            window.request_animation_frame();
        }
        if glow > 0. {
            // Also below the border of the button, which is there for the keyboard.
            let quad = fill(bounds.dilate(px(1.)), self.color.opacity(glow));
            window.paint_quad(quad.corner_radii(self.round));
        }
    }
}

/// An arrow that goes a little into its direction while the mouse is on the button.
pub struct Nudge {
    arrow: AnyElement,
    way: Point<f32>,
    felt: Felt,
}

impl Nudge {
    pub fn new(arrow: impl IntoElement, way: Point<f32>, felt: Felt) -> Self {
        Self {
            arrow: arrow.into_any_element(),
            way,
            felt,
        }
    }
}

impl Element for Nudge {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.arrow.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let felt = self.felt.0.get();
        let way = point(px(self.way.x * felt), px(self.way.y * felt));
        window.with_element_offset(way, |window| self.arrow.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.arrow.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_movement_starts_at_once_and_ends_in_time() {
        let start = Instant::now();
        let at = |millis| part(start, CALM, start + Duration::from_millis(millis));
        assert!(at(0) > 0.2, "the first frame shows something");
        let steps: Vec<f32> = (0..15).map(|step| at(step * 10)).collect();
        assert!(steps.is_sorted(), "{steps:?}");
        assert_eq!(at(140), 1.);
        assert_eq!(at(10_000), 1.);
        for lasts in [QUICK, CALM] {
            assert!((100..=150).contains(&lasts.as_millis()));
        }
    }
}
