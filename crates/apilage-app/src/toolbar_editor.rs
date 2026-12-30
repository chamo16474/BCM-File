// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The part of the settings that arranges the toolbar: a preview in which the buttons are
//! dragged, and below it a switch for every button there is.

use apilage_core::command::Command;
use apilage_core::settings::{SEPARATOR, Settings, ToolSize};
use gpui::{
    AnyElement, App, Context, Div, FontWeight, KeyDownEvent, Render, SharedString, Window, div,
    prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::switch::Switch;

use crate::browser::Browser;
use crate::direction::Directed as _;
use crate::language::tr;
use crate::toolbar::{Tool, opens_menu, tool};
use crate::ui::{DOWN, button, command_icon, icon};

pub const TITLE: &str = "Buttons";
pub const ABOUT: &str = "Drag the buttons to arrange them, or click one to move or remove it.";
const OWN: &str = "Own buttons";
const STAR: &str = "\u{e945}";

/// The place in the toolbar of the button that is being dragged.
struct DraggedTool(usize);

/// What hangs at the mouse meanwhile.
struct Label(Option<&'static str>, SharedString);

impl Render for Label {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .row()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().primary)
            .text_color(cx.theme().foreground)
            .text_sm()
            .children(self.0.map(icon))
            .child(self.1.clone())
    }
}

/// Moves an entry so that it stands before position `to`, or at the end. Returns its place.
fn move_tool(toolbar: &mut Vec<String>, from: usize, to: usize) -> usize {
    if from >= toolbar.len() {
        return from;
    }
    let to = to.min(toolbar.len());
    let to = to - usize::from(from < to);
    let id = toolbar.remove(from);
    toolbar.insert(to, id);
    to
}

/// Adds the button at the end, or takes it away. Its place does not matter to the user, who
/// can drag it afterwards.
fn show_tool(toolbar: &mut Vec<String>, id: &str, on: bool) {
    match on {
        true if toolbar.iter().any(|shown| shown == id) => {}
        true => toolbar.push(id.to_owned()),
        false => toolbar.retain(|shown| shown != id),
    }
}

/// The groups of the list, in this order.
const GROUPS: [&str; 6] = [
    "New and edit",
    "View",
    "Selected files",
    "Go to",
    "Tools",
    "Program",
];

/// `None` for buttons that are always in the first row.
fn group(command: Command) -> Option<&'static str> {
    if matches!(command, Command::Search | Command::OpenSettings) {
        return None;
    }
    tool(command.id(), &[])?;
    let kind = command.id().split('.').next().unwrap_or_default();
    Some(match kind {
        "new" | "edit" => "New and edit",
        "view" | "sort" | "column" | "theme" => "View",
        "item" | "menu" | "marks" | "favorite" | "cloud" | "archive" => "Selected files",
        "go" | "tab" | "pane" | "workspace" | "search" | "network" | "drive" => "Go to",
        "tools" | "git" | "security" => "Tools",
        _ => "Program",
    })
}

/// Whether all words are in the title. English words work in every language.
fn matches(title: &str, query: &str) -> bool {
    let text = format!("{title} {}", tr(title.to_owned())).to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}

impl Browser {
    /// The buttons whose names fit, for the search of the settings.
    pub fn finds_tools(&self, query: &str) -> bool {
        let found =
            |command: &Command| group(*command).is_some() && matches(command.title(), query);
        !query.trim().is_empty() && Command::ALL.iter().any(found)
    }

    fn tool_look(&self, id: &str) -> Option<(Option<&'static str>, String)> {
        Some(match tool(id, &self.settings.buttons)? {
            Tool::Separator => (Some("\u{e76f}"), "Separator".to_owned()),
            Tool::Command(command) => (command_icon(command), command.title().to_owned()),
            Tool::Custom(_, custom) => (Some(STAR), custom.name.clone()),
        })
    }

    /// `query` keeps only the switches whose names fit.
    pub fn render_toolbar_editor(&self, query: &str, cx: &mut Context<Self>) -> Div {
        self.block(TITLE, ABOUT, cx)
            .child(self.render_preview_row(cx))
            .child(self.render_chosen(cx))
            .children(self.render_switches(query, cx))
    }

