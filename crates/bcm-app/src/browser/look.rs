// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Colors and transparency of the window, as chosen here and in Windows.

use std::time::Duration;

use bcm_core::settings::{Backdrop, ThemeChoice};
use bcm_fs::places;
use gpui::{App, Context, Hsla, Window, rgba};
use gpui_component::{ActiveTheme as _, Theme, ThemeMode};

use crate::appearance::{self, Conditions, Palette};

use super::Browser;

/// How often to look for changed Windows settings and drives.
const POLL_WINDOWS: Duration = Duration::from_secs(2);

impl Browser {
    pub fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings.theme {
            ThemeChoice::System => Theme::sync_system_appearance(Some(window), cx),
            ThemeChoice::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            ThemeChoice::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        let dark = Theme::global(cx).mode.is_dark();
        let wanted = match self.conditions.allow_glass() && self.settings.translucency > 0 {
            true => self.settings.backdrop,
            false => Backdrop::Solid,
        };
        let clear = (wanted != Backdrop::Solid).then_some(self.settings.translucency);
        let shade = self.settings.dark_shade;
        self.palette = Palette::new(dark, shade, clear, self.settings.clear_list);
        if !self.conditions.high_contrast {
            self.palette.apply(dark, shade, cx);
        }
        // All texts and gaps outside the list of files grow with it.
        let text = gpui::px(self.settings.interface_text as f32);
        Theme::update(cx, |theme| theme.font_size = text);
        if let Err(error) = appearance::set_dark_frame(window, dark) {
            tracing::warn!("title bar theme: {error}");
        }
        if let Some(accent) = self
            .conditions
            .accent
            .filter(|_| !self.conditions.high_contrast)
        {
            let accent = accent.color(dark);
            Theme::update(cx, |theme| {
                theme.primary = accent;
                theme.ring = accent;
                theme.slider_bar = accent;
                theme.slider_thumb = accent;
                // Over a picture, the selection needs more color to be seen.
                theme.list_active = accent.opacity(if clear.is_some() { 0.4 } else { 0.25 });
            });
        }
        let base = Palette::new(dark, shade, None, false).window;
        if self.backdrop != Some((wanted, base)) {
            self.backdrop = Some((wanted, base));
            appearance::set_backdrop(window, wanted, base);
        }
        self.follow_wallpaper(cx);
        cx.set_reduce_motion(!self.conditions.allow_motion());
        cx.notify();
    }

    /// What the window is made of now, which is not always what the settings say.
    pub fn shown_backdrop(&self) -> Option<Backdrop> {
        self.backdrop.map(|(backdrop, _)| backdrop)
    }

    /// The color behind everything.
    pub fn window_color(&self, cx: &App) -> Hsla {
        match self.conditions.high_contrast {
            true => cx.theme().secondary,
            false => rgba(self.palette.window).into(),
        }
    }

    /// The color of the file list, the path and the open tab.
    pub fn sheet(&self, cx: &App) -> Hsla {
        match self.conditions.high_contrast {
            true => cx.theme().background,
            false => rgba(self.palette.sheet).into(),
        }
    }

    /// The color of a tile, or of a row in the settings.
    pub fn card(&self, cx: &App) -> Hsla {
        match self.conditions.high_contrast {
            true => cx.theme().background,
            false => rgba(self.palette.card).into(),
        }
    }

    /// Notices new drives, and changes to the accent color, transparency, contrast, animation
    /// effects and battery saver.
    pub(super) fn follow_windows(&self, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_WINDOWS).await;
                let read = cx
                    .background_executor()
                    .spawn(async { (Conditions::read(), places::drives()) });
                let (conditions, drives) = read.await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.conditions != conditions {
                        this.conditions = conditions;
                        this.apply_theme(window, cx);
                    }
                    this.follow_wallpaper(cx);
                    if this.drives != drives {
                        this.drives = drives;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn set_theme(&mut self, theme: ThemeChoice, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.theme = theme;
        self.apply_theme(window, cx);
        self.save(cx);
    }
}
