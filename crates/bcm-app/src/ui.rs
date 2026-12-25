// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Draws the main window. Nothing here may touch the disk, the network or the shell.

use std::ops::Range;
use std::path::{Path, PathBuf};

use bcm_core::category::Category;
use bcm_core::command::Command;
use bcm_core::marks::Mark;
use bcm_core::settings::{Column, Density, Place as ToolPlace, Settings, SortKey, ViewMode};
use bcm_fs::entry::{CloudState, Entry};
use bcm_fs::places::{DriveKind, LINUX};
use gpui::{
    Action, AnyElement, App, Context, Div, ExternalPaths, Hsla, ImageSource, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, NavigationDirection, ObjectFit,
    Pixels, Role, SharedString, Stateful, Window, actions, div, img, prelude::*, px, relative,
    transparent_black, uniform_list,
};
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, TitleBar};

use crate::browser::{Browser, Overlay};
use crate::context::About;
use crate::direction::{self, Directed as _, from_start, onward};
use crate::drag::Dragged;
use crate::format;
use crate::group::{Row, Rows};
use crate::home::{bar, drive_glyph, folder_look, fullness, home, is_home, known_look};
use crate::language::tr;
use crate::marks::{dot, signs};
use crate::remote::is_remote;
use crate::repository::letter_color;
use crate::tab::{LoadState, Pick, name_of};

/// Runs a command from the registry.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = bcm_files, no_json)]
pub struct Run(pub Command);

actions!(
    bcm_files,
    [PaletteUp, PaletteDown, Dismiss, FocusNext, FocusPrevious]
);

const ICON_FONT: &str = "Segoe Fluent Icons";
pub const FOLDER: &str = "\u{e8b7}";
const DOCUMENT: &str = "\u{e8a5}";
pub const DRIVE: &str = "\u{eda2}";
pub const NETWORK_DRIVE: &str = "\u{e8ce}";
pub const LINUX_SYSTEM: &str = "\u{e756}";
pub const CLOUD: &str = "\u{e753}";
pub const PHONE: &str = "\u{e8ea}";
const CHECK: &str = "\u{e73e}";
const KEPT: &str = "\u{e930}";
pub const STAR: &str = "\u{e734}";
pub const CLOCK: &str = "\u{e81c}";
const ADD: &str = "\u{e710}";
const CLOSE: &str = "\u{e711}";
const HOUSE: &str = "\u{e80f}";
const RIGHT: &str = "\u{e76c}";
pub const DOWN: &str = "\u{e70d}";

const LIST_WIDTH: f32 = 280.;
const GRID_WIDTH: f32 = 132.;
const GRID_HEIGHT: f32 = 128.;
const PICTURE_SIZE: f32 = 88.;
const RECENT_SHOWN: usize = 5;

pub fn bind_keys(settings: &Settings, cx: &mut App) {
    let mut bindings = vec![
        KeyBinding::new("tab", FocusNext, Some("Browser")),
        KeyBinding::new("shift-tab", FocusPrevious, Some("Browser")),
        KeyBinding::new("tab", FocusNext, Some("Browser > Input")),
        KeyBinding::new("shift-tab", FocusPrevious, Some("Browser > Input")),
        KeyBinding::new("up", PaletteUp, Some("Palette > Input")),
        KeyBinding::new("down", PaletteDown, Some("Palette > Input")),
        KeyBinding::new("escape", Dismiss, Some("Browser")),
        KeyBinding::new("escape", Dismiss, Some("Browser > Input")),
    ];
    for &command in Command::ALL {
        for keys in settings.keys(command) {
            let context = gpui::KeyBindingContextPredicate::parse("Browser")
                .ok()
                .map(Into::into);
            match KeyBinding::load(&keys, Box::new(Run(command)), context, false, None, cx) {
                Ok(binding) => bindings.push(binding),
                Err(error) => tracing::warn!("shortcut for {}: {error}", command.id()),
            }
        }
    }
    cx.bind_keys(bindings);
}

/// Takes the shortcuts of commands away. Later bindings win over earlier ones.
pub fn release_keys(settings: &Settings, cx: &mut App) {
    let keys = Command::ALL
        .iter()
        .flat_map(|command| settings.keys(*command));
    let released = keys.filter_map(|keys| {
        let context = gpui::KeyBindingContextPredicate::parse("Browser").ok();
        let context = context.map(Into::into);
        KeyBinding::load(&keys, Box::new(gpui::NoAction {}), context, false, None, cx).ok()
    });
    let released: Vec<_> = released.collect();
    cx.bind_keys(released);
}

pub fn icon(glyph: &'static str) -> Div {
    div().font_family(ICON_FONT).flex_none().child(glyph)
}

