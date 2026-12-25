// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What Windows and installed programs know about a file: the camera of a photo, the length
//! of a video, the author of a document. The same list as in the Properties window.

use std::path::Path;

use windows::Win32::Storage::EnhancedStorage::PKEY_PropList_FullDetails;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::UI::Shell::PropertiesSystem::{
    GPS_BESTEFFORT, IPropertyDescription, IPropertyDescriptionList, IPropertyStore, PDFF_DEFAULT,
};
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
use windows::core::{HSTRING, PWSTR, Result};

/// The app shows these itself, or they say nothing about the file.
const KNOWN: [&str; 14] = [
    "System.ComputerName",
    "System.DateAccessed",
    "System.DateCreated",
    "System.DateModified",
    "System.FileAttributes",
    "System.FileName",
    "System.FileOfflineAvailabilityStatus",
    "System.ItemFolderNameDisplay",
    "System.ItemFolderPathDisplay",
    "System.ItemNameDisplay",
    "System.ItemType",
    "System.ItemTypeText",
    "System.OfflineAvailability",
    "System.Size",
];
/// A comment can be a whole book.
const LONGEST: usize = 2000;

/// Takes the text over from Windows.
pub fn owned(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: Windows returned a null-terminated text that is ours to free, once.
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

/// The caller must not ask for files that are only online, because reading them would
/// download them.
pub fn read(path: &Path) -> Result<Vec<(String, String)>> {
    // SAFETY: COM is initialized on this thread, and the name lives through the call.
    let (list, store): (IPropertyDescriptionList, IPropertyStore) = unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        (
            item.GetPropertyDescriptionList(&PKEY_PropList_FullDetails)?,
            item.GetPropertyStore(GPS_BESTEFFORT)?,
        )
    };
    // SAFETY: a call without arguments on a live object.
    let count = unsafe { list.GetCount()? };
    let mut facts: Vec<(String, String)> = Vec::new();
    for index in 0..count {
        // One value that cannot be read must not hide the others.
        if let Ok(Some(fact)) = fact(&list, &store, index)
            && !facts.contains(&fact)
        {
            facts.push(fact);
        }
    }
    Ok(facts)
}

fn fact(
    list: &IPropertyDescriptionList,
    store: &IPropertyStore,
    index: u32,
) -> Result<Option<(String, String)>> {
    // SAFETY: the objects are alive, and every pointer is to a value that lives through its
    // call.
    unsafe {
        let property: IPropertyDescription = list.GetAt(index)?;
        let name = owned(property.GetCanonicalName()?);
        // These are the headings of the list.
        if name.starts_with("System.PropGroup.") || KNOWN.contains(&name.as_str()) {
            return Ok(None);
        }
        let mut key = Default::default();
        property.GetPropertyKey(&mut key)?;
        let value = store.GetValue(&key)?;
        if value.is_empty() {
            return Ok(None);
        }
        let shown = property.FormatForDisplay(&value, PDFF_DEFAULT);
        let shown = shown.or_else(|_| PropVariantToStringAlloc(&value))?;
        let text = plain(&owned(shown));
        let label = owned(property.GetDisplayName()?);
        Ok((!text.is_empty() && !label.is_empty()).then_some((label, text)))
    }
}

/// Without the invisible marks that Windows adds to dates for its own windows.
fn plain(text: &str) -> String {
    let visible = |letter: &char| {
        !matches!(
            letter,
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\0'
        )
    };
    let text: String = text.chars().filter(visible).take(LONGEST).collect();
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invisible_marks_are_removed() {
        assert_eq!(
            plain(" \u{200e}12/\u{200e}25/\u{200f}2026\0 "),
            "12/25/2026"
        );
        assert_eq!(plain(&"x".repeat(9000)).len(), LONGEST);
    }
}
