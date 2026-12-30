// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The Home page: the user's folders, the drives of this PC, and the places in the cloud and
//! on the network. It is shown in a tab like a folder, but there is no folder behind it.

use std::path::{Path, PathBuf};

use apilage_core::command::Command;
use apilage_fs::places::{Drive, DriveKind};
use apilage_fs::shares::{is_server, share_name};
use gpui::{
    AnyElement, App, Context, Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Role,
    SharedString, Stateful, Window, div, prelude::*, px, relative,
};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::context::About;
use crate::direction::{self, Directed as _};
use crate::format;
use crate::language::tr;
use crate::remote::{self, is_remote};
use crate::symbols::{of_known, symbol};
use crate::tab::name_of;
use crate::trash::is_bin;
use crate::ui::{button, icon};

/// A server name cannot contain a colon, so this is never the path of a real folder.
const HOME: &str = r"\\home:\This PC";
/// The narrowest tile. More of them stand side by side in a wide pane.
const TILE: f32 = 220.;
/// Drives also have numbers, a bar and buttons.
const DRIVE_TILE: f32 = 272.;
const GAP: f32 = 8.;
const MARGIN: f32 = 16.;
const RECENT_SHOWN: usize = 6;
/// From here on a drive counts as almost full.
const FULL: f32 = 0.9;
const WARNING: &str = "\u{e7ba}";
const CHART: &str = "\u{eb05}";
const EJECT: &str = "\u{f847}";

pub fn home() -> PathBuf {
    HOME.into()
}

pub fn is_home(path: &Path) -> bool {
    path == Path::new(HOME)
}

/// Commands that need no folder. All others would act on a place that does not exist.
pub fn works_at_home(command: Command) -> bool {
    matches!(
        command,
        Command::CommandPalette
            | Command::Search
            | Command::SearchHere
            | Command::NewTab
            | Command::CloseTab
            | Command::NextTab
            | Command::PreviousTab
            | Command::MoveTabToWindow
            | Command::NewWindow
            | Command::ToggleDualPane
            | Command::AddPane
            | Command::ClosePane
            | Command::PaneLayout
            | Command::SwitchPane
            | Command::SaveWorkspace
            | Command::ShowWorkspaces
            | Command::GoHome
            | Command::ShowBin
            | Command::RestoreFromBin
            | Command::EmptyBin
            | Command::Back
            | Command::Forward
            | Command::Up
            | Command::Refresh
            | Command::GoToFolder
            | Command::EditPath
            | Command::ToggleHidden
            | Command::ToggleExtensions
            | Command::TogglePreview
            | Command::ToggleThumbnails
            | Command::ToggleSidebar
            | Command::ToggleDensity
            | Command::ThemeLight
            | Command::ThemeDark
            | Command::ThemeSystem
            | Command::Undo
            | Command::Redo
            | Command::ShowMarked
            | Command::ForgetPasswords
            | Command::VerifyCopies
            | Command::ConnectServer
            | Command::MapDrive
            | Command::OpenSettings
            | Command::QuickSetup
            | Command::UseAsDefault
            | Command::ResetSettings
            | Command::CheckForUpdates
            | Command::ReportProblem
            | Command::About
            | Command::Quit
    )
}

/// True for the pages that are shown in a tab but have no folder behind them.
pub fn is_page(path: &Path) -> bool {
    is_home(path) || is_bin(path)
}

/// Whether the command makes sense while this page is shown.
pub fn works_on_page(path: &Path, command: Command) -> bool {
    works_at_home(command)
        || is_bin(path)
            && matches!(
                command,
                Command::SelectAll
                    | Command::InvertSelection
                    | Command::Delete
                    | Command::DeletePermanently
            )
}

/// The used part of a drive from zero to one, and whether it is almost full.
pub fn fullness(drive: &Drive) -> Option<(f32, bool)> {
    let space = drive.space?;
    let used = 1. - space.free as f32 / space.total.max(1) as f32;
    Some((used, used > FULL))
}

pub fn bar(used: f32, full: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let color = if full { theme.danger } else { theme.primary };
    div()
        .row()
        .rounded(px(2.))
        .bg(theme.border)
        .child(div().h_full().w(relative(used)).rounded(px(2.)).bg(color))
}

