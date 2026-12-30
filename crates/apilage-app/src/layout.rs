// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Up to four panes, how they are arranged, and saved workspaces.

use std::path::{Path, PathBuf};

use apilage_core::settings::{PaneLayout, Session, Workspace};
use apilage_fs::places::DriveKind;
use apilage_shell_host::Request;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, MOST_PANES, Pane};
use crate::form::Ask;
use crate::pages::{cell, row, tool};
use crate::tab::name_of;
use crate::ui::{button, icon};

/// Where a pane is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanePlace {
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    /// Panes in the same row.
    pub columns: usize,
}

fn place(layout: PaneLayout, pane: usize, count: usize) -> PanePlace {
    let per_row = match layout {
        PaneLayout::SideBySide => count,
        PaneLayout::Stacked => 1,
        PaneLayout::Grid => count.min(2),
    };
    let row = pane / per_row;
    PanePlace {
        row,
        column: pane % per_row,
        rows: count.div_ceil(per_row),
        columns: per_row.min(count - row * per_row),
    }
}

impl Browser {
    pub fn pane_place(&self, pane: usize) -> PanePlace {
        place(self.settings.pane_layout, pane, self.panes.len())
    }

    /// Where "the other pane" commands go to: the next one.
    pub fn other_pane(&self) -> Option<&Pane> {
        let next = (self.active_pane + 1) % self.panes.len();
        self.panes.get(next).filter(|_| next != self.active_pane)
    }

    /// The active pane and the next one, in their order on the screen.
    pub fn two_panes(&self) -> Option<[&Pane; 2]> {
        let other = self.other_pane()?;
        let active = &self.panes[self.active_pane];
        let last = self.active_pane + 1 == self.panes.len();
        Some(if last {
            [other, active]
        } else {
            [active, other]
        })
    }

