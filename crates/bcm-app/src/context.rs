// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The right-click menu: our own commands at once, then those of Windows and its extensions
//! when the shell host has read them. An extension that hangs never delays the first part.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bcm_archive::Format;
use bcm_core::category::Category;
use bcm_core::command::Command;
use bcm_fs::places::DriveKind;
use bcm_ops::split::first_part;
use bcm_shell_host::{MenuItem, Request, Response, ShellClient};
use gpui::{
    AnyElement, Context, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Role,
    ScrollHandle, Window, anchored, deferred, div, point, prelude::*, px,
};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, Overlay, lock};
use crate::format;
use crate::history;
use crate::language::tr;
use crate::media::Media;
use crate::remote;
use crate::ui::{command_icon, icon};
use crate::vault::is_locked;

/// Extensions that need longer are given up, and their process is restarted.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Reading a Windows menu for more items would take too long.
const MOST_ITEMS: usize = 500;

const ITEM: &[&[Command]] = &[
    &[
        Command::Open,
        Command::OpenInNewTab,
        Command::OpenWith,
        Command::OpenTerminal,
    ],
    &[Command::Cut, Command::Copy, Command::CopyPath],
    &[
        Command::ExtractHere,
        Command::ExtractToOtherPane,
        Command::TestArchive,
    ],
    &[
        Command::Rename,
        Command::Delete,
        Command::Compress,
        Command::EditMarks,
    ],
    &[
        Command::ConvertImages,
        Command::JoinParts,
        Command::CompareFiles,
        Command::CompareFolders,
        Command::MeasureSpace,
        Command::Checksums,
        Command::EditDetails,
        Command::ShowHiddenData,
    ],
    &[
        Command::Lock,
        Command::Unlock,
        Command::ChangeLockPassword,
        Command::Shred,
    ],
    &[Command::KeepOnDevice, Command::FreeUpSpace],
    &[Command::Properties],
];
/// Inside an archive.
const PACKED: &[&[Command]] = &[
    &[Command::Open],
    &[Command::ExtractHere, Command::ExtractToOtherPane],
    &[Command::Delete],
    &[Command::SelectAll, Command::CopyPath],
];
/// On a server.
const REMOTE: &[&[Command]] = &[
    &[Command::Open, Command::OpenInNewTab],
    &[Command::CopyToOtherPane],
    &[Command::Rename, Command::Delete],
    &[Command::NewFolder, Command::SelectAll, Command::CopyPath],
];
const FOLDER: &[&[Command]] = &[
    &[Command::Paste, Command::NewFolder, Command::NewFile],
    &[
        Command::ViewDetails,
        Command::ViewList,
        Command::ViewGrid,
        Command::ViewGallery,
        Command::ViewColumns,
        Command::ToggleFlat,
    ],
    &[Command::SelectAll, Command::Refresh, Command::Undo],
    &[Command::MeasureSpace, Command::FindDuplicates],
    &[
        Command::ToggleFavorite,
        Command::OpenTerminal,
        Command::CopyPath,
    ],
    &[Command::Properties],
];
const FOUND: &[&[Command]] = &[
    &[Command::Open, Command::ShowInFolder, Command::OpenWith],
    &[Command::Cut, Command::Copy, Command::CopyPath],
    &[Command::Rename, Command::Delete],
    &[Command::Properties],
];
const PLACE: &[&[Command]] = &[
    &[Command::Open, Command::OpenInNewTab, Command::OpenTerminal],
    &[
        Command::ReconnectDrive,
        Command::DisconnectDrive,
        Command::EjectDrive,
    ],
    &[Command::CopyPath, Command::Properties],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// The selected items.
    Items,
    /// The shown folder itself.
    Folder,
    /// A line of the sidebar.
    Place,
    /// A file that was found by a search.
    FoundFile,
}

pub enum Windows {
    Loading,
    Ready(Vec<MenuItem>),
    Failed(String),
}

pub struct ContextMenu {
    id: u64,
    position: Point<Pixels>,
    paths: Vec<PathBuf>,
    is_file: bool,
    elsewhere: bool,
    commands: Vec<Vec<Command>>,
    pub windows: Windows,
    /// Submenus of Windows that are open, by position.
    open: HashSet<usize>,
    /// The chosen line, counting only lines that can be chosen.
    chosen: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Separator,
    Command(Command),
    /// Position in the items of Windows.
    Windows(usize),
    Submenu(usize),
}

pub fn menu_client() -> ShellClient {
    ShellClient::new(history::host_program(), TIMEOUT)
}

/// For work in which Windows can ask the user something. In a process of its own, so that
/// menus still open meanwhile.
pub fn network_client() -> ShellClient {
    ShellClient::new(history::host_program(), Duration::from_secs(30 * 60))
}

