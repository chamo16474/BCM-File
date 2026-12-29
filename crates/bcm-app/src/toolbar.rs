// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The navigation row, the toolbar, and what its buttons need.

use std::path::PathBuf;

use bcm_core::category::Category;
use bcm_core::command::Command;
use bcm_core::settings::{CustomButton, SEPARATOR, SortKey, ToolSize, ViewMode};
use bcm_fs::shares::is_server;
use gpui::{AnyElement, App, Context, Div, Stateful, Window, canvas, div, point, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::direction::{Directed as _, is_right_to_left};
use crate::format;
use crate::home::{is_home, is_page, works_on_page};
use crate::language::tr;
use crate::launch;
use crate::motion::{Felt, Nudge};
use crate::network;
use crate::trash::is_bin;
use crate::ui::{DOWN, button, command_icon, feeling_button, icon};

/// Always visible, so that nobody can lose the way back to the settings.
const NAVIGATION: [Command; 4] = [
    Command::Back,
    Command::Forward,
    Command::Up,
    Command::Refresh,
];

/// One entry of the toolbar, as named in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool<'a> {
    Separator,
    Command(Command),
    Custom(usize, &'a CustomButton),
}

pub fn tool<'a>(id: &str, buttons: &'a [CustomButton]) -> Option<Tool<'a>> {
    if id == SEPARATOR {
        return Some(Tool::Separator);
    }
    if let Some(command) = Command::from_id(id) {
        // These are in the row above already.
        return (!NAVIGATION.contains(&command)).then_some(Tool::Command(command));
    }
    let position = buttons.iter().position(|button| button.id() == id)?;
    Some(Tool::Custom(position, &buttons[position]))
}

/// The commands that fit the selected files, for the smart toolbar.
fn fitting(categories: &[Category]) -> Vec<Command> {
    let Some(first) = categories.first() else {
        return Vec::new();
    };
    let mut commands = Vec::new();
    match first {
        Category::Folder if categories.len() == 1 => {
            commands.extend([Command::OpenInNewTab, Command::ToggleFavorite]);
        }
        _ if categories.len() == 1 => {
            commands.extend([Command::Open, Command::OpenWith, Command::QuickPreview]);
        }
        _ => {}
    }
    commands.extend([Command::CopyPath, Command::Properties]);
    commands
}

/// Whether the button of this command has a list below it.
pub fn opens_menu(command: Command) -> bool {
    matches!(
        command,
        Command::NewItem | Command::SortMenu | Command::ViewMenu
    )
}

impl Browser {
    /// Whether the command can do something now. Others are drawn faintly.
    pub fn is_enabled(&self, command: Command) -> bool {
        let tab = self.tab();
        if is_page(&tab.path) && !works_on_page(&tab.path, command) {
            return false;
        }
        if is_bin(&tab.path) && matches!(command, Command::Delete | Command::DeletePermanently) {
            return !self.trash.chosen().is_empty();
        }
        if is_server(&tab.path) && !network::works(command) {
            return false;
        }
        match command {
            Command::Back => tab.can_go_back(),
            Command::Forward => tab.can_go_forward(),
            Command::Up => !is_home(&tab.path),
            Command::Cut
            | Command::Copy
            | Command::Rename
            | Command::Delete
            | Command::DeletePermanently
            | Command::CopyPath
            | Command::Open
            | Command::OpenWith
            | Command::QuickPreview => !tab.marked.is_empty(),
            Command::CopyToOtherPane | Command::MoveToOtherPane => {
                self.panes.len() > 1 && !tab.marked.is_empty()
            }
            _ => true,
        }
    }

