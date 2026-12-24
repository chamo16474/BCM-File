// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! "Always keep on this device" and "Free up space" for OneDrive. Only the wish is recorded,
//! as an attribute. OneDrive does the rest, and removes only content that is in the cloud.
//! <https://learn.microsoft.com/onedrive/files-on-demand-windows>

use std::path::Path;

use bcm_fs::listing::{Cancel, list};

use crate::control::Control;
use crate::win;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Always keep on this device.
    Always,
    /// Free up space.
    Online,
}

/// Marks an item, and for a folder everything in it. Returns how many were marked. Reads no
/// content, so nothing is downloaded by this itself.
pub fn mark(path: &Path, keep: Keep, control: &Control) -> Result<usize, String> {
    let text = |error: windows::core::Error| format!("{}: {}", path.display(), error.message());
    if control.is_cancelled() {
        return Ok(0);
    }
    let item = win::Item::look(path).map_err(text)?;
    let (folder, link) = (item.is_dir(), item.link);
    drop(item);
    if link {
        return Ok(0);
    }
    win::set_pinned(path, keep == Keep::Always).map_err(text)?;
    let mut count = 1;
    if folder {
        let mut names = Vec::new();
        list(path, &Cancel::default(), |batch| {
            names.extend(batch.into_iter().map(|entry| entry.name));
        })
        .map_err(|error| format!("{}: {error}", path.display()))?;
        for name in names {
            count += mark(&path.join(name), keep, control)?;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::MetadataExt;

    use super::*;

    #[test]
    fn everything_in_a_folder_is_marked_and_other_attributes_stay() {
        const PINNED: u32 = 0x8_0000;
        const UNPINNED: u32 = 0x10_0000;
        const HIDDEN: u32 = 2;
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("sub")).unwrap();
        let file = folder.path().join("sub/a.txt");
        std::fs::write(&file, "text").unwrap();
        win::set_attributes(&file, HIDDEN).unwrap();
        let control = Control::default();
        let attributes = |path: &Path| std::fs::metadata(path).unwrap().file_attributes();
        assert_eq!(mark(folder.path(), Keep::Always, &control), Ok(3));
        assert_eq!(
            attributes(&file) & (PINNED | UNPINNED | HIDDEN),
            PINNED | HIDDEN
        );
        assert_eq!(mark(folder.path(), Keep::Online, &control), Ok(3));
        assert_eq!(
            attributes(&file) & (PINNED | UNPINNED | HIDDEN),
            UNPINNED | HIDDEN
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"text");
        assert!(mark(&folder.path().join("missing"), Keep::Always, &control).is_err());
    }
}
