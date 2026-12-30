// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Opens another window, empty or with a tab that is taken out of this one. It belongs to the same
//! process, so the tab itself moves, with its way back, its selection and its view, and all
//! windows know about each other's operations. See ADR 0027 and 0029.

use std::path::PathBuf;

use bcm_core::settings::{Settings, SettingsFile};
use gpui::{
    App, AppContext as _, Bounds, Context, DisplayId, DragMoveEvent, Entity, MouseUpEvent, Pixels,
    Point, Task, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, point,
    prelude::*, px, size, transparent_black,
};
use gpui_component::Root;

use crate::background;
use crate::browser::{Browser, Start};
use crate::drag::DraggedTab;
use crate::home::home;
use crate::instance::Calls;
use crate::tab::Tab;

/// The pointer is above the first tab of the new window.
const POINTER: Point<Pixels> = Point {
    x: px(120.),
    y: px(60.),
};
/// Without a pointer, the new window is a little beside the old one.
const BESIDE: Pixels = px(40.);

/// What a window needs to begin.
pub struct Opening {
    pub settings: Settings,
    pub file: SettingsFile,
    pub start: Start,
    pub problem: Option<String>,
    pub journals: PathBuf,
    /// Another window of this process has done what is needed once: looking for faults and
    /// updates, and cleaning up. This one shows the folders of `start`, or waits for a tab.
    pub beside: bool,
}

/// Opens a window at this place.
pub fn open_window(
    opening: Opening,
    place: (WindowBounds, Option<DisplayId>),
    cx: &mut App,
) -> Task<gpui::Result<WindowHandle<Root>>> {
    let options = WindowOptions {
        window_bounds: Some(place.0),
        display_id: place.1,
        window_min_size: Some(size(px(480.), px(320.))),
        titlebar: Some(TitlebarOptions {
            title: Some("BCM Files".into()),
            // The window draws its own title bar, so that it is one piece of glass.
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Browser::new(opening, window, cx));
        background::come_back(cx);
        // Root paints an opaque background, which would hide what shines through.
        cx.new(|cx| Root::new(view, window, cx).bg(transparent_black()))
    })
}

/// The windows of this process that show folders.
pub fn browsers(cx: &App) -> Vec<(WindowHandle<Root>, Entity<Browser>)> {
    let active = cx.active_window();
    let mut windows = cx.windows();
    // The one that is used now comes first.
    windows.sort_by_key(|window| Some(*window) != active);
    let known = windows.into_iter().filter_map(|window| {
        let window = window.downcast::<Root>()?;
        let view = window.read(cx).ok()?.view().clone();
        Some((window, view.downcast::<Browser>().ok()?))
    });
    known.collect()
}

/// Does what other starts of the program ask for, in the window that is used now, or in a new
/// one if the program goes on without a window.
pub fn follow_calls(calls: Calls, cx: &App) {
    /// Only if a call was missed. Rare, because it also wakes a program without a window.
    const LOOK: std::time::Duration = std::time::Duration::from_secs(10 * 60);
    cx.spawn(async move |cx| {
        loop {
            calls.signal.wait(LOOK, cx).await;
            cx.update(background::do_wishes);
            while let Some(start) = calls.next() {
                if start.ends {
                    cx.update(background::end_without_window);
                    continue;
                }
                // Somebody has started the program once more, and wants another window.
                if start == Start::default() && cx.update(another_window) {
                    continue;
                }
                if let Some(start) = cx.update(|cx| background::show(start, cx)) {
                    background::open_again(start, cx).await;
                }
            }
        }
    })
    .detach();
}

/// Opens Home in a new window beside the one that is used now. False if there is none.
fn another_window(cx: &mut App) -> bool {
    let mut windows = browsers(cx).into_iter();
    let used = windows.find(|(_, browser)| {
        let browser = browser.read(cx);
        browser.hidden.is_none() && !browser.quitting
    });
    let Some((window, browser)) = used else {
        return false;
    };
    let opened = window.update(cx, |_, window, cx| {
        browser.update(cx, |browser, cx| {
            browser.open_another(Vec::new(), window, cx)
        });
    });
    opened.is_ok()
}

/// Where the new window is: under the pointer, or beside the old one. As large as the old one.
fn place(old: Bounds<Pixels>, pointer: Option<Point<Pixels>>) -> Bounds<Pixels> {
    let origin = match pointer {
        Some(pointer) => old.origin + pointer - POINTER,
        None => old.origin + point(BESIDE, BESIDE),
    };
    Bounds {
        origin,
        size: old.size,
    }
}