/// The visible lines, without separators at the ends or next to each other.
fn lines(commands: &[Vec<Command>], windows: &[MenuItem], open: &HashSet<usize>) -> Vec<Line> {
    let mut lines = Vec::new();
    for group in commands {
        lines.extend(group.iter().copied().map(Line::Command));
        lines.push(Line::Separator);
    }
    let mut hidden_below = None;
    for (index, item) in windows.iter().enumerate() {
        if hidden_below.is_some_and(|depth| item.depth > depth) {
            continue;
        }
        hidden_below = None;
        lines.push(if item.submenu {
            if !open.contains(&index) {
                hidden_below = Some(item.depth);
            }
            Line::Submenu(index)
        } else if item.is_separator() {
            Line::Separator
        } else {
            Line::Windows(index)
        });
    }
    lines.dedup_by(|a, b| *a == Line::Separator && *b == Line::Separator);
    if lines.last() == Some(&Line::Separator) {
        lines.pop();
    }
    lines
}

impl ContextMenu {
    pub fn lines(&self) -> Vec<Line> {
        let windows = match &self.windows {
            Windows::Ready(items) => &items[..],
            Windows::Loading | Windows::Failed(_) => &[],
        };
        lines(&self.commands, windows, &self.open)
    }

    fn choices(&self) -> Vec<Line> {
        let mut lines = self.lines();
        lines.retain(|line| match line {
            Line::Separator => false,
            Line::Windows(index) => self.item(*index).is_some_and(|item| item.enabled),
            Line::Command(_) | Line::Submenu(_) => true,
        });
        lines
    }

    fn item(&self, index: usize) -> Option<&MenuItem> {
        match &self.windows {
            Windows::Ready(items) => items.get(index),
            Windows::Loading | Windows::Failed(_) => None,
        }
    }
}