pub fn command_icon(command: Command) -> Option<&'static str> {
    Some(match command {
        Command::Back if crate::direction::is_right_to_left() => "\u{e72a}",
        Command::Forward if crate::direction::is_right_to_left() => "\u{e72b}",
        Command::Back => "\u{e72b}",
        Command::Forward => "\u{e72a}",
        Command::Up => "\u{e74a}",
        Command::GoHome => HOUSE,
        Command::Refresh => "\u{e72c}",
        Command::ToggleDualPane => "\u{e89f}",
        Command::AddPane => "\u{f246}",
        Command::PaneLayout => "\u{f0e2}",
        Command::ShowWorkspaces | Command::SaveWorkspace => "\u{e8a9}",
        Command::GoToFolder => "\u{e8f0}",
        Command::ViewGallery => "\u{e91b}",
        Command::ViewColumns => "\u{ea40}",
        Command::ToggleFlat => "\u{e8a4}",
        Command::ToggleFolderSizes => "\u{e9d9}",
        Command::EjectDrive => "\u{f847}",
        Command::CommandPalette => "\u{e765}",
        Command::OpenSettings => "\u{e713}",
        Command::TogglePreview => "\u{e8a1}",
        Command::QuickPreview => "\u{e7b3}",
        Command::ToggleGroups => "\u{f168}",
        Command::ToggleHidden => "\u{ed1a}",
        Command::ToggleSidebar => "\u{e90c}",
        Command::DeletePermanently => "\u{e74d}",
        Command::KeepOnDevice => "\u{e896}",
        Command::FreeUpSpace => CLOUD,
        Command::MapDrive | Command::ConnectServer => NETWORK_DRIVE,
        Command::ShowInFolder => "\u{e838}",
        Command::ThemeLight => "\u{e706}",
        Command::ThemeDark => "\u{e708}",
        Command::Search | Command::SearchHere => "\u{e721}",
        Command::NewTab => ADD,
        Command::Filter => "\u{e71c}",
        Command::ToggleFavorite => STAR,
        Command::OpenTerminal => "\u{e756}",
        Command::ViewDetails => "\u{e8fd}",
        Command::ViewGrid => "\u{e80a}",
        Command::ViewList => "\u{ea37}",
        Command::About => "\u{e946}",
        Command::Cut => "\u{e8c6}",
        Command::Copy => "\u{e8c8}",
        Command::Paste => "\u{e77f}",
        Command::Rename => "\u{e8ac}",
        Command::Undo => "\u{e7a7}",
        Command::Redo => "\u{e7a6}",
        Command::Delete => "\u{e74d}",
        Command::SelectAll => "\u{e8b3}",
        Command::NewItem => "\u{ecc8}",
        Command::NewFolder => "\u{e8f4}",
        Command::NewFile => "\u{e8a5}",
        Command::Open => "\u{e8e5}",
        Command::OpenInNewTab => "\u{e8a7}",
        Command::OpenWith => "\u{e7ac}",
        Command::Properties => "\u{e90f}",
        Command::CopyPath => "\u{f0e3}",
        Command::ExtractHere | Command::ExtractToOtherPane => "\u{e8b5}",
        Command::Compress | Command::CompressZip | Command::CompressSevenZip => "\u{f012}",
        Command::Share => "\u{e72d}",
        Command::EditDetails => "\u{e946}",
        Command::ShowHiddenData => "\u{e8d7}",
        Command::EditMarks | Command::ShowMarked => "\u{e8ec}",
        Command::Lock | Command::ChangeLockPassword => "\u{e72e}",
        Command::LookInside => "\u{e7b3}",
        Command::Unlock => "\u{e785}",
        Command::Shred => "\u{e75c}",
        Command::TestArchive => "\u{e9d5}",
        Command::FindDuplicates => "\u{f413}",
        Command::MeasureSpace => "\u{eb05}",
        Command::CompareFolders | Command::CompareFiles => "\u{e9d9}",
        Command::ConvertImages => "\u{e91b}",
        Command::RenameWithPlugin | Command::ReportWithPlugin => "\u{ea86}",
        Command::Checksums => "\u{e928}",
        Command::CloseTab | Command::ClosePane => "\u{e711}",
        Command::SwitchPane => "\u{e8ab}",
        Command::EditPath => "\u{e70f}",
        Command::ToggleThumbnails => "\u{e8b9}",
        Command::ThemeSystem => "\u{e770}",
        Command::ContextMenu => "\u{e712}",
        Command::CopyToOtherPane => "\u{f413}",
        Command::MoveToOtherPane => "\u{e8de}",
        Command::InvertSelection => "\u{e762}",
        Command::SplitFile => "\u{e8c6}",
        Command::JoinParts => "\u{e71b}",
        Command::ShowChanges => "\u{e81c}",
        Command::VerifyCopies => "\u{e73e}",
        Command::DisconnectDrive => "\u{e8cd}",
        Command::ReconnectDrive => "\u{e8ce}",
        Command::UseAsDefault => "\u{e8fb}",
        Command::ExportProfile => "\u{ede1}",
        Command::ImportProfile => "\u{e8b5}",
        Command::CheckForUpdates => "\u{e895}",
        Command::ReportProblem => "\u{ed15}",
        _ => return None,
    })
}

pub fn category_of(entry: &Entry) -> Category {
    match entry.extension().and_then(|extension| extension.to_str()) {
        _ if entry.is_dir() => Category::Folder,
        Some(extension) => Category::of(extension),
        None => Category::Other,
    }
}

/// The yellow that everybody knows. The accent color can be red, which looks like an error.
pub fn folder_color(cx: &App) -> Hsla {
    gpui::rgb(match cx.theme().mode.is_dark() {
        true => 0xff_c83d,
        false => 0xd4_8c00,
    })
    .into()
}

/// The picture and color for a kind of file.
pub fn item_icon(entry: &Entry, cx: &App) -> (&'static str, Hsla) {
    let theme = cx.theme();
    match category_of(entry) {
        Category::Folder => ("\u{e8d5}", folder_color(cx)),
        Category::Image => ("\u{e91b}", theme.green),
        Category::Video => ("\u{e714}", theme.magenta),
        Category::Audio => ("\u{e8d6}", theme.cyan),
        Category::Document => (DOCUMENT, theme.blue),
        Category::Code => ("\u{e943}", theme.yellow),
        Category::Archive => ("\u{f012}", theme.yellow),
        Category::Program => ("\u{ecaa}", theme.muted_foreground),
        Category::Other => ("\u{e7c3}", theme.muted_foreground),
    }
}

/// A flat button with hover color, label for screen readers, and tooltip.
pub fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let label = label.into();
    let (hover, ring) = (cx.theme().list_hover, cx.theme().ring);
    let selector = label.clone();
    let label = tr(label);
    div()
        .id(id)
        .debug_selector(move || format!("button-{selector}"))
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |style| style.border_color(ring))
        .role(Role::Button)
        .aria_label(label.clone())
        .row()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

/// One line of the sidebar.
struct Place {
    section: &'static str,
    /// Position in its section, before filtering.
    index: usize,
    glyph: &'static str,
    color: Hsla,
    label: String,
    path: PathBuf,
    depth: usize,
    /// `None` for places that are not in the tree.
    expanded: Option<bool>,
    /// The used part of a drive from zero to one, whether it is almost full, and the free
    /// space in words: short, and with the size of the drive.
    used: Option<(f32, bool, String, String)>,
}

pub fn row_height(settings: &Settings) -> Pixels {
    match settings.density {
        Density::Compact => px(24.),
        Density::Comfortable => px(32.),
    }
}

fn column_title(column: Column) -> &'static str {
    match column {
        Column::Modified => "Date modified",
        Column::Type => "Type",
        Column::Size => "Size",
        Column::Created => "Date created",
        Column::Status => "Status",
    }
}

fn column_width(column: Column) -> Pixels {
    match column {
        Column::Modified | Column::Created => px(140.),
        Column::Type => px(110.),
        Column::Size => px(90.),
        Column::Status => px(60.),
    }
}

/// The columns that fit beside the name. The least useful ones make way first, so the name
/// always stays readable.
fn fitting_columns(columns: &[Column], width: f32) -> Vec<Column> {
    const NAME_WIDTH: f32 = 200.;
    const GAP: f32 = 8.;
    let mut shown = columns.to_vec();
    for column in [
        Column::Created,
        Column::Type,
        Column::Status,
        Column::Size,
        Column::Modified,
    ] {
        let used: f32 = shown
            .iter()
            .map(|c| f32::from(column_width(*c)) + GAP)
            .sum();
        if used + NAME_WIDTH <= width {
            break;
        }
        shown.retain(|c| *c != column);
    }
    shown
}

/// Home, and every folder from the drive or share down to `path`, with its name.
fn breadcrumbs(path: &Path) -> Vec<(String, PathBuf)> {
    let crumb = |folder: &Path| (name_of(folder), folder.to_owned());
    let mut crumbs: Vec<_> = path.ancestors().map(crumb).collect();
    if !is_home(path) {
        crumbs.push(crumb(&home()));
    }
    crumbs.reverse();
    crumbs
}