fn section(title: &'static str) -> Div {
    div()
        .pt_4()
        .pb_2()
        .font_weight(FontWeight::SEMIBOLD)
        .child(tr(title))
}

impl Browser {
    /// True, with a message, if the command needs a folder and the Home page is shown.
    pub fn refuse_at_home(&mut self, command: Command) -> bool {
        let other = self.other_pane();
        let other = other.is_some_and(|pane| is_page(&pane.tabs[pane.active].path));
        let uses_other = matches!(
            command,
            Command::CopyToOtherPane
                | Command::MoveToOtherPane
                | Command::ExtractToOtherPane
                | Command::CompareFolders
        );
        let path = &self.tab().path;
        let here = is_page(path) && self.acting_on.is_none();
        let refused = here && !works_on_page(path, command) || uses_other && other;
        if refused {
            self.message = Some("Open a folder first.".into());
        }
        refused
    }

    /// The arrow keys go through the tiles. Enter opens one.
    pub fn on_home_key(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match direction::key(&event.keystroke.key) {
            "right" | "down" => window.focus_next(cx),
            "left" | "up" => window.focus_prev(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn tile(
        &self,
        id: (&'static str, usize),
        label: SharedString,
        width: f32,
        cx: &App,
    ) -> Stateful<Div> {
        button(id, label, cx)
            .role(Role::Link)
            .anchored_at_start()
            .w(px(width))
            .px_3()
            .gap_3()
            .bg(self.card(cx))
            .border_color(cx.theme().border)
    }

    /// A tile that opens a folder.
    fn place_tile(
        &self,
        id: (&'static str, usize),
        path: &Path,
        label: SharedString,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (open, menu) = (path.to_owned(), path.to_owned());
        self.tile(id, label, width, cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.navigate(open.clone(), window, cx);
                this.focus_list(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(About::Place, Some(&menu), event.position, window, cx);
                }),
            )
    }

    fn folder_tile(
        &self,
        id: (&'static str, usize),
        path: &Path,
        name: String,
        picture: &'static str,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = SharedString::from(name);
        let below = match apilage_fs::shares::parent(path).filter(|_| !is_remote(path)) {
            Some(parent) => parent.display().to_string(),
            None => String::new(),
        };
        self.place_tile(id, path, name.clone(), width, cx)
            .h(px(56.))
            .child(symbol(picture, 32.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_sm().child(name))
                    .when(!below.is_empty(), |text| {
                        text.child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(below),
                        )
                    }),
            )
            .into_any_element()
    }

    fn drive_tile(
        &self,
        index: usize,
        drive: &Drive,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (danger, muted) = (cx.theme().danger, cx.theme().muted_foreground);
        let name: SharedString = drive_label(drive).into();
        let kind = match drive.kind {
            DriveKind::Local => "Drive",
            DriveKind::Removable => "Removable drive",
            DriveKind::Network => "Network drive",
            DriveKind::Optical => "CD or DVD",
        };
        let about = drive.space.map_or(tr(kind), |space| {
            tr(format!(
                "{} free of {}",
                format::bytes(space.free),
                format::bytes(space.total)
            ))
        });
        let fullness = fullness(drive);
        let full = fullness.is_some_and(|(_, full)| full);
        // Not only the color and the sign say that there is little space.
        let spoken = match full {
            true => format!("{name}, {} {about}", tr("Almost full:")),
            false => format!("{name}, {about}"),
        };
        // Counting on a server would take very long, and a CD has nothing to clean up.
        let can_measure =
            drive.space.is_some() && matches!(drive.kind, DriveKind::Local | DriveKind::Removable);
        let measure = can_measure.then(|| {
            let root = drive.root.clone();
            self.tile_tool(("home-space", index), "Show what uses the space", CHART, cx)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.measure_space_of(root.clone(), window, cx);
                }))
        });
        let eject = (drive.is_pluggable() && self.can_eject(&drive.root)).then(|| {
            let root = drive.root.clone();
            self.tile_tool(("home-eject", index), "Eject this drive", EJECT, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.eject(root.clone(), cx);
                    cx.notify();
                }))
        });
        self.place_tile(("home-drive", index), &drive.root, spoken.into(), width, cx)
            .pad_end(px(6.))
            .debug_selector({
                let root = drive.root.display().to_string();
                move || format!("home-{root}")
            })
            .h(px(80.))
            .child(symbol(drive_symbol(drive), 40.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .row()
                            .items_center()
                            .gap_1()
                            .text_sm()
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .children(full.then(|| icon(WARNING).text_color(danger))),
                    )
                    .children(fullness.map(|(used, full)| bar(used, full, cx).w_full().h(px(5.))))
                    .child(
                        // The words beside the sign would leave no room for the numbers.
                        div().truncate().text_xs().text_color(muted).child(about),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap_1()
                    .children(measure)
                    .children(eject),
            )
            .into_any_element()
    }