    /// The toolbar as it will look, on the color of the window.
    fn render_preview_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.settings.toolbar.iter().enumerate();
        let tools: Vec<_> = shown
            .filter_map(|(at, id)| self.render_tool(at, id, cx))
            .collect();
        let ring = cx.theme().ring;
        let is_empty = tools.is_empty();
        div()
            .id("shown-tools")
            .debug_selector(|| "shown-tools".to_owned())
            .row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .p_2()
            .min_h(px(52.))
            .rounded(px(8.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .on_key_down(cx.listener(Self::on_tool_key))
            .drag_over::<DraggedTool>(move |style, _, _, _| style.border_color(ring))
            // Behind the last button.
            .on_drop(cx.listener(|this, dropped: &DraggedTool, _, cx| {
                this.move_shown_tool(dropped.0, usize::MAX, cx);
            }))
            .children(tools)
            .when(is_empty, |row| {
                row.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("Nothing yet. Switch on what you need below.")),
                )
            })
            .into_any_element()
    }

    fn render_tool(&self, at: usize, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (glyph, title) = self.tool_look(id)?;
        let entry = tool(id, &self.settings.buttons)?;
        let theme = cx.theme();
        let (ring, line, active) = (theme.ring, theme.muted_foreground, theme.list_active);
        let (primary, chosen) = (theme.primary, self.page.tool == Some(at));
        let (height, text) = match self.settings.toolbar_size {
            ToolSize::Small => (26., 13.),
            ToolSize::Medium => (32., 16.),
            ToolSize::Large => (42., 21.),
        };
        let name = match entry {
            Tool::Separator => None,
            Tool::Custom(_, custom) => Some(custom.name.clone()),
            Tool::Command(command) => {
                let named = self.settings.toolbar_labels || glyph.is_none();
                let named = named || opens_menu(command);
                named.then(|| command.short_title().to_owned())
            }
        };
        let has_menu = matches!(entry, Tool::Command(command) if opens_menu(command));
        let dragged = DraggedTool(at);
        let label = (glyph, tr(title.clone()));
        let base = button(("tool", at), title, cx)
            .debug_selector(move || format!("tool-{at}"))
            .aria_selected(chosen)
            .h(px(height))
            .cursor_grab()
            .when(chosen, |b| b.bg(active).border_color(primary))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page.tool = (this.page.tool != Some(at)).then_some(at);
                cx.notify();
            }))
            .on_drag(dragged, move |_, _, _, cx| {
                let label = label.clone();
                cx.new(|_| Label(label.0, label.1))
            })
            .drag_over::<DraggedTool>(move |style, _, _, _| style.bg(active).border_color(ring))
            .on_drop(cx.listener(move |this, dropped: &DraggedTool, _, cx| {
                cx.stop_propagation();
                this.move_shown_tool(dropped.0, at, cx);
            }));
        Some(match entry {
            Tool::Separator => base
                .w(px(14.))
                .child(div().w(px(1.)).h(px(20.)).bg(line))
                .into_any_element(),
            _ => base
                .min_w(px(height))
                .px_2()
                .gap_2()
                .text_size(px(text))
                .children(glyph.map(icon))
                .children(name.map(|name| div().text_sm().child(tr(name))))
                .when(has_menu, |b| b.child(icon(DOWN).text_size(px(9.))))
                .into_any_element(),
        })
    }

    /// What can be done with the clicked button, for everybody who does not drag.
    fn render_chosen(&self, cx: &mut Context<Self>) -> Div {
        let count = self.settings.toolbar.len();
        let chosen = self.page.tool.filter(|at| *at < count);
        let look = chosen.and_then(|at| Some((at, self.tool_look(&self.settings.toolbar[at])?)));
        let row = div().row().items_center().gap_2().min_h(px(30.));
        let row = match look {
            None => row
                .child(
                    Self::text_button("add-separator", "Add a separator", cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.set(cx, |settings| settings.toolbar.push(SEPARATOR.to_owned()));
                            this.page.tool = Some(this.settings.toolbar.len() - 1);
                        }),
                    ),
                )
                .child(div().flex_1()),
            Some((at, (glyph, title))) => row
                .children(glyph.map(icon))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(tr(title)),
                )
                .child(
                    Self::text_button("tool-earlier", "Move left", cx)
                        .when(at == 0, |b| b.opacity(0.4))
                        .on_click(cx.listener(|this, _, _, cx| this.step_tool(false, cx))),
                )
                .child(
                    Self::text_button("tool-later", "Move right", cx)
                        .when(at + 1 == count, |b| b.opacity(0.4))
                        .on_click(cx.listener(|this, _, _, cx| this.step_tool(true, cx))),
                )
                .child(
                    Self::text_button("tool-remove", "Remove", cx)
                        .on_click(cx.listener(|this, _, _, cx| this.remove_tool(cx))),
                ),
        };
        row.child(
            Self::text_button("original-tools", "Original buttons", cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.page.tool = None;
                    this.set(cx, |settings| {
                        settings.toolbar = Settings::default().toolbar
                    });
                },
            )),
        )
    }

    fn move_shown_tool(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let mut place = from;
        self.set(cx, |settings| {
            place = move_tool(&mut settings.toolbar, from, to)
        });
        // The moved button stays chosen, but dragging alone chooses nothing.
        self.page.tool = self.page.tool.map(|_| place);
    }

    fn step_tool(&mut self, later: bool, cx: &mut Context<Self>) {
        let Some(at) = self.page.tool else { return };
        let to = match later {
            true => at + 2,
            false => at.saturating_sub(1),
        };
        self.move_shown_tool(at, to, cx);
    }

    fn remove_tool(&mut self, cx: &mut Context<Self>) {
        let count = self.settings.toolbar.len();
        if let Some(at) = self.page.tool.take().filter(|at| *at < count) {
            self.set(cx, |settings| drop(settings.toolbar.remove(at)));
        }
    }

    /// The arrow keys move the chosen button, and Delete takes it away.
    fn on_tool_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.page.tool.is_none() {
            return;
        }
        match crate::direction::key(&event.keystroke.key) {
            "left" => self.step_tool(false, cx),
            "right" => self.step_tool(true, cx),
            "delete" => self.remove_tool(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// All buttons in groups, each with a switch.
    fn render_switches(&self, query: &str, cx: &mut Context<Self>) -> Vec<Div> {
        let mut groups = Vec::new();
        for name in GROUPS {
            let commands = Command::ALL.iter().copied();
            let commands = commands.filter(|command| group(*command) == Some(name));
            let commands = commands.filter(|command| matches(command.title(), query));
            let rows: Vec<_> = commands
                .map(|command| self.render_switch(command.id(), None, cx))
                .collect();
            if !rows.is_empty() {
                groups.push(titled(name, rows, cx));
            }
        }
        let own = self.settings.buttons.iter().enumerate();
        let own = own.filter(|(_, custom)| matches(&custom.name, query));
        let rows: Vec<_> = own
            .map(|(at, custom)| self.render_switch(&custom.id(), Some(at), cx))
            .collect();
        if !rows.is_empty() {
            groups.push(titled(OWN, rows, cx));
        }
        groups
    }

    /// `own` is the number of a button that the user has made. Only those can be deleted.
    fn render_switch(&self, id: &str, own: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let (glyph, title) = self.tool_look(id).unwrap_or_default();
        let on = self.settings.toolbar.iter().any(|shown| shown == id);
        let browser = cx.entity();
        let (switched, selector) = (id.to_owned(), id.to_owned());
        let muted = cx.theme().muted_foreground;
        let name = SharedString::from(format!("switch-{id}"));
        div()
            .row()
            .items_center()
            .gap_3()
            .h(px(34.))
            .min_w_0()
            .child(div().row().flex_none().justify_center().w(px(20.)).child({
                // A letter stands for buttons that show their name.
                let color = if on { cx.theme().primary } else { muted };
                let glyph = glyph.unwrap_or("\u{e8d2}");
                icon(glyph).text_size(px(15.)).text_color(color)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(tr(title)),
            )
            .children(own.map(|at| {
                button(("delete-own", at), "Delete this button", cx)
                    .size(px(24.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page.tool = None;
                        this.set(cx, |settings| {
                            let id = settings.buttons.remove(at).id();
                            show_tool(&mut settings.toolbar, &id, false);
                        });
                    }))
                    .child(icon("\u{e74d}").text_size(px(13.)))
            }))
            .child(
                div()
                    .flex_none()
                    .debug_selector(move || format!("switch-{selector}"))
                    .child(Switch::new(name).checked(on).on_change(move |on, _, cx| {
                        browser.update(cx, |this, cx| {
                            this.page.tool = None;
                            this.set(cx, |settings| {
                                show_tool(&mut settings.toolbar, &switched, *on);
                            });
                        });
                    })),
            )
            .into_any_element()
    }
}

/// A group in two columns.
fn titled(name: &'static str, rows: Vec<AnyElement>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(tr(name)),
        )
        .child(div().grid().grid_cols(2).gap_x_6().children(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn buttons_move_to_where_they_are_dropped() {
        let mut toolbar = list("a b c d");
        assert_eq!(move_tool(&mut toolbar, 0, 2), 1);
        assert_eq!(toolbar, list("b a c d"));
        assert_eq!(move_tool(&mut toolbar, 3, 0), 0);
        assert_eq!(toolbar, list("d b a c"));
        assert_eq!(move_tool(&mut toolbar, 1, 1), 1);
        assert_eq!(move_tool(&mut toolbar, 0, usize::MAX), 3);
        assert_eq!(toolbar, list("b a c d"));
        assert_eq!(move_tool(&mut toolbar, 9, 0), 9);
        assert_eq!(toolbar, list("b a c d"));
    }

    #[test]
    fn switches_add_once_and_remove_all() {
        let mut toolbar = list("a b");
        show_tool(&mut toolbar, "c", true);
        show_tool(&mut toolbar, "c", true);
        assert_eq!(toolbar, list("a b c"));
        show_tool(&mut toolbar, "a", false);
        assert_eq!(toolbar, list("b c"));
    }

    #[test]
    fn every_button_is_in_a_group_that_is_shown() {
        for command in Command::ALL {
            if let Some(group) = group(*command) {
                assert!(GROUPS.contains(&group), "{command:?}");
            }
        }
        assert_eq!(group(Command::Back), None, "already in the first row");
        // Nothing of the original toolbar is missing in the list.
        for id in Settings::default().toolbar {
            let command = Command::from_id(&id);
            assert!(id == SEPARATOR || group(command.unwrap()).is_some(), "{id}");
        }
    }
}
