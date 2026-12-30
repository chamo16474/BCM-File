// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The window of setup: the 3D folder on one side, and one short page after the other beside
//! it. The files fly into the folder as far as the installing is. If this computer cannot show
//! it, the pages of `wizard` do the same work with the controls of Windows.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use apilage_scene::Stage;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, Hsla, KeyDownEvent, PathPromptOptions,
    Role, SharedString, Stateful, TitlebarOptions, Window, WindowAppearance, WindowBounds,
    WindowControlArea, WindowOptions, div, prelude::*, px, relative, rgb, size,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::BOOL;

use crate::wizard::{Choice, Wizard, check_folder, replaces};

const WIDTH: f32 = 880.;
const HEIGHT: f32 = 540.;
const STAGE: f32 = 380.;
const LOOK: Duration = Duration::from_millis(16);
/// The files fly at most this fast, so that a quick computer still shows them: parts per second.
const FASTEST: f32 = 0.6;
/// Seconds in which the folder closes and turns.
const CLOSING: f32 = 1.7;

struct Colors {
    back: Hsla,
    ink: Hsla,
    quiet: Hsla,
    line: Hsla,
    strong: Hsla,
    on_strong: Hsla,
    problem: Hsla,
}

fn colors(dark: bool) -> Colors {
    let hex = |color: u32| -> Hsla { rgb(color).into() };
    match dark {
        true => Colors {
            back: hex(0x12_192b),
            ink: hex(0xee_f3ff),
            quiet: hex(0xa9_b5cf),
            line: hex(0x34_4160),
            strong: hex(0x60_a5fa),
            on_strong: hex(0x08_1230),
            problem: hex(0xff_9b9b),
        },
        false => Colors {
            back: hex(0xff_ffff),
            ink: hex(0x0f_1b33),
            quiet: hex(0x50_5d77),
            line: hex(0xcf_d8e6),
            strong: hex(0x1d_4ed8),
            on_strong: hex(0xff_ffff),
            problem: hex(0xb4_1f1f),
        },
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Page {
    Start,
    License,
    Installing,
    Done(Instant),
    Failed(String),
}

type Outcome = Arc<Mutex<Option<Result<(), String>>>>;

struct Setup {
    wizard: Wizard,
    choice: Choice,
    page: Page,
    /// What is wrong with the folder.
    problem: Option<String>,
    stage: Stage,
    /// How far the files are, which is never farther than the installing.
    gathered: f32,
    focus: FocusHandle,
    /// Set when the user is through: whether to start the program.
    end: Rc<Cell<Option<bool>>>,
}

fn is_dark(window: &Window) -> bool {
    // To look at both without changing Windows.
    #[cfg(test)]
    if std::env::var_os("APILAGE_DARK").is_some() {
        return true;
    }
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// The build server knows by it where it is (.github/test-setup.ps1).
fn title(page: &Page) -> &'static str {
    match page {
        Page::Start => "APILAGEFile setup",
        Page::License => "License - APILAGEFile setup",
        Page::Installing => "Installing - APILAGEFile setup",
        Page::Done(_) => "Ready - APILAGEFile setup",
        Page::Failed(_) => "Not installed - APILAGEFile setup",
    }
}

/// Whether Windows shows animations. If it does not tell, it does.
fn shows_motion() -> bool {
    let mut on = BOOL(1);
    // SAFETY: this value asks for a BOOL, and the variable lives through the call.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    on.as_bool()
}

impl Setup {
    fn new(wizard: Wizard, end: Rc<Cell<Option<bool>>>, cx: &mut Context<Self>) -> Self {
        Self {
            choice: wizard.choice.clone(),
            wizard,
            page: Page::Start,
            problem: None,
            stage: Stage::start(),
            gathered: 0.,
            focus: cx.focus_handle().tab_stop(true),
            end,
        }
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        // The taskbar and screen readers tell it, too.
        window.set_window_title(title(&self.page));
        // The most important button of every page has it.
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = answer.await else {
                return;
            };
            let Some(folder) = folders.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.use_folder(folder);
                cx.notify();
            });
        })
        .detach();
    }

    fn use_folder(&mut self, folder: PathBuf) {
        let checked = match folder.to_str() {
            Some(text) => check_folder(text),
            None => Err("The name of this folder cannot be used.".to_owned()),
        };
        match checked {
            Ok(folder) => (self.choice.folder, self.problem) = (folder, None),
            Err(problem) => self.problem = Some(problem),
        }
    }

    fn install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Installing {
            return;
        }
        // Something may have changed there since it was chosen.
        self.use_folder(self.choice.folder.clone());
        if self.problem.is_some() {
            self.go(Page::Start, window, cx);
            return;
        }
        let (progress, outcome) = (Arc::new(AtomicU32::new(0)), Outcome::default());
        let (install, choice) = (self.wizard.install.clone(), self.choice.clone());
        let (seen, place) = (progress.clone(), outcome.clone());
        std::thread::spawn(move || {
            let work = || install(&choice, &|percent| seen.store(percent, Ordering::Relaxed));
            let result = catch_unwind(AssertUnwindSafe(work));
            let result = result.unwrap_or_else(|_| Err("Setup has a fault.".to_owned()));
            *place.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        });
        self.gathered = 0.;
        self.go(Page::Installing, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(LOOK).await;
                let passed = last.elapsed().as_secs_f32();
                last = Instant::now();
                let result = outcome
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                let percent = progress.load(Ordering::Relaxed);
                let step = this.update_in(cx, |this, window, cx| {
                    let known = match &result {
                        Some(Ok(())) => 1.,
                        // The entries in Windows come after the files.
                        _ => percent.min(97) as f32 / 100.,
                    };
                    let farthest = match cx.reduce_motion() {
                        true => 1.,
                        false => this.gathered + passed.min(0.1) * FASTEST,
                    };
                    this.gathered = known.min(farthest).max(this.gathered);
                    let next = match result {
                        Some(Err(problem)) => Some(Page::Failed(problem)),
                        Some(Ok(())) if this.gathered >= 1. => Some(Page::Done(Instant::now())),
                        _ => None,
                    };
                    let is_over = next.is_some();
                    if let Some(page) = next {
                        this.go(page, window, cx);
                    }
                    cx.notify();
                    is_over
                });
                if step.unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    fn finish(&mut self, start: bool, window: &mut Window) {
        self.end.set(Some(start));
        window.remove_window();
    }

    fn close(&mut self, window: &mut Window) {
        match self.page {
            // Half an installation helps nobody, and it takes only seconds.
            Page::Installing => {}
            Page::Done(_) => self.finish(false, window),
            _ => window.remove_window(),
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match (
            event.keystroke.key.as_str(),
            event.keystroke.modifiers.shift,
        ) {
            ("tab", false) => window.focus_next(cx),
            ("tab", true) => window.focus_prev(cx),
            ("escape", _) if self.page == Page::License => self.go(Page::Start, window, cx),
            ("escape", _) => self.close(window),
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---- The pages ----

    fn page_start(&self, look: &Colors, cx: &mut Context<Self>) -> Div {
        let update = self.wizard.is_update;
        let megabytes = self.wizard.bytes.div_ceil(1_000_000);
        let title = if update {
            "Update APILAGEFile"
        } else {
            "APILAGEFile"
        };
        let words = match update {
            _ if self.wizard.replaces_old_name => replaces(),
            true => "The new version takes the place of the old one. Your settings stay.".into(),
            false => "A fast file manager that takes care of your files.".into(),
        };
        let folder: SharedString = self.choice.folder.display().to_string().into();
        let place = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().text_color(look.quiet).child("Folder"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(look.line)
                            .text_sm()
                            .child(div().truncate().child(folder)),
                    )
                    .when(!update, |line| {
                        line.child(
                            plain("change", "Change", look)
                                .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                        )
                    }),
            )
            .child(match &self.problem {
                Some(problem) => div()
                    .text_sm()
                    .text_color(look.problem)
                    .child(problem.clone()),
                None => div()
                    .text_xs()
                    .text_color(look.quiet)
                    .child(format!("Needs {megabytes} MB. No administrator is needed.")),
            });
        let on = self.choice.desktop;
        let desktop = feels("desktop", "Shortcut on the desktop", look)
            .role(Role::CheckBox)
            .aria_selected(on)
            .gap_2()
            .px_1()
            .py_1()
            .text_sm()
            .on_click(cx.listener(|this, _, _, cx| {
                this.choice.desktop = !this.choice.desktop;
                cx.notify();
            }))
            .child(
                div()
                    .flex_none()
                    .size(px(18.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if on { look.strong } else { look.quiet })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .when(on, |check| {
                        check
                            .bg(look.strong)
                            .text_color(look.on_strong)
                            .child("\u{2713}")
                    }),
            )
            .child("Shortcut on the desktop");
        let go = if update { "Update" } else { "Install" };
        page(title, words, look)
            .children(
                self.wizard
                    .note
                    .clone()
                    .map(|note| div().mt_3().text_sm().text_color(look.problem).child(note)),
            )
            .child(div().flex_1())
            .child(place)
            // The box stands below the text above.
            .child(div().mt_3().mx(px(-5.)).flex().child(desktop))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        strong("install", go, look)
                            .track_focus(&self.focus)
                            .on_click(cx.listener(|this, _, window, cx| this.install(window, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(look.quiet)
                            .child(format!("With \"{go}\" you accept the"))
                            .child(
                                feels("license", "Read the license", look)
                                    .text_color(look.strong)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.go(Page::License, window, cx);
                                    }))
                                    .child("license"),
                            ),
                    ),
            )
    }

    fn page_license(&self, look: &Colors, cx: &mut Context<Self>) -> Div {
        page("License", "", look)
            .child(
                div()
                    .id("license-text")
                    .flex_1()
                    .min_h_0()
                    .mt_2()
                    .mb_4()
                    .overflow_y_scroll()
                    .text_sm()
                    .text_color(look.ink)
                    .children(self.wizard.license.lines().map(|line| {
                        // An empty line keeps its height.
                        div().min_h(px(12.)).child(line.to_owned())
                    })),
            )
            .child(
                div().flex().child(
                    strong("back", "Back", look)
                        .track_focus(&self.focus)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.go(Page::Start, window, cx);
                        })),
                ),
            )
    }

    fn page_installing(&self, look: &Colors) -> Div {
        let percent = (self.gathered * 100.).round() as u32;
        page(
            "Installing",
            "Your files and settings are not touched.",
            look,
        )
        .child(div().flex_1())
        .child(
            div()
                .text_size(px(64.))
                .line_height(px(72.))
                .font_weight(FontWeight::LIGHT)
                .child(format!("{percent} %")),
        )
        .child(
            div()
                .id("progress")
                .role(Role::ProgressIndicator)
                .aria_label(format!("{percent} %"))
                .mt_3()
                .h(px(6.))
                .w_full()
                .rounded(px(3.))
                .bg(look.line)
                .child(
                    div()
                        .h_full()
                        .w(relative(self.gathered))
                        .rounded(px(3.))
                        .bg(look.strong),
                ),
        )
        .child(div().flex_1())
    }

    fn page_done(&self, look: &Colors, cx: &mut Context<Self>) -> Div {
        let words = "Find it in the Start menu whenever you need it. To remove it, use the apps in the Windows settings.";
        page("APILAGEFile is ready", words, look)
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        strong("open", "Open APILAGEFile", look)
                            .track_focus(&self.focus)
                            .on_click(cx.listener(|this, _, window, _| this.finish(true, window))),
                    )
                    .child(
                        plain("later", "Not now", look)
                            .on_click(cx.listener(|this, _, window, _| this.finish(false, window))),
                    ),
            )
    }

    fn page_failed(&self, problem: &str, look: &Colors, cx: &mut Context<Self>) -> Div {
        let words = "What was there before is still there.";
        page("APILAGEFile was not installed", words, look)
            .child(
                div()
                    .mt_4()
                    .text_sm()
                    .text_color(look.problem)
                    .child(problem.to_owned()),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        strong("again", "Try again", look)
                            .track_focus(&self.focus)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.gathered = 0.;
                                this.go(Page::Start, window, cx);
                            })),
                    )
                    .child(
                        plain("give-up", "Close", look)
                            .on_click(cx.listener(|this, _, window, _| this.close(window))),
                    ),
            )
    }
}