    /// Whether the command is a switch that is on.
    pub fn is_on(&self, command: Command) -> bool {
        let view = &self.tab().view;
        let path = &self.tab().path;
        if command == Command::ShowBin {
            return is_bin(path);
        }
        if command == Command::GoHome || is_page(path) && !works_on_page(path, command) {
            return command == Command::GoHome && is_home(&self.tab().path);
        }
        match command {
            Command::ViewDetails => view.mode == ViewMode::Details,
            Command::ViewList => view.mode == ViewMode::List,
            Command::ViewGrid => view.mode == ViewMode::Grid,
            Command::ViewExtraLarge => view.mode == ViewMode::ExtraLarge,
            Command::ViewLarge => view.mode == ViewMode::Large,
            Command::ViewSmall => view.mode == ViewMode::Small,
            Command::ViewTiles => view.mode == ViewMode::Tiles,
            Command::ViewContent => view.mode == ViewMode::Content,
            Command::SortByName => view.sort == SortKey::Name,
            Command::SortByModified => view.sort == SortKey::Modified,
            Command::SortByType => view.sort == SortKey::Type,
            Command::SortBySize => view.sort == SortKey::Size,
            // The first column is not used "then".
            Command::ThenByName => view.order_of(SortKey::Name).is_some_and(|o| o.0 > 0),
            Command::ThenByModified => view.order_of(SortKey::Modified).is_some_and(|o| o.0 > 0),
            Command::ThenByType => view.order_of(SortKey::Type).is_some_and(|o| o.0 > 0),
            Command::ThenBySize => view.order_of(SortKey::Size).is_some_and(|o| o.0 > 0),
            Command::SortAscending => !view.descending,
            Command::SortDescending => view.descending,
            Command::ViewGallery => view.mode == ViewMode::Gallery,
            Command::ViewColumns => view.mode == ViewMode::Columns,
            Command::ToggleFlat => self.tab().flat,
            Command::ToggleFolderSizes => self.settings.folder_sizes,
            Command::ToggleGroups => view.grouped,
            Command::TogglePreview => self.settings.show_preview,
            Command::ToggleDualPane => self.panes.len() > 1,
            Command::ToggleHidden => self.settings.show_hidden,
            Command::VerifyCopies => self.settings.verify_copies,
            _ => false,
        }
    }

    pub fn command_button(
        &self,
        command: Command,
        labels: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = match self.settings.keys(command).first() {
            Some(keys) => format!("{} ({})", tr(command.title()), format::keys(keys)),
            None => tr(command.title()).to_string(),
        };
        if opens_menu(command) {
            return self.menu_button(command, label, cx);
        }
        let (enabled, on) = (self.is_enabled(command), self.is_on(command));
        let glyph = command_icon(command);
        let felt = Felt::default();
        let button = feeling_button(command.id(), label, felt.clone(), cx);
        // The arrows go a little to where they lead.
        let way = match command {
            Command::Back if is_right_to_left() => Some(point(1., 0.)),
            Command::Forward if is_right_to_left() => Some(point(-1., 0.)),
            Command::Back => Some(point(-1., 0.)),
            Command::Forward => Some(point(1., 0.)),
            Command::Up => Some(point(0., -1.)),
            _ => None,
        };
        let glyph = glyph.map(|glyph| {
            let icon = icon(glyph).debug_selector(|| format!("icon-{}", command.id()));
            match way.filter(|_| enabled) {
                Some(way) => Nudge::new(icon, way.map(|side| side * 2.), felt).into_any_element(),
                None => icon.into_any_element(),
            }
        });
        let only_text = glyph.is_none();
        self.as_tool(button)
            .when(!enabled, |button| button.opacity(0.4))
            .when(on, |button| button.bg(cx.theme().list_active))
            .on_click(cx.listener(move |this, _, window, cx| this.run(command, window, cx)))
            .children(glyph)
            .when(labels || only_text, |button| {
                button.child(div().text_sm().child(tr(command.short_title())))
            })
    }

