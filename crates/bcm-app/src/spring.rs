// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Dragged files that are held over a folder, a tab or a place for a moment open it, so that
//! they can be dropped deeper inside. This works for files from this window and from other
//! programs.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, DragMoveEvent, HitboxBehavior, MouseMoveEvent,
    Pixels, Point, Window, canvas, fill, point, prelude::*, px, size,
};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::home::is_page;

const HOLD: Duration = Duration::from_millis(800);
/// The line shows how much of the time has passed.
const LINE: Pixels = px(3.);
/// A hand is never quite still. After opening something, only a real movement counts, or a
/// folder that happens to be under the mouse would open next.
const STILL: Pixels = px(6.);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Opens in this pane, or in the active one.
    Folder(Option<usize>, PathBuf),
    Tab(u64),
}

#[derive(Debug)]
struct Held {
    target: Target,
    since: Instant,
    bounds: Bounds<Pixels>,
}

#[derive(Debug, Default)]
pub struct Spring {
    held: Option<Held>,
    /// Where files are dragged. Tabs and titles of columns can be dragged too, but open nothing.
    files_at: Option<Point<Pixels>>,
    opened_at: Option<Point<Pixels>>,
}

impl Spring {
    pub fn release(&mut self) {
        *self = Self::default();
    }
}

fn is_near(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    (a.x - b.x).abs().max((a.y - b.y).abs()) < STILL
}

impl Browser {
    /// Files are dragged over the window. This hears of it before the targets do.
    pub fn follow_files<T: 'static>(
        &mut self,
        event: &DragMoveEvent<T>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = event.event.position;
        let spring = &mut self.spring;
        spring.files_at = Some(place);
        if spring.opened_at.is_some_and(|at| !is_near(at, place)) {
            spring.opened_at = None;
        }
        if spring
            .held
            .take_if(|held| !held.bounds.contains(&place))
            .is_some()
        {
            cx.notify();
        }
    }

    /// Whether holding files over it would show something new.
    fn can_spring(&self, target: &Target) -> bool {
        match target {
            Target::Tab(id) => {
                let at = self.tab_place(*id);
                at.is_some_and(|(pane, tab)| self.panes[pane].active != tab)
            }
            Target::Folder(pane, path) => {
                let pane = &self.panes[pane.unwrap_or(self.active_pane).min(self.panes.len() - 1)];
                // A folder cannot be dropped into itself.
                pane.tabs[pane.active].path != *path
                    && !is_page(path)
                    && !self.dragged.contains(path)
            }
        }
    }

    fn tab_place(&self, id: u64) -> Option<(usize, usize)> {
        let mut panes = self.panes.iter().enumerate();
        panes.find_map(|(pane, shown)| {
            let at = shown.tabs.iter().position(|tab| tab.id == id)?;
            Some((pane, at))
        })
    }

    fn hold(
        &mut self,
        target: &Target,
        place: Point<Pixels>,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let spring = &mut self.spring;
        if spring.files_at != Some(place) || spring.opened_at.is_some() {
            return;
        }
        if let Some(held) = &mut spring.held
            && held.target == *target
        {
            held.bounds = bounds;
            return;
        }
        spring.held = None;
        cx.notify();
        if !self.can_spring(target) {
            return;
        }
        let since = cx.background_executor().now();
        self.spring.held = Some(Held {
            target: target.clone(),
            since,
            bounds,
        });
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(HOLD).await;
            let _ = this.update_in(cx, |this, window, cx| this.open_held(since, window, cx));
        })
        .detach();
    }

    fn open_held(&mut self, since: Instant, window: &mut Window, cx: &mut Context<Self>) {
        // Something else is held by now, or nothing any more.
        let Some(held) = self.spring.held.take_if(|held| held.since == since) else {
            return;
        };
        cx.notify();
        // The files were dropped, or have left the window.
        if !cx.has_active_drag() {
            return;
        }
        self.spring.opened_at = self.spring.files_at;
        match held.target {
            Target::Tab(id) => {
                if let Some((pane, tab)) = self.tab_place(id) {
                    self.select_tab(pane, tab, window, cx);
                }
            }
            Target::Folder(pane, path) => {
                if let Some(pane) = pane.filter(|pane| *pane < self.panes.len()) {
                    self.activate_pane(pane, window, cx);
                }
                self.navigate(path, window, cx);
            }
        }
    }

    /// Lies above something that opens when files are held over it. What it lies in must be
    /// `relative`.
    pub fn spring_over(&self, target: Target, cx: &Context<Self>) -> AnyElement {
        let browser = cx.entity();
        let held = self.spring.held.as_ref();
        let since = held
            .filter(|held| held.target == target)
            .map(|held| held.since);
        let color = cx.theme().primary;
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                if let Some(since) = since {
                    let part = if cx.reduce_motion() {
                        1.
                    } else {
                        window.request_animation_frame();
                        let passed = cx.background_executor().now() - since;
                        (passed.as_secs_f32() / HOLD.as_secs_f32()).min(1.)
                    };
                    let line = Bounds::new(
                        point(bounds.left(), bounds.bottom() - LINE),
                        size(bounds.size.width * part, LINE),
                    );
                    window.paint_quad(fill(line, color));
                }
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && cx.has_active_drag()
                        && hitbox.is_hovered_at(event.position, window)
                    {
                        browser.update(cx, |this, cx| {
                            this.hold(&target, event.position, bounds, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }

    #[cfg(test)]
    pub fn held(&self) -> Option<&Target> {
        self.spring.held.as_ref().map(|held| &held.target)
    }
}