fn page(title: &'static str, words: impl Into<SharedString>, look: &Colors) -> Div {
    let words: SharedString = words.into();
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(30.))
                .line_height(px(38.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .when(!words.is_empty(), |page| {
            page.child(div().mt_1().text_color(look.quiet).child(words))
        })
}

/// Everything that can be pressed, by mouse and by keyboard.
fn feels(id: &'static str, label: &'static str, look: &Colors) -> Stateful<Div> {
    let ring = look.strong;
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |style| style.border_color(ring))
        .cursor_pointer()
}

fn strong(id: &'static str, label: &'static str, look: &Colors) -> Stateful<Div> {
    let (color, ring) = (look.strong, look.ink);
    feels(id, label, look)
        .h(px(40.))
        .px_6()
        .bg(color)
        .text_color(look.on_strong)
        .font_weight(FontWeight::SEMIBOLD)
        .focus_visible(move |style| style.border_color(ring))
        .hover(move |style| style.bg(color.opacity(0.88)))
        .child(label)
}

fn plain(id: &'static str, label: &'static str, look: &Colors) -> Stateful<Div> {
    let hover = look.line.opacity(0.4);
    feels(id, label, look)
        .h(px(36.))
        .px_4()
        .text_sm()
        .border_color(look.line)
        .hover(move |style| style.bg(hover))
        .child(label)
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = is_dark(window);
        let look = colors(dark);
        let closed = match &self.page {
            Page::Done(since) if !cx.reduce_motion() => {
                (since.elapsed().as_secs_f32() / CLOSING).min(1.)
            }
            Page::Done(_) => 1.,
            _ => 0.,
        };
        let stage = self.stage.render(self.gathered, closed, dark, window, cx);
        let content: AnyElement = match self.page.clone() {
            Page::Start => self.page_start(&look, cx),
            Page::License => self.page_license(&look, cx),
            Page::Installing => self.page_installing(&look),
            Page::Done(_) => self.page_done(&look, cx),
            Page::Failed(problem) => self.page_failed(&problem, &look, cx),
        }
        .into_any_element();
        let can_close = self.page != Page::Installing;
        let hover = look.line.opacity(0.5);
        let head = div().flex().flex_none().h(px(40.)).child(
            div()
                .id("drag")
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        );
        let head = head.when(can_close, |head| {
            head.child(
                feels("close", "Close", &look)
                    .rounded(px(0.))
                    .w(px(46.))
                    .h_full()
                    .justify_center()
                    .text_sm()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|this, _, window, _| this.close(window)))
                    .child("\u{2715}"),
            )
        });
        div()
            .size_full()
            .flex()
            .bg(look.back)
            .text_color(look.ink)
            .font_family("Segoe UI")
            .on_key_down(cx.listener(Self::on_key))
            .child(
                div()
                    .id("stage")
                    .flex_none()
                    .w(px(STAGE))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag)
                    .child(stage),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(head)
                    .child(div().flex_1().min_h_0().px_8().pb_8().child(content)),
            )
    }
}

