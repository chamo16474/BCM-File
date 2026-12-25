// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The settings page: look, toolbar editor, custom buttons, search and profiles.

use std::path::PathBuf;
use std::sync::Arc;

use bcm_core::command::Command;
use bcm_core::settings::{
    CustomButton, Density, Language, Place, SEPARATOR, Settings, SettingsFile, ThemeChoice,
    ToolSize,
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, Render, Role, SharedString, Stateful,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputState};
use gpui_component::slider::{Slider, SliderEvent, SliderState, SliderValue};

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::language::{self, tr};
use crate::toolbar::{Tool, tool};
use crate::ui::{button, command_icon, icon};

const PROFILE_HINT: &str = "Name of the profile";
const NAME_HINT: &str = "Name";
const PROGRAM_HINT: &str = "Program and arguments. {files} and {folder} are filled in";

pub struct SettingsPage {
    translucency: Entity<SliderState>,
    pub profile_name: Entity<InputState>,
    pub button_name: Entity<InputState>,
    pub button_program: Entity<InputState>,
    pub profiles: Vec<String>,
    _changes: Subscription,
}

/// A toolbar entry that is being dragged: its ID, and its place if it is in the toolbar.
#[derive(Clone)]
struct DraggedTool {
    id: String,
    from: Option<usize>,
}

struct Label(SharedString);

impl Render for Label {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().primary)
            .text_sm()
            .child(self.0.clone())
    }
}

/// Moves or adds an entry so that it stands before position `to`.
fn place_tool(toolbar: &mut Vec<String>, id: String, from: Option<usize>, to: usize) {
    let mut to = to.min(toolbar.len());
    if let Some(from) = from.filter(|from| *from < toolbar.len()) {
        toolbar.remove(from);
        to -= usize::from(from < to);
    }
    toolbar.insert(to, id);
}

/// Splits like a command line: spaces separate, quotes keep together.
fn split_command(text: &str) -> Vec<String> {
    let (mut parts, mut part, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            ' ' if !quoted => {
                if any || !part.is_empty() {
                    parts.push(std::mem::take(&mut part));
                }
                any = false;
            }
            c => part.push(c),
        }
    }
    if any || !part.is_empty() {
        parts.push(part);
    }
    parts
}

/// Only names that are safe as a file name.
fn profile_file(name: &str) -> Option<String> {
    let name = name.trim();
    let good = !name.is_empty()
        && name.len() <= 60
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    good.then(|| format!("{name}.toml"))
}

impl SettingsPage {
    pub fn new(settings: &Settings, window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let mut input =
            |text: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(tr(text)));
        let profile_name = input(PROFILE_HINT);
        let button_name = input(NAME_HINT);
        let button_program = input(PROGRAM_HINT);
        let value = settings.translucency as f32;
        let translucency = cx.new(|_| {
            let state = SliderState::new().min(0.).max(100.).step(5.);
            state.default_value(value)
        });
        let changes = cx.subscribe(&translucency, |this: &mut Browser, _, event, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            if let SliderValue::Single(value) = value {
                this.settings.translucency = value.clamp(0., 100.) as u32;
            }
            if matches!(event, SliderEvent::Release(_)) {
                this.save(cx);
            }
            cx.notify();
        });
        Self {
            translucency,
            profile_name,
            button_name,
            button_program,
            profiles: Vec::new(),
            _changes: changes,
        }
    }

    pub fn inputs(&self) -> [&Entity<InputState>; 3] {
        [&self.profile_name, &self.button_name, &self.button_program]
    }
}

fn section(title: &'static str) -> Div {
    div()
        .pt_4()
        .pb_1()
        .font_weight(FontWeight::SEMIBOLD)
        .child(tr(title))
}

fn row(label: &'static str, control: impl IntoElement) -> Div {
    div()
        .row()
        .items_center()
        .justify_between()
        .gap_4()
        .min_h(px(36.))
        .child(div().text_sm().child(tr(label)))
        .child(control)
}

impl Browser {
    fn profiles_folder(&self) -> PathBuf {
        self.data_folder.join("Profiles")
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = Overlay::Settings;
        self.focus_list(window, cx);
        self.find_profiles(cx);
        cx.notify();
    }

