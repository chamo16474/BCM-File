// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Every different name once. Most names on a drive are there many times.
//!
//! A search needs the lowercase form, so that is stored. The name itself is rebuilt from it and
//! from a few more bytes that say what differs, usually only which letters are capitals.

use std::ffi::{OsStr, OsString};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::ffi::{OsStrExt, OsStringExt};

use hashbrown::HashTable;

/// One bit for each byte of the lowercase form: here is a capital letter from A to Z.
const CAPITALS: u8 = 0;
/// The whole name in UTF-8, because more than such letters differ.
const TEXT: u8 = 1;
/// The whole name in UTF-16, because it has no form in UTF-8.
const UNITS: u8 = 2;

#[derive(Default)]
pub(crate) struct Names {
    /// The lowercase form of each name, and right after it what differs. Nothing if they are
    /// the same.
    text: Vec<u8>,
    /// Where each name starts in `text`. It ends where the next one starts.
    starts: Vec<u32>,
    /// The length of the lowercase form.
    lengths: Vec<u16>,
    /// The numbers of the names by the hash of their bytes in `text`.
    lookup: HashTable<u32>,
}

/// A name in the form in which it is stored. The same name always has the same form.
pub(crate) struct Form {
    bytes: Vec<u8>,
    length: usize,
}

pub(crate) fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn lower(name: &OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

/// Room for one more, but not for twice as many as `Vec` does, because it is never used.
pub(crate) fn push<T>(list: &mut Vec<T>, value: T) {
    make_room(list, 1);
    list.push(value);
}

fn make_room<T>(list: &mut Vec<T>, more: usize) {
    if list.capacity() - list.len() < more {
        list.reserve_exact(more + list.len() / 8 + 16);
    }
}

impl Form {
    pub fn of(name: &OsStr) -> Self {
        let mut bytes = lower(name).into_bytes();
        let length = bytes.len();
        let Some(text) = name.to_str() else {
            bytes.push(UNITS);
            bytes.extend(name.encode_wide().flat_map(u16::to_le_bytes));
            return Self { bytes, length };
        };
        if text.as_bytes() == bytes {
            return Self { bytes, length };
        }
        if !text.as_bytes().eq_ignore_ascii_case(&bytes) {
            bytes.push(TEXT);
            bytes.extend(text.as_bytes());
            return Self { bytes, length };
        }
        let mut capitals = vec![0; length.div_ceil(8)];
        for (at, letter) in text.bytes().enumerate() {
            capitals[at / 8] |= u8::from(letter.is_ascii_uppercase()) << (at % 8);
        }
        bytes.push(CAPITALS);
        bytes.extend(capitals);
        Self { bytes, length }
    }
}

/// The name from its two parts. `None` if they were not made by `Form`.
fn rebuild(lower: &[u8], rest: &[u8]) -> Option<OsString> {
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).ok().map(OsString::from);
    match rest.split_first() {
        None => text(lower.to_vec()),
        Some((&CAPITALS, bits)) if bits.len() == lower.len().div_ceil(8) => {
            let letters = lower.iter().enumerate();
            let letters = letters.map(|(at, letter)| match bits[at / 8] >> (at % 8) & 1 {
                1 => letter.to_ascii_uppercase(),
                _ => *letter,
            });
            text(letters.collect())
        }
        Some((&TEXT, bytes)) => text(bytes.to_vec()),
        Some((&UNITS, bytes)) if bytes.len() % 2 == 0 => {
            let units = bytes.as_chunks::<2>().0.iter();
            let units: Vec<u16> = units.map(|unit| u16::from_le_bytes(*unit)).collect();
            Some(OsString::from_wide(&units))
        }
        _ => None,
    }
}

impl Names {
    pub fn len(&self) -> usize {
        self.starts.len()
    }

    /// The bytes of a name in `text`.
    fn bytes(&self, name: u32) -> &[u8] {
        let start = self.starts[name as usize] as usize;
        let end = self.starts.get(name as usize + 1);
        &self.text[start..end.map_or(self.text.len(), |end| *end as usize)]
    }

    /// The lowercase form in UTF-8.
    pub fn lower(&self, name: u32) -> &[u8] {
        let start = self.starts[name as usize] as usize;
        &self.text[start..start + usize::from(self.lengths[name as usize])]
    }

    pub fn get(&self, name: u32) -> OsString {
        let (lower, rest) = self
            .bytes(name)
            .split_at(self.lengths[name as usize].into());
        // `add` made these parts, and `load` has tried them.
        rebuild(lower, rest).unwrap_or_default()
    }

