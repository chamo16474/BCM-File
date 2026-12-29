// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Draws what opens above the window: dialogs, the large preview and the command palette.

use std::ops::Range;

use bcm_core::command::Command;
use gpui::{
    AnyElement, Context, Div, Hsla, MouseButton, Role, Stateful, Window, div, prelude::*, px,
    relative, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::input::Input;

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::format;
use crate::language::tr;
use crate::motion::Appearing as _;
use crate::symbols::symbol;

use super::{button, command_icon, icon};

impl Browser {
    pub(super) fn render_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let done = self.motion.overlay(window, cx);
        let content = match self.overlay {
            Overlay::None => return None,
            Overlay::Menu => return self.render_menu(window, cx),
            Overlay::Preview => return Some(self.render_quick_preview(done, cx)),
            Overlay::Palette => self.render_palette(cx),
            Overlay::Search => self.render_search(cx),
            Overlay::Settings => self.render_settings(window, cx),
            Overlay::Name => self.render_name(cx),
            Overlay::Form => self.render_form(cx)?,
            Overlay::Page => self.render_page(cx)?,
            Overlay::Delete
            | Overlay::Question(_)
            | Overlay::Conflicts
            | Overlay::Quit
            | Overlay::Confirm => self.render_dialog(cx)?,
            Overlay::About => div()
                .p_6()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(symbol("folder", 64.))
                .children(crate::about().lines().map(str::to_owned))
                .child(
                    button("close-about", "Close", cx)
                        .track_focus(&self.about_focus)
                        .mt_3()
                        .px_4()
                        .py_1()
                        .border_1()
                        .border_color(cx.theme().border)
                        .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)))
                        .child(tr("Close")),
                )
                .into_any_element(),
        };
        let wide_form =
            self.overlay == Overlay::Form && self.form.as_ref().is_some_and(|form| form.is_wide());
        let large = wide_form || matches!(self.overlay, Overlay::Search | Overlay::Conflicts);
        let settings = self.overlay == Overlay::Settings;
        let page = self.overlay == Overlay::Page;
        let top = if page || self.overlay == Overlay::Settings {
            40.
        } else {
            80.
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .row()
                .justify_center()
                .items_start()
                .pt(px(top))
                .occlude()
                .bg(Hsla {
                    // The settings show their effect on the window at once.
                    a: if settings { 0.1 } else { 0.25 } * done,
                    ..gpui::black()
                })
                .child(
                    div()
                        .id("dialog")
                        .role(Role::Dialog)
                        .aria_label(match self.overlay {
                            Overlay::About => "About BCM Files".to_owned(),
                            Overlay::Name => "Name".to_owned(),
                            Overlay::Form => self
                                .form
                                .as_ref()
                                .map_or(String::new(), |form| form.title.clone()),
                            Overlay::Page => self.page_title(),
                            Overlay::Search => "Search".to_owned(),
                            Overlay::Settings => "Settings".to_owned(),
                            _ => self
                                .dialog()
                                .map_or("Command palette".to_owned(), |dialog| dialog.title),
                        })
                        .key_context("Palette")
                        .w(px(if large { 820. } else { 560. }))
                        .max_w(relative(0.94))
                        // A page uses the whole window, because it shows much.
                        .when(page, |dialog| dialog.w(relative(0.94)).h(relative(0.92)))
                        .when(settings, |dialog| dialog.w(px(900.)).h(px(660.)))
                        .max_h(match self.overlay {
                            Overlay::Page => relative(0.92),
                            Overlay::Settings => relative(0.92),
                            Overlay::Form => relative(0.8),
                            _ => px(if large { 560. } else { 440. }).into(),
                        })
                        .flex()
                        .flex_col()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .shadow_lg()
                        .appearing(done, true)
                        .on_mouse_down_out(
                            cx.listener(|this, _, window, cx| this.dismiss(window, cx)),
                        )
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn render_quick_preview(&self, done: f32, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("quick-preview")
            .absolute()
            .inset_0()
            .p(relative(0.05))
            .occlude()
            .bg(Hsla {
                a: 0.35 * done,
                ..gpui::black()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.dismiss(window, cx)),
            )
            .child(
                div()
                    .size_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .shadow_lg()
                    .overflow_hidden()
                    .appearing(done, true)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.render_preview(true, cx)),
            )
            .into_any_element()
    }

    fn render_palette(&self, cx: &mut Context<Self>) -> AnyElement {
        const ROW: f32 = 34.;
        const EDGE: f32 = 8.;
        let commands = self.palette_matches(cx);
        let count = commands.len();
        // Only the visible ones are drawn, because every frame draws them anew.
        let rows = uniform_list(
            "commands",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let rows = range.filter_map(|index| {
                    let command = *commands.get(index)?;
                    Some(this.render_command(index, count, command, cx).h(px(ROW)))
                });
                rows.collect::<Vec<_>>()
            }),
        );
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .flex_none()
                    .p_2()
                    .child(Input::new(&self.palette_input)),
            )
            .child(match count {
                0 => div()
                    .px_4()
                    .pt_2()
                    .pb_4()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("No matching command"))
                    .into_any_element(),
                _ => div()
                    .id("command-list")
                    .role(Role::ListBox)
                    .min_h_0()
                    .h(px(ROW * count as f32 + EDGE))
                    .px_2()
                    .pb(px(EDGE))
                    .child(rows.track_scroll(&self.palette_scroll).size_full())
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn render_command(
        &self,
        index: usize,
        count: usize,
        command: Command,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (hover, active, muted) = (
            cx.theme().list_hover,
            cx.theme().list_active,
            cx.theme().muted_foreground,
        );
        div()
            .id(("command", index))
            .role(Role::ListBoxOption)
            .aria_label(tr(command.title()))
            .aria_selected(index == self.palette_selected)
            .aria_position_in_set(index + 1)
            .aria_size_of_set(count)
            .when(index == self.palette_selected, |row| {
                row.aria_active_descendant()
            })
            .row()
            .w_full()
            .items_center()
            .gap_2()
            .px_2()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .when(index == self.palette_selected, |row| row.bg(active))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.dismiss(window, cx);
                this.run(command, window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(20.))
                    .children(command_icon(command).map(icon)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(tr(command.title())),
            )
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(match index == self.palette_selected {
                        true => cx.theme().foreground,
                        false => muted,
                    })
                    .child({
                        let keys = self.settings.keys(command);
                        let keys = keys.iter().map(|keys| format::keys(keys));
                        keys.collect::<Vec<_>>().join(", ")
                    }),
            )
    }
}