impl Browser {
    pub fn pane_width(&self, pane: usize, window: &Window) -> f32 {
        let sidebar = if self.settings.show_sidebar {
            self.settings.sidebar_width as f32
        } else {
            0.
        };
        let preview = match self.settings.show_preview {
            true => self.settings.preview_width as f32 + 8.,
            false => 0.,
        };
        // Leaves room for the borders and the scrollbar.
        (f32::from(window.viewport_size().width) - sidebar - preview)
            / self.pane_place(pane).columns as f32
            - 24.
    }

    /// The number of items side by side in a pane.
    pub fn row_length(&self, pane: usize, window: &Window) -> usize {
        let shown = &self.panes[pane];
        let item = match shown.tabs[shown.active].view.mode {
            ViewMode::Details | ViewMode::Columns => return 1,
            ViewMode::List => LIST_WIDTH,
            ViewMode::Grid | ViewMode::Gallery => GRID_WIDTH,
        };
        (self.pane_width(pane, window) / item).max(1.) as usize
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        const PAGE: usize = 15;
        if is_home(&self.tab().path) {
            self.on_home_key(event, window, cx);
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let key = direction::key(&event.keystroke.key);
        let turn = match key {
            "left" => -1,
            "right" => 1,
            _ => 0,
        };
        if turn != 0 && self.overlay == Overlay::Preview && self.turn_page(turn, cx) {
            cx.stop_propagation();
            return;
        }
        if modifiers.alt || modifiers.platform {
            return;
        }
        let pick = match (modifiers.control, modifiers.shift) {
            (_, true) => Pick::Range,
            (true, false) => Pick::Keep,
            (false, false) => Pick::Only,
        };
        let length = self.row_length(self.active_pane, window);
        let (current, count) = (self.tab().selected, self.tab().shown.order.len());
        let mode = self.tab().view.mode;
        // The gallery has one endless row.
        let row = if mode == ViewMode::Gallery {
            count
        } else {
            length
        };
        let rows = Rows::new(&self.tab().shown, row);
        let at = current.unwrap_or(0);
        // The first arrow key selects the first item instead of skipping it.
        let forward = |step: usize| if current.is_some() { at + step } else { 0 };
        let mut pick = pick;
        let target = match key {
            "down" | "up" => match current {
                Some(at) => rows.neighbor(at, event.keystroke.key == "down"),
                None => 0,
            },
            "left" if mode == ViewMode::Columns => {
                self.run(Command::Up, window, cx);
                cx.stop_propagation();
                return;
            }
            "right" if mode == ViewMode::Columns => {
                let entry = current.and_then(|at| self.tab().entry(at));
                if let (Some(at), Some(true)) = (current, entry.map(Entry::is_dir)) {
                    self.open_item(at, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "right" if length > 1 || mode == ViewMode::Gallery => forward(1),
            "left" if length > 1 || mode == ViewMode::Gallery => at.saturating_sub(1),
            "pagedown" => forward(PAGE * length),
            "pageup" => at.saturating_sub(PAGE * length),
            "home" => 0,
            "end" => count.saturating_sub(1),
            "space" if modifiers.control => {
                self.select(at, Pick::Toggle, cx);
                cx.stop_propagation();
                return;
            }
            _ if modifiers.control => return,
            "space" => {
                self.toggle_quick_preview(window, cx);
                cx.stop_propagation();
                return;
            }
            "enter" => {
                if self.overlay == Overlay::Preview {
                    self.dismiss(window, cx);
                }
                if let Some(selected) = current {
                    self.open_item(selected, window, cx);
                }
                return;
            }
            "backspace" => {
                self.run(Command::Up, window, cx);
                return;
            }
            _ => {
                let typed = event.keystroke.key_char.as_deref().unwrap_or_default();
                match self.find_typed(typed) {
                    // Shift only makes the letter a capital.
                    Some(position) => {
                        pick = Pick::Only;
                        position
                    }
                    None => return,
                }
            }
        };
        self.select_and_show(target, pick, cx);
        cx.stop_propagation();
    }

    /// The next item whose name starts with the typed character.
    fn find_typed(&self, typed: &str) -> Option<usize> {
        let typed = typed.to_lowercase();
        if typed.trim().is_empty() {
            return None;
        }
        let tab = self.tab();
        let count = tab.shown.order.len();
        let start = tab.selected.map_or(0, |selected| selected + 1);
        (0..count).map(|step| (start + step) % count).find(|&i| {
            tab.entry(i)
                .is_some_and(|e| e.name.to_string_lossy().to_lowercase().starts_with(&typed))
        })
    }

    // ---- Toolbar and tabs ----

    pub fn render_path(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.editing_path {
            return div()
                .flex_1()
                .child(Input::new(&self.path_input))
                .into_any_element();
        }
        let crumbs = breadcrumbs(&self.tab().path);
        let last = crumbs.len().saturating_sub(1);
        let items = crumbs.into_iter().enumerate().map(|(index, (name, path))| {
            // A path is read from left to right, also in a mirrored window.
            div()
                .flex()
                .flex_none()
                .items_center()
                .child(
                    button(("crumb", index), name.clone(), cx)
                        // Reached through "Up" and "Edit path", to keep the Tab order short.
                        .tab_stop(false)
                        .px_1()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.navigate(path.clone(), window, cx);
                        }))
                        .map(|crumb| match index == 0 {
                            true => crumb
                                .gap_2()
                                .child(icon(HOUSE))
                                .when(last == 0, |crumb| crumb.child(name)),
                            false => crumb.child(name),
                        }),
                )
                .when(index < last, |item| {
                    item.child(icon(RIGHT).text_size(px(9.)).px_1())
                })
        });
        div()
            .id("path")
            .role(Role::Group)
            .aria_label("Path")
            .flex()
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .px_1()
            .items_center()
            .overflow_x_scroll()
            .rounded(px(6.))
            .bg(self.sheet(cx))
            .on_click(cx.listener(|this, _, window, cx| this.run(Command::EditPath, window, cx)))
            .children(items)
            .into_any_element()
    }

    fn render_tabs(&self, pane: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.panes[pane].active;
        let tabs = self.panes[pane]
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let active = index == active_tab;
                let theme = cx.theme();
                let (hover, background, ring) = (theme.list_hover, self.sheet(cx), theme.ring);
                let (glyph, color) = match is_home(&tab.path) {
                    true => (HOUSE, theme.primary),
                    false => folder_look(cx),
                };
                let full_path: SharedString = tab.path.to_string_lossy().into_owned().into();
                div()
                    .id(("tab", tab.id as usize))
                    .role(Role::Tab)
                    .aria_label(tab.title())
                    .aria_selected(active)
                    .tab_index(0)
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(move |style| style.border_color(ring))
                    .row()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(32.))
                    .max_w(px(220.))
                    .px_2()
                    .rounded_t(px(6.))
                    .cursor_pointer()
                    .when(active, |tab| tab.bg(background))
                    .when(!active, |tab| tab.hover(move |style| style.bg(hover)))
                    .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_tab(pane, index, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            this.close_tab(pane, index, window, cx)
                        }),
                    )
                    .child(icon(glyph).text_color(color))
                    .child(div().min_w_0().truncate().text_sm().child(tab.title()))
                    .child(
                        button(("close", tab.id as usize), "Close tab", cx)
                            .tab_stop(false)
                            .size(px(20.))
                            .rounded(px(4.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(pane, index, window, cx);
                            }))
                            .child(icon(CLOSE).text_size(px(9.))),
                    )
            });
        div()
            .id(("tabs", pane))
            .role(Role::TabList)
            .aria_label("Open folders")
            .flex()
            .flex_none()
            .px_1()
            .overflow_x_scroll()
            .children(tabs)
            .child(
                button(("new-tab", pane), "New tab", cx)
                    .size(px(32.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_pane(pane, window, cx);
                        this.run(Command::NewTab, window, cx);
                    }))
                    .child(icon(ADD).text_size(px(12.))),
            )
    }

    // ---- Sidebar ----

    /// Every line of the sidebar, from top to bottom, that matches its filter.
    fn places(&self, cx: &App) -> Vec<Place> {
        let filter = self.sidebar_input.read(cx).value().to_lowercase();
        let recent = &self.settings.recent[..self.settings.recent.len().min(RECENT_SHOWN)];
        let groups = [
            ("Favorites", STAR, &self.settings.favorites[..]),
            ("Recent", CLOCK, recent),
        ];
        let accent = cx.theme().primary;
        // Without a heading, above everything else.
        let mut places = vec![Place {
            section: "",
            index: 0,
            glyph: HOUSE,
            color: accent,
            label: name_of(&home()),
            path: home(),
            depth: 0,
            expanded: None,
            used: None,
        }];
        places.extend(self.known.iter().enumerate().map(|(index, (kind, path))| {
            let (glyph, color) = known_look(*kind, cx);
            Place {
                section: "Your folders",
                index,
                glyph,
                color,
                label: name_of(path),
                path: path.clone(),
                depth: 0,
                expanded: None,
                used: None,
            }
        }));
        for (section, glyph, paths) in groups {
            places.extend(paths.iter().enumerate().map(|(index, path)| Place {
                section,
                index,
                glyph,
                color: accent,
                label: name_of(path),
                path: path.clone(),
                depth: 0,
                expanded: None,
                used: None,
            }));
        }
        for (index, row) in self.tree_rows().into_iter().enumerate() {
            let drive = self.drives.iter().find(|drive| drive.root == row.path);
            let (glyph, color) = match drive {
                Some(drive) => (drive_glyph(drive), accent),
                None if row.depth == 0 && row.path.starts_with(LINUX) => (LINUX_SYSTEM, accent),
                None if row.depth == 0 && is_remote(&row.path) => (PHONE, accent),
                None if row.depth == 0 => (CLOUD, accent),
                None => folder_look(cx),
            };
            places.push(Place {
                section: "This PC",
                index,
                glyph,
                color,
                label: row.label,
                path: row.path,
                depth: row.depth,
                expanded: Some(row.expanded),
                used: drive.and_then(|drive| {
                    let (space, (used, full)) = (drive.space?, fullness(drive)?);
                    let (free, total) = (format::bytes(space.free), format::bytes(space.total));
                    let short = tr(format!("{free} free")).to_string();
                    Some((
                        used,
                        full,
                        short,
                        tr(format!("{free} free of {total}")).to_string(),
                    ))
                }),
            });
        }
        places.retain(|place| filter.is_empty() || place.label.to_lowercase().contains(&filter));
        places
    }

    fn on_tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let places = self.places(cx);
        let at = self.place.min(places.len().saturating_sub(1));
        let Some(place) = places.get(at) else {
            return;
        };
        let target = match direction::key(&event.keystroke.key) {
            "down" => at + 1,
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => places.len() - 1,
            "right" => match place.expanded {
                Some(false) => {
                    self.toggle_tree(place.path.clone(), cx);
                    at
                }
                Some(true) => at + 1,
                None => at,
            },
            "left" => match place.expanded {
                Some(true) => {
                    self.toggle_tree(place.path.clone(), cx);
                    at
                }
                // The parent is the nearest line above that is less indented.
                _ => places[..at]
                    .iter()
                    .rposition(|above| above.depth < place.depth)
                    .unwrap_or(at),
            },
            "enter" | "space" => {
                self.navigate(place.path.clone(), window, cx);
                self.focus_list(window, cx);
                at
            }
            _ => return,
        };
        self.place = target.min(places.len() - 1);
        // Headings take a place in the scrolled column too.
        let headings = places[..=self.place]
            .chunk_by(|a, b| a.section == b.section)
            .filter(|group| !group[0].section.is_empty())
            .count();
        self.tree_scroll.scroll_to_item(self.place + headings);
        cx.stop_propagation();
        cx.notify();
    }

    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.tree_focus.is_focused(window);
        let places = self.places(cx);
        let current = self.place.min(places.len().saturating_sub(1));
        let mut items: Vec<AnyElement> = Vec::new();
        let mut section = "";
        for (position, place) in places.into_iter().enumerate() {
            if place.section != section {
                section = place.section;
                items.push(heading(section, cx));
            }
            items.push(self.render_place(place, position, focused && position == current, cx));
        }

        div()
            .debug_selector(|| "sidebar".to_owned())
            .flex()
            .flex_none()
            .flex_col()
            .w(px(self.settings.sidebar_width as f32))
            .h_full()
            .child(
                div()
                    .p_2()
                    .child(Input::new(&self.sidebar_input).cleanable(true)),
            )
            .child(
                div()
                    .id("places")
                    .role(Role::Tree)
                    .aria_label("Places")
                    .track_focus(&self.tree_focus)
                    .on_key_down(cx.listener(Self::on_tree_key))
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pb_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.tree_scroll)
                    .children(items),
            )
    }

    /// One line in the sidebar. The full path appears on hover.
    fn render_place(
        &self,
        place: Place,
        position: usize,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (hover, active, ring) = (theme.list_hover, theme.list_active, theme.ring);
        let mut full_path = place.path.to_string_lossy().into_owned();
        if is_home(&place.path) {
            full_path = tr(Command::GoHome.title()).to_string();
        }
        if let Some((_, _, _, free)) = &place.used {
            full_path += &format!("  ({free})");
        }
        let full_path = SharedString::from(full_path);
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let line = place.used.as_ref().map(|(used, full, ..)| {
            bar(*used, *full, cx)
                .absolute()
                .bottom(px(1.))
                .at_start(px(28.))
                .at_end(px(8.))
                .h(px(3.))
        });
        // In words too, because not everybody sees the color.
        let free = place.used.map(|(_, full, free, _)| {
            div()
                .row()
                .flex_none()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(muted)
                .when(full, |line| line.child(icon("\u{e7ba}").text_color(danger)))
                .child(free)
        });
        let here = self.tab().path == place.path;
        let (open, toggle, menu) = (place.path.clone(), place.path.clone(), place.path.clone());
        let (inside, outside) = (place.path.clone(), place.path);
        let arrow = place.expanded.map(|expanded| {
            div()
                .id("arrow")
                .flex_none()
                .size(px(24.))
                .rounded(px(4.))
                .hover(move |style| style.bg(hover))
                .row()
                .items_center()
                .justify_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_tree(toggle.clone(), cx);
                }))
                .child(icon(if expanded { DOWN } else { onward() }).text_size(px(9.)))
        });
        div()
            .id((place.section, place.index))
            .role(Role::TreeItem)
            .aria_label(place.label.clone())
            .aria_description(full_path.clone())
            .aria_level(place.depth + 1)
            .aria_selected(here)
            .when_some(place.expanded, |row, expanded| row.aria_expanded(expanded))
            .when(focused, |row| row.aria_active_descendant())
            .row()
            .items_center()
            .gap_1()
            .h(row_height(&self.settings))
            .pad_start(px(match place.expanded {
                Some(_) => 14. * place.depth as f32,
                None => 6.,
            }))
            .pad_end(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(if focused { ring } else { transparent_black() })
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .when(here, |row| row.bg(active))
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(active).border_color(ring))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(active).border_color(ring))
            .on_drop(cx.listener(move |this, _: &Dragged, window, cx| {
                this.dropped_inside(&inside, window, cx);
            }))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                this.dropped_from_outside(paths.paths(), &outside, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(About::Place, Some(&menu), event.position, window, cx);
                }),
            )
            .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.place = position;
                this.navigate(open.clone(), window, cx);
                this.focus_list(window, cx);
            }))
            .relative()
            .children(line)
            .children(arrow)
            .child(icon(place.glyph).text_color(place.color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pad_start(px(4.))
                    .truncate()
                    .text_sm()
                    .child(place.label),
            )
            .children(free)
            .into_any_element()
    }

    // ---- File list ----

    fn render_pane(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let active = pane == self.active_pane;
        let ring = cx.theme().ring;
        let border = if active && self.panes.len() > 1 {
            cx.theme().primary
        } else {
            cx.theme().border
        };
        let at_home = is_home(&tab.path);
        let empty = tab.state == LoadState::Ready
            && tab.shown.order.is_empty()
            && tab.filter.is_empty()
            && tab.archive.is_none();
        let message = match &tab.state {
            _ if at_home => None,
            LoadState::Failed(error) => Some(error.clone()),
            LoadState::Slow => Some("This location is not responding yet.".to_owned()),
            LoadState::Loading if tab.entries.is_empty() => None,
            _ if tab.shown.order.is_empty() && !tab.filter.is_empty() => {
                Some("No item matches the filter.".to_owned())
            }
            LoadState::Ready if tab.shown.order.is_empty() => {
                Some("This folder is empty.".to_owned())
            }
            _ => None,
        };
        let failed = matches!(tab.state, LoadState::Failed(_) | LoadState::Slow);
        let mapped = self
            .drives
            .iter()
            .any(|drive| drive.kind == DriveKind::Network && tab.path.starts_with(&drive.root));
        let content = match message {
            Some(message) => div()
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(cx.theme().muted_foreground)
                .when(empty, |content| {
                    content.child(icon(FOLDER).text_size(px(48.)).text_color(folder_color(cx)))
                })
                .child(tr(message))
                .when(empty, |content| {
                    let action = |(command, text): (Command, &'static str),
                                  cx: &mut Context<Self>| {
                        self.tool_button(("empty", command as usize), tr(text).to_string(), cx)
                            .when(!self.is_enabled(command), |button| button.opacity(0.4))
                            .children(command_icon(command).map(icon))
                            .child(div().text_sm().child(tr(text)))
                            .debug_selector(move || format!("empty-{}", command.id()))
                            .px_3()
                            .border_color(cx.theme().border)
                            .text_color(cx.theme().foreground)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_pane(pane, window, cx);
                                this.run(command, window, cx);
                            }))
                    };
                    let actions = [
                        (Command::NewFolder, "New folder"),
                        (Command::Paste, "Paste"),
                    ];
                    let actions = actions.map(|command| action(command, cx));
                    content.child(div().row().gap_2().children(actions))
                })
                .when(failed, |content| {
                    content.child(
                        button(("retry", pane), "Try again", cx)
                            .px_3()
                            .py_1()
                            .border_1()
                            .border_color(cx.theme().border)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_pane(pane, window, cx);
                                this.run(Command::Refresh, window, cx);
                            }))
                            .child(tr("Try again")),
                    )
                })
                .when(failed && mapped, |content| {
                    content.child(
                        button(("reconnect", pane), "Reconnect", cx)
                            .px_3()
                            .py_1()
                            .border_1()
                            .border_color(cx.theme().border)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_pane(pane, window, cx);
                                this.run(Command::ReconnectDrive, window, cx);
                            }))
                            .child(tr("Reconnect")),
                    )
                })
                .into_any_element(),
            None if at_home => self.render_home(pane, window, cx),
            None => match tab.view.mode {
                ViewMode::Gallery => self.render_gallery(pane, window, cx),
                ViewMode::Columns if tab.archive.is_none() && !is_remote(&tab.path) => {
                    self.render_columns(pane, window, cx)
                }
                _ => self.render_items(pane, window, cx),
            },
        };
        let (inside, outside) = (tab.path.clone(), tab.path.clone());
        div()
            .id(("pane", pane))
            .flex()
            .flex_1()
            .flex_col()
            .min_w_0()
            .h_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.activate_pane(pane, window, cx)),
            )
            .child(self.render_tabs(pane, cx))
            .child(
                div()
                    .id(("list", pane))
                    .role(Role::ListBox)
                    .aria_label(format!("Files in {}", tab.title()))
                    .track_focus(&self.panes[pane].focus)
                    .on_key_down(cx.listener(Self::on_list_key))
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_h_0()
                    .bg(self.sheet(cx))
                    .border_1()
                    .border_color(border)
                    .focus_visible(move |style| style.border_color(ring))
                    .rounded(px(6.))
                    .drag_over::<Dragged>(move |style, _, _, _| style.border_color(ring))
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(ring))
                    .on_drop(cx.listener(move |this, _: &Dragged, window, cx| {
                        this.dropped_inside(&inside, window, cx);
                    }))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                        this.dropped_from_outside(paths.paths(), &outside, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.activate_pane(pane, window, cx);
                            this.open_menu(About::Folder, None, event.position, window, cx);
                        }),
                    )
                    .when(tab.view.mode == ViewMode::Details && !at_home, |list| {
                        list.child(self.render_header(pane, window, cx))
                    })
                    .child(content),
            )
            .child(self.render_status(pane, cx))
    }

    fn render_header(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let title = |id: usize, text: &'static str, key: Option<SortKey>| {
            let text = tr(text);
            let arrow = (key == Some(tab.view.sort)).then(|| {
                icon(if tab.view.descending {
                    "\u{e70d}"
                } else {
                    "\u{e70e}"
                })
                .text_size(px(9.))
            });
            div()
                .id(("header", id))
                .role(Role::ColumnHeader)
                .aria_label(text.clone())
                .row()
                .items_center()
                .gap_1()
                .text_sm()
                .child(text)
                .children(arrow)
                .when_some(key, |header, key| {
                    header
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.activate_pane(pane, window, cx);
                            this.sort_by(key, cx);
                        }))
                })
        };
        let shown = self.shown_columns(pane, window);
        let columns = shown.into_iter().enumerate().map(|(index, column)| {
            let key = match column {
                Column::Modified => Some(SortKey::Modified),
                Column::Type => Some(SortKey::Type),
                Column::Size => Some(SortKey::Size),
                Column::Created | Column::Status => None,
            };
            title(index + 1, column_title(column), key)
                .flex_none()
                .w(column_width(column))
                .when(column == Column::Size, |title| {
                    title.justify_end().pad_end(px(12.))
                })
        });
        div()
            .row()
            .flex_none()
            .h(px(32.))
            .px_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_color(cx.theme().muted_foreground)
            .child(title(0, "Name", Some(SortKey::Name)).flex_1())
            .children(columns)
    }

    pub fn render_items(&self, pane: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let length = self.row_length(pane, window);
        let rows = Rows::new(&tab.shown, length);
        tab.row_length.set(length);
        let scroll = tab.scroll.clone();
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                uniform_list(
                    ("files", tab.id as usize),
                    rows.count,
                    cx.processor(move |this, range: Range<usize>, window, cx| {
                        let tab = &this.panes[pane].tabs[this.panes[pane].active];
                        let rows = Rows::new(&tab.shown, length);
                        let columns = this.shown_columns(pane, window);
                        let drawn = range
                            .filter(|&row| row < rows.count)
                            .map(|row| match rows.row(row) {
                                Row::Title(group) => this.render_group(pane, group, cx),
                                Row::Items(items) => this.render_row(pane, items, &columns, cx),
                            })
                            .collect::<Vec<_>>();
                        this.follow_thumbnails(cx);
                        drawn
                    }),
                )
                .track_scroll(&scroll)
                .size_full(),
            )
            .vertical_scrollbar(&scroll)
            .into_any_element()
    }

    /// The status is only known in folders that OneDrive or Dropbox keeps in sync.
    fn shown_columns(&self, pane: usize, window: &Window) -> Vec<Column> {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let mut columns = tab.view.columns.clone();
        if !self.in_onedrive(&tab.path) {
            columns.retain(|column| *column != Column::Status);
        }
        fitting_columns(&columns, self.pane_width(pane, window))
    }

    /// As high as the other rows, which the virtual list requires.
    fn render_group(&self, pane: usize, group: usize, cx: &mut Context<Self>) -> Div {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let groups = &tab.shown.groups;
        let end = groups.get(group + 1);
        let end = end.map_or(tab.shown.order.len(), |next| next.start);
        let height = match tab.view.mode {
            ViewMode::Grid | ViewMode::Gallery => px(GRID_HEIGHT),
            ViewMode::Details | ViewMode::List | ViewMode::Columns => row_height(&self.settings),
        };
        let title = groups[group].title.clone();
        let count = end - groups[group].start;
        div()
            .row()
            .w_full()
            .h(height)
            .px_3()
            .pb_1()
            .gap_2()
            .items_end()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .text_color(cx.theme().foreground)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr(title)),
            )
            .child(format!("{count}"))
    }

    pub fn render_row(
        &self,
        pane: usize,
        items: Range<usize>,
        columns: &[Column],
        cx: &mut Context<Self>,
    ) -> Div {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let in_cloud = self.in_onedrive(&tab.path);
        let row = div().row().w_full().px_1();
        row.children(items.filter_map(|position| {
            let entry = tab.entry(position)?;
            Some(self.render_item(pane, position, entry, in_cloud, columns, cx))
        }))
    }

    fn render_item(
        &self,
        pane: usize,
        position: usize,
        entry: &Entry,
        in_cloud: bool,
        columns: &[Column],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let theme = cx.theme();
        let (hover, active, muted) = (theme.list_hover, theme.list_active, theme.muted_foreground);
        let name = format::name(entry, self.settings.show_extensions);
        let (glyph, color) = item_icon(entry, cx);
        let selected = tab.marked.contains(&position);
        // The accent color can be anything, so gray text on it could be hard to read.
        let quiet = if selected {
            theme.foreground.opacity(0.85)
        } else {
            muted
        };
        // Shows where the keyboard is, if that is not obvious.
        let current = tab.selected == Some(position);
        let outlined = current && (!selected || tab.marked.len() > 1);
        let ring = theme.ring;
        let browser = cx.entity();
        let item = div()
            .id(position)
            .debug_selector(|| format!("item-{}", entry.name.to_string_lossy()))
            .role(Role::ListBoxOption)
            .aria_label(name.clone())
            .aria_selected(selected)
            .aria_position_in_set(position + 1)
            .aria_size_of_set(tab.shown.order.len())
            .when(current, |item| item.aria_active_descendant())
            .row()
            .items_center()
            .px_1()
            .rounded(px(6.))
            .border_1()
            .border_color(if outlined { ring } else { transparent_black() })
            .when(entry.is_hidden(), |item| item.opacity(0.6))
            .when(selected, |item| item.bg(active))
            .when(!selected, |item| item.hover(move |style| style.bg(hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.activate_pane(pane, window, cx);
                    this.focus_list(window, cx);
                    let pick = if event.modifiers.shift {
                        Pick::Range
                    } else if event.modifiers.control {
                        Pick::Toggle
                    } else if this.tab().marked.contains(&position) {
                        // The other selected items stay until the button is released.
                        Pick::Keep
                    } else {
                        Pick::Only
                    };
                    this.select(position, pick, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.activate_pane(pane, window, cx);
                    let pick = match this.tab().marked.contains(&position) {
                        true => Pick::Keep,
                        false => Pick::Only,
                    };
                    this.select(position, pick, cx);
                    this.open_menu(About::Items, None, event.position, window, cx);
                }),
            )
            .on_drag(Dragged, move |_, _, _, cx| {
                browser.update(cx, |this, cx| this.start_drag(cx))
            })
            .when(entry.is_dir(), |item| {
                let (inside, outside) = (tab.path.join(&entry.name), tab.path.join(&entry.name));
                item.drag_over::<Dragged>(move |style, _, _, _| style.bg(active))
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(active))
                    .on_drop(cx.listener(move |this, _: &Dragged, window, cx| {
                        cx.stop_propagation();
                        this.dropped_inside(&inside, window, cx);
                    }))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                        cx.stop_propagation();
                        this.dropped_from_outside(paths.paths(), &outside, window, cx);
                    }))
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    let modifiers = event.modifiers();
                    if event.click_count() == 2 {
                        this.open_item(position, window, cx);
                    } else if !modifiers.shift && !modifiers.control {
                        this.select(position, Pick::Only, cx);
                    }
                }),
            );
        let mark = self.mark_of(&tab.path, entry);
        let label = || {
            let label = div().flex_1().min_w_0().truncate().child(name.clone());
            let row = div()
                .row()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(label);
            let letter = self.git_letter(&tab.path, &entry.name.to_string_lossy());
            row.children(mark.map(|mark| signs(mark, cx)))
                .children(letter.map(|letter| {
                    div()
                        .flex_none()
                        .w(px(14.))
                        .text_sm()
                        .text_color(letter_color(letter, cx))
                        .child(letter.to_string())
                }))
        };
        match tab.view.mode {
            ViewMode::Grid | ViewMode::Gallery => {
                item.flex_col()
                    .justify_center()
                    .gap_1()
                    .w(px(GRID_WIDTH))
                    .h(px(GRID_HEIGHT))
                    .child(
                        div()
                            .row()
                            .flex_none()
                            .size(px(PICTURE_SIZE))
                            .items_center()
                            .justify_center()
                            .map(|frame| match self.thumbnail(&tab.path, entry) {
                                Some(image) => frame.child(
                                    img(ImageSource::Render(image))
                                        .debug_selector(|| {
                                            format!("thumbnail-{}", entry.name.to_string_lossy())
                                        })
                                        .size_full()
                                        .object_fit(ObjectFit::ScaleDown)
                                        .rounded(px(4.)),
                                ),
                                None => match self.type_icon(entry) {
                                    Some(image) => frame.child(
                                        img(ImageSource::Render(image))
                                            .size(px(64.))
                                            .object_fit(ObjectFit::ScaleDown),
                                    ),
                                    None => frame
                                        .child(icon(glyph).text_size(px(48.)).text_color(color)),
                                },
                            }),
                    )
                    .child(
                        div()
                            .row()
                            .w_full()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .text_sm()
                            .children(mark.and_then(|mark| mark.color).map(|color| dot(color, cx)))
                            .child(div().min_w_0().truncate().text_center().child(name)),
                    )
            }
            ViewMode::List => item
                .gap_2()
                .w(px(LIST_WIDTH))
                .h(row_height(&self.settings))
                .child(icon(glyph).text_color(color))
                .child(label()),
            ViewMode::Columns => item
                .gap_2()
                .w_full()
                .h(row_height(&self.settings))
                .child(icon(glyph).text_color(color))
                .child(label())
                .children(
                    entry
                        .is_dir()
                        .then(|| icon(onward()).text_size(px(9.)).text_color(muted)),
                ),
            ViewMode::Details => item
                .gap_2()
                .w_full()
                .h(row_height(&self.settings))
                .child(icon(glyph).text_color(color))
                .child(label())
                .children(columns.iter().map(|&column| {
                    let cell = div()
                        .flex_none()
                        .w(column_width(column))
                        .truncate()
                        .text_sm()
                        .text_color(quiet)
                        .when(column == Column::Size, |cell| {
                            cell.text_end().pad_end(px(12.))
                        });
                    match column {
                        Column::Modified => cell.child(format::date(entry.modified)),
                        Column::Created => cell.child(format::date(entry.created)),
                        Column::Type => cell.child(tr(format::kind(entry))),
                        Column::Size => match tab.folder_sizes.get(&entry.name) {
                            Some(size) if entry.is_dir() => cell.child(format::bytes(*size)),
                            _ => cell.child(format::size(entry)),
                        },
                        Column::Status if in_cloud => cell.child(cloud_status(position, entry, cx)),
                        Column::Status => cell,
                    }
                })),
        }
        .into_any_element()
    }

    /// Tags and so on of one item. Folders without marks cost one look into a table.
    fn mark_of(&self, folder: &Path, entry: &Entry) -> Option<&Mark> {
        let marks = self.marks.in_folder(folder)?;
        let name = entry.name.to_str()?.to_lowercase();
        marks.get(&name).map(|(_, mark)| mark)
    }

    fn render_status(&self, pane: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let count = tab.shown.order.len();
        let mut text = match tab.state {
            LoadState::Loading => tr("Loading...").to_string(),
            LoadState::Slow | LoadState::Failed(_) => String::new(),
            LoadState::Ready if is_home(&tab.path) => String::new(),
            LoadState::Ready if count == 1 => tr("1 item").to_string(),
            LoadState::Ready => tr(format!("{count} items")).to_string(),
        };
        if tab.flat {
            text += &format!("  |  {}", tr("All subfolders"));
        }
        if tab.marked.len() > 1 {
            let bytes = tab.marked_entries().map(|entry| entry.size).sum();
            let folders = tab.marked_entries().any(Entry::is_dir);
            text += "  |  ";
            text += &tr(format!("{} selected", tab.marked.len()));
            // Folder sizes are not known, so a sum would be wrong.
            if !folders {
                text += &format!("  {}", format::bytes(bytes));
            }
        } else if let Some(entry) = tab.marked_entries().next() {
            text += &format!(
                "  |  {}  {}",
                entry.name.to_string_lossy(),
                format::size(entry)
            );
        }
        let message = self.message.clone().filter(|_| pane == self.active_pane);
        div()
            .row()
            .flex_none()
            .h(px(24.))
            .px_2()
            .gap_4()
            .items_center()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_none().child(text))
            .children(self.render_branch(&tab.path, cx))
            .children(message.map(|message| {
                div()
                    .id("message")
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().foreground)
                    .child(tr(message))
            }))
    }

    // ---- Overlays ----

    fn render_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let content = match self.overlay {
            Overlay::None => return None,
            Overlay::Menu => return self.render_menu(window, cx),
            Overlay::Preview => return Some(self.render_quick_preview(cx)),
            Overlay::Palette => self.render_palette(cx),
            Overlay::Search => self.render_search(cx),
            Overlay::Settings => self.render_settings(window, cx),
            Overlay::Name => self.render_name(cx),
            Overlay::Form => self.render_form(cx)?,
            Overlay::Page => self.render_page(cx)?,
            Overlay::Delete | Overlay::Question(_) | Overlay::Quit | Overlay::Confirm => {
                self.render_dialog(cx)?
            }
            Overlay::About => div()
                .p_6()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(
                    icon(FOLDER)
                        .text_size(px(48.))
                        .text_color(cx.theme().primary),
                )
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
        let large = wide_form || self.overlay == Overlay::Search;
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
                    a: if settings { 0.1 } else { 0.25 },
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
                        .on_mouse_down_out(
                            cx.listener(|this, _, window, cx| this.dismiss(window, cx)),
                        )
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn render_quick_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("quick-preview")
            .absolute()
            .inset_0()
            .p(relative(0.05))
            .occlude()
            .bg(Hsla {
                a: 0.35,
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
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.render_preview(true, cx)),
            )
            .into_any_element()
    }

    fn render_palette(&self, cx: &mut Context<Self>) -> AnyElement {
        let commands = self.palette_matches(cx);
        let (hover, active, muted) = (
            cx.theme().list_hover,
            cx.theme().list_active,
            cx.theme().muted_foreground,
        );
        let empty = commands.is_empty();
        let rows = commands.into_iter().enumerate().map(|(index, command)| {
            div()
                .id(("command", index))
                .role(Role::ListBoxOption)
                .aria_label(tr(command.title()))
                .aria_selected(index == self.palette_selected)
                .when(index == self.palette_selected, |row| {
                    row.aria_active_descendant()
                })
                .row()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(34.))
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
        });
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
            .child(
                div()
                    .id("commands")
                    .role(Role::ListBox)
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .px_2()
                    .pb_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.palette_scroll)
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .p_2()
                                .text_color(muted)
                                .child(tr("No matching command")),
                        )
                    }),
            )
            .into_any_element()
    }
}