    pub fn form(&self, name: u32) -> Form {
        Form {
            bytes: self.bytes(name).to_vec(),
            length: self.lengths[name as usize].into(),
        }
    }

    pub fn find(&self, form: &Form) -> Option<u32> {
        let same = |name: &u32| {
            usize::from(self.lengths[*name as usize]) == form.length
                && self.bytes(*name) == form.bytes
        };
        self.lookup.find(hash(&form.bytes), same).copied()
    }

    /// The number of a name, which is stored if it is new. `None` if there is no more room.
    pub fn add(&mut self, form: &Form) -> Option<u32> {
        if let Some(name) = self.find(form) {
            return Some(name);
        }
        let length = u16::try_from(form.length).ok()?;
        let start = u32::try_from(self.text.len()).ok()?;
        let name = u32::try_from(self.len()).ok()?;
        make_room(&mut self.text, form.bytes.len());
        self.text.extend(&form.bytes);
        push(&mut self.starts, start);
        push(&mut self.lengths, length);
        self.remember(name);
        Some(name)
    }

    fn remember(&mut self, name: u32) {
        let mut lookup = std::mem::take(&mut self.lookup);
        let hash = |name: &u32| hash(self.bytes(*name));
        lookup.insert_unique(hash(&name), name, hash);
        self.lookup = lookup;
    }

    /// Gives back the memory that was kept for more names.
    pub fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.starts.shrink_to_fit();
        self.lengths.shrink_to_fit();
        let mut lookup = std::mem::take(&mut self.lookup);
        lookup.shrink_to_fit(|name| hash(self.bytes(*name)));
        self.lookup = lookup;
    }

    /// The two lengths and the bytes of a name, to be saved.
    pub fn saved(&self, name: u32) -> (u16, &[u8]) {
        (self.lengths[name as usize], self.bytes(name))
    }

    /// The names from a file: the length of the lowercase form and of everything for each, and
    /// the bytes of all. `None` if something does not fit together.
    pub fn load(lengths: impl ExactSizeIterator<Item = (u16, u32)>, text: &[u8]) -> Option<Self> {
        let count = lengths.len();
        let mut names = Self {
            text: text.to_vec(),
            starts: Vec::with_capacity(count),
            lengths: Vec::with_capacity(count),
            lookup: HashTable::with_capacity(count),
        };
        let mut start = 0usize;
        for (lower, all) in lengths {
            let end = start.checked_add(all as usize)?;
            let bytes = text.get(start..end)?;
            let (lower_part, rest) = bytes.split_at_checked(lower.into())?;
            std::str::from_utf8(lower_part).ok()?;
            rebuild(lower_part, rest)?;
            names.starts.push(u32::try_from(start).ok()?);
            names.lengths.push(lower);
            start = end;
        }
        if start != text.len() {
            return None;
        }
        for name in 0..count {
            names.remember(name as u32);
        }
        Some(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_comes_back_exactly() {
        let odd = |units: &[u16]| OsString::from_wide(units);
        let all: Vec<OsString> = [
            "readme.md",
            "README.md",
            "ReadMe.MD",
            "Café.TXT",
            "ÉCOLE",
            "İstanbul",
            "ΣΑΣ",
            "\u{212a}", // The sign for kelvin, whose lowercase form is the letter k.
            "k",
            "\u{fffd}a",
            "",
        ]
        .map(OsString::from)
        .into_iter()
        .chain([
            odd(&[0xD800, 0x41]),
            odd(&[0xDC00, 0x61]),
            odd(&[0x41, 0xD800]),
        ])
        .collect();
        let mut names = Names::default();
        let numbers: Vec<u32> = all
            .iter()
            .map(|name| names.add(&Form::of(name)).unwrap())
            .collect();
        for (name, number) in all.iter().zip(&numbers) {
            assert_eq!(names.get(*number), *name);
            assert_eq!(names.lower(*number), lower(name).as_bytes());
            assert_eq!(names.add(&Form::of(name)), Some(*number));
        }
        assert_eq!(names.len(), all.len());
        names.shrink();
        assert_eq!(names.find(&Form::of(&all[1])), Some(numbers[1]));
        assert_eq!(names.find(&Form::of(OsStr::new("other"))), None);
    }

    #[test]
    fn capitals_need_only_a_few_bytes() {
        let name = "A Name With Several Capitals.TXT";
        let form = Form::of(OsStr::new(name));
        assert_eq!(form.bytes.len(), name.len() + 1 + name.len().div_ceil(8));
    }
}