/// Opens the window, and tells whether it came.
fn open(
    wizard: Wizard,
    end: Rc<Cell<Option<bool>>>,
    told: Rc<Cell<Option<Result<(), String>>>>,
    cx: &mut App,
) {
    cx.set_reduce_motion(!shows_motion());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            size(px(WIDTH), px(HEIGHT)),
            cx,
        )),
        titlebar: Some(TitlebarOptions {
            title: Some(title(&Page::Start).into()),
            appears_transparent: true,
            ..Default::default()
        }),
        is_resizable: false,
        ..Default::default()
    };
    let window = cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| Setup::new(wizard, end, cx));
        let setup = view.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let page = setup.read_with(cx, |setup, _| setup.page.clone());
            let page = page.unwrap_or(Page::Start);
            if let Page::Done(_) = page {
                let _ = setup.update(cx, |setup, _| setup.end.set(Some(false)));
            }
            page != Page::Installing
        });
        view.read(cx).focus.clone().focus(window, cx);
        view
    });
    cx.spawn(async move |cx| {
        let shown = match window.await {
            Ok(window) => window.update(cx, |_, window, cx| {
                window.activate_window();
                cx.activate(true);
            }),
            Err(error) => Err(error),
        };
        if shown.is_err() {
            cx.update(|cx| cx.quit());
        }
        told.set(Some(shown.map_err(|error| error.to_string())));
    })
    .detach();
}

