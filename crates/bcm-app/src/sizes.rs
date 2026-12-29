// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Works out the height of rows and the size of cells from the sizes that the user chose.

use bcm_core::settings::{Settings, ViewMode};
use gpui::{Pixels, px};

/// The column widths are made for this size of the text.
const USUAL_TEXT: f32 = 15.;
/// Around the text of a tile.
const INNER: f32 = 6.;
/// Between the picture and the name below it, and around both.
pub const AROUND: f32 = 5.;
/// Free at both ends of a row.
pub const EDGE: f32 = 4.;
/// Around a title, mostly above it, because it belongs to what is below.
const AROUND_TITLE: f32 = 16.;
/// Cells share what is left of a row, but do not become wider than this many times their width.
const WIDEST: f32 = 1.4;
/// The strip of the gallery stays small, because the large picture is above it.
const STRIP_PICTURE: f32 = 88.;
/// Larger pictures are not made.
const LARGEST_PICTURE: f32 = 512.;

fn line(text: f32) -> f32 {
    (text * 1.35).round()
}

pub fn file_text(settings: &Settings) -> Pixels {
    px(settings.file_text as f32)
}

/// Date, type and size, a little smaller than the name.
pub fn column_text(settings: &Settings) -> Pixels {
    px((settings.file_text as f32 * 0.88).round())
}

/// How much wider everything has to be than with the usual text.
pub fn stretch(settings: &Settings) -> f32 {
    settings.file_text as f32 / USUAL_TEXT
}

pub fn row_height(settings: &Settings) -> Pixels {
    let content = line(settings.file_text as f32).max(settings.list_icon as f32);
    px(content + settings.row_spacing as f32)
}

pub fn sidebar_icon(settings: &Settings) -> f32 {
    settings.sidebar_text as f32 + 4.
}

pub fn sidebar_row(settings: &Settings) -> Pixels {
    let content = line(settings.sidebar_text as f32).max(sidebar_icon(settings));
    px(content + settings.sidebar_spacing as f32)
}

/// One item of the grid, with the free space around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub width: f32,
    pub height: f32,
    pub picture: f32,
    pub lines: usize,
    pub line_height: f32,
}

/// How large an icon or a thumbnail is.
pub fn picture(settings: &Settings, mode: ViewMode) -> f32 {
    let medium = settings.grid_picture as f32;
    match mode {
        ViewMode::ExtraLarge => (medium * 8. / 3.).round().min(LARGEST_PICTURE),
        ViewMode::Large => (medium * 5. / 3.).round(),
        ViewMode::Grid => medium,
        ViewMode::Gallery => medium.min(STRIP_PICTURE),
        ViewMode::Tiles => 48.,
        ViewMode::Content => 40.,
        ViewMode::Small => 16.,
        ViewMode::Details | ViewMode::List | ViewMode::Columns => settings.list_icon as f32,
    }
}

/// The width of one item, or `None` if it is as wide as the list.
pub fn item_width(settings: &Settings, mode: ViewMode) -> Option<f32> {
    let picture = picture(settings, mode);
    let beside = |text: f32| Some((text * stretch(settings)).round() + picture);
    match mode {
        ViewMode::Details | ViewMode::Columns | ViewMode::Content => None,
        ViewMode::List => beside(260.),
        ViewMode::Small => beside(180.),
        ViewMode::Tiles => beside(212.),
        _ => Some(cell(settings, mode).width),
    }
}

/// How many items stand side by side in a list of this width. They share what is left over.
pub fn row_length(settings: &Settings, mode: ViewMode, width: f32) -> usize {
    match item_width(settings, mode) {
        Some(item) => ((width - 2. * EDGE) / item).max(1.) as usize,
        None => 1,
    }
}

/// The free space between two items, beside and below them. It is part of their size.
pub fn gaps(settings: &Settings, mode: ViewMode) -> (f32, f32) {
    match mode {
        ViewMode::Details | ViewMode::Columns | ViewMode::Content => (0., 0.),
        ViewMode::List | ViewMode::Small => (4., 0.),
        ViewMode::Tiles => (4., 4.),
        _ => (settings.grid_spacing as f32, settings.grid_spacing as f32),
    }
}

/// How wide an item may become, so that a picture is not lost in the middle of a wide cell.
pub fn widest(settings: &Settings, mode: ViewMode) -> Option<f32> {
    match mode {
        ViewMode::Grid | ViewMode::Large | ViewMode::ExtraLarge | ViewMode::Gallery => {
            Some((cell(settings, mode).width * WIDEST).round())
        }
        _ => None,
    }
}

