// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The settings page: look, custom buttons, search and profiles.

use std::path::PathBuf;
use std::sync::Arc;

use apilage_core::command::Command;
use apilage_core::settings::{
    Backdrop, CustomButton, FileIcons, Language, Measure, Place, Settings, SettingsFile,
    ThemeChoice, ToolSize,
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, Role, ScrollHandle, Stateful,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputState};
use gpui_component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_component::switch::Switch;

use crate::browser::{Browser, Overlay};
use crate::direction::Directed as _;
use crate::language::{self, tr};
use crate::launch;
use crate::toolbar_editor;
use crate::ui::{button, icon};

const PROFILE_HINT: &str = "Name of the profile";
const SEARCH_HINT: &str = "Search the settings";
const NAME_HINT: &str = "Name";
const PROGRAM_HINT: &str = "Program and arguments. {files} and {folder} are filled in";

pub struct SettingsPage {
    translucency: Entity<SliderState>,
    /// In the order of `Measure::ALL`.
    measures: [Entity<SliderState>; Measure::ALL.len()],
    pub search: Entity<InputState>,
    pub topic: Topic,
    /// The chosen button in the preview of the toolbar.
    pub tool: Option<usize>,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    pub profile_name: Entity<InputState>,
    pub button_name: Entity<InputState>,
    pub button_program: Entity<InputState>,
    pub profiles: Vec<String>,
    _changes: Vec<Subscription>,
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
        let search = input(SEARCH_HINT);
        let profile_name = input(PROFILE_HINT);
        let button_name = input(NAME_HINT);
        let button_program = input(PROGRAM_HINT);
        let value = settings.translucency as f32;
        let translucency = cx.new(|_| {
            let state = SliderState::new().min(0.).max(100.).step(5.);
            state.default_value(value)
        });
        let typed = cx.observe(&search, |_, _, cx| cx.notify());
        let changes = cx.subscribe_in(&translucency, window, |this, _, event, window, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            if let SliderValue::Single(value) = value {
                this.settings.translucency = value.clamp(0., 100.) as u32;
                this.apply_theme(window, cx);
            }
            if matches!(event, SliderEvent::Release(_)) {
                this.save(cx);
            }
            cx.notify();
        });
        let measures = Measure::ALL.map(|measure| {
            let (least, most, step) = measure.range();
            let value = measure.get(settings) as f32;
            cx.new(|_| {
                let state = SliderState::new().min(least as f32).max(most as f32);
                state.step(step as f32).default_value(value)
            })
        });
        let mut _changes = vec![changes, typed];
        for (measure, slider) in Measure::ALL.into_iter().zip(&measures) {
            _changes.push(
                cx.subscribe_in(slider, window, move |this, _, event, window, cx| {
                    let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                    if let SliderValue::Single(value) = value {
                        measure.set(&mut this.settings, value.max(0.).round() as u32);
                        if matches!(measure, Measure::Shade | Measure::InterfaceText) {
                            this.apply_theme(window, cx);
                        }
                    }
                    if matches!(event, SliderEvent::Release(_)) {
                        this.save(cx);
                    }
                    cx.notify();
                }),
            );
        }
        Self {
            translucency,
            measures,
            search,
            topic: Topic::Look,
            tool: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            profile_name,
            button_name,
            button_program,
            profiles: Vec::new(),
            _changes,
        }
    }

    pub fn inputs(&self) -> [&Entity<InputState>; 4] {
        [
            &self.search,
            &self.profile_name,
            &self.button_name,
            &self.button_program,
        ]
    }
}

/// The settings are sorted into these, like chapters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    Look,
    Sizes,
    Files,
    Toolbar,
    Work,
    Profiles,
    About,
}

impl Topic {
    const ALL: [Self; 7] = [
        Self::Look,
        Self::Sizes,
        Self::Files,
        Self::Toolbar,
        Self::Work,
        Self::Profiles,
        Self::About,
    ];

