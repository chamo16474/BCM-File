// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Draws the main window. Nothing here may touch the disk, the network or the shell.

mod file_list;
mod overlays;
mod sidebar;

pub use file_list::empty_space;

use std::path::{Path, PathBuf};

use bcm_core::category::Category;
use bcm_core::command::Command;
use bcm_core::settings::{Place as ToolPlace, Settings};
use bcm_fs::entry::Entry;
use bcm_fs::shares;
use gpui::{
    Action, AnyElement, App, Context, Div, ExternalPaths, KeyBinding, MouseButton, MouseMoveEvent,
    NavigationDirection, Role, SharedString, Stateful, Window, actions, canvas, div, prelude::*,
    px, transparent_black,
};
use gpui_component::input::Input;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, TitleBar};

use crate::browser::{Browser, Overlay};
use crate::direction::{Directed as _, from_start};
use crate::drag::{Dragged, DraggedTab, Ghost};
use crate::home::{home, is_home};
use crate::language::tr;
use crate::motion::{Felt, Glow};
use crate::spring::Target;
use crate::symbols::symbol;
use crate::tab::name_of;
use crate::trash::is_bin;

/// Runs a command from the registry.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = bcm_files, no_json)]
pub struct Run(pub Command);

actions!(
    bcm_files,
    [PaletteUp, PaletteDown, Dismiss, FocusNext, FocusPrevious]
);

const ICON_FONT: &str = "Segoe Fluent Icons";
const NETWORK_DRIVE: &str = "\u{e8ce}";
const CLOUD: &str = "\u{e753}";
const STAR: &str = "\u{e734}";
const ADD: &str = "\u{e710}";
const CLOSE: &str = "\u{e711}";
const HOUSE: &str = "\u{e80f}";
const RIGHT: &str = "\u{e76c}";
pub const DOWN: &str = "\u{e70d}";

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
        Command::ViewMenu => "\u{e71d}",
        Command::SortMenu => "\u{e8cb}",
        Command::ViewExtraLarge => "\u{e7f4}",
        Command::ViewLarge => "\u{e739}",
        Command::ViewSmall => "\u{f0e2}",
        Command::ViewTiles => "\u{eca5}",
        Command::ViewContent => "\u{f168}",
        Command::SortAscending => "\u{e74a}",
        Command::SortDescending => "\u{e74b}",
        Command::ViewLarger => "\u{e8a3}",
        Command::ViewSmaller => "\u{e71f}",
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
        Command::Quit => "\u{e7e8}",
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
        Command::OrganizeFolder => "\u{e8cb}",
        Command::ShowBin | Command::EmptyBin => "\u{e74d}",
        Command::RestoreFromBin => "\u{e7a7}",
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
        Command::SignIn => "\u{e77b}",
        Command::QuickSetup => "\u{e771}",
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

/// A flat button with hover color, label for screen readers, and tooltip.
pub fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    feeling_button(id, label, Felt::default(), cx)
}

/// Tells its content how much the mouse is felt.
pub fn feeling_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    felt: Felt,
    cx: &App,
) -> Stateful<Div> {
    const ROUND: f32 = 6.;
    let label = label.into();
    let theme = cx.theme();
    let (hover, ring, muted) = (theme.list_hover, theme.ring, theme.muted_foreground);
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
        .rounded(px(ROUND))
        .cursor_pointer()
        .relative()
        // The glow draws the color. This only asks for a frame when the mouse comes or goes.
        .hover(|style| style)
        .active(move |style| style.bg(hover).text_color(muted))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .child(Glow::new(hover, px(ROUND), felt))
}

/// Home, and every folder from the drive or server down to `path`, with its name.
fn breadcrumbs(path: &Path) -> Vec<(String, PathBuf)> {
    let crumb = |folder: &Path| {
        // The server stands before it already.
        let share = shares::share_name(folder).map(|name| name.to_string_lossy().into_owned());
        (share.unwrap_or_else(|| name_of(folder)), folder.to_owned())
    };
    let way = std::iter::successors(Some(path.to_owned()), |folder| shares::parent(folder));
    let mut crumbs: Vec<_> = way.map(|folder| crumb(&folder)).collect();
    if !is_home(path) {
        crumbs.push(crumb(&home()));
    }
    crumbs.reverse();
    crumbs
}

impl Browser {
    /// Writes the new sizes once, at the end.
    fn end_resizing(&mut self, cx: &mut Context<Self>) {
        let sidebar = std::mem::take(&mut self.resizing_sidebar);
        let preview = std::mem::take(&mut self.resizing_preview);
        if self.moved_border.take().is_some() || preview || sidebar {
            self.save(cx);
            cx.notify();
        }
    }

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
                        .child(self.spring_over(Target::Folder(None, path.clone()), cx))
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