    /// A small button on a tile. The tile itself must not feel the click.
    fn tile_tool(
        &self,
        id: (&'static str, usize),
        label: &'static str,
        sign: &'static str,
        cx: &App,
    ) -> Stateful<Div> {
        button(id, label, cx)
            .debug_selector(move || format!("{}-{}", id.0, id.1))
            .size(px(28.))
            .text_color(cx.theme().muted_foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon(sign))
    }

    pub fn render_home(&self, pane: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let space = (self.pane_width(pane, window) - 2. * MARGIN).max(TILE);
        let width_of = |narrowest: f32| {
            let columns = ((space + GAP) / (narrowest + GAP)).floor().clamp(1., 6.);
            ((space + GAP) / columns - GAP).floor()
        };
        let width = width_of(TILE);
        let grid = |tiles: Vec<AnyElement>| div().row().flex_wrap().gap(px(GAP)).children(tiles);
        let mut page: Vec<Div> = Vec::new();

        let known: Vec<_> = self.known.iter().enumerate().collect();
        let tiles = known.into_iter().map(|(index, (kind, path))| {
            let (id, look) = (("home-known", index), of_known(*kind));
            self.folder_tile(id, path, name_of(path), look, width, cx)
        });
        let tiles: Vec<_> = tiles.collect();
        if !tiles.is_empty() {
            page.extend([section("Your folders"), grid(tiles)]);
        }

        let drives = self.drives.iter().enumerate();
        let tiles = drives.map(|(index, drive)| {
            self.drive_tile(index, drive, width_of(DRIVE_TILE).max(TILE), cx)
        });
        let tiles: Vec<_> = tiles.collect();
        page.extend([section("This PC"), grid(tiles)]);

        let mut more: Vec<(PathBuf, String, &'static str)> = Vec::new();
        for (accounts, picture) in [(&self.accounts, "cloud"), (&self.linux, "linux")] {
            let accounts = accounts.iter();
            more.extend(accounts.map(|a| (a.folder.clone(), a.name.clone(), picture)));
        }
        more.extend(self.phones.iter().map(|phone| {
            let folder = apilage_remote::Server::phone(phone).path("");
            (folder, phone.clone(), "phone")
        }));
        let mut tiles: Vec<AnyElement> = more
            .iter()
            .enumerate()
            .map(|(index, (path, name, picture))| {
                let (id, look) = (("home-more", index), *picture);
                self.folder_tile(id, path, name.clone(), look, width, cx)
            })
            .collect();
        for (index, (command, text)) in [
            (Command::ConnectServer, "Connect to a server..."),
            (Command::MapDrive, "Map a network drive..."),
        ]
        .into_iter()
        .enumerate()
        {
            let label = tr(text);
            tiles.push(
                self.tile(("home-connect", index), label.clone(), width, cx)
                    .role(Role::Button)
                    .h(px(56.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run(command, window, cx);
                    }))
                    .child(symbol("network-drive", 32.))
                    .child(div().min_w_0().truncate().text_sm().child(label))
                    .into_any_element(),
            );
        }
        page.extend([section("Cloud and network"), grid(tiles)]);

        let recent = &self.settings.recent[..self.settings.recent.len().min(RECENT_SHOWN)];
        for (title, id, paths, look) in [
            (
                "Favorites",
                "home-star",
                &self.settings.favorites[..],
                "star",
            ),
            ("Recent", "home-recent", recent, "clock"),
        ] {
            let tiles = paths.iter().enumerate();
            let tiles = tiles.map(|(at, path)| {
                let look = self.special_look(path).unwrap_or(look);
                self.folder_tile((id, at), path, name_of(path), look, width, cx)
            });
            let tiles: Vec<_> = tiles.collect();
            if !tiles.is_empty() {
                page.extend([section(title), grid(tiles)]);
            }
        }
        div()
            .id(("home", pane))
            .debug_selector(|| "home".to_owned())
            .flex_1()
            .min_h_0()
            .px(px(MARGIN))
            .pb_4()
            .overflow_y_scroll()
            .children((!self.settings.quick_setup_done).then(|| self.render_quick_setup(space, cx)))
            .children(page)
            .into_any_element()
    }
}

impl Browser {
    /// The picture of a place that is more than a folder, such as a drive, a computer in the
    /// network or the storage of a phone. Looks only at the path.
    pub fn special_look(&self, path: &Path) -> Option<&'static str> {
        if is_home(path) {
            return Some("home");
        }
        if is_bin(path) {
            return Some("recycle-bin");
        }
        if is_remote(path) {
            return remote::look_of(path);
        }
        if is_server(path) {
            return Some("server");
        }
        if let Some(drive) = self.drives.iter().find(|drive| drive.root == path) {
            return Some(drive_symbol(drive));
        }
        let mut systems = self.linux.iter();
        if systems.any(|system| system.folder == path) {
            return Some("linux");
        }
        if share_name(path).is_some() {
            return Some("shared-folder");
        }
        let mut accounts = self.accounts.iter();
        if accounts.any(|account| account.folder == path) {
            return Some("cloud");
        }
        let known = self.known.iter().find(|(_, folder)| folder == path);
        known.map(|(kind, _)| of_known(*kind))
    }
}