/// These act on the selected files, not on the text that is being typed.
fn changes_files(command: Command) -> bool {
    matches!(
        command,
        Command::Cut
            | Command::Copy
            | Command::Paste
            | Command::Rename
            | Command::Undo
            | Command::Redo
            | Command::Delete
            | Command::DeletePermanently
            | Command::SelectAll
            | Command::CopyPath
            | Command::OpenInNewTab
            | Command::Properties
            | Command::QuickPreview
    )
}

fn heading(title: &'static str, cx: &App) -> AnyElement {
    div()
        .pt_2()
        .pb_1()
        .px_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(tr(title))
        .into_any_element()
}

fn cloud_status(position: usize, entry: &Entry, cx: &App) -> impl IntoElement {
    let (glyph, label) = match entry.cloud_state() {
        CloudState::OnlineOnly => (CLOUD, "Available when online"),
        CloudState::AlwaysKept => (KEPT, "Always kept on this device"),
        CloudState::OnThisDevice => (CHECK, "Available on this device"),
    };
    div()
        .id(("cloud", position))
        .role(Role::Image)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .child(icon(glyph).text_color(cx.theme().primary))
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_selection(window, cx);
        self.follow_levels(cx);
        let mut rows: Vec<Div> = Vec::new();
        for pane in 0..self.panes.len() {
            let drawn = self.render_pane(pane, window, cx).into_any_element();
            if self.pane_place(pane).column == 0 {
                rows.push(div().row().flex_1().min_h_0().w_full().gap_1());
            }
            rows = match rows.pop() {
                Some(row) => {
                    rows.push(row.child(drawn));
                    rows
                }
                None => rows,
            };
        }
        let resizer = div()
            .id("resize-sidebar")
            .flex_none()
            .w(px(5.))
            .h_full()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.resizing_sidebar = true),
            );
        let preview = self.settings.show_preview.then(|| {
            let resizer = div()
                .id("resize-preview")
                .flex_none()
                .w(px(5.))
                .h_full()
                .cursor_col_resize()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.resizing_preview = true),
                );
            div()
                .row()
                .flex_none()
                .h_full()
                .pb_1()
                .child(resizer)
                .child(
                    div()
                        .w(px(self.settings.preview_width as f32))
                        .h_full()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(self.sheet(cx))
                        .overflow_hidden()
                        .child(self.render_preview(false, cx)),
                )
        });
        div()
            .key_context("Browser")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .when(crate::direction::is_right_to_left(), |div| div.text_right())
            .text_color(cx.theme().foreground)
            .when(!self.on_wallpaper(), |root| root.bg(self.window_color(cx)))
            .children(self.render_wallpaper(window, cx))
            .on_action(cx.listener(|this, run: &Run, window, cx| {
                // A dialog has to be closed first.
                if this.overlay == Overlay::None
                    && !(changes_files(run.0) && this.is_typing(window, cx))
                {
                    this.run(run.0, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismiss(window, cx)))
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                // An open dialog keeps the focus.
                if this.overlay == Overlay::None {
                    window.focus_next(cx);
                } else {
                    this.focus_in_dialog(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                if this.overlay == Overlay::None {
                    window.focus_prev(cx);
                } else {
                    this.focus_in_dialog(-1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PaletteUp, _, cx| this.move_choice(-1, cx)))
            .on_action(cx.listener(|this, _: &PaletteDown, _, cx| this.move_choice(1, cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| this.run(Command::Back, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| this.run(Command::Forward, window, cx)),
            )
            .on_drag_move(cx.listener(Self::on_drag_move))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if this.resizing_sidebar {
                    let width = window.viewport_size().width;
                    this.set_sidebar_width(from_start(event.position.x, width), cx);
                } else if this.resizing_preview {
                    let width = window.viewport_size().width;
                    let width = width - from_start(event.position.x, width);
                    this.set_preview_width(width, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let sidebar = std::mem::take(&mut this.resizing_sidebar);
                    if std::mem::take(&mut this.resizing_preview) || sidebar {
                        this.save(cx);
                    }
                }),
            )
            .child(
                TitleBar::new().bg(transparent_black()).border_b_0().child(
                    div()
                        .row()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .child(
                            icon("\u{e8d5}")
                                .text_size(px(14.))
                                .text_color(folder_color(cx)),
                        )
                        .child("BCM Files"),
                ),
            )
            .child(self.render_navigation(cx))
            .children(
                (self.settings.toolbar_place == ToolPlace::Top)
                    .then(|| self.render_toolbar(cx))
                    .flatten(),
            )
            .when(self.filtering, |root| {
                root.child(
                    div()
                        .flex_none()
                        .px_2()
                        .pb_1()
                        .child(Input::new(&self.filter_input).cleanable(true)),
                )
            })
            .child(
                div()
                    .row()
                    .flex_1()
                    .min_h_0()
                    .when(self.settings.show_sidebar, |main| {
                        main.child(self.render_sidebar(window, cx)).child(resizer)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .pr_1()
                            .children(rows),
                    )
                    .children(preview),
            )
            .children(self.render_jobs(cx))
            .children(
                (self.settings.toolbar_place == ToolPlace::Bottom)
                    .then(|| self.render_toolbar(cx))
                    .flatten(),
            )
            .children(self.render_overlay(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_panes_drop_columns_to_keep_the_name() {
        let all = [Column::Status, Column::Modified, Column::Type, Column::Size];
        assert_eq!(fitting_columns(&all, 900.), all);
        assert_eq!(
            fitting_columns(&all, 456.),
            [Column::Modified, Column::Size]
        );
        assert!(fitting_columns(&all, 220.).is_empty());
    }

    #[test]
    fn breadcrumbs_cover_drives_and_shares() {
        let names = |path: &str| -> Vec<String> {
            let crumbs = breadcrumbs(Path::new(path));
            assert_eq!(crumbs.last().unwrap().1, Path::new(path));
            crumbs.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(r"C:\"), ["Home", "C:"]);
        assert_eq!(names(r"C:\a\b c"), ["Home", "C:", "a", "b c"]);
        assert_eq!(names(r"\\server\share\x"), ["Home", r"\\server\share", "x"]);
        assert_eq!(names(&home().to_string_lossy()), ["Home"]);
        // A server that runs Windows.
        let windows = names(r"\\sftp:\me@host,23\C:\Users");
        assert_eq!(windows, ["Home", "me@host:23", "C:", "Users"]);
    }
}