    fn render_tabs(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_tab = self.panes[pane].active;
        // The tabs behind a closed one glide into its place.
        let gap = self.motion.gap(pane, window, cx);
        let gap_before = |index: usize| {
            let gap = gap.filter(|(at, _)| *at == index);
            gap.map(|(_, width)| div().flex_none().w(width).into_any_element())
        };
        let count = self.panes[pane].tabs.len();
        let tabs = self.panes[pane]
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let active = index == active_tab;
                let theme = cx.theme();
                let (hover, background, ring) = (theme.list_hover, self.sheet(cx), theme.ring);
                let picture = match &tab.path {
                    path if is_home(path) => "home",
                    path if is_bin(path) => "recycle-bin",
                    _ => "folder",
                };
                let full_path: SharedString = tab.path.to_string_lossy().into_owned().into();
                let opened = self.motion.opened(tab.id, window, cx);
                let switched = self.motion.switched(tab.id, window, cx);
                let width = tab.title_width.clone();
                let (id, name) = (tab.id, tab.title());
                let title = div()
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
                    .when(active, |tab| tab.bg(background.opacity(switched)))
                    .relative()
                    .when(opened < 1., |tab| {
                        tab.opacity(opened).top(px(6. * (1. - opened)))
                    })
                    .when(!active, |tab| tab.hover(move |style| style.bg(hover)))
                    .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx))
                    .debug_selector(move || format!("tab-{pane}-{index}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_tab(pane, index, window, cx);
                    }))
                    .on_drag(DraggedTab(id), move |_, _, _, cx| {
                        cx.new(|_| Ghost::new(name.clone().into()))
                    })
                    .drag_over::<DraggedTab>(move |style, _, _, _| {
                        style.bg(hover).border_color(ring)
                    })
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                        cx.stop_propagation();
                        this.move_tab(dragged.0, pane, index, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            this.close_tab(pane, index, window, cx)
                        }),
                    )
                    .child(symbol(picture, 18.))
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
                    .child(
                        canvas(
                            move |bounds, _, _| width.set(bounds.size.width),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(self.spring_over(Target::Tab(tab.id), cx));
                [gap_before(index), Some(title.into_any_element())]
            });
        let tabs = div()
            .id(("tabs", pane))
            .role(Role::TabList)
            .aria_label("Open folders")
            .flex()
            .flex_1()
            .min_w_0()
            .px_1()
            .overflow_x_scroll()
            // Behind the last tab.
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                this.move_tab(dragged.0, pane, usize::MAX, window, cx);
            }))
            .children(tabs.flatten().flatten())
            .children(gap_before(count))
            .child(
                button(("new-tab", pane), "New tab", cx)
                    .size(px(32.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_pane(pane, window, cx);
                        this.run(Command::NewTab, window, cx);
                    }))
                    .child(icon(ADD).text_size(px(12.))),
            );
        // The last pane is closed with the window.
        let close = (self.panes.len() > 1).then(|| {
            button(("close-pane", pane), Command::ClosePane.title(), cx)
                .debug_selector(move || format!("close-pane-{pane}"))
                .flex_none()
                .size(px(32.))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_pane(pane, window, cx);
                }))
                .child(icon(CLOSE).text_size(px(12.)))
        });
        div().row().flex_none().w_full().child(tabs).children(close)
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

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_name_field(window, cx);
        self.follow_selection(window, cx);
        self.follow_levels(cx);
        self.motion.follow_overlay(self.overlay, cx);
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
                if this.name_next(1, window, cx) {
                } else if this.overlay == Overlay::None {
                    window.focus_next(cx);
                } else {
                    this.focus_in_dialog(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                if this.name_next(-1, window, cx) {
                } else if this.overlay == Overlay::None {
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
            .on_drag_move(cx.listener(Self::follow_files::<Dragged>))
            .on_drag_move(cx.listener(Self::follow_tab))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::drop_tab_outside))
            .on_drag_move(cx.listener(Self::follow_files::<ExternalPaths>))
            .on_drag_move(cx.listener(Self::on_drag_move))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    // It was released outside of the window.
                    this.end_resizing(cx);
                    return;
                }
                if this.move_border(event.position.x, window, cx) {
                } else if this.resizing_sidebar {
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
                cx.listener(|this, _, _, cx| this.end_resizing(cx)),
            )
            .child(
                TitleBar::new().bg(transparent_black()).border_b_0().child(
                    div()
                        .row()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .child(symbol("folder", 16.))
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
    fn breadcrumbs_cover_drives_and_shares() {
        let names = |path: &str| -> Vec<String> {
            let crumbs = breadcrumbs(Path::new(path));
            assert_eq!(crumbs.last().unwrap().1, Path::new(path));
            crumbs.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(r"C:\"), ["Home", "C:"]);
        assert_eq!(names(r"C:\a\b c"), ["Home", "C:", "a", "b c"]);
        assert_eq!(names(r"\\server\share\x"), ["Home", "server", "share", "x"]);
        assert_eq!(names(r"\\server"), ["Home", "server"]);
        assert_eq!(names(&home().to_string_lossy()), ["Home"]);
        // A server that runs Windows.
        let windows = names(r"\\sftp:\me@host,23\C:\Users");
        assert_eq!(windows, ["Home", "me@host:23", "C:", "Users"]);
    }
}
