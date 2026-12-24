// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! One window for the Phase 0 checks: a 100,000-row list, text input with IME, Mica,
//! dragging to and from Explorer, and the shell menu from a separate process.
//!
//! `--bench` scrolls the list for a few seconds, prints frame times and exits.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bcm_prototypes::appearance::{Conditions, set_dark_frame};
use bcm_prototypes::drag_out;
use bcm_prototypes::shell_client::ShellClient;
use bcm_prototypes::wire::MenuItem;
use gpui::{
    App, Bounds, ClickEvent, Context, Entity, ExternalPaths, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollStrategy, SharedString, TitlebarOptions,
    UniformListScrollHandle, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, div,
    prelude::*, px, size, transparent_black, uniform_list,
};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, Root, Theme, ThemeMode};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

const ROWS: usize = 100_000;
const BENCH_WARMUP_FRAMES: usize = 30;
const BENCH_FRAMES: usize = 1_000;
const BENCH_ROWS_PER_FRAME: usize = 7;
const DRAG_THRESHOLD: Pixels = px(4.);

fn main() -> Result<(), String> {
    let started = Instant::now();
    let bench = std::env::args().any(|arg| arg == "--bench");
    let samples = Samples::create().map_err(|e| format!("cannot create sample files: {e}"))?;
    let files = samples.files.clone();
    let host = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("proto-shell-host.exe");

    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let defaults = WindowOptions::default();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1100.), px(720.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("BCM Files: Phase 0 prototype".into()),
                    ..Default::default()
                }),
                focus: !bench,
                // GPUI slows unfocused windows to 30 fps, which would spoil the measurement.
                inactive_frame_interval: defaults.inactive_frame_interval.filter(|_| !bench),
                ..defaults
            };
            cx.open_window(options, move |window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
                let view = cx.new(|cx| Prototype::new(files, host, window, cx));
                view.update(cx, |view, cx| view.apply_backdrop(window, cx));
                if bench {
                    let scroll = view.read(cx).scroll.clone();
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, _| {
                            println!("start to second frame: {:?}", started.elapsed());
                            Bench::default().step(scroll, window);
                        });
                    });
                }
                // Root paints an opaque background, which would hide Mica.
                cx.new(|cx| Root::new(view, window, cx).bg(transparent_black()))
            })
            .detach_and_log_err(cx);
        });
    drop(samples);
    Ok(())
}

/// A new temporary folder with a few files to drag. Removed when the app closes.
struct Samples {
    folder: PathBuf,
    files: Vec<PathBuf>,
}

impl Samples {
    fn create() -> std::io::Result<Self> {
        let folder =
            std::env::temp_dir().join(format!("bcm-files-prototype-{}", std::process::id()));
        // Fails if the folder exists, so nothing that was already there can be deleted later.
        std::fs::create_dir(&folder)?;
        let mut samples = Self {
            folder,
            files: Vec::new(),
        };
        for name in ["Drag me 1.txt", "Drag me 2.txt", "සිංහල தமிழ் 😀.txt"] {
            let path = samples.folder.join(name);
            std::fs::write(&path, "BCM Files prototype sample\n")?;
            samples.files.push(path);
        }
        Ok(samples)
    }
}

impl Drop for Samples {
    fn drop(&mut self) {
        // Removes only what `create` made. Anything else keeps the folder in place.
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
        let _ = std::fs::remove_dir(&self.folder);
    }
}

struct Prototype {
    files: Vec<PathBuf>,
    scroll: UniformListScrollHandle,
    selected: Option<usize>,
    input: Entity<InputState>,
    mica: bool,
    pressed: Option<(usize, Point<Pixels>)>,
    shell: Arc<Mutex<ShellClient>>,
    menu: Option<(PathBuf, Vec<MenuItem>)>,
    status: SharedString,
}