    /// Opens the list of the command below itself.
    fn menu_button(
        &self,
        command: Command,
        label: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let places = self.menu_places.clone();
        self.tool_button(command.id(), label, cx)
            .relative()
            .when(!self.is_enabled(command), |button| button.opacity(0.4))
            .on_click(cx.listener(move |this, _, window, cx| this.run(command, window, cx)))
            .children(command_icon(command).map(|glyph| icon(glyph).text_color(cx.theme().primary)))
            .child(div().text_sm().child(tr(command.short_title())))
            .child(icon(DOWN).text_size(px(9.)))
            .child(
                canvas(
                    move |bounds, _, _| {
                        places.borrow_mut().insert(command, bounds);
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    }

    /// A button without an action. The caller adds it.
    pub fn tool_button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: String,
        cx: &App,
    ) -> Stateful<Div> {
        self.as_tool(button(id, label, cx))
    }

    /// A button in the size that the user has chosen.
    fn as_tool(&self, button: Stateful<Div>) -> Stateful<Div> {
        let (height, text) = match self.settings.toolbar_size {
            ToolSize::Small => (26., 13.),
            ToolSize::Medium => (32., 16.),
            ToolSize::Large => (42., 21.),
        };
        button
            .h(px(height))
            .min_w(px(height))
            .px_2()
            .gap_2()
            .text_size(px(text))
    }

    /// Back, forward, up and refresh, the path, and the search.
    pub fn render_navigation(&self, cx: &mut Context<Self>) -> Div {
        let row = div()
            .row()
            .flex_none()
            .items_center()
            .gap_1()
            .p_1()
            .children(NAVIGATION.map(|command| self.command_button(command, false, cx)))
            .child(self.render_path(cx));
        let row = match self.settings.single_row {
            true => row.children(self.tools(cx)),
            false => row,
        };
        row.child(self.command_button(Command::Search, false, cx))
            .child(self.command_button(Command::OpenSettings, false, cx))
    }

    /// `None` if it is part of the navigation row, or empty.
    pub fn render_toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.settings.single_row {
            return None;
        }
        let tools = self.tools(cx);
        if tools.is_empty() {
            return None;
        }
        Some(
            div()
                .id("toolbar")
                .debug_selector(|| "toolbar".to_owned())
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .px_1()
                .pb_1()
                .overflow_x_scroll()
                .children(tools)
                .into_any_element(),
        )
    }

    fn tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let labels = self.settings.toolbar_labels;
        let separator = |cx: &App| {
            div()
                .flex_none()
                .w(px(1.))
                .h(px(20.))
                .mx_1()
                .bg(cx.theme().border)
                .into_any_element()
        };
        // Drawing the buttons sets them again.
        self.menu_places.borrow_mut().clear();
        let mut tools = Vec::new();
        for id in &self.settings.toolbar {
            match tool(id, &self.settings.buttons) {
                Some(Tool::Separator) => tools.push(separator(cx)),
                Some(Tool::Command(command)) => {
                    tools.push(self.command_button(command, labels, cx).into_any_element());
                }
                Some(Tool::Custom(index, custom)) => tools.push(
                    self.tool_button(("custom", index), custom.name.clone(), cx)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run_custom(index, window, cx);
                        }))
                        .child(icon("\u{e945}"))
                        .child(div().text_sm().child(custom.name.clone()))
                        .into_any_element(),
                ),
                None => {}
            }
        }
        if self.settings.smart_toolbar {
            let entries = self.tab().marked_entries().take(200);
            let categories: Vec<Category> = entries.map(crate::ui::category_of).collect();
            let fitting = fitting(&categories);
            let shown = &self.settings.toolbar;
            let new = fitting
                .into_iter()
                .filter(|command| !shown.iter().any(|id| id == command.id()));
            let new: Vec<_> = new
                .map(|command| {
                    self.command_button(command, labels, cx)
                        .debug_selector(move || format!("smart-{}", command.id()))
                        .text_color(cx.theme().primary)
                        .into_any_element()
                })
                .collect();
            if !new.is_empty() {
                tools.push(separator(cx));
                tools.extend(new);
            }
        }
        tools
    }

    /// Runs a program that the user has set up. Asks the first time, because the button may
    /// come from an imported profile.
    pub fn run_custom(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(custom) = self.settings.buttons.get(index).cloned() else {
            return;
        };
        let (folder, paths) = (self.tab().path.clone(), self.tab().marked_paths());
        if is_page(&folder) {
            self.message = Some("Open a folder first.".into());
            return;
        }
        if crate::remote::is_remote(&folder) {
            self.message = Some("Other programs cannot work on this server.".into());
            return;
        }
        if custom.confirmed {
            self.start_custom(&custom, folder, paths, cx);
            return;
        }
        let lines = vec![
            custom.program.clone(),
            custom.arguments.join(" "),
            "This question comes only once for this button.".to_owned(),
        ];
        let title = format!("Let \"{}\" start this program?", custom.name);
        self.confirm(title, lines, "Start it", window, cx, move |this, _, cx| {
            let same = this.settings.buttons.get_mut(index);
            if let Some(button) = same.filter(|button| **button == custom) {
                button.confirmed = true;
                this.save(cx);
                this.start_custom(&custom, folder, paths, cx);
            }
        });
    }

    fn start_custom(
        &mut self,
        custom: &CustomButton,
        folder: PathBuf,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let custom = custom.clone();
        self.start("Cannot start the program", cx, move || {
            launch::program(&custom, &folder, &paths)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_found_by_their_id() {
        let buttons = [CustomButton {
            name: "Editor".into(),
            program: "edit.exe".into(),
            ..Default::default()
        }];
        assert_eq!(tool("separator", &buttons), Some(Tool::Separator));
        assert_eq!(
            tool("edit.copy", &buttons),
            Some(Tool::Command(Command::Copy))
        );
        assert_eq!(tool("go.back", &buttons), None, "already in the first row");
        assert_eq!(
            tool("button:Editor", &buttons),
            Some(Tool::Custom(0, &buttons[0]))
        );
        assert_eq!(tool("button:gone", &buttons), None);
    }

    #[test]
    fn the_smart_part_follows_the_selection() {
        assert!(fitting(&[]).is_empty());
        assert!(fitting(&[Category::Image]).contains(&Command::QuickPreview));
        assert!(fitting(&[Category::Folder]).contains(&Command::OpenInNewTab));
        let many = fitting(&[Category::Image, Category::Image]);
        assert!(!many.contains(&Command::Open));
    }
}