    fn find_profiles(&self, cx: &mut Context<Self>) {
        let folder = self.profiles_folder();
        cx.spawn(async move |this, cx| {
            let work = async move {
                let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
                let names = files.filter_map(|file| {
                    let name = file.file_name().into_string().ok()?;
                    name.strip_suffix(".toml").map(str::to_owned)
                });
                let mut names: Vec<String> = names.collect();
                names.sort();
                names
            };
            let names = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                this.page.profiles = names;
                cx.notify();
            });
        })
        .detach();
    }

    /// Changes one setting and saves it.
    fn set(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.save(cx);
        cx.notify();
    }

    /// Writes the look and the shortcuts, but no folders, into a file.
    fn write_profile(&mut self, path: PathBuf, done: String, cx: &mut Context<Self>) {
        let profile = self.settings.as_profile();
        cx.spawn(async move |this, cx| {
            let work = async move { SettingsFile::new(path).save(&profile) };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                this.message = Some(match result {
                    Ok(()) => done.into(),
                    Err(error) => error.to_string().into(),
                });
                this.find_profiles(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_profile(&mut self, cx: &mut Context<Self>) {
        let name = self.page.profile_name.read(cx).value().to_string();
        match profile_file(&name) {
            Some(file) => {
                let path = self.profiles_folder().join(file);
                self.write_profile(path, format!("Saved the profile \"{}\".", name.trim()), cx);
            }
            None => self.message = Some("Use letters, digits and spaces for the name.".into()),
        }
        cx.notify();
    }

    /// Puts the profile as a new file into the open folder.
    pub fn export_profile(&mut self, cx: &mut Context<Self>) {
        let folder = self.tab().path.clone();
        let profile = self.settings.as_profile();
        cx.spawn(async move |this, cx| {
            let work = async move {
                let text = toml_text(&profile)?;
                for number in 1..1000 {
                    let name = match number {
                        1 => "BCM Files profile.toml".to_owned(),
                        number => format!("BCM Files profile ({number}).toml"),
                    };
                    // Never replaces an existing file.
                    let options = std::fs::File::create_new(folder.join(&name));
                    match options {
                        Ok(mut file) => {
                            use std::io::Write;
                            file.write_all(text.as_bytes())
                                .map_err(|error| error.to_string())?;
                            return Ok(name);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error.to_string()),
                    }
                }
                Err("there are too many profiles in this folder".to_owned())
            };
            let result: Result<String, String> = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                this.message = Some(match result {
                    Ok(name) => format!("Exported to \"{name}\".").into(),
                    Err(error) => format!("Not exported: {error}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Loads a profile file, and asks before using it.
    pub fn import_profile(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let work = async move {
                // Loading a missing file would give the defaults.
                std::fs::metadata(&path).map_err(|error| error.to_string())?;
                let profile = SettingsFile::new(path.clone()).load();
                Ok((profile.map_err(|error| error.to_string())?, path))
            };
            let result: Result<(Settings, PathBuf), String> =
                cx.background_executor().spawn(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (profile, path) = match result {
                    Ok(loaded) => loaded,
                    Err(error) => {
                        this.message = Some(format!("Not imported: {error}").into());
                        cx.notify();
                        return;
                    }
                };
                let name = crate::tab::name_of(&path);
                let mut lines = vec![
                    "Theme, layout, toolbar and shortcuts change. Folders and searches stay."
                        .to_owned(),
                ];
                if !profile.buttons.is_empty() {
                    lines.push(format!(
                        "It has {} button(s) that start programs. Each asks before its first start.",
                        profile.buttons.len()
                    ));
                }
                let title = format!("Use the profile \"{name}\"?");
                this.confirm(title, lines, "Use it", window, cx, move |this, window, cx| {
                    crate::ui::release_keys(&this.settings, cx);
                    this.settings.use_profile(profile);
                    this.settings_changed(window, cx);
                });
            });
        })
        .detach();
    }

    pub fn reset_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = vec!["Favorites, recent folders and saved searches stay.".to_owned()];
        let title = "Go back to the original settings?".to_owned();
        self.confirm(title, lines, "Reset", window, cx, |this, window, cx| {
            crate::ui::release_keys(&this.settings, cx);
            this.settings.use_profile(Settings::default());
            this.settings_changed(window, cx);
        });
    }

    fn set_language(&mut self, language: Language, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.language = language;
        language::set(language);
        crate::direction::set(self.settings.right_to_left, cx);
        let page = [
            (&self.page.profile_name, PROFILE_HINT),
            (&self.page.button_name, NAME_HINT),
            (&self.page.button_program, PROGRAM_HINT),
        ];
        for (input, hint) in self.hints().into_iter().chain(page) {
            input.update(cx, |input, cx| input.set_placeholder(tr(hint), window, cx));
        }
    }

    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::ui::bind_keys(&self.settings, cx);
        self.set_language(self.settings.language, window, cx);
        self.apply_theme(window, cx);
        self.rearrange_all(cx);
        self.save(cx);
    }

    fn add_button(&mut self, cx: &mut Context<Self>) {
        let name = self.page.button_name.read(cx).value().trim().to_owned();
        let mut parts = split_command(&self.page.button_program.read(cx).value()).into_iter();
        let taken = self.settings.buttons.iter().any(|other| other.name == name);
        let Some(program) = parts.next().filter(|_| !name.is_empty() && !taken) else {
            self.message = Some("Give the button a new name and a program.".into());
            cx.notify();
            return;
        };
        let custom = CustomButton {
            name,
            program,
            arguments: parts.collect(),
            confirmed: false,
        };
        self.set(cx, |settings| {
            settings.toolbar.push(custom.id());
            settings.buttons.push(custom);
        });
    }

    // ---- Drawing ----

    fn choice<T: PartialEq + Copy + 'static>(
        &self,
        name: &'static str,
        options: &[(&'static str, T)],
        current: T,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        let apply = Arc::new(apply);
        let buttons = options.iter().enumerate().map(|(index, &(label, value))| {
            let (on, apply) = (value == current, apply.clone());
            button((name, index), label, cx)
                .role(Role::RadioButton)
                .aria_selected(on)
                .px_3()
                .h(px(28.))
                .text_sm()
                .when(on, |button| {
                    button
                        .bg(cx.theme().list_active)
                        .border_color(cx.theme().primary)
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    apply(this, value, window, cx);
                    this.save(cx);
                    cx.notify();
                }))
                .child(tr(label))
        });
        div().row().gap_1().children(buttons.collect::<Vec<_>>())
    }

    fn switch(
        &self,
        name: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Settings, bool) + 'static,
    ) -> Div {
        self.choice(
            name,
            &[("Off", false), ("On", true)],
            on,
            cx,
            move |this, on, _, _| apply(&mut this.settings, on),
        )
    }

    fn text_button(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
        button(id, label, cx)
            .px_3()
            .h(px(30.))
            .text_sm()
            .border_color(cx.theme().border)
            .child(tr(label))
    }

    fn chip(&self, id: gpui::ElementId, entry: &str, cx: &App) -> Option<Stateful<Div>> {
        let (glyph, label) = match tool(entry, &self.settings.buttons)? {
            Tool::Separator => (Some("\u{e76f}"), "Separator".to_owned()),
            Tool::Command(command) => (command_icon(command), command.title().to_owned()),
            Tool::Custom(_, custom) => (Some("\u{e945}"), custom.name.clone()),
        };
        Some(
            div()
                .id(id)
                .row()
                .items_center()
                .gap_2()
                .h(px(30.))
                .px_2()
                .text_sm()
                .rounded(px(6.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .cursor_grab()
                .children(glyph.map(icon))
                .child(tr(label)),
        )
    }

    fn render_toolbar_editor(&self, cx: &mut Context<Self>) -> Div {
        let ring = cx.theme().ring;
        let shown = self.settings.toolbar.iter().enumerate();
        let chips: Vec<_> = shown
            .filter_map(|(at, id)| {
                let dragged = DraggedTool {
                    id: id.clone(),
                    from: Some(at),
                };
                let chip = self.chip(("tool", at).into(), id, cx)?;
                Some(
                    chip.debug_selector(|| format!("tool-{at}"))
                        .on_drag(dragged, |tool, _, _, cx| {
                            let label = tool.id.clone().into();
                            cx.new(|_| Label(label))
                        })
                        .drag_over::<DraggedTool>(move |style, _, _, _| style.border_color(ring))
                        .on_drop(cx.listener(move |this, dropped: &DraggedTool, _, cx| {
                            cx.stop_propagation();
                            let dropped = dropped.clone();
                            this.set(cx, |settings| {
                                place_tool(&mut settings.toolbar, dropped.id, dropped.from, at);
                            });
                        }))
                        .child(
                            button(("remove-tool", at), "Remove", cx)
                                .size(px(18.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.set(cx, |settings| {
                                        let id = settings.toolbar.remove(at);
                                        settings.buttons.retain(|button| button.id() != id);
                                    });
                                }))
                                .child(icon("\u{e711}").text_size(px(8.))),
                        ),
                )
            })
            .collect();
        let others = Command::ALL.iter().map(|command| command.id());
        let others = others.filter(|id| !self.settings.toolbar.iter().any(|shown| shown == id));
        let available: Vec<_> = std::iter::once(SEPARATOR)
            .chain(others)
            .enumerate()
            .filter_map(|(at, id)| {
                let dragged = DraggedTool {
                    id: id.to_owned(),
                    from: None,
                };
                let chip = self.chip(("other-tool", at).into(), id, cx)?;
                Some(
                    chip.on_drag(dragged, |tool, _, _, cx| {
                        let label = tool.id.clone().into();
                        cx.new(|_| Label(label))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set(cx, |settings| settings.toolbar.push(id.to_owned()));
                    })),
                )
            })
            .collect();
        let area = |id: &'static str| {
            div()
                .id(id)
                .row()
                .flex_wrap()
                .gap_1()
                .p_2()
                .rounded(px(6.))
                .border_1()
                .border_color(cx.theme().border)
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                area("shown-tools")
                    .min_h(px(48.))
                    .drag_over::<DraggedTool>(move |style, _, _, _| style.border_color(ring))
                    .on_drop(cx.listener(|this, dropped: &DraggedTool, _, cx| {
                        let dropped = dropped.clone();
                        this.set(cx, |settings| {
                            let end = settings.toolbar.len();
                            place_tool(&mut settings.toolbar, dropped.id, dropped.from, end);
                        });
                    }))
                    .children(chips),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(
                        "Drag to arrange. Click or drag one from below to add it.",
                    )),
            )
            .child(
                area("other-tools")
                    .max_h(px(170.))
                    .overflow_y_scroll()
                    .drag_over::<DraggedTool>(move |style, _, _, _| style.border_color(ring))
                    // Dragging an entry out of the toolbar removes it.
                    .on_drop(cx.listener(|this, dropped: &DraggedTool, _, cx| {
                        if let Some(from) = dropped.from {
                            this.set(cx, |settings| drop(settings.toolbar.remove(from)));
                        }
                    }))
                    .children(available),
            )
    }

    pub fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = &self.settings;
        let muted = cx.theme().muted_foreground;
        let themes = [
            ("Windows", ThemeChoice::System),
            ("Light", ThemeChoice::Light),
            ("Dark", ThemeChoice::Dark),
        ];
        // In their own letters, so that everybody finds the way back.
        let languages = [
            ("English", Language::English),
            ("සිංහල", Language::Sinhala),
            ("தமிழ்", Language::Tamil),
        ];
        let sizes = [
            ("Small", ToolSize::Small),
            ("Medium", ToolSize::Medium),
            ("Large", ToolSize::Large),
        ];
        let rows = [
            ("Compact", Density::Compact),
            ("Comfortable", Density::Comfortable),
        ];
        let profiles = self.page.profiles.iter().enumerate().map(|(at, name)| {
            let file = self.profiles_folder().join(format!("{name}.toml"));
            button(("profile", at), name.clone(), cx)
                .px_3()
                .h(px(30.))
                .text_sm()
                .border_color(cx.theme().border)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.import_profile(file.clone(), window, cx);
                }))
                .child(name.clone())
        });
        let profiles: Vec<_> = profiles.collect();
        let folders = match settings.search_folders.len() {
            0 => tr("All local drives").to_string(),
            _ => settings
                .search_folders
                .iter()
                .map(|folder| folder.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        };
        let opacity = format!("{} %", settings.translucency);
        div()
            .id("settings")
            .debug_selector(|| "settings".to_owned())
            .flex()
            .flex_col()
            .min_h_0()
            .px_5()
            .pb_5()
            .overflow_y_scroll()
            .child(section("Appearance"))
            .child(row(
                "Language",
                self.choice(
                    "language",
                    &languages,
                    settings.language,
                    cx,
                    |this, language, window, cx| this.set_language(language, window, cx),
                ),
            ))
            .child(row(
                "Read from right to left",
                self.choice(
                    "direction",
                    &[("Off", false), ("On", true)],
                    settings.right_to_left,
                    cx,
                    |this, on, _, cx| {
                        this.settings.right_to_left = on;
                        crate::direction::set(on, cx);
                    },
                ),
            ))
            .child(row(
                "Theme",
                self.choice(
                    "theme",
                    &themes,
                    settings.theme,
                    cx,
                    |this, theme, window, cx| {
                        this.set_theme(theme, window, cx);
                    },
                ),
            ))
            .child(row(
                "Rows",
                self.choice(
                    "rows",
                    &rows,
                    settings.density,
                    cx,
                    |this, density, _, _| {
                        this.settings.density = density;
                    },
                ),
            ))
            .child(row(
                "Translucency (0 switches it off)",
                div()
                    .row()
                    .items_center()
                    .gap_3()
                    .child(div().text_sm().text_color(muted).child(opacity))
                    .child(
                        div()
                            .w(px(200.))
                            .child(Slider::new(&self.page.translucency)),
                    ),
            ))
            .child(row(
                "Thumbnails",
                self.switch(
                    "thumbnails",
                    settings.show_thumbnails,
                    cx,
                    |settings, on| {
                        settings.show_thumbnails = on;
                    },
                ),
            ))
            .child(row(
                "File extensions",
                self.switch(
                    "extensions",
                    settings.show_extensions,
                    cx,
                    |settings, on| {
                        settings.show_extensions = on;
                    },
                ),
            ))
            .child(section("Toolbar"))
            .child(row(
                "Size",
                self.choice(
                    "size",
                    &sizes,
                    settings.toolbar_size,
                    cx,
                    |this, size, _, _| {
                        this.settings.toolbar_size = size;
                    },
                ),
            ))
            .child(row(
                "Position",
                self.choice(
                    "position",
                    &[("Top", Place::Top), ("Bottom", Place::Bottom)],
                    settings.toolbar_place,
                    cx,
                    |this, place, _, _| this.settings.toolbar_place = place,
                ),
            ))
            .child(row(
                "Text beside the icons",
                self.switch("labels", settings.toolbar_labels, cx, |settings, on| {
                    settings.toolbar_labels = on;
                }),
            ))
            .child(row(
                "Everything in one row",
                self.switch("single-row", settings.single_row, cx, |settings, on| {
                    settings.single_row = on;
                }),
            ))
            .child(row(
                "Extra buttons for the selected files",
                self.switch("smart", settings.smart_toolbar, cx, |settings, on| {
                    settings.smart_toolbar = on;
                }),
            ))
            .child(self.render_toolbar_editor(cx))
            .child(section("Own button"))
            .child(
                div()
                    .row()
                    .gap_2()
                    .child(div().w(px(160.)).child(Input::new(&self.page.button_name)))
                    .child(div().flex_1().child(Input::new(&self.page.button_program)))
                    .child(
                        Self::text_button("add-button", "Add", cx)
                            .on_click(cx.listener(|this, _, _, cx| this.add_button(cx))),
                    ),
            )
            .child(section("Copying and searching"))
            .child(row(
                "Compare every copy with its original",
                self.switch("verify", settings.verify_copies, cx, |settings, on| {
                    settings.verify_copies = on;
                }),
            ))
            .child(row(
                "Instant search covers",
                div().text_sm().text_color(muted).child(folders),
            ))
            .child(row(
                "Look for a new version at every start (asks GitHub)",
                self.switch("updates", settings.check_updates, cx, |settings, on| {
                    settings.check_updates = on;
                }),
            ))
            .child(section("Profiles"))
            .child(
                div()
                    .row()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.page.profile_name)))
                    .child(
                        Self::text_button("save-profile", "Save", cx)
                            .debug_selector(|| "save-profile".to_owned())
                            .on_click(cx.listener(|this, _, _, cx| this.save_profile(cx))),
                    )
                    .child(
                        Self::text_button("export-profile", "Export to this folder", cx)
                            .on_click(cx.listener(|this, _, _, cx| this.export_profile(cx))),
                    )
                    .child(Self::text_button("reset", "Reset", cx).on_click(
                        cx.listener(|this, _, window, cx| this.reset_settings(window, cx)),
                    )),
            )
            .child(div().pt_2().row().flex_wrap().gap_1().children(profiles))
            .child(div().pt_1().text_xs().text_color(muted).child(tr(
                "To import a profile, select its file and run \"Import the selected profile\".",
            )))
            .into_any_element()
    }
}