pub fn drive_symbol(drive: &Drive) -> &'static str {
    match drive.kind {
        DriveKind::Network => "network-drive",
        _ if drive.is_online() => "cloud",
        DriveKind::Optical => "optical-drive",
        DriveKind::Removable => "removable-drive",
        DriveKind::Local => "drive",
    }
}

/// Such as "Data (D:)", or only "D:" without a name.
pub fn drive_label(drive: &Drive) -> String {
    let letter = drive.root.to_string_lossy();
    let letter = letter.trim_end_matches('\\');
    match drive.label.as_str() {
        "" => letter.to_owned(),
        label => format!("{label} ({letter})"),
    }
}

#[cfg(test)]
mod tests {
    use apilage_fs::places::Space;

    use super::*;

    #[test]
    fn home_is_no_real_folder() {
        assert!(is_home(&home()));
        assert_eq!(home().parent(), None);
        assert!(!is_remote(&home()));
        // Windows refuses the name, so nothing can ever be written there.
        assert!(std::fs::create_dir(home()).is_err());
        assert!(!home().exists());
    }

    #[test]
    fn nothing_that_changes_files_runs_at_home() {
        for command in [
            Command::Paste,
            Command::NewItem,
            Command::NewFolder,
            Command::NewFile,
            Command::Delete,
            Command::DeletePermanently,
            Command::Shred,
            Command::Rename,
            Command::ExtractHere,
            Command::ExportProfile,
            Command::OpenTerminal,
            Command::Properties,
        ] {
            assert!(!works_at_home(command), "{command:?}");
        }
    }

    #[test]
    fn drives_are_named_and_measured() {
        let mut drive = Drive {
            root: r"D:\".into(),
            kind: DriveKind::Local,
            label: "Data".into(),
            space: Some(Space {
                free: 5,
                total: 100,
            }),
            target: None,
            external: false,
        };
        assert_eq!(drive_label(&drive), "Data (D:)");
        assert!(fullness(&drive).unwrap().1);
        (drive.label, drive.space) = (String::new(), None);
        assert_eq!(drive_label(&drive), "D:");
        assert!(fullness(&drive).is_none());
    }
}