impl Browser {
    /// Opens the menu with the keyboard, beside the list.
    pub fn open_menu_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let about = if self.tab().marked.is_empty() {
            About::Folder
        } else {
            About::Items
        };
        let sidebar = if self.settings.show_sidebar {
            self.settings.sidebar_width as f32
        } else {
            0.
        };
        let place = self.pane_place(self.active_pane);
        let left = self.pane_width(self.active_pane, window) * place.column as f32;
        let height = f32::from(window.viewport_size().height) - 130.;
        let top = 130. + height * place.row as f32 / place.rows as f32;
        let position = point(px(sidebar + left + 60.), px(top));
        self.open_menu(about, None, position, window, cx);
    }

    pub fn open_menu(
        &mut self,
        about: About,
        place: Option<&Path>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let packed = self.tab().archive.is_some() && matches!(about, About::Items | About::Folder);
        let remote = match (about, place) {
            (About::Items | About::Folder, _) => remote::is_remote(&self.tab().path),
            (_, place) => place.is_some_and(remote::is_remote),
        };
        let (paths, groups) = match about {
            About::Items if packed => (self.tab().marked_paths(), PACKED),
            About::Folder if packed => (vec![self.tab().path.clone()], &PACKED[1..]),
            About::Items if remote => (self.tab().marked_paths(), REMOTE),
            About::Items => (self.tab().marked_paths(), ITEM),
            About::Folder => (vec![self.tab().path.clone()], FOLDER),
            About::Place => (place.map(Path::to_owned).into_iter().collect(), PLACE),
            About::FoundFile => (place.map(Path::to_owned).into_iter().collect(), FOUND),
        };
        if paths.is_empty() {
            return;
        }
        let folders = match about {
            About::Items => self.tab().marked_entries().all(|entry| entry.is_dir()),
            About::Folder | About::Place => true,
            About::FoundFile => false,
        };
        let archives = packed || paths.iter().all(|path| Format::of(path).is_some());
        let two_panes = self.panes.len() > 1;
        let fits = |command: &Command| match command {
            command if remote && !remote::works(*command) => false,
            Command::CopyToOtherPane => two_panes,
            Command::ExtractHere => archives,
            Command::ExtractToOtherPane => archives && two_panes,
            Command::TestArchive => archives && paths.len() == 1,
            Command::Delete => about != About::Folder,
            Command::MeasureSpace => folders && paths.len() == 1,
            Command::CompareFolders => folders && paths.len() == 2,
            Command::CompareFiles => !folders && paths.len() == 2,
            Command::Checksums => !folders,
            Command::EditDetails => paths.iter().all(|path| Media::of(path).is_some()),
            Command::ShowHiddenData => paths.len() == 1,
            Command::Lock => paths.len() == 1 && !is_locked(&paths[0]),
            Command::Unlock | Command::ChangeLockPassword => {
                paths.len() == 1 && is_locked(&paths[0])
            }
            Command::Shred => about != About::Folder,
            Command::JoinParts => paths.len() == 1 && first_part(&paths[0]).is_some(),
            Command::ConvertImages => paths.iter().all(|path| {
                let ending = path.extension().and_then(|ending| ending.to_str());
                ending.is_some_and(|ending| Category::of(ending) == Category::Image)
            }),
            Command::OpenInNewTab => folders,
            Command::OpenTerminal => folders && paths.len() == 1,
            Command::OpenWith => !folders && paths.len() == 1,
            // Several selected items open the batch rename.
            Command::Rename => paths.len() == 1 || about == About::Items,
            Command::KeepOnDevice | Command::FreeUpSpace => self.in_onedrive(&paths[0]),
            Command::EjectDrive => self.can_eject(&paths[0]),
            Command::ReconnectDrive | Command::DisconnectDrive => self
                .drives
                .iter()
                .any(|drive| drive.kind == DriveKind::Network && drive.root == paths[0]),
            _ => true,
        };
        let commands = groups
            .iter()
            .map(|group| group.iter().copied().filter(fits).collect::<Vec<_>>())
            .filter(|group| !group.is_empty())
            .collect();
        let id = self.new_id();
        let too_many = paths.len() > MOST_ITEMS;
        self.context = Some(ContextMenu {
            id,
            position,
            paths: paths.clone(),
            commands,
            windows: if packed || remote {
                Windows::Ready(Vec::new())
            } else if too_many {
                Windows::Failed("Too many items for the Windows menu".to_owned())
            } else {
                Windows::Loading
            },
            open: HashSet::new(),
            chosen: None,
            is_file: about == About::FoundFile,
            elsewhere: matches!(about, About::FoundFile | About::Place),
        });
        self.menu_scroll = ScrollHandle::new();
        self.overlay = Overlay::Menu;
        self.menu_focus.focus(window, cx);
        cx.notify();
        if too_many || packed || remote {
            return;
        }
        let shell = self.menu_shell.clone();
        cx.spawn(async move |this, cx| {
            let work = async move {
                let mut items = Vec::new();
                let result = lock(&shell).call(&Request::Menu(paths), |answer| {
                    if let Response::Item(item) = answer {
                        items.push(item);
                    }
                });
                match result {
                    Ok(()) => Windows::Ready(items),
                    Err(error) => Windows::Failed(format!("Windows menu: {error}")),
                }
            };
            let windows = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(menu) = this.context.as_mut().filter(|menu| menu.id == id) {
                    menu.windows = windows;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn on_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.context.as_mut() else {
            return;
        };
        let choices = menu.choices();
        let Some(last) = choices.len().checked_sub(1) else {
            return;
        };
        let chosen = menu.chosen.map(|chosen| chosen.min(last));
        menu.chosen = match (event.keystroke.key.as_str(), chosen) {
            ("down", None) | ("home", _) => Some(0),
            ("up", None) | ("end", _) => Some(last),
            ("down", Some(at)) => Some((at + 1) % choices.len()),
            ("up", Some(at)) => Some((at + last) % choices.len()),
            ("enter" | "space" | "right" | "left", Some(at)) => {
                let key = event.keystroke.key.as_str();
                match choices[at] {
                    Line::Submenu(index) => {
                        let opens = match key {
                            "right" => true,
                            "left" => false,
                            _ => !menu.open.contains(&index),
                        };
                        if opens {
                            menu.open.insert(index);
                        } else {
                            menu.open.remove(&index);
                        }
                    }
                    line if key == "enter" || key == "space" => {
                        self.choose(line, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    _ => {}
                }
                Some(at)
            }
            _ => return,
        };
        if let Some(line) = menu.chosen.and_then(|at| choices.get(at))
            && let Some(row) = menu.lines().iter().position(|other| other == line)
        {
            self.menu_scroll.scroll_to_item(row);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn choose(&mut self, line: Line, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if let Line::Submenu(index) = line {
            if let Some(menu) = &mut self.context
                && !menu.open.remove(&index)
            {
                menu.open.insert(index);
            }
            return;
        }
        let Some(menu) = self.context.take() else {
            return;
        };
        self.dismiss(window, cx);
        match line {
            Line::Command(command) => {
                self.acting_on = Some(menu.paths);
                self.acting_on_file = menu.is_file;
                self.acting_elsewhere = menu.elsewhere;
                self.run(command, window, cx);
                self.acting_on = None;
                self.acting_on_file = false;
                self.acting_elsewhere = false;
            }
            Line::Windows(index) => {
                if let Some(item) = menu.item(index)
                    && let Some(id) = item.id
                {
                    let text = item.text.clone();
                    let paths = menu.paths;
                    self.ask_menu_host(Request::Invoke { paths, id, text }, cx);
                }
            }
            Line::Separator | Line::Submenu(_) => {}
        }
    }

    /// Sends a request that answers at once, such as showing a dialog of Windows.
    pub fn ask_menu_host(&mut self, request: Request, cx: &mut Context<Self>) {
        self.ask_host(self.menu_shell.clone(), request, cx, |_, _| {});
    }

    /// Runs `then` only if it worked.
    pub fn ask_host(
        &self,
        shell: history::Shell,
        request: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let work = async move { lock(&shell).call(&request, |_| {}) };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => then(this, cx),
                    Err(error) => this.message = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context.as_ref()?;
        let theme = cx.theme();
        let (hover, active, muted, border) = (
            theme.list_hover,
            theme.list_active,
            theme.muted_foreground,
            theme.border,
        );
        let chosen = menu.chosen.and_then(|at| menu.choices().get(at).copied());
        let lines = menu.lines().into_iter().enumerate();
        let rows = lines.map(|(row, line)| {
            let (glyph, label, keys, depth, enabled) = match line {
                Line::Separator => {
                    return div()
                        .flex_none()
                        .h(px(1.))
                        .my_1()
                        .bg(border)
                        .into_any_element();
                }
                Line::Command(command) => (
                    command_icon(command),
                    tr(command.title()).to_string(),
                    self.settings
                        .keys(command)
                        .first()
                        .map(|keys| format::keys(keys)),
                    0,
                    true,
                ),
                Line::Windows(index) | Line::Submenu(index) => {
                    let Some(item) = menu.item(index) else {
                        return div().into_any_element();
                    };
                    let arrow = match line {
                        Line::Submenu(_) if menu.open.contains(&index) => Some("\u{e70d}"),
                        Line::Submenu(_) => Some("\u{e76c}"),
                        _ => None,
                    };
                    (arrow, item.text.clone(), None, item.depth, item.enabled)
                }
            };
            let is_chosen = chosen == Some(line);
            div()
                .id(("menu", row))
                .role(Role::MenuItem)
                .aria_label(label.clone())
                .when(is_chosen, |row| row.aria_active_descendant().bg(active))
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(28.))
                .pl(px(8. + 16. * depth as f32))
                .pr_2()
                .rounded(px(4.))
                .child(div().flex_none().w(px(18.)).children(glyph.map(icon)))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .children(keys.map(|keys| div().text_xs().text_color(muted).child(keys)))
                .when(!enabled, |row| row.opacity(0.45))
                .when(enabled, |row| {
                    row.cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(line, window, cx)),
                        )
                })
                .into_any_element()
        });
        let note = match &menu.windows {
            Windows::Loading => Some("Reading the Windows menu...".to_owned()),
            Windows::Failed(message) => Some(message.clone()),
            Windows::Ready(_) => None,
        };
        let content = div()
            .id("context-menu")
            .debug_selector(|| "context-menu".to_owned())
            .role(Role::Menu)
            .aria_label(tr("Actions"))
            .track_focus(&self.menu_focus)
            .on_key_down(cx.listener(Self::on_menu_key))
            .occlude()
            .w(px(300.))
            .max_h(px(620.))
            .overflow_y_scroll()
            .track_scroll(&self.menu_scroll)
            .p_1()
            .flex()
            .flex_col()
            .text_sm()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(theme.popover)
            .shadow_lg()
            .children(rows)
            .children(note.map(|note| div().px_2().py_1().text_xs().text_color(muted).child(note)));
        // Below the menu, so that a click beside it only closes it.
        let close = || cx.listener(|this, _: &MouseDownEvent, window, cx| this.dismiss(window, cx));
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, close())
                .on_mouse_down(MouseButton::Right, close())
                .child(
                    deferred(
                        anchored()
                            .position(menu.position)
                            .snap_to_window_with_margin(px(8.))
                            .child(
                                div()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(content),
                            ),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, depth: u32, submenu: bool) -> MenuItem {
        MenuItem {
            id: (!submenu && !text.is_empty()).then_some(1),
            depth,
            enabled: true,
            submenu,
            text: text.to_owned(),
        }
    }

    #[test]
    fn submenus_open_in_place_and_separators_stay_tidy() {
        let commands = [vec![Command::Open], vec![Command::Copy]];
        let windows = [
            item("", 0, false),
            item("Send to", 0, true),
            item("Desktop", 1, false),
            item("More", 1, true),
            item("Mail", 2, false),
            item("Scan", 0, false),
            item("", 0, false),
        ];
        let shut = lines(&commands, &windows, &HashSet::new());
        assert_eq!(
            shut,
            [
                Line::Command(Command::Open),
                Line::Separator,
                Line::Command(Command::Copy),
                Line::Separator,
                Line::Submenu(1),
                Line::Windows(5),
            ]
        );
        let open = lines(&[], &windows, &HashSet::from([1]));
        assert_eq!(
            open[1..],
            [
                Line::Submenu(1),
                Line::Windows(2),
                Line::Submenu(3),
                Line::Windows(5)
            ]
        );
    }
}
