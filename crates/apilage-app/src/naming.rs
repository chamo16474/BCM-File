// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Asks for names. An item that is in the list is renamed right there, as in File Explorer. New
//! items, and items that are not in the list, have a dialog.
//!
//! In the list, Enter and a click elsewhere keep the new name, Tab goes on with the next item,
//! and Escape gives up. If the name is not possible, the text stays, so that it can be corrected.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use apilage_core::settings::ViewMode;
use apilage_ops::Change;
use apilage_ops::admin::Order;
use apilage_ops::items::{self, ItemError};
use gpui::{
    AnyElement, App, Context, Entity, Focusable as _, MouseButton, Window, anchored, deferred, div,
    prelude::*, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Sizable as _, Size};
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;

use crate::browser::{Browser, Overlay};
use crate::history::Action;
use crate::language::tr;
use crate::remote;
use crate::sizes;
use crate::tab::Pick;

/// What the name is for.
#[derive(Clone, Debug)]
pub enum Naming {
    /// Create a folder in this one.
    Folder(PathBuf),
    File(PathBuf),
    /// Rename this item.
    Item(PathBuf),
}

/// Where the text field is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NameField {
    #[default]
    Dialog,
    List,
    /// In the list too, and the disk is asked at this moment.
    Saving,
}

impl Browser {
    pub fn ask_name(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let text = match &naming {
            Naming::Folder(_) => "New folder".to_owned(),
            Naming::File(_) => "New file.txt".to_owned(),
            Naming::Item(path) => {
                let name = path.file_name().unwrap_or_default();
                let Some(name) = name.to_str() else {
                    // Editing would replace the characters that cannot be shown.
                    self.message = Some("This name cannot be edited as text.".into());
                    return;
                };
                name.to_owned()
            }
        };
        let listed = match &naming {
            Naming::Item(path) => self.listed(path),
            _ => None,
        };
        // The ending of a file is rarely changed, so typing leaves it as it is.
        let folder = match &naming {
            Naming::Folder(_) => true,
            Naming::File(_) => false,
            Naming::Item(_) => listed
                .and_then(|at| self.tab().entry(at))
                .is_some_and(|entry| entry.is_dir()),
        };
        let stem = match Path::new(&text).file_stem().and_then(|stem| stem.to_str()) {
            Some(stem) if !folder => stem.len(),
            _ => text.len(),
        };
        self.naming = Some(naming);
        self.name_problem = None;
        // The gallery shows only a strip of small items.
        let in_list = listed
            .filter(|_| self.overlay == Overlay::None && self.tab().view.mode != ViewMode::Gallery);
        match in_list {
            Some(at) => {
                self.name_field = NameField::List;
                self.select_and_show(at, Pick::Only, cx);
            }
            None => {
                self.name_field = NameField::Dialog;
                self.overlay = Overlay::Name;
            }
        }
        self.name_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
            input.set_selected_range(0..stem, cx);
        });
        cx.notify();
    }

    /// Where an item is in the active list.
    fn listed(&self, path: &Path) -> Option<usize> {
        let tab = self.tab();
        let name = path.file_name()?;
        if path.parent() != Some(&*tab.path) {
            return None;
        }
        let is_it = |at: &usize| tab.entry(*at).is_some_and(|entry| entry.name == name);
        // Mostly the one that the keyboard is on.
        let first = tab.selected.filter(is_it);
        first.or_else(|| (0..tab.shown.order.len()).find(is_it))
    }

    /// The item with the text field, if it is in this folder.
    pub fn named_in_list(&self, folder: &Path) -> Option<&std::ffi::OsStr> {
        match &self.naming {
            Some(Naming::Item(path)) if self.name_field != NameField::Dialog => {
                (path.parent() == Some(folder)).then(|| path.file_name())?
            }
            _ => None,
        }
    }

    fn is_naming(&self) -> bool {
        self.naming.is_some()
            && (self.name_field != NameField::Dialog || self.overlay == Overlay::Name)
    }

    /// Leaves the text field in the list without a new name. Returns false if there is none.
    pub fn stop_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.naming.is_none() || self.name_field == NameField::Dialog {
            return false;
        }
        self.naming = None;
        self.focus_list(window, cx);
        cx.notify();
        true
    }

    pub fn on_name_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // It also comes after Enter, when nothing has changed.
            InputEvent::Change if input.read(cx).value() != self.tried_name => {
                self.name_problem = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } if self.name_field != NameField::Saving => {
                self.apply_name(window, cx);
            }
            _ => {}
        }
    }

    /// Keeps the name when the person goes on with something else. The field has the focus
    /// also while another program is used, or while it is scrolled out of sight.
    pub fn follow_name_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.naming.is_none() || self.name_input.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        match self.name_field {
            NameField::Dialog => {}
            NameField::List => self.apply_name_and_leave(window, cx),
            NameField::Saving => self.naming = None,
        }
    }

    /// The field in the list stays until the disk has answered.
    fn apply_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.naming.clone() else {
            return;
        };
        cx.notify();
        self.tried_name = self.name_input.read(cx).value();
        let name = OsString::from(self.tried_name.to_string());
        if let Err(error) = items::check_name(&name) {
            self.name_problem = Some(error.to_string());
            return;
        }
        if matches!(&naming, Naming::Item(path) if path.file_name() == Some(&name)) {
            self.dismiss(window, cx);
            return;
        }
        if self.name_field == NameField::List {
            self.name_field = NameField::Saving;
        }
        self.write_name(naming, name, window, cx);
    }

    /// The person goes on with something else. A problem is only told.
    fn apply_name_and_leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.naming.take() else {
            return;
        };
        cx.notify();
        let name = OsString::from(self.name_input.read(cx).value().to_string());
        if matches!(&naming, Naming::Item(path) if path.file_name() == Some(&name)) {
            return;
        }
        if let Err(error) = items::check_name(&name) {
            self.message = Some(error.to_string().into());
            return;
        }
        self.write_name(naming, name, window, cx);
    }

    /// Keeps the name and goes on with the item above or below.
    pub fn name_next(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.naming.is_none() || self.name_field != NameField::List {
            return false;
        }
        let at = self.tab().selected.unwrap_or(0);
        let next = at.checked_add_signed(step).and_then(|at| {
            let entry = self.tab().entry(at)?;
            Some(self.tab().path.join(&entry.name))
        });
        self.apply_name_and_leave(window, cx);
        match next {
            Some(path) => self.ask_name(Naming::Item(path), window, cx),
            None => self.focus_list(window, cx),
        }
        true
    }

    fn write_name(
        &mut self,
        naming: Naming,
        name: OsString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = match &naming {
            Naming::Folder(path) | Naming::File(path) | Naming::Item(path) => path.clone(),
        };
        if remote::is_remote(&place) {
            self.name_remote(naming, name, window, cx);
            return;
        }
        let work = move || match naming {
            Naming::Folder(parent) => {
                items::create_folder(&parent, &name).map(Change::CreatedFolder)
            }
            Naming::File(parent) => items::create_file(&parent, &name).map(Change::Created),
            Naming::Item(from) => items::rename(&from, &name).map(|to| Change::Moved { from, to }),
        };
        self.ask_disk(&place, work, window, cx, Self::named);
    }

    fn named(
        &mut self,
        result: Result<Change, ItemError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = match result {
            Ok(change) => change,
            Err(ItemError::Denied(_)) if self.is_waiting_for_name() => {
                let name = OsString::from(self.name_input.read(cx).value().to_string());
                let order = match self.naming.clone() {
                    Some(Naming::Folder(parent)) => Order::NewFolder(parent, name),
                    Some(Naming::Item(path)) => Order::Rename(path, name),
                    Some(Naming::File(_)) | None => {
                        self.name_problem = Some("Windows does not allow it here.".to_owned());
                        return;
                    }
                };
                self.dismiss(window, cx);
                self.offer_admin_for(order, window, cx);
                return;
            }
            Err(error) => {
                self.name_refused(error.to_string());
                return;
            }
        };
        self.name_accepted(window, cx);
        let path = match &change {
            Change::Moved { to, .. } => to.clone(),
            change => change.paths()[0].to_owned(),
        };
        let before = match &change {
            Change::Moved { from, .. } => from.file_name().map(OsString::from),
            _ => None,
        };
        self.remember(
            Action {
                changes: vec![change],
                ..Default::default()
            },
            cx,
        );
        let Some(folder) = path.parent().map(Path::to_owned) else {
            return;
        };
        // Something else can be selected by now, and stays selected.
        let moved_on = before.is_some() && self.tab().selected_name() != before;
        if self.tab().path == folder && !moved_on {
            self.tab_mut().reselect = path.file_name().map(OsString::from);
        }
        self.refresh(&[folder], cx);
    }

    /// The answer of the disk belongs to the field that is still open.
    fn is_waiting_for_name(&self) -> bool {
        self.is_naming() && self.name_field != NameField::List
    }

    pub fn name_accepted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_waiting_for_name() {
            self.dismiss(window, cx);
        }
    }

    /// An open field stays, so that the name can be corrected.
    pub fn name_refused(&mut self, problem: String) {
        if self.is_waiting_for_name() {
            self.name_problem = Some(problem);
            if self.name_field == NameField::Saving {
                self.name_field = NameField::List;
            }
        } else {
            self.message = Some(problem.into());
        }
    }

    /// A second click on the name of the only selected item, but not a double click.
    pub fn clicked_name_again(
        &mut self,
        position: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.tab().entry(position) else {
            return;
        };
        let path = self.tab().path.join(&entry.name);
        self.slow_click += 1;
        let click = self.slow_click;
        // SAFETY: takes nothing and only reads a setting.
        let wait = Duration::from_millis(unsafe { GetDoubleClickTime() }.into());
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let calm = this.slow_click == click
                    && this.overlay == Overlay::None
                    && this.naming.is_none()
                    && this.dragged.is_empty()
                    && window.is_window_active();
                let only = this.tab().marked.len() == 1 && this.tab().selected == Some(position);
                if calm && only && this.listed(&path) == Some(position) {
                    this.ask_name(Naming::Item(path), window, cx);
                }
            });
        })
        .detach();
    }

    /// The text field in the place of the name.
    pub fn render_name_field(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let color = match self.name_problem {
            Some(_) => theme.danger,
            None => theme.primary,
        };
        let text = sizes::file_text(&self.settings);
        let problem = self.name_problem.clone().map(|problem| {
            let note = div()
                .debug_selector(|| "name-problem".to_owned())
                .mt(text * 1.7)
                .max_w(px(360.))
                .px_2()
                .py_1()
                .rounded(px(4.))
                .border_1()
                .border_color(theme.danger)
                .bg(theme.popover)
                .text_color(theme.foreground)
                .text_sm()
                .child(tr(problem));
            deferred(anchored().snap_to_window().child(note))
        });
        div()
            .debug_selector(|| "name-field".to_owned())
            .flex_1()
            .w_full()
            .min_w_0()
            // The item under it is neither selected nor dragged.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .rounded(px(4.))
            .border_1()
            .border_color(color)
            .bg(theme.background)
            .children(problem)
            .child(
                Input::new(&self.name_input)
                    .aria_label(tr("Name"))
                    .appearance(false)
                    .with_size(Size::XSmall)
                    .text_size(text),
            )
            .into_any_element()
    }
}
