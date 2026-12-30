// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The columns of the details: how wide they are, and in which order. The border between two of
//! them can be moved with the mouse, a double click on it fits the column to its content, and a
//! title can be dragged to another place.
//!
//! The widths are the same for all folders, because they depend on the text and not on the
//! folder. The order belongs to the folder, like everything about its view.

use apilage_core::settings::{Column, Settings};
use apilage_fs::entry::Entry;
use apilage_fs::shares::is_server;
use gpui::{
    AnyElement, App, ClickEvent, Context, MouseButton, MouseDownEvent, Pixels, Window, div,
    prelude::*, px,
};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::direction::{Directed as _, from_start};
use crate::format;
use crate::language::tr;
use crate::remote;
use crate::sizes;
use crate::tab::Tab;

/// The free space between two columns.
pub const GAP: f32 = 8.;
const LEAST: f32 = 48.;
const MOST: f32 = 600.;
/// The size is written at the end of its column, with this much space after it.
pub const AFTER_SIZE: f32 = 12.;

/// A title that is dragged to another place.
#[derive(Clone, Copy, Debug)]
pub struct DraggedColumn(pub Column);

/// The border before a column, while it is moved.
#[derive(Clone, Copy, Debug)]
pub struct MovedBorder {
    /// Where the mouse was pressed, from the side where the reading begins.
    from: Pixels,
    column: (Column, f32),
    /// The name has no width of its own: it takes what is left.
    before: Option<(Column, f32)>,
}

pub fn title(column: Column) -> &'static str {
    match column {
        Column::Modified => "Date modified",
        Column::Type => "Type",
        Column::Size => "Size",
        Column::Created => "Date created",
        Column::Status => "Status",
    }
}

fn usual(column: Column) -> f32 {
    match column {
        Column::Modified | Column::Created => 140.,
        Column::Type => 110.,
        Column::Size => 90.,
        Column::Status => 60.,
    }
}

/// With the usual size of the text, which the settings keep.
fn plain_width(settings: &Settings, column: Column) -> f32 {
    let own = settings.column_widths.get(&column);
    // Somebody can have written anything into the file.
    own.map_or(usual(column), |&width| (width as f32).clamp(LEAST, MOST))
}

pub fn width(settings: &Settings, column: Column) -> Pixels {
    px((plain_width(settings, column) * sizes::stretch(settings)).round())
}

/// The columns that fit beside the name. The least useful ones make way first, so the name
/// always stays readable.
pub fn fitting(columns: &[Column], room: f32, settings: &Settings) -> Vec<Column> {
    const NAME_WIDTH: f32 = 200.;
    let mut shown = columns.to_vec();
    for column in [
        Column::Created,
        Column::Type,
        Column::Status,
        Column::Size,
        Column::Modified,
    ] {
        let widths = shown.iter().map(|c| f32::from(width(settings, *c)) + GAP);
        if widths.sum::<f32>() + NAME_WIDTH * sizes::stretch(settings) <= room {
            break;
        }
        shown.retain(|c| *c != column);
    }
    shown
}

/// Both widths after the border between them has moved. Nothing beside them moves.
fn moved(before: Option<f32>, after: f32, by: f32) -> (Option<f32>, f32) {
    let least = before.map_or(-MOST, |before| LEAST - before);
    let by = by.clamp(least.max(after - MOST), after - LEAST);
    let by = before.map_or(by, |before| by.min(MOST - before));
    (before.map(|before| before + by), after - by)
}

/// Puts the column at the place of another one.
fn reorder(columns: &mut Vec<Column>, column: Column, target: Column) {
    let place = |wanted| columns.iter().position(|c| *c == wanted);
    if let (Some(from), Some(to)) = (place(column), place(target)) {
        columns.remove(from);
        columns.insert(to, column);
    }
}

pub fn text(tab: &Tab, entry: &Entry, column: Column) -> String {
    match column {
        Column::Modified => format::date(entry.modified),
        Column::Created => format::date(entry.created),
        Column::Type if entry.is_dir() && is_server(&tab.path) => tr("Shared folder").to_string(),
        Column::Type if remote::look_of(&tab.path) == Some("phone") => tr("Storage").to_string(),
        Column::Type => tr(format::kind(entry)).to_string(),
        Column::Size => match tab.folder_sizes.get(&entry.name) {
            Some(size) if entry.is_dir() => format::bytes(*size),
            _ => format::size(entry),
        },
        // A symbol, not a text.
        Column::Status => String::new(),
    }
}

impl Browser {
    /// `from` is where the mouse was pressed.
    fn begin_border(
        &mut self,
        (column, before): (Column, Option<Column>),
        from: Pixels,
        window: &Window,
    ) {
        let width = |column| (column, plain_width(&self.settings, column));
        self.moved_border = Some(MovedBorder {
            from: from_start(from, window.viewport_size().width),
            column: width(column),
            before: before.map(width),
        });
    }

    /// Returns false if no border is held.
    pub fn move_border(&mut self, to: Pixels, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(border) = self.moved_border else {
            return false;
        };
        let to = from_start(to, window.viewport_size().width);
        let by = f32::from(to - border.from) / sizes::stretch(&self.settings);
        let (before, after) = moved(border.before.map(|(_, width)| width), border.column.1, by);
        let before = border.before.zip(before);
        let before = before.map(|((column, _), width)| (column, width));
        for (column, width) in before.into_iter().chain([(border.column.0, after)]) {
            self.settings
                .column_widths
                .insert(column, width.round() as u32);
        }
        cx.notify();
        true
    }

