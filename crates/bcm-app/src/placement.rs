// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Remembers where the window was and how large, also on a second screen. If that screen is gone,
//! the window opens in the middle of the main one, because nobody could reach it otherwise.

use std::time::Duration;

use bcm_core::settings::WindowPlace;
use gpui::{App, Bounds, Context, DisplayId, Pixels, Window, WindowBounds, point, px, size};

use crate::browser::Browser;

/// The settings are written once the window stays where it is.
const CALM: Duration = Duration::from_millis(700);
const USUAL: gpui::Size<Pixels> = gpui::Size {
    width: px(1200.),
    height: px(760.),
};

/// A screen, with its name for Windows.
struct Screen {
    id: DisplayId,
    name: String,
    bounds: Bounds<Pixels>,
}

/// Every screen has its own scale, so the same numbers can be on two of them. The name decides.
fn find<'a>(place: &WindowPlace, screens: &'a [Screen]) -> Option<(&'a Screen, Bounds<Pixels>)> {
    let wanted = Bounds {
        origin: point(px(place.x as f32), px(place.y as f32)),
        size: size(px(place.width as f32), px(place.height as f32)),
    };
    let fits = |screen: &&Screen| screen.bounds.contains(&wanted.center());
    let same = screens.iter().find(|screen| screen.name == place.screen);
    let screen = same.filter(fits).or_else(|| screens.iter().find(fits))?;
    Some((
        screen,
        Bounds {
            origin: wanted.origin,
            size: wanted.size.min(&screen.bounds.size),
        },
    ))
}

/// Where the window opens, and on which screen.
pub fn restore(place: Option<&WindowPlace>, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let screens: Vec<Screen> = cx
        .displays()
        .iter()
        .map(|display| Screen {
            id: display.id(),
            name: name_of(&**display),
            bounds: display.bounds(),
        })
        .collect();
    let found = place.and_then(|place| Some((place.maximized, find(place, &screens)?)));
    match found {
        Some((true, (screen, bounds))) => (WindowBounds::Maximized(bounds), Some(screen.id)),
        Some((false, (screen, bounds))) => (WindowBounds::Windowed(bounds), Some(screen.id)),
        None => {
            let middle = Bounds::centered(None, USUAL, cx);
            let maximized = place.is_some_and(|place| place.maximized);
            match maximized {
                true => (WindowBounds::Maximized(middle), None),
                false => (WindowBounds::Windowed(middle), None),
            }
        }
    }
}

fn name_of(display: &dyn gpui::PlatformDisplay) -> String {
    display
        .uuid()
        .map(|name| name.to_string())
        .unwrap_or_default()
}

impl Browser {
    /// Called for every step of a movement, and writes only after the last one.
    pub fn follow_window_place(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Fullscreen(_) => return,
        };
        let screen = window.display(cx).map(|display| name_of(&*display));
        let round = |length: Pixels| f32::from(length).round() as i32;
        let place = WindowPlace {
            x: round(bounds.origin.x),
            y: round(bounds.origin.y),
            width: round(bounds.size.width).max(0) as u32,
            height: round(bounds.size.height).max(0) as u32,
            maximized,
            screen: screen.unwrap_or_default(),
        };
        if self.settings.session.window.as_ref() == Some(&place) {
            return;
        }
        self.settings.session.window = Some(place.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CALM).await;
            let _ = this.update(cx, |this, cx| {
                if this.settings.session.window.as_ref() == Some(&place) {
                    this.save(cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(id: u64, name: &str, x: f32, width: f32) -> Screen {
        Screen {
            id: DisplayId::from(id),
            name: name.to_owned(),
            bounds: Bounds {
                origin: point(px(x), px(0.)),
                size: size(px(width), px(1000.)),
            },
        }
    }

    #[test]
    fn a_window_is_never_opened_where_no_screen_is() {
        let place = |x, name: &str| WindowPlace {
            x,
            y: 100,
            width: 800,
            height: 600,
            maximized: false,
            screen: name.to_owned(),
        };
        let both = [screen(1, "a", 0., 1900.), screen(2, "b", 1500., 1900.)];
        let id = |place: WindowPlace, screens: &[Screen]| {
            find(&place, screens).map(|(screen, _)| u64::from(screen.id))
        };
        // The numbers would fit on both, because the scales differ.
        assert_eq!(id(place(1300, "a"), &both), Some(1));
        assert_eq!(id(place(1300, "b"), &both), Some(2));
        // The second screen was taken away.
        assert_eq!(id(place(2200, "b"), &both[..1]), None);
        // Or another one stands in its place.
        assert_eq!(id(place(2200, "c"), &both), Some(2));
        // A window that is larger than the screen of today.
        let large = WindowPlace {
            width: 2400,
            ..place(-300, "a")
        };
        let (_, bounds) = find(&large, &both).unwrap();
        assert_eq!(bounds.size.width, px(1900.));
    }
}
