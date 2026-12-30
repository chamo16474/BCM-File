// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Quick setup: the few choices that matter on the first day, at the top of the Home page. All
//! of them are in the settings, too, so closing it loses nothing.

use apilage_core::command::Command;
use apilage_core::settings::{Language, ThemeChoice};
use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, Role, Window, div, prelude::*, px, relative, rgb,
};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::direction::Directed as _;
use crate::home::home;
use crate::language::tr;
use crate::ui::{button, icon};

/// Below this width the two halves stand below each other.
const WIDE: f32 = 760.;

/// The colors of a small window: behind it, its frame, its list, and its lines.
struct Small(u32, u32, u32, u32);

const LIGHT: Small = Small(0xc9_d9f0, 0xee_f2f8, 0xff_ffff, 0xb4_bfce);
const DARK: Small = Small(0x24_3352, 0x26_2a33, 0x1b_1d23, 0x59_6272);

/// A window as small as a stamp. It shows a theme better than its name does.
fn small_window(colors: &Small, accent: Hsla) -> Div {
    let Small(behind, frame, list, line) = *colors;
    let row = |width: f32, color: Hsla| {
        div()
            .flex_none()
            .h(px(3.))
            .w(relative(width))
            .rounded(px(1.5))
            .bg(color)
    };
    let line: Hsla = rgb(line).into();
    div()
        .flex_1()
        .h_full()
        .overflow_hidden()
        .bg(rgb(behind))
        .pt(px(9.))
        .pad_start(px(10.))
        .child(
            div()
                .row()
                .size_full()
                .rounded_t(px(4.))
                .overflow_hidden()
                .bg(rgb(frame))
                .child(
                    div()
                        .flex_none()
                        .w(px(22.))
                        .px(px(4.))
                        .pt(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(row(1., line))
                        .child(row(0.7, line))
                        .child(row(0.85, line)),
                )
                .child(
                    div()
                        .flex_1()
                        .mt(px(6.))
                        .px(px(5.))
                        .pt(px(5.))
                        .rounded_t(px(3.))
                        .bg(rgb(list))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(row(0.9, accent))
                        .child(row(0.6, line))
                        .child(row(0.75, line)),
                ),
        )
}

impl Browser {
    /// Shows quick setup again, on the Home page.
    pub fn open_quick_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.quick_setup_done = false;
        self.look_at_default(cx);
        self.save(cx);
        self.navigate(home(), window, cx);
        cx.notify();
    }

    fn close_quick_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.quick_setup_done = true;
        self.save(cx);
        self.message = Some("\"Quick setup\" in the command palette brings this back.".into());
        self.focus_list(window, cx);
        cx.notify();
    }

    fn quick_themes(&self, cx: &mut Context<Self>) -> Div {
        let accent = cx.theme().primary;
        let themes = [
            ("Light", ThemeChoice::Light, vec![&LIGHT]),
            ("Dark", ThemeChoice::Dark, vec![&DARK]),
            // Windows decides, so it is both.
            ("Windows", ThemeChoice::System, vec![&LIGHT, &DARK]),
        ];
        let themes = themes.into_iter().enumerate();
        let themes = themes.map(|(index, (label, theme, windows))| {
            let on = self.settings.theme == theme;
            button(("quick-theme", index), label, cx)
                .role(Role::RadioButton)
                .aria_selected(on)
                .flex_1()
                .flex_col()
                .gap_1()
                .p_1()
                .when(on, |choice| choice.border_color(accent))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_theme(theme, window, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .row()
                        .w_full()
                        .h(px(58.))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .children(windows.into_iter().map(|look| small_window(look, accent))),
                )
                .child(
                    div()
                        .text_sm()
                        .when(on, |name| name.font_weight(FontWeight::SEMIBOLD))
                        .child(tr(label)),
                )
        });
        let themes: Vec<_> = themes.collect();
        div().row().w_full().gap_2().children(themes)
    }

    pub fn render_quick_setup(&self, room: f32, cx: &mut Context<Self>) -> AnyElement {
        let settings = &self.settings;
        let muted = cx.theme().muted_foreground;
        let look = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.quick_themes(cx))
            .child(
                self.choice(
                    "quick-language",
                    // In their own letters, so that everybody finds their language.
                    &[
                        ("English", Language::English),
                        ("සිංහල", Language::Sinhala),
                        ("தமிழ்", Language::Tamil),
                    ],
                    settings.language,
                    cx,
                    |this, language, window, cx| this.set_language(language, window, cx),
                )
                .flex_wrap(),
            );
        let line = |title: &'static str, about: &'static str, control: AnyElement| {
            div()
                .row()
                .items_center()
                .gap_4()
                .py(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().child(tr(title)))
                        .child(div().text_xs().text_color(muted).child(tr(about))),
                )
                .child(div().flex_none().child(control))
        };
        let switches = [
            line(
                "Open folders and Win+E here",
                "APILAGEFile opens instead of File Explorer. It asks before it changes anything.",
                self.switch(
                    "quick-default",
                    self.is_default,
                    cx,
                    |this, _, window, cx| {
                        this.ask_default(window, cx);
                    },
                )
                .into_any_element(),
            ),
            line(
                "Keep running after the last window is closed",
                "The next window opens at once.",
                self.switch(
                    "quick-running",
                    settings.keep_running,
                    cx,
                    |this, on, _, _| {
                        this.settings.keep_running = on;
                    },
                )
                .into_any_element(),
            ),
            line(
                "Preview pane",
                "Shows the selected file and its details beside the list.",
                self.switch(
                    "quick-preview",
                    settings.show_preview,
                    cx,
                    |this, on, _, _| {
                        this.settings.show_preview = on;
                    },
                )
                .into_any_element(),
            ),
            line(
                "Sizes of folders",
                "Adds up what is in every folder on local drives.",
                self.switch(
                    "quick-sizes",
                    settings.folder_sizes,
                    cx,
                    |this, _, _, cx| {
                        this.toggle_folder_sizes(cx);
                    },
                )
                .into_any_element(),
            ),
            line(
                "Look for a new version at every start",
                "Asks GitHub. Nothing about you or your files is sent.",
                self.switch(
                    "quick-updates",
                    settings.check_updates,
                    cx,
                    |this, on, _, _| {
                        this.settings.check_updates = on;
                    },
                )
                .into_any_element(),
            ),
        ];
        let buttons = |cx: &mut Context<Self>| {
            div()
                .row()
                .gap_2()
                .child(
                    Self::text_button("quick-done", "Done", cx)
                        .bg(cx.theme().primary)
                        .text_color(cx.theme().primary_foreground)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_quick_setup(window, cx);
                        })),
                )
                .child(
                    Self::text_button("quick-settings", "All settings", cx).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run(Command::OpenSettings, window, cx);
                        },
                    )),
                )
        };
        let wide = room >= WIDE;
        let halves = match wide {
            true => div().row().items_start().gap(px(32.)),
            false => div().flex().flex_col().gap_4(),
        };
        let half = |part: Div| if wide { part.flex_1().min_w_0() } else { part };
        div()
            .debug_selector(|| "quick-setup".to_owned())
            .flex_none()
            .mt_4()
            .p_5()
            .rounded(px(8.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(self.card(cx))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .row()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr("Make APILAGEFile yours")),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(tr("You can change all of this later in the settings.")),
                            ),
                    )
                    .child(
                        button("quick-close", "Close quick setup", cx)
                            .size(px(28.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_quick_setup(window, cx);
                            }))
                            .child(icon("\u{e711}")),
                    ),
            )
            .child(
                halves
                    .child(half(look.when(wide, |look| look.child(buttons(cx)))))
                    .child(half(div().flex().flex_col().children(switches)))
                    .when(!wide, |halves| halves.child(buttons(cx))),
            )
            .into_any_element()
    }
}