    /// Makes a column as wide as its longest text.
    fn fit_column(&mut self, column: Column, window: &Window, cx: &mut Context<Self>) {
        /// Enough to be right for nearly every folder, and still done at once.
        const LOOKED_AT: usize = 5000;
        const MEASURED: usize = 12;
        let tab = self.tab();
        let count = tab.shown.order.len().min(LOOKED_AT);
        let mut texts: Vec<String> = (0..count)
            .filter_map(|at| Some(text(tab, tab.entry(at)?, column)))
            .collect();
        texts.sort_unstable_by_key(|text| std::cmp::Reverse(text.chars().count()));
        texts.dedup();
        texts.truncate(MEASURED);
        texts.push(tr(title(column)).to_string());
        let size = sizes::column_text(&self.settings);
        let widest = texts.into_iter().map(|text| {
            let run = window.text_style().to_run(text.len());
            let line = window.text_system().layout_line(text, size, &[run], None);
            f32::from(line.width)
        });
        // With room for the arrow of the order.
        let after = if column == Column::Size {
            AFTER_SIZE
        } else {
            0.
        } + 16.;
        let width = (widest.fold(0., f32::max) + after) / sizes::stretch(&self.settings);
        let width = width.ceil().clamp(LEAST, MOST);
        self.settings.column_widths.insert(column, width as u32);
        self.save(cx);
        cx.notify();
    }

    pub fn move_column(&mut self, column: Column, target: Column, cx: &mut Context<Self>) {
        self.change_view(cx, |view| reorder(&mut view.columns, column, target));
    }

    pub fn reset_columns(&mut self, cx: &mut Context<Self>) {
        self.settings.column_widths.clear();
        let usual = self.settings.default_view.columns.clone();
        self.change_view(cx, |view| view.columns = usual);
    }

    /// The border before a title.
    pub fn render_border(
        &self,
        pane: usize,
        column: Column,
        before: Option<Column>,
        cx: &Context<Self>,
    ) -> AnyElement {
        const ROOM: f32 = 11.;
        let theme = cx.theme();
        let (line, held) = (theme.border, theme.primary);
        let is_held = self.moved_border.is_some_and(|b| b.column.0 == column);
        div()
            .id(("border", column as usize))
            .debug_selector(move || format!("border-{}", title(column)))
            .group("border")
            .absolute()
            .top_0()
            .at_start(px(-(GAP + ROOM) / 2.))
            .w(px(ROOM))
            .h_full()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The title is neither sorted by nor dragged.
                    cx.stop_propagation();
                    this.activate_pane(pane, window, cx);
                    this.begin_border((column, before), event.position.x, window);
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.fit_column(column, window, cx);
                }
            }))
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .bg(if is_held { held } else { line })
                    .group_hover("border", move |style| style.bg(held)),
            )
            .into_any_element()
    }
}

/// The title follows the mouse.
pub fn ghost(column: Column, cx: &mut App) -> gpui::Entity<crate::drag::Ghost> {
    cx.new(|_| crate::drag::Ghost::new(tr(title(column))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_panes_drop_columns_to_keep_the_name() {
        let all = [Column::Status, Column::Modified, Column::Type, Column::Size];
        let mut settings = Settings::default();
        assert_eq!(fitting(&all, 900., &settings), all);
        assert_eq!(
            fitting(&all, 456., &settings),
            [Column::Modified, Column::Size]
        );
        assert!(fitting(&all, 220., &settings).is_empty());
        // A wide column leaves less room for the others.
        settings.column_widths.insert(Column::Size, 500);
        assert!(fitting(&all, 900., &settings).len() < all.len());
        settings.column_widths.clear();
        // Larger text needs wider columns, so fewer of them fit.
        settings.file_text = 27;
        assert!(fitting(&all, 900., &settings).len() < all.len());
    }

    #[test]
    fn a_border_moves_only_what_is_beside_it() {
        // Beside the name, only one column changes.
        assert_eq!(moved(None, 140., -30.), (None, 170.));
        assert_eq!(moved(None, 140., 500.), (None, LEAST));
        assert_eq!(moved(None, 140., -900.), (None, MOST));
        // The sum of two columns stays the same, so the next ones stay where they are.
        assert_eq!(moved(Some(110.), 90., 20.), (Some(130.), 70.));
        assert_eq!(moved(Some(110.), 90., 500.), (Some(152.), LEAST));
        assert_eq!(moved(Some(110.), 90., -500.), (Some(LEAST), 152.));
    }

    #[test]
    fn a_column_takes_the_place_of_another_one() {
        use Column::{Modified, Size, Status, Type};
        let mut columns = vec![Status, Modified, Type, Size];
        reorder(&mut columns, Size, Modified);
        assert_eq!(columns, [Status, Size, Modified, Type]);
        reorder(&mut columns, Status, Type);
        assert_eq!(columns, [Size, Modified, Type, Status]);
        // Hidden by now.
        reorder(&mut columns, Column::Created, Type);
        assert_eq!(columns, [Size, Modified, Type, Status]);
    }
}
