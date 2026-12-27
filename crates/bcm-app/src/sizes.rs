// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Works out the height of rows and the size of cells from the sizes that the user chose.

use bcm_core::settings::Settings;
use gpui::{Pixels, px};

/// The column widths are made for this size of the text.
const USUAL_TEXT: f32 = 15.;
/// Between the picture and the name, and around both.
const INNER: f32 = 6.;
/// The strip of the gallery stays small, because the large picture is above it.
const STRIP_PICTURE: f32 = 88.;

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

/// One item of the grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub width: f32,
    pub height: f32,
    pub picture: f32,
    pub lines: usize,
    pub line_height: f32,
}

pub fn cell(settings: &Settings, gallery: bool) -> Cell {
    let (picture, lines) = match gallery {
        true => ((settings.grid_picture as f32).min(STRIP_PICTURE), 1),
        false => (settings.grid_picture as f32, settings.name_lines as usize),
    };
    let line_height = line(settings.file_text as f32);
    let spacing = settings.grid_spacing as f32;
    Cell {
        // Below a small picture, a name still needs room.
        width: picture.max(72. * stretch(settings)) + 24. + spacing,
        height: picture + lines as f32 * line_height + 3. * INNER + spacing,
        picture,
        lines,
        line_height,
    }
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
    fn text_and_pictures_fit_at_both_ends_of_every_size() {
        for measure in Measure::ALL {
            let (least, most, _) = measure.range();
            for value in [least, most] {
                let mut settings = Settings::default();
                measure.set(&mut settings, value);
                let row = f32::from(row_height(&settings));
                assert!(row >= settings.file_text as f32 * 1.2 && row >= settings.list_icon as f32);
                for gallery in [false, true] {
                    let cell = cell(&settings, gallery);
                    let names = cell.lines as f32 * cell.line_height;
                    assert!(cell.height >= cell.picture + names, "{measure:?} {value}");
                    assert!(cell.width >= cell.picture, "{measure:?} {value}");
                }
            }
        }
    }
}