fn toml_text(settings: &Settings) -> Result<String, String> {
    settings.to_text().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_move_before_the_place_where_they_are_dropped() {
        let list = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let mut toolbar = list("a b c d");
        place_tool(&mut toolbar, "a".into(), Some(0), 2);
        assert_eq!(toolbar, list("b a c d"));
        place_tool(&mut toolbar, "d".into(), Some(3), 0);
        assert_eq!(toolbar, list("d b a c"));
        place_tool(&mut toolbar, "x".into(), None, 9);
        assert_eq!(toolbar, list("d b a c x"));
        place_tool(&mut toolbar, "b".into(), Some(1), 1);
        assert_eq!(toolbar, list("d b a c x"));
    }

    #[test]
    fn command_lines_are_split_at_spaces_outside_quotes() {
        assert_eq!(
            split_command(r#""C:\My App\a.exe" -x  "" {files}"#),
            [r"C:\My App\a.exe", "-x", "", "{files}"]
        );
    }

    #[test]
    fn profile_names_stay_inside_their_folder() {
        assert_eq!(profile_file(" Büro 1 "), Some("Büro 1.toml".into()));
        for bad in ["", "..", r"a\b", "a/b", "C:x", "a.b"] {
            assert_eq!(profile_file(bad), None, "{bad}");
        }
    }
}