    pub fn new_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.len() == MOST_PANES {
            self.message = Some(format!("There are already {MOST_PANES} panes.").into());
            return;
        }
        let path = self.tab().path.clone();
        self.add_pane(vec![path], 0, cx);
        self.active_pane = self.panes.len() - 1;
        self.show_tab(window, cx);
    }

    /// Closes a pane with all its tabs.
    pub fn close_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.len() == 1 {
            self.message = Some("This is the only pane.".into());
            return;
        }
        self.panes.remove(pane);
        if self.active_pane > pane || self.active_pane == self.panes.len() {
            self.active_pane -= 1;
        }
        self.show_tab(window, cx);
    }

    pub fn next_layout(&mut self, cx: &mut Context<Self>) {
        let (next, text) = match self.settings.pane_layout {
            PaneLayout::Grid => (PaneLayout::SideBySide, "Panes are side by side."),
            PaneLayout::SideBySide => (PaneLayout::Stacked, "Panes are stacked."),
            PaneLayout::Stacked => (PaneLayout::Grid, "Three or four panes form a grid."),
        };
        self.settings.pane_layout = next;
        self.message = Some(text.into());
        self.save(cx);
    }

    // ---- Workspaces ----

    pub fn ask_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.settings.workspaces.iter().map(|w| w.name.as_str());
        let known = names.collect::<Vec<_>>().join(", ");
        let mut lines = vec!["Remembers all open panes, tabs and folders.".to_owned()];
        if !known.is_empty() {
            lines.push(format!("The same name replaces a saved one: {known}"));
        }
        self.ask(
            "Save workspace",
            lines,
            vec![Ask::Text {
                label: "Name",
                start: String::new(),
            }],
            "Save",
            window,
            cx,
            |this, answers, window, cx| {
                let name = answers.text(0).trim().to_owned();
                if name.is_empty() {
                    return Err("Type a name.".to_owned());
                }
                // Also takes the open folders over into the settings.
                this.save(cx);
                let workspace = Workspace {
                    layout: this.settings.pane_layout,
                    session: Session {
                        window: None,
                        ..this.settings.session.clone()
                    },
                    name: name.clone(),
                };
                let saved = &mut this.settings.workspaces;
                match saved.iter_mut().find(|other| other.name == name) {
                    Some(other) => *other = workspace,
                    None => saved.push(workspace),
                }
                saved.sort_by_key(|workspace| workspace.name.to_lowercase());
                this.message = Some(format!("Saved the workspace {name}.").into());
                this.save(cx);
                this.dismiss(window, cx);
                Ok(())
            },
        );
    }

    pub fn open_workspace(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.settings.workspaces.get(index).cloned() else {
            return;
        };
        self.dismiss(window, cx);
        self.settings.pane_layout = workspace.layout;
        let folder = self.tab().path.clone();
        // A file that was changed by hand could have a workspace without folders.
        let empty = workspace.session.panes.iter().all(|p| p.tabs.is_empty());
        let folders = if empty { vec![folder] } else { Vec::new() };
        self.open_session(&workspace.session, folders, cx);
        self.message = Some(format!("Opened the workspace {}.", workspace.name).into());
        self.show_tab(window, cx);
    }

    pub fn render_workspaces(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let count = self.settings.workspaces.len();
        let list = self.page_list(count, cx, |this, index, cx| {
            let workspace = this.settings.workspaces.get(index)?;
            let panes = &workspace.session.panes;
            let folders: Vec<String> = panes
                .iter()
                .flat_map(|pane| &pane.tabs)
                .map(|folder| name_of(folder))
                .collect();
            let about = match panes.len() {
                1 => "1 pane".to_owned(),
                panes => format!("{panes} panes"),
            };
            let line = row(("workspace", index), cx)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_workspace(index, window, cx);
                }))
                .child(icon("\u{e8a9}").text_color(cx.theme().primary))
                .child(div().w(px(220.)).truncate().child(workspace.name.clone()))
                .child(cell(about, px(70.), cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(folders.join(", ")),
                )
                .child(
                    button(("forget-workspace", index), "Remove this workspace", cx)
                        .size(px(24.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if index < this.settings.workspaces.len() {
                                this.settings.workspaces.remove(index);
                                this.save(cx);
                                cx.notify();
                            }
                        }))
                        .child(icon("\u{e74d}")),
                );
            Some(line.into_any_element())
        });
        let save = tool("save-workspace", "Save what is open now...", cx)
            .on_click(cx.listener(|this, _, window, cx| this.ask_workspace(window, cx)));
        let hint = (count == 0).then_some("A workspace remembers panes, tabs and folders.");
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                self.bar()
                    .child(save)
                    .children(hint.map(|hint| div().text_color(muted).child(hint))),
            )
            .child(list)
            .into_any_element()
    }

    // ---- Drives ----

    pub fn can_eject(&self, path: &Path) -> bool {
        let system = std::env::var_os("SystemDrive").map(|drive| {
            let mut root = drive;
            root.push("\\");
            PathBuf::from(root)
        });
        let drive = self.drives.iter().find(|drive| drive.root == path);
        drive.is_some_and(|drive| {
            drive.kind != DriveKind::Network && Some(&drive.root) != system.as_ref()
        })
    }

    /// External hard disks look like internal ones, so Windows decides what can be ejected.
    pub fn eject_drive(&mut self, cx: &mut Context<Self>) {
        let path = self.targets().pop();
        let path = path.unwrap_or_else(|| self.tab().path.clone());
        let root = path.ancestors().last().unwrap_or(&path).to_owned();
        self.eject(root, cx);
    }

    pub fn eject(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if !self.can_eject(&root) {
            self.message = Some("This drive cannot be ejected.".into());
            return;
        }
        if self.queue.is_any_busy() {
            self.message = Some("Wait until the running operations are finished.".into());
            return;
        }
        self.leave(&root, cx);
        self.message = Some(format!("Windows is ejecting {}", name_of(&root)).into());
        self.ask_menu_host(Request::Eject(root), cx);
    }

    /// Shows something else in all tabs of this drive, because showing a folder keeps the
    /// drive in use.
    pub fn leave(&mut self, root: &Path, cx: &mut Context<Self>) {
        let home = std::env::var_os("USERPROFILE").map_or_else(|| r"C:\".into(), PathBuf::from);
        let settings = self.settings.clone();
        let mut moved = Vec::new();
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            if tab.path.starts_with(root) {
                tab.go(home.clone(), &settings);
                moved.push(tab.id);
            }
        }
        for id in moved {
            self.load(id, cx);
        }
        self.levels.clear();
    }

    /// Lists again what is on this drive, for example after it was reconnected.
    pub fn reload_below(&mut self, root: &Path, cx: &mut Context<Self>) {
        let tabs = self.panes.iter().flat_map(|pane| &pane.tabs);
        let below = tabs.filter(|tab| tab.path.starts_with(root));
        for id in below.map(|tab| tab.id).collect::<Vec<_>>() {
            self.load(id, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_are_arranged() {
        let places = |layout, count| {
            let places = (0..count).map(|pane| place(layout, pane, count));
            places
                .map(|p| (p.row, p.column, p.rows, p.columns))
                .collect::<Vec<_>>()
        };
        assert_eq!(places(PaneLayout::Grid, 1), [(0, 0, 1, 1)]);
        assert_eq!(places(PaneLayout::Grid, 2), [(0, 0, 1, 2), (0, 1, 1, 2)]);
        assert_eq!(
            places(PaneLayout::Grid, 3),
            [(0, 0, 2, 2), (0, 1, 2, 2), (1, 0, 2, 1)]
        );
        assert_eq!(places(PaneLayout::SideBySide, 3)[2], (0, 2, 1, 3));
        assert_eq!(places(PaneLayout::Stacked, 3)[2], (2, 0, 3, 1));
    }
}
