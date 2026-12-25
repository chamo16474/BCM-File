// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The Home page: the user's folders, the drives of this PC, and the places in the cloud and
//! on the network. It is shown in a tab like a folder, but there is no folder behind it.

use std::path::{Path, PathBuf};

use bcm_core::command::Command;
use bcm_fs::places::{Drive, DriveKind, Known};
use gpui::{
    AnyElement, App, Context, Div, FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent,
    Role, SharedString, Stateful, Window, div, prelude::*, px, relative,
};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::context::About;
use crate::direction::{self, Directed as _};
use crate::format;
use crate::language::tr;
use crate::remote::is_remote;
use crate::tab::name_of;
use crate::ui::{
    CLOCK, CLOUD, DRIVE, FOLDER, LINUX_SYSTEM, NETWORK_DRIVE, PHONE, STAR, button, folder_color,
    icon,
};

/// A server name cannot contain a colon, so this is never the path of a real folder.
const HOME: &str = r"\\home:\This PC";
/// The narrowest tile. More of them stand side by side in a wide pane.
const TILE: f32 = 220.;
const GAP: f32 = 8.;
const MARGIN: f32 = 16.;
const RECENT_SHOWN: usize = 6;
/// From here on a drive counts as almost full.
const FULL: f32 = 0.9;
const WARNING: &str = "\u{e7ba}";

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
            | Command::ToggleDualPane
            | Command::AddPane
            | Command::ClosePane
            | Command::PaneLayout
            | Command::SwitchPane
            | Command::SaveWorkspace
            | Command::ShowWorkspaces
            | Command::GoHome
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
            | Command::UseAsDefault
            | Command::ResetSettings
            | Command::CheckForUpdates
            | Command::ReportProblem
            | Command::About
    )
}

/// The picture and color of the user's own folders, in the sidebar and here.
pub fn known_look(kind: Known, cx: &App) -> (&'static str, Hsla) {
    let theme = cx.theme();
    match kind {
        Known::Desktop => ("\u{e7f4}", theme.cyan),
        Known::Downloads => ("\u{e896}", theme.green),
        Known::Documents => ("\u{e8a5}", theme.blue),
        Known::Pictures => ("\u{e91b}", theme.magenta),
        Known::Music => ("\u{e8d6}", theme.red),
        Known::Videos => ("\u{e714}", theme.magenta),
    }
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
        let other = other.is_some_and(|pane| is_home(&pane.tabs[pane.active].path));
        let uses_other = matches!(
            command,
            Command::CopyToOtherPane
                | Command::MoveToOtherPane
                | Command::ExtractToOtherPane
                | Command::CompareFolders
        );
        let here = is_home(&self.tab().path) && self.acting_on.is_none();
        let refused = here && !works_at_home(command) || uses_other && other;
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
        (glyph, color): (&'static str, Hsla),
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = SharedString::from(name);
        let below = match path.parent().filter(|_| !is_remote(path)) {
            Some(parent) => parent.display().to_string(),
            None => String::new(),
        };
        self.place_tile(id, path, name.clone(), width, cx)
            .h(px(56.))
            .child(icon(glyph).text_size(px(22.)).text_color(color))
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
        let spoken = format!("{name}, {about}");
        self.place_tile(("home-drive", index), &drive.root, spoken.into(), width, cx)
            .debug_selector({
                let root = drive.root.display().to_string();
                move || format!("home-{root}")
            })
            .h(px(80.))
            .child(
                icon(drive_glyph(drive))
                    .text_size(px(26.))
                    .text_color(cx.theme().primary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().truncate().text_sm().child(name))
                    .children(fullness.map(|(used, full)| bar(used, full, cx).w_full().h(px(5.))))
                    .child(
                        div()
                            .row()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(muted)
                            // Not only the color says that there is little space.
                            .when(full, |line| {
                                line.child(icon(WARNING).text_color(danger))
                                    .child(div().flex_none().child(tr("Almost full:")))
                            })
                            .child(div().min_w_0().truncate().child(about)),
                    ),
            )
            .into_any_element()
    }

    pub fn render_home(&self, pane: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let space = (self.pane_width(pane, window) - 2. * MARGIN).max(TILE);
        let columns = ((space + GAP) / (TILE + GAP)).floor().clamp(1., 6.);
        let width = ((space + GAP) / columns - GAP).floor();
        let grid = |tiles: Vec<AnyElement>| div().row().flex_wrap().gap(px(GAP)).children(tiles);
        let mut page: Vec<Div> = Vec::new();

        let known: Vec<_> = self.known.iter().enumerate().collect();
        let tiles = known.into_iter().map(|(index, (kind, path))| {
            let (id, look) = (("home-known", index), known_look(*kind, cx));
            self.folder_tile(id, path, name_of(path), look, width, cx)
        });
        let tiles: Vec<_> = tiles.collect();
        if !tiles.is_empty() {
            page.extend([section("Your folders"), grid(tiles)]);
        }

        let drives = self.drives.iter().enumerate();
        let tiles = drives.map(|(index, drive)| self.drive_tile(index, drive, width, cx));
        let tiles: Vec<_> = tiles.collect();
        page.extend([section("This PC"), grid(tiles)]);

        let accent = cx.theme().primary;
        let mut more: Vec<(PathBuf, String, &'static str)> = Vec::new();
        for (accounts, glyph) in [(&self.accounts, CLOUD), (&self.linux, LINUX_SYSTEM)] {
            let accounts = accounts.iter();
            more.extend(accounts.map(|a| (a.folder.clone(), a.name.clone(), glyph)));
        }
        more.extend(self.phones.iter().map(|phone| {
            let folder = bcm_remote::Server::phone(phone).path("");
            (folder, phone.clone(), PHONE)
        }));
        let mut tiles: Vec<AnyElement> = more
            .iter()
            .enumerate()
            .map(|(index, (path, name, glyph))| {
                let (id, look) = (("home-more", index), (*glyph, accent));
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
                    .child(icon(NETWORK_DRIVE).text_size(px(22.)).text_color(accent))
                    .child(div().min_w_0().truncate().text_sm().child(label))
                    .into_any_element(),
            );
        }
        page.extend([section("Cloud and network"), grid(tiles)]);

        let (star, folder) = ((STAR, accent), folder_color(cx));
        let recent = &self.settings.recent[..self.settings.recent.len().min(RECENT_SHOWN)];
        for (title, id, paths, look) in [
            ("Favorites", "home-star", &self.settings.favorites[..], star),
            ("Recent", "home-recent", recent, (CLOCK, folder)),
        ] {
            let tiles = paths.iter().enumerate();
            let tiles = tiles
                .map(|(at, path)| self.folder_tile((id, at), path, name_of(path), look, width, cx));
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
            .children(page)
            .into_any_element()
    }
}

pub fn drive_glyph(drive: &Drive) -> &'static str {
    match drive.kind {
        DriveKind::Network => NETWORK_DRIVE,
        _ if drive.is_online() => CLOUD,
        DriveKind::Optical => "\u{e958}",
        DriveKind::Removable => "\u{e88e}",
        DriveKind::Local => DRIVE,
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

/// The picture of a folder in the tree.
pub fn folder_look(cx: &App) -> (&'static str, Hsla) {
    (FOLDER, folder_color(cx))
}

#[cfg(test)]
mod tests {
    use bcm_fs::places::Space;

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
        };
        assert_eq!(drive_label(&drive), "Data (D:)");
        assert!(fullness(&drive).unwrap().1);
        (drive.label, drive.space) = (String::new(), None);
        assert_eq!(drive_label(&drive), "D:");
        assert!(fullness(&drive).is_none());
    }
}
