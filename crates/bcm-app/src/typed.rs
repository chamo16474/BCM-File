// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Finds an item in the list by typing the beginning of its name. Letters that follow each other
//! quickly belong together, so "rep" finds "report". One letter again and again goes through all
//! items that begin with it.

use std::ffi::OsStr;
use std::time::Duration;

use gpui::Context;

use crate::browser::Browser;
use crate::tab::{Pick, Tab};

/// After this pause, a new name begins.
const PAUSE: Duration = Duration::from_millis(1000);

#[derive(Default)]
pub struct Typed {
    /// In lowercase. Empty after the pause.
    pub text: String,
    /// Changes with every letter.
    number: u64,
}

fn begins_with(name: &OsStr, lowercase: &str) -> bool {
    let name = name.to_string_lossy();
    let mut letters = name.chars().flat_map(char::to_lowercase);
    lowercase
        .chars()
        .all(|letter| letters.next() == Some(letter))
}

/// The first item from `start` on that begins with the text, also before `start` at the end.
fn find(tab: &Tab, start: usize, text: &str) -> Option<usize> {
    let count = tab.shown.order.len();
    let begins = |at: &usize| {
        tab.entry(*at)
            .is_some_and(|entry| begins_with(&entry.name, text))
    };
    (start.min(count)..count)
        .chain(0..start.min(count))
        .find(begins)
}

fn is_one_letter(text: &str) -> bool {
    let mut letters = text.chars();
    let first = letters.next();
    first.is_some() && letters.all(|letter| Some(letter) == first)
}

impl Browser {
    /// Goes to the item that is meant. Returns false if the key was not for a name.
    pub fn type_to_find(&mut self, letter: &str, cx: &mut Context<Self>) -> bool {
        let is_text = letter.chars().next().is_some_and(|c| !c.is_control());
        // A name rarely begins with a space, and a space alone opens the preview.
        if !is_text || (self.typed.text.is_empty() && letter.trim().is_empty()) {
            return false;
        }
        self.typed.text += &letter.to_lowercase();
        self.typed.number += 1;
        let (text, number) = (self.typed.text.clone(), self.typed.number);
        let tab = self.tab();
        let current = tab.selected;
        // The item that fits already stays while more letters come.
        let mut found = match text.chars().count() {
            1 => find(tab, current.map_or(0, |at| at + 1), &text),
            _ => find(tab, current.unwrap_or(0), &text),
        };
        if found.is_none() && is_one_letter(&text) {
            let letter: String = text.chars().take(1).collect();
            found = find(tab, current.map_or(0, |at| at + 1), &letter);
        }
        if let Some(at) = found {
            self.select_and_show(at, Pick::Only, cx);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                if this.typed.number == number {
                    this.typed.text.clear();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_case_does_not_matter_and_every_letter_does() {
        let begins = |name: &str, text: &str| begins_with(OsStr::new(name), text);
        assert!(begins("Report.docx", "rep") && begins("ÄPFEL", "äp"));
        assert!(!begins("Re", "rep") && !begins("a report", "rep"));
        assert!(is_one_letter("aaa") && !is_one_letter("ab") && !is_one_letter(""));
    }
}
