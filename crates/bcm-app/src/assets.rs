// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The pictures of the buttons in the title bar, and an arrow that can turn. The component library asks for them by these
//! names and shows an empty button if nobody has them. Files and folders are in `symbols`.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

pub struct Assets;

macro_rules! picture {
    ($lines:literal) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" "##,
            r##"stroke="#000" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round">"##,
            $lines,
            "</svg>"
        )
    };
}

/// Points to the right.
pub const ARROW: &str = "icons/arrow.svg";

const PICTURES: [(&str, &str); 5] = [
    (ARROW, picture!(r#"<path d="M6 3.5l4.5 4.5L6 12.5"/>"#)),
    (
        "icons/window-minimize.svg",
        picture!(r#"<path d="M3 8h10"/>"#),
    ),
    (
        "icons/window-maximize.svg",
        picture!(r#"<rect x="3" y="3" width="10" height="10" rx="1.5"/>"#),
    ),
    (
        "icons/window-restore.svg",
        picture!(
            r#"<rect x="3" y="5" width="8" height="8" rx="1.5"/><path d="M5.5 3h5a2.5 2.5 0 0 1 2.5 2.5v5"/>"#
        ),
    ),
    (
        "icons/window-close.svg",
        picture!(r#"<path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/>"#),
    ),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let found = PICTURES.iter().find(|(name, _)| *name == path);
        let found = found.map(|(_, picture)| Cow::Borrowed(picture.as_bytes()));
        let drawn = || crate::symbols::load(path).map(|picture| Cow::Owned(picture.into_bytes()));
        Ok(found.or_else(drawn))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let names = PICTURES.iter().map(|(name, _)| *name);
        Ok(names
            .filter(|name| name.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use gpui_component::{IconName, IconNamed};

    use super::*;

    #[test]
    fn every_button_of_the_title_bar_has_a_picture() {
        for icon in [
            IconName::WindowMinimize,
            IconName::WindowMaximize,
            IconName::WindowRestore,
            IconName::WindowClose,
        ] {
            let path = icon.path();
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
    }
}