impl Prototype {
    fn new(
        files: Vec<PathBuf>,
        host: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            files,
            scroll: UniformListScrollHandle::new(),
            selected: None,
            input: cx.new(|cx| InputState::new(window, cx).placeholder("Type here with an IME")),
            mica: Conditions::read().allow_mica(),
            pressed: None,
            shell: Arc::new(Mutex::new(ShellClient::new(host, Duration::from_secs(10)))),
            menu: None,
            status: "Ready".into(),
        }
    }

    fn apply_backdrop(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_background_appearance(if self.mica {
            WindowBackgroundAppearance::MicaBackdrop
        } else {
            WindowBackgroundAppearance::Opaque
        });
        cx.notify();
    }

    fn toggle_mica(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.mica = !self.mica && Conditions::read().allow_mica();
        self.apply_backdrop(window, cx);
    }

    fn toggle_theme(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if cx.theme().mode.is_dark() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        Theme::change(mode, Some(window), cx);
        // SAFETY: no arguments. During a click this window is the active one of this thread.
        let handle = unsafe { GetActiveWindow() };
        if let Err(error) = set_dark_frame(handle, mode.is_dark()) {
            self.set_status(format!("Title bar theme failed: {error}"), cx);
        }
        self.apply_backdrop(window, cx);
    }

    fn drag_if_moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((index, start)) = self.pressed else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.pressed = None;
            return;
        }
        let moved = event.position - start;
        if moved.x.abs() < DRAG_THRESHOLD && moved.y.abs() < DRAG_THRESHOLD {
            return;
        }
        self.pressed = None;
        let path = self.files[index].clone();
        // The drag loop dispatches window messages, so it must start after this handler has
        // returned and GPUI has released its state. This task runs on the same thread.
        cx.spawn(async move |this, cx| {
            let result = drag_out::run(std::slice::from_ref(&path));
            let status = match result {
                Ok(outcome) => format!("Drag out: {outcome:?}. Original exists: {}", path.exists()),
                Err(error) => format!("Drag out failed: {error}"),
            };
            let _ = this.update(cx, |this, cx| this.set_status(status, cx));
        })
        .detach();
    }

    fn open_menu(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.set_status("Reading the shell menu...", cx);
        let shell = self.shell.clone();
        cx.spawn(async move |this, cx| {
            let query = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let start = Instant::now();
                    let items = lock(&shell).query(&query);
                    (items, start.elapsed())
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                (Ok(items), time) => {
                    this.set_status(
                        format!("Shell menu: {} entries in {time:?}", items.len()),
                        cx,
                    );
                    this.menu = Some((path, items));
                }
                (Err(error), _) => this.set_status(format!("Shell menu failed: {error:?}"), cx),
            });
        })
        .detach();
    }

    fn invoke(&mut self, path: PathBuf, id: u32, cx: &mut Context<Self>) {
        self.menu = None;
        let shell = self.shell.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { lock(&shell).invoke(&path, id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.set_status(format!("Shell command: {result:?}"), cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn set_status(&mut self, status: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = status.into();
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hover = cx.theme().accent;
        let button = |id: &'static str, label: String| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(label)
        };
        let files = self.files.iter().enumerate().map(|(index, path)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let menu_path = path.clone();
            button("sample", name.into_owned())
                .id(("sample", index))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, _| {
                        this.pressed = Some((index, event.position));
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| this.open_menu(menu_path.clone(), cx)),
                )
        });
        let menu = self.menu.iter().flat_map(|(path, items)| {
            items.iter().enumerate().map(|(index, item)| {
                let row = div()
                    .id(("menu", index))
                    .pl(px(12. + 14. * item.depth as f32))
                    .text_sm()
                    .child(item.text.replace('&', ""));
                match item.id {
                    Some(id) => {
                        let path = path.clone();
                        row.cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.invoke(path.clone(), id, cx);
                            }))
                    }
                    None => row.text_color(cx.theme().muted_foreground),
                }
            })
        });
        div()
            .id("sidebar")
            .w(px(300.))
            .h_full()
            .p_2()
            .gap_1()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(
                button(
                    "mica",
                    format!("Mica: {}", if self.mica { "on" } else { "off" }),
                )
                .on_click(cx.listener(Self::toggle_mica)),
            )
            .child(
                button("theme", "Switch light / dark".to_owned())
                    .on_click(cx.listener(Self::toggle_theme)),
            )
            .child(
                div()
                    .pt_2()
                    .text_sm()
                    .child("Drag these out, or right-click them:"),
            )
            .children(files)
            .children(menu)
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        uniform_list(
            "files",
            ROWS,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let theme = cx.theme();
                let (accent, muted) = (theme.accent, theme.muted_foreground);
                range
                    .map(|index| {
                        div()
                            .id(index)
                            .w_full()
                            .h(px(28.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .hover(move |style| style.bg(accent))
                            .when(this.selected == Some(index), |row| row.bg(accent))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some(index);
                                cx.notify();
                            }))
                            .child(div().size_4().rounded(px(4.)).bg(muted))
                            .child(div().flex_1().child(format!("Document {index:06}.txt")))
                            .child(
                                div()
                                    .w(px(140.))
                                    .child(format!("2026-12-{:02}", index % 28 + 1)),
                            )
                            .child(div().w(px(90.)).child(format!("{} KB", index * 37 % 9_973)))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
    }
}

/// A panic in another task cannot corrupt the client, which is replaced after any failure.
fn lock(shell: &Mutex<ShellClient>) -> std::sync::MutexGuard<'_, ShellClient> {
    shell
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Render for Prototype {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        div()
            .size_full()
            .flex()
            .text_color(cx.theme().foreground)
            .when(!self.mica, |root| root.bg(cx.theme().secondary))
            .on_mouse_move(cx.listener(Self::drag_if_moved))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.pressed = None),
            )
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .id("content")
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(background)
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        let names: Vec<_> = paths
                            .paths()
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect();
                        this.set_status(format!("Dropped in: {}", names.join(", ")), cx);
                    }))
                    .child(div().p_2().child(Input::new(&self.input)))
                    .child(self.render_list(cx))
                    .child(div().p_2().text_sm().child(self.status.clone())),
            )
    }
}

/// Scrolls a fixed distance every frame and records the time between frames.
#[derive(Default)]
struct Bench {
    frames: usize,
    last: Option<Instant>,
    times: Vec<Duration>,
}

impl Bench {
    fn step(mut self, scroll: UniformListScrollHandle, window: &mut Window) {
        let now = Instant::now();
        if let Some(last) = self.last.replace(now)
            && self.frames > BENCH_WARMUP_FRAMES
        {
            self.times.push(now - last);
        }
        if self.times.len() == BENCH_FRAMES {
            self.report();
            window.remove_window();
            return;
        }
        self.frames += 1;
        let row = self.frames * BENCH_ROWS_PER_FRAME % ROWS;
        scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
        window.refresh();
        window.on_next_frame(move |window, _| self.step(scroll, window));
    }

    fn report(&mut self) {
        self.times.sort_unstable();
        let at = |percent: usize| self.times[(self.times.len() - 1) * percent / 100];
        let total: Duration = self.times.iter().sum();
        println!(
            "{ROWS} rows, {} frames: average {:.1} fps, median {:?}, p95 {:?}, p99 {:?}, worst {:?}",
            self.times.len(),
            self.times.len() as f64 / total.as_secs_f64(),
            at(50),
            at(95),
            at(99),
            at(100),
        );
        let late = self.times.iter().filter(|t| t.as_micros() > 16_667).count();
        println!("frames slower than 60 fps: {late}");
    }
}
