// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The About window: the 3D folder, the version and the author, and the ways to help.

use apilage_core::command::Command;
use apilage_core::provenance::AUTHOR;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, FontWeight, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, Overlay};
use crate::direction::{self, Directed as _};
use crate::language::tr;
use crate::launch;
use crate::ui::{button, icon};
use apilage_scene::Stage;

const PROJECT: &str = "https://github.com/chamo16474/BCM-File";
const NOTICES: &str = "https://github.com/chamo16474/BCM-File/blob/main/THIRD_PARTY_NOTICES.md";
/// Lies beside the installed program.
const LICENSES: &str = "Third-party licenses.txt";
const STAGE: f32 = 300.;

fn line(id: &'static str, sign: &'static str, title: &'static str, cx: &App) -> Stateful<Div> {
    let muted = cx.theme().muted_foreground;
    button(id, title, cx)
        .w_full()
        .h(px(38.))
        .px_2()
        .gap_3()
        .anchored_at_start()
        .text_sm()
        .child(icon(sign).text_color(muted))
        .child(div().flex_1().min_w_0().truncate().child(tr(title)))
        .child(
            icon(direction::onward())
                .text_size(px(9.))
                .text_color(muted),
        )
}

impl Browser {
    pub fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = Overlay::About;
        self.stage = Some(Stage::start());
        self.about_focus.focus(window, cx);
        cx.notify();
    }

    fn copy_version(&mut self, cx: &mut Context<Self>) {
        // What a report about a problem needs.
        let text = format!(
            "APILAGEFile {} ({})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::ARCH
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.message = Some("Copied.".into());
        cx.notify();
    }

    fn show_licenses(&mut self, cx: &mut Context<Self>) {
        self.start("Cannot open the licenses", cx, || {
            let beside = std::env::current_exe().map(|program| program.with_file_name(LICENSES));
            match beside {
                Ok(file) if file.is_file() => launch::open(&file),
                // The program was not started from its package.
                _ => launch::web_page(NOTICES),
            }
        });
    }

    pub fn render_about(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let dark = cx.theme().mode.is_dark();
        let stage = self.stage.as_ref();
        let stage = stage.map(|stage| stage.render(0., 0., dark, window, cx));
        let version = SharedString::new_static(env!("CARGO_PKG_VERSION"));
        let command = |id, sign, title, command: Command, cx: &mut Context<Self>| {
            line(id, sign, title, cx).on_click(cx.listener(move |this, _, window, cx| {
                this.dismiss(window, cx);
                this.run(command, window, cx);
            }))
        };
        let lines = [
            command(
                "about-updates",
                "\u{e895}",
                "Look for a new version",
                Command::CheckForUpdates,
                cx,
            ),
            command(
                "about-setup",
                "\u{e771}",
                "Quick setup",
                Command::QuickSetup,
                cx,
            ),
            command(
                "about-problem",
                "\u{ebe8}",
                "Report a problem",
                Command::ReportProblem,
                cx,
            ),
            line("about-project", "\u{e774}", "Project page", cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.start("Cannot open the browser", cx, || launch::web_page(PROJECT));
                },
            )),
            line(
                "about-licenses",
                "\u{e8a5}",
                "Licenses of the parts from others",
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.show_licenses(cx))),
        ];
        let close = button("close-about", "Close", cx)
            .track_focus(&self.about_focus)
            .size(px(30.))
            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)))
            .child(icon("\u{e711}"));
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .p_5()
            .child(
                div()
                    .row()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("APILAGEFile"),
                    )
                    .child(close),
            )
            .child(
                div()
                    .row()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(tr(format!("Version {version}")))
                    .child(
                        button("copy-version", "Copy the version", cx)
                            .size(px(26.))
                            .on_click(cx.listener(|this, _, _, cx| this.copy_version(cx)))
                            .child(icon("\u{e8c8}").text_color(muted)),
                    ),
            )
            .child(div().mt_4().text_sm().child(tr(
                "A file manager that never loses your files and never makes you wait.",
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .mt_4()
                    // The signs stand below the text above.
                    .mx(px(-8.))
                    .children(lines),
            )
            .child(div().flex_1())
            .child(
                div()
                    .mt_4()
                    .text_xs()
                    .text_color(muted)
                    .child(tr(format!("Made by {AUTHOR}")))
                    .child(format!("Copyright (c) 2026 {AUTHOR}. MIT License.")),
            );
        div()
            .row()
            .w_full()
            .h(px(480.))
            .child(
                div()
                    .flex_none()
                    .w(px(STAGE))
                    .h_full()
                    .rounded(px(7.))
                    .overflow_hidden()
                    .children(stage),
            )
            .child(text)
            .into_any_element()
    }
}