    const fn title(self) -> &'static str {
        match self {
            Self::Look => "Appearance",
            Self::Sizes => "Text and spacing",
            Self::Files => "Files and folders",
            Self::Toolbar => "Toolbar",
            Self::Work => "Copy and search",
            Self::Profiles => "Profiles",
            Self::About => "About and updates",
        }
    }

    const fn glyph(self) -> &'static str {
        match self {
            Self::Look => "\u{e790}",
            Self::Sizes => "\u{e8d2}",
            Self::Files => "\u{e8b7}",
            Self::Toolbar => "\u{e90f}",
            Self::Work => "\u{e8c8}",
            Self::Profiles => "\u{e77b}",
            Self::About => "\u{e946}",
        }
    }
}

impl Browser {
    fn profiles_folder(&self) -> PathBuf {
        self.data_folder.join("Profiles")
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = Overlay::Settings;
        self.page.search.update(cx, |search, cx| {
            search.set_value("", window, cx);
            search.focus(window, cx);
        });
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
    pub fn set(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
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
                        1 => "APILAGEFile profile.toml".to_owned(),
                        number => format!("APILAGEFile profile ({number}).toml"),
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

    pub fn set_language(
        &mut self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.language = language;
        language::set(language);
        crate::direction::set(self.settings.right_to_left, cx);
        let page = [
            (&self.page.search, SEARCH_HINT),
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
        let strength = self.settings.translucency as f32;
        self.page
            .translucency
            .update(cx, |slider, cx| slider.set_value(strength, window, cx));
        self.show_sizes(window, cx);
        self.apply_theme(window, cx);
        self.rearrange_all(cx);
        self.save(cx);
    }

    /// Moves the sliders to the sizes that were changed in another way.
    pub fn show_sizes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (measure, slider) in Measure::ALL.into_iter().zip(&self.page.measures) {
            let value = measure.get(&self.settings) as f32;
            slider.update(cx, |slider, cx| slider.set_value(value, window, cx));
        }
        cx.notify();
    }

    fn measure(&self, measure: Measure, title: &str, unit: &str, cx: &App) -> Div {
        let at = Measure::ALL.iter().position(|other| *other == measure);
        let slider = &self.page.measures[at.unwrap_or(0)];
        let value = measure.get(&self.settings);
        div()
            .row()
            .items_center()
            .gap_3()
            .child(
                div()
                    .debug_selector(move || format!("measure-{measure:?}"))
                    .w(px(180.))
                    .child(Slider::new(slider).accessibility_label(tr(title.to_owned()))),
            )
            .child(
                div()
                    .w(px(52.))
                    .text_end()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{value} {unit}").trim_end().to_owned()),
            )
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

    pub fn choice<T: PartialEq + Copy + 'static>(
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

    pub fn switch(
        &self,
        name: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) -> Switch {
        let browser = cx.entity();
        Switch::new(name)
            .checked(on)
            .on_change(move |on, window, cx| {
                browser.update(cx, |this, cx| {
                    apply(this, *on, window, cx);
                    this.save(cx);
                    cx.notify();
                });
            })
    }

    pub fn text_button(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
        button(id, label, cx)
            .px_3()
            .h(px(30.))
            .text_sm()
            .border_color(cx.theme().border)
            .child(tr(label))
    }

    /// The rows of one topic, or of every topic while something is searched.
    fn settings_rows(&self, cx: &mut Context<Self>) -> Vec<(Topic, AnyElement)> {
        let settings = &self.settings;
        let muted = cx.theme().muted_foreground;
        let query = self.page.search.read(cx).value().to_lowercase();
        let topic = self.page.topic;
        let wanted = |of: Topic, title: &'static str, about: &'static str| {
            if query.trim().is_empty() {
                return of == topic;
            }
            // The English words still work, as in the command palette.
            let text = [title, about, of.title()].map(|text| format!("{text} {}", tr(text)));
            let text = text.join(" ").to_lowercase();
            query.split_whitespace().all(|word| text.contains(word))
        };
        let mut rows: Vec<(Topic, AnyElement)> = Vec::new();
        // The control is only made for rows that are shown.
        macro_rules! row {
            ($topic:expr, $glyph:literal, $title:literal, $about:literal, $control:expr) => {
                if wanted($topic, $title, $about) {
                    let control = $control;
                    let row = self.setting($glyph, $title, $about, control, cx);
                    rows.push(($topic, row.into_any_element()));
                }
            };
        }
        // In their own letters, so that everybody finds the way back.
        let languages = [
            ("English", Language::English),
            ("සිංහල", Language::Sinhala),
            ("தமிழ்", Language::Tamil),
        ];

        // ---- Look ----
        row!(
            Topic::Look,
            "\u{e790}",
            "Theme",
            "Light, dark, or the same as Windows.",
            self.choice(
                "theme",
                &[
                    ("Windows", ThemeChoice::System),
                    ("Light", ThemeChoice::Light),
                    ("Dark", ThemeChoice::Dark),
                ],
                settings.theme,
                cx,
                |this, theme, window, cx| this.set_theme(theme, window, cx),
            )
        );
        row!(
            Topic::Look,
            "\u{f2b7}",
            "Language",
            "Names of files are never translated.",
            self.choice(
                "language",
                &languages,
                settings.language,
                cx,
                |this, language, window, cx| this.set_language(language, window, cx),
            )
        );
        row!(
            Topic::Look,
            "\u{e81e}",
            "Window material",
            "Acrylic blurs what is behind the window, if Windows can. Clear shows it without blur. Wallpaper blurs your desktop picture. Mica has only a hint of it.",
            self.choice(
                "backdrop",
                &[
                    ("Acrylic", Backdrop::Acrylic),
                    ("Clear", Backdrop::Clear),
                    ("Wallpaper", Backdrop::Wallpaper),
                    ("Mica", Backdrop::Mica),
                    ("Solid", Backdrop::Solid),
                ],
                settings.backdrop,
                cx,
                |this, backdrop, window, cx| {
                    this.settings.backdrop = backdrop;
                    this.apply_theme(window, cx);
                },
            )
        );
        if settings.backdrop != Backdrop::Solid
            && topic == Topic::Look
            && query.trim().is_empty()
            && let Some(why) = self.conditions.why_solid()
        {
            let open = Self::text_button("windows-colors", "Open Windows settings", cx).on_click(
                cx.listener(|this, _, _, cx| {
                    this.start("Cannot open the settings", cx, launch::color_settings);
                }),
            );
            let note = div()
                .row()
                .flex_none()
                .items_center()
                .gap_4()
                .px_4()
                .py_2()
                .rounded(px(6.))
                .border_1()
                .border_color(cx.theme().warning)
                .child(icon("\u{e7ba}").text_size(px(18.)))
                .child(div().flex_1().min_w_0().text_sm().child(tr(why)))
                .child(open);
            rows.push((Topic::Look, note.into_any_element()));
        }
        if settings.backdrop != Backdrop::Solid {
            row!(
                Topic::Look,
                "\u{e7b3}",
                "See-through strength",
                "Left is solid, right is clearest. Above 60 %, text can be hard to read over bright pictures.",
                div()
                    .row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(180.))
                            .child(Slider::new(&self.page.translucency)),
                    )
                    .child(
                        div()
                            .w(px(44.))
                            .text_end()
                            .text_sm()
                            .text_color(muted)
                            .child(format!("{} %", settings.translucency)),
                    )
            );
            row!(
                Topic::Look,
                "\u{e8a4}",
                "See-through file list",
                "Off keeps the list solid, and only the frame around it see-through.",
                self.switch(
                    "clear-list",
                    settings.clear_list,
                    cx,
                    |this, on, window, cx| {
                        this.settings.clear_list = on;
                        this.apply_theme(window, cx);
                    }
                )
            );
        }
        row!(
            Topic::Look,
            "\u{e793}",
            "Background in the dark theme",
            "Left is black, right is a lighter gray.",
            self.measure(Measure::Shade, "Background in the dark theme", "", cx)
        );
        row!(
            Topic::Look,
            "\u{e8a5}",
            "Icons of files",
            "Of the program that opens them, or a page in the color of the type.",
            self.choice(
                "file-icons",
                &[
                    ("Programs", FileIcons::Programs),
                    ("Colored pages", FileIcons::Drawn),
                ],
                settings.file_icons,
                cx,
                |this, icons, _, _| this.settings.file_icons = icons,
            )
        );
        row!(
            Topic::Look,
            "\u{ecaa}",
            "Program on thumbnails",
            "Its icon stands in the corner of every picture in the grid.",
            self.switch("badge", settings.program_badge, cx, |this, on, _, _| {
                this.settings.program_badge = on;
            })
        );
        row!(
            Topic::Look,
            "\u{e8ab}",
            "Read from right to left",
            "Mirrors the window, for languages such as Arabic and Hebrew.",
            self.switch(
                "direction",
                settings.right_to_left,
                cx,
                |this, on, _, cx| {
                    this.settings.right_to_left = on;
                    crate::direction::set(on, cx);
                }
            )
        );

        // ---- Text and spacing ----
        row!(
            Topic::Sizes,
            "\u{e8cb}",
            "Row height",
            "Compact rows show more files at once.",
            self.choice(
                "rows",
                &[("Compact", true), ("Comfortable", false)],
                settings.is_compact(),
                cx,
                |this, compact, window, cx| {
                    this.settings.set_compact(compact);
                    this.show_sizes(window, cx);
                },
            )
        );
        row!(
            Topic::Sizes,
            "\u{e8d2}",
            "Text of files and folders",
            "Names in every view. Dates and sizes are a little smaller.",
            self.measure(Measure::FileText, "Text of files and folders", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e8d2}",
            "Text of the sidebar",
            "Its pictures grow with it.",
            self.measure(Measure::SidebarText, "Text of the sidebar", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e8d2}",
            "Text of everything else",
            "Menus, toolbar, dialogs and settings.",
            self.measure(Measure::InterfaceText, "Text of everything else", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e8b9}",
            "Icons in lists",
            "In the details, list and column views.",
            self.measure(Measure::ListIcon, "Icons in lists", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e8cb}",
            "Space between rows",
            "In the details, list and column views.",
            self.measure(Measure::RowSpacing, "Space between rows", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e90c}",
            "Space in the sidebar",
            "Between its lines.",
            self.measure(Measure::SidebarSpacing, "Space in the sidebar", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e80a}",
            "Pictures in the grid",
            "Of medium icons. The larger ones follow.",
            self.measure(Measure::GridPicture, "Pictures in the grid", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{f0e2}",
            "Space in the grid",
            "Between the pictures.",
            self.measure(Measure::GridSpacing, "Space in the grid", "px", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e8a4}",
            "Lines for a name in the grid",
            "Longer names end with dots.",
            self.measure(Measure::NameLines, "Lines for a name in the grid", "", cx)
        );
        row!(
            Topic::Sizes,
            "\u{e777}",
            "Original sizes",
            "Only what is on this page, and the background.",
            Self::text_button("reset-sizes", "Reset", cx).on_click(cx.listener(
                |this, _, window, cx| {
                    let usual = Settings::default();
                    for measure in Measure::ALL {
                        measure.set(&mut this.settings, measure.get(&usual));
                    }
                    this.show_sizes(window, cx);
                    this.apply_theme(window, cx);
                    this.save(cx);
                }
            ))
        );

        // ---- Files ----
        row!(
            Topic::Files,
            "\u{e91b}",
            "Thumbnails",
            "Small pictures instead of symbols. Never downloads files from the cloud.",
            self.switch(
                "thumbnails",
                settings.show_thumbnails,
                cx,
                |this, on, _, _| {
                    this.settings.show_thumbnails = on;
                }
            )
        );
        row!(
            Topic::Files,
            "\u{e8a5}",
            "File extensions",
            "Shows the ending of a name, such as .pdf.",
            self.switch(
                "extensions",
                settings.show_extensions,
                cx,
                |this, on, _, _| {
                    this.settings.show_extensions = on;
                }
            )
        );
        row!(
            Topic::Files,
            "\u{ed1a}",
            "Hidden files",
            "Shows files that Windows or a program has hidden.",
            self.switch("hidden", settings.show_hidden, cx, |this, on, _, cx| {
                this.settings.show_hidden = on;
                this.rearrange_all(cx);
            })
        );
        row!(
            Topic::Files,
            "\u{e8a1}",
            "Preview pane",
            "Shows the selected file and its details beside the list.",
            self.switch("preview", settings.show_preview, cx, |this, on, _, _| {
                this.settings.show_preview = on;
            })
        );

        // ---- Toolbar ----
        row!(
            Topic::Toolbar,
            "\u{e8e9}",
            "Size of the buttons",
            "Large buttons are easier to touch.",
            self.choice(
                "size",
                &[
                    ("Small", ToolSize::Small),
                    ("Medium", ToolSize::Medium),
                    ("Large", ToolSize::Large),
                ],
                settings.toolbar_size,
                cx,
                |this, size, _, _| this.settings.toolbar_size = size,
            )
        );
        row!(
            Topic::Toolbar,
            "\u{e90e}",
            "Position",
            "Above or below the files.",
            self.choice(
                "position",
                &[("Top", Place::Top), ("Bottom", Place::Bottom)],
                settings.toolbar_place,
                cx,
                |this, place, _, _| this.settings.toolbar_place = place,
            )
        );
        row!(
            Topic::Toolbar,
            "\u{e8d2}",
            "Text beside the icons",
            "Names every button.",
            self.switch("labels", settings.toolbar_labels, cx, |this, on, _, _| {
                this.settings.toolbar_labels = on;
            })
        );
        row!(
            Topic::Toolbar,
            "\u{e76f}",
            "Everything in one row",
            "Puts the buttons beside the path.",
            self.switch("single-row", settings.single_row, cx, |this, on, _, _| {
                this.settings.single_row = on;
            })
        );
        row!(
            Topic::Toolbar,
            "\u{e945}",
            "Buttons that come when they are useful",
            "Such as \"Eject\" on a USB drive, or \"Extract\" for an archive. Your own buttons always stay, and are faint while they have no purpose.",
            self.switch("smart", settings.smart_toolbar, cx, |this, on, _, _| {
                this.settings.smart_toolbar = on;
            })
        );
        let editor = wanted(Topic::Toolbar, toolbar_editor::TITLE, toolbar_editor::ABOUT);
        if editor || self.finds_tools(&query) {
            // Found by the name of a button, only the switches that fit are shown.
            let editor = self.render_toolbar_editor(if editor { "" } else { &query }, cx);
            rows.push((Topic::Toolbar, editor.into_any_element()));
        }
        if wanted(Topic::Toolbar, "Own button", "Starts a program.") {
            let fields = div()
                .row()
                .gap_2()
                .child(div().w(px(150.)).child(Input::new(&self.page.button_name)))
                .child(div().flex_1().child(Input::new(&self.page.button_program)))
                .child(
                    Self::text_button("add-button", "Add", cx)
                        .on_click(cx.listener(|this, _, _, cx| this.add_button(cx))),
                );
            let block = self
                .block("Own button", "Starts a program.", cx)
                .child(fields);
            rows.push((Topic::Toolbar, block.into_any_element()));
        }

        // ---- Copying and searching ----
        row!(
            Topic::Work,
            "\u{e73e}",
            "Compare every copy with its original",
            "Safer, but copying takes longer.",
            self.switch("verify", settings.verify_copies, cx, |this, on, _, _| {
                this.settings.verify_copies = on;
            })
        );
        row!(
            Topic::Work,
            "\u{e721}",
            "Instant search covers",
            "These places are searched without waiting.",
            div()
                .max_w(px(260.))
                .truncate()
                .text_sm()
                .text_color(muted)
                .child(match settings.search_folders.len() {
                    0 => tr("All local drives"),
                    _ => settings
                        .search_folders
                        .iter()
                        .map(|folder| folder.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                        .into(),
                })
        );

        row!(
            Topic::Work,
            "\u{e7e8}",
            "Keep running after the last window is closed",
            "The next window opens at once, and searching knows every change. An icon beside the clock opens it, or ends the program.",
            self.switch(
                "keep-running",
                settings.keep_running,
                cx,
                |this, on, _, _| {
                    this.settings.keep_running = on;
                }
            )
        );

        // ---- Profiles ----
        if wanted(
            Topic::Profiles,
            "Save the look and the shortcuts",
            "Folders and searches are not part of a profile.",
        ) {
            let fields = div()
                .row()
                .gap_2()
                .child(div().flex_1().child(Input::new(&self.page.profile_name)))
                .child(
                    Self::text_button("save-profile", "Save", cx)
                        .debug_selector(|| "save-profile".to_owned())
                        .on_click(cx.listener(|this, _, _, cx| this.save_profile(cx))),
                )
                .child(
                    Self::text_button("export-profile", "Export to this folder", cx).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.run(Command::ExportProfile, window, cx);
                        }),
                    ),
                );
            let saved = self.page.profiles.iter().enumerate().map(|(at, name)| {
                let file = self.profiles_folder().join(format!("{name}.toml"));
                button(("profile", at), name.clone(), cx)
                    .px_3()
                    .h(px(30.))
                    .gap_2()
                    .text_sm()
                    .border_color(cx.theme().border)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.import_profile(file.clone(), window, cx);
                    }))
                    .child(icon("\u{e77b}"))
                    .child(name.clone())
            });
            let saved: Vec<_> = saved.collect();
            let hint =
                "To import a profile, select its file and run \"Import the selected profile\".";
            let block = self
                .block(
                    "Save the look and the shortcuts",
                    "Folders and searches are not part of a profile.",
                    cx,
                )
                .child(fields)
                .when(!saved.is_empty(), |block| {
                    block.child(div().row().flex_wrap().gap_2().children(saved))
                })
                .child(div().text_xs().text_color(muted).child(tr(hint)));
            rows.push((Topic::Profiles, block.into_any_element()));
        }
        row!(
            Topic::Profiles,
            "\u{e777}",
            "Original settings",
            "Favorites, recent folders and saved searches stay.",
            Self::text_button("reset", "Reset", cx)
                .on_click(cx.listener(|this, _, window, cx| this.reset_settings(window, cx)))
        );

        // ---- About ----
        row!(
            Topic::About,
            "\u{e946}",
            "About APILAGEFile",
            "The version and the developer.",
            Self::text_button("show-about", "Show", cx)
                .on_click(cx.listener(|this, _, window, cx| this.run(Command::About, window, cx)))
        );
        row!(
            Topic::About,
            "\u{e895}",
            "Look for a new version at every start",
            "Asks GitHub. Nothing about you or your files is sent.",
            self.switch("updates", settings.check_updates, cx, |this, on, _, _| {
                this.settings.check_updates = on;
            })
        );
        rows
    }

    /// One setting: what it is, what it does, and the control at the end of the line.
    fn setting(
        &self,
        glyph: &'static str,
        title: &'static str,
        about: &'static str,
        control: impl IntoElement,
        cx: &App,
    ) -> Div {
        div()
            .row()
            .flex_none()
            .items_center()
            .gap_4()
            .min_h(px(60.))
            .px_4()
            .py_2()
            .rounded(px(6.))
            .bg(cx.theme().foreground.opacity(0.04))
            .child(icon(glyph).text_size(px(18.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().child(tr(title)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(about)),
                    ),
            )
            .child(div().flex_none().child(control))
    }

    /// A setting that needs the whole width below its title.
    pub fn block(&self, title: &'static str, about: &'static str, cx: &App) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_3()
            .px_4()
            .py_3()
            .rounded(px(6.))
            .bg(cx.theme().foreground.opacity(0.04))
            .child(
                div().child(div().text_sm().child(tr(title))).child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(about)),
                ),
            )
    }

    fn choose_topic(&mut self, topic: Topic, window: &mut Window, cx: &mut Context<Self>) {
        self.page.topic = topic;
        self.page.scroll.set_offset(Default::default());
        self.page
            .search
            .update(cx, |search, cx| search.set_value("", window, cx));
        cx.notify();
    }

    /// Goes to the next control, and never out of the settings.
    pub fn focus_in_settings(&self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        // More than there are controls in the window.
        for _ in 0..500 {
            match step > 0 {
                true => window.focus_next(cx),
                false => window.focus_prev(cx),
            }
            if self.page.focus.contains_focused(window, cx) {
                return;
            }
        }
    }

    pub fn render_settings(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // A narrow window has room for the symbols only.
        let narrow = window.viewport_size().width < px(760.);
        let searching = !self.page.search.read(cx).value().trim().is_empty();
        let topics = Topic::ALL.map(|topic| {
            let on = topic == self.page.topic && !searching;
            let primary = cx.theme().primary;
            button(topic.title(), topic.title(), cx)
                .debug_selector(move || format!("topic-{}", topic.title()))
                .role(Role::Tab)
                .aria_selected(on)
                .relative()
                .anchored_at_start()
                .h(px(38.))
                .px_3()
                .gap_3()
                .text_sm()
                .when(on, |tab| {
                    tab.bg(cx.theme().list_hover).child(
                        div()
                            .absolute()
                            .at_start(px(0.))
                            .top(px(10.))
                            .w(px(3.))
                            .h(px(16.))
                            .rounded(px(2.))
                            .bg(primary),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_topic(topic, window, cx);
                }))
                .child(icon(topic.glyph()).text_size(px(16.)))
                .when(!narrow, |tab| {
                    tab.child(div().min_w_0().truncate().child(tr(topic.title())))
                })
        });
        let mut shown: Vec<AnyElement> = Vec::new();
        let mut last = None;
        for (topic, row) in self.settings_rows(cx) {
            if last != Some(topic) {
                last = Some(topic);
                shown.push(
                    div()
                        .flex_none()
                        .pb_1()
                        .when(shown.len() > 1, |title| title.pt_3())
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr(topic.title()))
                        .into_any_element(),
                );
            }
            shown.push(row);
        }
        if shown.is_empty() {
            let text = div().p_4().text_color(cx.theme().muted_foreground);
            shown.push(text.child(tr("No setting matches.")).into_any_element());
        }
        div()
            .debug_selector(|| "settings".to_owned())
            .track_focus(&self.page.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(
                div()
                    .row()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .row()
                            .flex_none()
                            .items_center()
                            .gap_3()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icon("\u{e713}").font_weight(FontWeight::NORMAL))
                            .child(tr("Settings")),
                    )
                    .child(
                        div()
                            .row()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .w(px(if narrow { 180. } else { 280. }))
                                    .child(Input::new(&self.page.search).cleanable(true)),
                            )
                            .child(
                                button("close-settings", "Close", cx)
                                    .size(px(32.))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss(window, cx);
                                    }))
                                    .child(icon("\u{e711}").text_size(px(12.))),
                            ),
                    ),
            )
            .child(
                div()
                    .row()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("topics")
                            .role(Role::TabList)
                            .flex()
                            .flex_none()
                            .flex_col()
                            .gap_1()
                            .p_3()
                            .w(px(if narrow { 68. } else { 210. }))
                            .line_at_end()
                            .border_color(cx.theme().border)
                            .children(topics),
                    )
                    .child(
                        div()
                            .id("settings")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_4()
                            .overflow_y_scroll()
                            .track_scroll(&self.page.scroll)
                            .children(shown),
                    ),
            )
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