/// Shows the window until the user is through. The answer is like that of the other wizard:
/// `None` if nothing was installed, otherwise whether to start the program. An error means
/// that no window came, and nothing was done.
pub fn show(wizard: Wizard) -> Result<Option<bool>, String> {
    let (end, opened) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let (answer, told) = (end.clone(), opened.clone());
    let run = || {
        gpui_platform::application()
            .with_quit_mode(gpui::QuitMode::LastWindowClosed)
            .run(move |cx| open(wizard, end, told, cx));
    };
    let ended = catch_unwind(AssertUnwindSafe(run));
    match (opened.take(), ended) {
        (Some(Err(problem)), _) => Err(problem),
        (Some(Ok(())), _) => Ok(answer.get()),
        (None, _) => Err("The window did not open.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;

    fn wizard(folder: PathBuf, install: crate::wizard::Install) -> Wizard {
        Wizard {
            version: "0.1.0",
            author: "Buddhimal Chamod Madagedara",
            choice: Choice {
                folder,
                desktop: true,
            },
            is_update: false,
            license: "First line.\n\nLast line.".into(),
            bytes: 47_000_000,
            note: None,
            replaces_old_name: false,
            install,
        }
    }

    fn click(window: &mut VisualTestContext, name: &'static str) {
        window.run_until_parked();
        let bounds = window.debug_bounds(name);
        let bounds = bounds.unwrap_or_else(|| panic!("{name} is not on the screen"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    /// The work is on a real thread, so both kinds of time have to go on.
    fn wait(window: &mut VisualTestContext, name: &'static str) {
        let started = Instant::now();
        while window.debug_bounds(name).is_none() {
            assert!(started.elapsed() < Duration::from_secs(30), "no {name}");
            std::thread::sleep(Duration::from_millis(5));
            window.executor().advance_clock(LOOK);
            window.run_until_parked();
        }
    }

    #[gpui::test]
    fn one_click_installs_and_one_more_opens(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("APILAGEFile");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let install = Arc::new(move |choice: &Choice, progress: &dyn Fn(u32)| {
            progress(50);
            seen.lock().unwrap().push(choice.clone());
            Ok(())
        });
        let end = Rc::new(Cell::new(None));
        let (wizard, answer) = (wizard(folder.clone(), install), end.clone());
        let (_, window) = cx.add_window_view(|_, cx| Setup::new(wizard, answer, cx));
        click(window, "license");
        click(window, "back");
        click(window, "desktop");
        click(window, "install");
        wait(window, "open");
        let choice = Choice {
            folder,
            desktop: false,
        };
        assert_eq!(*asked.lock().unwrap(), [choice]);
        assert_eq!(end.get(), None);
        click(window, "open");
        assert_eq!(end.get(), Some(true));
    }

    /// The real window with a pretended installation, to look at.
    #[test]
    #[ignore = "shows a window"]
    fn the_window_can_be_looked_at() {
        let install = Arc::new(|_: &Choice, progress: &dyn Fn(u32)| {
            for percent in 0..=100 {
                progress(percent);
                std::thread::sleep(Duration::from_millis(40));
            }
            Ok(())
        });
        let folder = r"C:\Users\me\AppData\Local\Programs\APILAGEFile".into();
        println!("{:?}", show(wizard(folder, install)));
    }

    #[gpui::test]
    fn a_failure_is_told_and_can_be_tried_again(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let install = Arc::new(|_: &Choice, _: &dyn Fn(u32)| Err("The disk is full.".to_owned()));
        let wizard = wizard(root.path().join("new"), install);
        let end = Rc::new(Cell::new(None));
        let answer = end.clone();
        let (view, window) = cx.add_window_view(|_, cx| Setup::new(wizard, answer, cx));
        click(window, "install");
        wait(window, "again");
        let page = view.read_with(window, |setup, _| setup.page.clone());
        assert_eq!(page, Page::Failed("The disk is full.".into()));
        click(window, "again");
        assert!(window.debug_bounds("install").is_some());
        assert_eq!(end.get(), None);
    }

    #[gpui::test]
    fn a_folder_with_other_files_is_not_used(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("APILAGEFile");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("mine.txt"), "mine").unwrap();
        let install = Arc::new(|_: &Choice, _: &dyn Fn(u32)| panic!("must not run"));
        let wizard = wizard(root.path().join("new"), install);
        let (view, window) = cx.add_window_view(|_, cx| Setup::new(wizard, Rc::default(), cx));
        // With files of the user in it, the folder of the user gets one in it for the program,
        // which is not free here.
        view.update(window, |setup, _| setup.use_folder(root.path().to_owned()));
        let (problem, kept) = view.read_with(window, |setup, _| {
            (setup.problem.clone(), setup.choice.folder.clone())
        });
        assert!(problem.unwrap().contains("other files"));
        assert_eq!(kept, root.path().join("new"));
    }
}