/// The title of a group is equally high in every view.
pub fn title_height(settings: &Settings) -> Pixels {
    px(line(settings.file_text as f32) + AROUND_TITLE)
}

/// All items of a list are equally high, so that the virtual list need not measure them.
pub fn item_height(settings: &Settings, mode: ViewMode) -> Pixels {
    let name = line(settings.file_text as f32);
    let detail = line(f32::from(column_text(settings)));
    let spacing = settings.row_spacing as f32 / 2.;
    let around = |text: f32| text.max(picture(settings, mode)) + spacing;
    match mode {
        ViewMode::Details | ViewMode::List | ViewMode::Columns => row_height(settings),
        ViewMode::Small => px(around(name)),
        ViewMode::Tiles => px(around(name + 2. * detail) + 2. * INNER + 4.),
        ViewMode::Content => px(around(name + detail) + 2. * INNER),
        _ => px(cell(settings, mode).height),
    }
}

/// One item with its name below the picture.
pub fn cell(settings: &Settings, mode: ViewMode) -> Cell {
    let picture = picture(settings, mode);
    let lines = match mode {
        ViewMode::Gallery => 1,
        _ => settings.name_lines as usize,
    };
    let line_height = line(settings.file_text as f32);
    let spacing = settings.grid_spacing as f32;
    Cell {
        // Below a small picture, a name still needs room.
        width: picture.max(72. * stretch(settings)) + 24. + spacing,
        height: picture + lines as f32 * line_height + 3. * AROUND + spacing,
        picture,
        lines,
        line_height,
    }
}

/// The icon of an item without a picture, in the place of a picture. On a name it has the same
/// free space above it as a photo, which is wider than high. Beside a text it stays calm.
pub fn symbol(picture: f32, on_name: bool) -> f32 {
    (picture * if on_name { 0.9 } else { 0.75 }).round()
}

/// The icon of the program in the corner of a picture.
pub fn badge(picture: f32) -> f32 {
    (picture * 0.28).round().clamp(16., 56.)
}

#[cfg(test)]
mod tests {
    use bcm_core::settings::Measure;

    use super::*;

    #[test]
    fn rows_have_the_heights_of_before() {
        let mut settings = Settings::default();
        assert_eq!(row_height(&settings), px(32.));
        assert_eq!(sidebar_row(&settings), px(32.));
        settings.set_compact(true);
        assert_eq!(row_height(&settings), px(24.));
        assert_eq!(sidebar_row(&settings), px(24.));
    }

    #[test]
    fn as_many_items_stand_side_by_side_as_fit() {
        let settings = Settings::default();
        let item = item_width(&settings, ViewMode::Grid).unwrap();
        let length = |width: f32| row_length(&settings, ViewMode::Grid, width);
        assert_eq!(length(3. * item + 2. * EDGE), 3);
        assert_eq!(length(3. * item + 2. * EDGE - 1.), 2);
        // A pane can be narrower than one item, or not known yet.
        assert_eq!((length(20.), length(0.), length(-50.)), (1, 1, 1));
        assert_eq!(row_length(&settings, ViewMode::Details, 3000.), 1);
    }

    #[test]
    fn text_and_pictures_fit_at_both_ends_of_every_size() {
        for measure in Measure::ALL {
            let (least, most, _) = measure.range();
            for value in [least, most] {
                let mut settings = Settings::default();
                measure.set(&mut settings, value);
                let row = f32::from(row_height(&settings));
                assert!(row >= settings.file_text as f32 * 1.2 && row >= settings.list_icon as f32);
                let modes = [
                    ViewMode::Gallery,
                    ViewMode::Grid,
                    ViewMode::Large,
                    ViewMode::ExtraLarge,
                ];
                for mode in modes {
                    let cell = cell(&settings, mode);
                    let names = cell.lines as f32 * cell.line_height;
                    let space = cell.height - settings.grid_spacing as f32;
                    assert!(space >= cell.picture + names, "{measure:?} {value}");
                    assert!(cell.width >= cell.picture, "{measure:?} {value}");
                }
                let sizes = modes.map(|mode| picture(&settings, mode));
                assert!(sizes.is_sorted(), "{measure:?} {value}: {sizes:?}");
                for mode in [ViewMode::Small, ViewMode::Tiles, ViewMode::Content] {
                    let height = f32::from(item_height(&settings, mode));
                    assert!(height >= picture(&settings, mode), "{measure:?} {value}");
                    assert!(
                        height >= settings.file_text as f32 * 1.2,
                        "{measure:?} {value}"
                    );
                }
            }
        }
    }
}