impl Browser {
    /// Remembers whether a dragged tab is outside of the window.
    pub fn follow_tab(
        &mut self,
        event: &DragMoveEvent<DraggedTab>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let outside = !event.bounds.contains(&event.event.position);
        self.tab_outside = outside.then_some(event.drag(cx).0);
    }

    /// The mouse was released outside of the window.
    pub fn drop_tab_outside(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Without a drag, it has ended with Esc.
        if let Some(id) = self.tab_outside.take().filter(|_| cx.has_active_drag()) {
            self.take_apart(id, Some(event.position), window, cx);
        }
    }

    /// Moves a tab into a new window. It stays here until that window is open.
    pub fn take_apart(
        &mut self,
        id: u64,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs: usize = self.panes.iter().map(|pane| pane.tabs.len()).sum();
        if tabs < 2 {
            self.message = Some("This is the only tab of the window.".into());
            cx.notify();
            return;
        }
        self.open_beside(
            Start::default(),
            pointer,
            window,
            cx,
            move |this, opened, window, cx| {
                opened.and_then(|new| this.give_tab(id, new, window, cx))
            },
        );
    }

    /// Opens a new window with these folders in tabs, or with Home.
    pub fn open_another(
        &mut self,
        mut folders: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if folders.is_empty() {
            folders.push(home());
        }
        let start = Start {
            folders,
            ..Default::default()
        };
        self.open_beside(start, None, window, cx, |_, opened, _, cx| {
            opened?.update(cx, |_, window, _| window.activate_window())
        });
    }

    fn open_beside(
        &mut self,
        start: Start,
        pointer: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(
            &mut Self,
            gpui::Result<WindowHandle<Root>>,
            &mut Window,
            &mut Context<Self>,
        ) -> gpui::Result<()>
        + 'static,
    ) {
        // A maximized window becomes one of the usual size, which can be moved.
        let old = window.window_bounds().get_bounds();
        let old = Bounds {
            origin: window.bounds().origin,
            size: old.size,
        };
        let bounds = WindowBounds::Windowed(place(old, pointer));
        let display = window.display(cx).map(|display| display.id());
        let (settings, journals) = (self.settings.clone(), self.journals.clone());
        let path = self.settings_path.clone();
        let read = cx.background_executor().spawn(async move {
            let mut file = SettingsFile::new(path);
            // What is in it is known. If it cannot be read, it is not written either.
            let problem = file.load().err();
            (
                file,
                problem.map(|error| format!("Settings not loaded. {error}")),
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let (file, problem) = read.await;
            let opening = Opening {
                settings,
                file,
                start,
                problem,
                journals,
                beside: true,
            };
            let opened = cx.update(|_, cx| open_window(opening, (bounds, display), cx));
            let opened = match opened {
                Ok(opening) => opening.await,
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = then(this, opened, window, cx) {
                    this.message = Some(format!("The new window did not open. {error}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn give_tab(
        &mut self,
        id: u64,
        new: WindowHandle<Root>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Result<()> {
        let Some((pane, at)) = self.place_of_tab(id) else {
            // It was closed meanwhile.
            return new.update(cx, |_, window, _| window.remove_window());
        };
        // Handed over inside, so that it is still here if the window is gone already.
        let mut tab = Some(self.take_tab(pane, at));
        let result = new.update(cx, |root, window, cx| {
            let browser = root.view().clone().downcast::<Browser>();
            if let (Ok(browser), Some(tab)) = (browser, tab.take()) {
                browser.update(cx, |new, cx| new.adopt(tab, window, cx));
            }
            window.activate_window();
        });
        if let Some(tab) = tab {
            self.put_back(tab, pane, at);
        }
        self.show_tab(window, cx);
        result
    }

    /// The first tab of a window that was opened for it.
    fn adopt(&mut self, mut tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        // The numbers of the other window mean nothing here.
        tab.id = self.new_id();
        let id = tab.id;
        let pane = &mut self.panes[0];
        pane.tabs = vec![tab];
        pane.active = 0;
        self.active_pane = 0;
        // Everything is kept, but what was going on belonged to the other window.
        self.load(id, cx);
        self.show_tab(window, cx);
    }
}
