// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Dialogs for locking, unlocking and shredding. Passwords and recovery keys are never
//! stored, logged or put into a message.

use std::path::{Path, PathBuf};

use apilage_core::old_name;
use apilage_ops::Control;
use apilage_vault::secrecy::{ExposeSecret as _, SecretString};
use apilage_vault::{ENDING, Error, Key, Medium, Originals, Shredded};
use gpui::{AnyElement, Context, FontWeight, Role, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, lock};
use crate::clipboard;
use crate::direction::Directed as _;
use crate::form::{Ask, Tone};
use crate::format;
use crate::operations::items_text;
use crate::pages::{Lines, Page, check, tool};
use crate::tab::name_of;

const SHORTEST: usize = 10;

/// Shown once after locking. The originals go only when the user says so here.
pub struct Recovery {
    source: PathBuf,
    file: PathBuf,
    key: SecretString,
    originals: Originals,
    medium: Medium,
    overwrite: bool,
}

#[cfg(test)]
impl Recovery {
    pub fn key_for_test(&self) -> String {
        self.key.expose_secret().to_owned()
    }
}

pub fn is_locked(path: &Path) -> bool {
    path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case(ENDING) || ending.eq_ignore_ascii_case(old_name::LOCKED)
    })
}

/// Says what is wrong with a new password. Long ones are what helps, not special characters.
fn problem_of(password: &str, again: &str) -> Result<(), String> {
    let mut letters: Vec<char> = password.chars().collect();
    if letters.len() < SHORTEST {
        return Err(format!(
            "Use {SHORTEST} characters or more. A sentence is easy to remember"
        ));
    }
    letters.sort_unstable();
    letters.dedup();
    if letters.len() < 5 {
        return Err("This password is too easy to guess".into());
    }
    if password != again {
        return Err("The passwords are not the same".into());
    }
    Ok(())
}

impl Browser {
    pub fn one_target(&mut self) -> Option<PathBuf> {
        let mut targets = self.targets();
        if targets.len() != 1 {
            self.message = Some("Select one file or folder.".into());
            return None;
        }
        targets.pop()
    }

    pub fn ask_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.one_target() else {
            return;
        };
        if is_locked(&source) {
            self.message = Some("This is locked already.".into());
            return;
        }
        if let Some(why) = apilage_vault::refuse(&source) {
            self.message = Some(format!("Not locked: {why}.").into());
            return;
        }
        let mut lines = vec![
            "Everything goes into one encrypted file. Names are hidden too.".to_owned(),
            "Without the password and the recovery key, nobody can open it again, not even the \
             maker of this program. This feature is new (beta), so keep a backup."
                .to_owned(),
        ];
        if self.in_onedrive(&source) {
            lines.push("OneDrive may keep earlier versions that are not encrypted.".into());
        }
        self.ask(
            format!("Lock {}", name_of(&source)),
            lines,
            vec![
                Ask::Secret("New password"),
                Ask::Secret("New password again"),
            ],
            "Lock",
            window,
            cx,
            move |this, answers, window, cx| {
                let password = SecretString::from(answers.text(0).to_owned());
                problem_of(password.expose_secret(), answers.text(1))?;
                this.lock_now(source.clone(), password, window, cx);
                Ok(())
            },
        );
        self.show_outlook(
            |answers| match problem_of(answers.text(0), answers.text(1)) {
                _ if answers.text(0).is_empty() => Vec::new(),
                Ok(()) => vec![("This password can be used.".into(), Tone::Quiet)],
                Err(problem) => vec![(format!("{problem}."), Tone::Problem)],
            },
        );
    }

    fn lock_now(
        &mut self,
        source: PathBuf,
        password: SecretString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = source.clone();
        self.run_task(
            format!("Locking {}", name_of(&source)),
            None,
            window,
            cx,
            move |control| {
                let medium = apilage_vault::medium(&from);
                let result = apilage_vault::lock(&from, password.expose_secret(), control);
                (result, medium)
            },
            move |this, (result, medium), window, cx| match result {
                Ok(locked) => {
                    this.refresh(
                        &[locked.path.parent().unwrap_or(&locked.path).to_owned()],
                        cx,
                    );
                    let page = Recovery {
                        source,
                        file: locked.path,
                        key: locked.recovery,
                        originals: locked.originals,
                        medium,
                        overwrite: true,
                    };
                    this.open_page(Page::Recovery(Box::new(page)), window, cx);
                }
                Err(error) => this.message = Some(format!("Not locked: {error}.").into()),
            },
        );
    }

    pub fn render_recovery(&self, page: &Recovery, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let key: Vec<char> = page.key.expose_secret().chars().collect();
        // In groups, because people copy it to paper. Spaces do not matter when it is typed.
        let groups = key.chunks(5).map(|group| {
            let group: String = group.iter().collect();
            div().child(group)
        });
        let count = page.originals.files();
        let on = page.overwrite;
        let text = |text: String| div().text_sm().text_color(muted).child(text);
        div()
            .id("recovery")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_start()
            .gap_3()
            .px_4()
            .pb_4()
            .child(format!(
                "{} is written, and was opened again as a check.",
                name_of(&page.file)
            ))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("This is the recovery key. It is shown only now."),
            )
            .child(text(
                "It opens this file if you forget the password. Write it on paper or put it into a \
                 password manager, and not next to the locked file. Whoever has it can open the file."
                    .into(),
            ))
            .child(
                div()
                    .debug_selector(|| "recovery-key".to_owned())
                    .row()
                    .flex_wrap()
                    .gap_x_3()
                    .gap_y_1()
                    .p_3()
                    .max_w(px(640.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .font_family("Cascadia Mono")
                    .children(groups),
            )
            .child(
                tool("copy-key", "Copy the recovery key", cx).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(Page::Recovery(page)) = &this.results {
                        let key = page.key.clone();
                        this.start("Cannot copy", cx, move || {
                            clipboard::put_secret(key.expose_secret()).map_err(Into::into)
                        });
                    }
                })),
            )
            .child(
                div()
                    .mt_4()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("The unlocked originals are still there."),
            )
            .child(
                div()
                    .id("overwrite-originals")
                    .debug_selector(|| "overwrite-originals".to_owned())
                    .role(Role::CheckBox)
                    .aria_toggled(on.into())
                    .row()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(Page::Recovery(page)) = &mut this.results {
                            page.overwrite = !page.overwrite;
                        }
                        cx.notify();
                    }))
                    .child(check(on, cx))
                    .child("Overwrite them before deleting"),
            )
            .when(on, |view| view.child(text(page.medium.note().into())))
            .child(
                div()
                    .row()
                    .gap_2()
                    .child(
                        tool(
                            "remove-originals",
                            format!("I saved the key. Delete {}", crate::archives::files_text(count as u64)),
                            cx,
                        )
                        .bg(cx.theme().primary)
                        .text_color(cx.theme().primary_foreground)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.remove_originals(window, cx);
                        })),
                    )
                    .child(
                        tool("keep-originals", "Keep the originals", cx).on_click(cx.listener(
                            |this, _, window, cx| this.dismiss(window, cx),
                        )),
                    ),
            )
            .into_any_element()
    }

    fn remove_originals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Recovery(page)) = self.results.take() else {
            return;
        };
        self.dismiss(window, cx);
        let folder = page.file.parent().unwrap_or(&page.file).to_owned();
        let source = page.source.clone();
        self.run_task(
            "Deleting the unlocked originals",
            Some(page.originals.bytes()),
            window,
            cx,
            move |control| apilage_vault::remove(&page.originals, page.overwrite, control),
            move |this, done, window, cx| {
                this.refresh(&[folder], cx);
                this.forget_places(&[source], cx);
                this.show_shredded(done, window, cx);
            },
        );
    }

    fn show_shredded(&mut self, done: Shredded, window: &mut Window, cx: &mut Context<Self>) {
        let files = crate::archives::files_text(done.files);
        let mut text = format!("Deleted {files}.");
        if done.cancelled {
            text = format!("Stopped. {files} were deleted before.");
        }
        if done.problems.is_empty() {
            self.message = Some(text.into());
            return;
        }
        let mut lines = vec![(text, Tone::Quiet)];
        lines.extend(done.problems.into_iter().map(|line| (line, Tone::Problem)));
        let title = "Not everything went as planned".to_owned();
        self.open_page(Page::Lines(Lines { title, lines }), window, cx);
    }

    // ---- Unlocking ----

    pub fn unlock_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.one_target() {
            Some(file) if is_locked(&file) => self.ask_unlock(file, None, window, cx),
            Some(_) => {
                self.message = Some(format!("Select a file that ends with .{ENDING}.").into())
            }
            None => {}
        }
    }

    pub fn ask_unlock(
        &mut self,
        file: PathBuf,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            format!("Unlock {}", name_of(&file)),
            problem.into_iter().collect(),
            vec![
                Ask::Secret("Password or recovery key"),
                Ask::Switch {
                    label: "Keep the locked file too",
                    start: true,
                },
            ],
            "Unlock",
            window,
            cx,
            move |this, answers, window, cx| {
                let key = key_of(answers.text(0))?;
                let keep = answers.on(1);
                let (file, folder) = (file.clone(), file.parent().unwrap_or(&file).to_owned());
                this.run_task(
                    format!("Unlocking {}", name_of(&file)),
                    None,
                    window,
                    cx,
                    {
                        let (file, folder) = (file.clone(), folder.clone());
                        move |control| apilage_vault::unlock(&file, &key, &folder, control)
                    },
                    move |this, result, window, cx| match result {
                        Ok(unlocked) => {
                            this.refresh(&[folder], cx);
                            let name = name_of(&unlocked.path);
                            this.message = Some(format!("Unlocked as {name}.").into());
                            let whole = unlocked.problems.is_empty();
                            if !whole {
                                let lines = unlocked.problems.into_iter();
                                let lines = lines.map(|line| (line, Tone::Problem)).collect();
                                let title = format!("{name} was unlocked, but with differences");
                                this.open_page(Page::Lines(Lines { title, lines }), window, cx);
                            } else if !keep {
                                // It is encrypted, so the Recycle Bin is a fine place.
                                this.recycle(vec![file], window, cx);
                            }
                        }
                        Err(Error::WrongKey) => {
                            let text = "This password or recovery key is wrong.".to_owned();
                            this.ask_unlock(file, Some(text), window, cx);
                        }
                        Err(error) => this.message = Some(format!("Not unlocked: {error}.").into()),
                    },
                );
                Ok(())
            },
        );
    }

    pub fn ask_new_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.one_target().filter(|file| is_locked(file)) else {
            self.message = Some(format!("Select a file that ends with .{ENDING}.").into());
            return;
        };
        self.ask(
            format!("New password for {}", name_of(&file)),
            vec![
                "The recovery key stays the same. Other copies of the file keep the old password."
                    .into(),
            ],
            vec![
                Ask::Secret("Present password or recovery key"),
                Ask::Secret("New password"),
                Ask::Secret("New password again"),
            ],
            "Change",
            window,
            cx,
            move |this, answers, window, cx| {
                let key = key_of(answers.text(0))?;
                problem_of(answers.text(1), answers.text(2))?;
                let (file, new) = (file.clone(), SecretString::from(answers.text(1).to_owned()));
                this.run_task(
                    format!("Changing the password of {}", name_of(&file)),
                    None,
                    window,
                    cx,
                    move |control| {
                        apilage_vault::change_password(&file, &key, new.expose_secret(), control)
                    },
                    |this, result, _, _| {
                        this.message = Some(match result {
                            Ok(()) => "The new password works.".into(),
                            Err(error) => format!("Not finished: {error}.").into(),
                        });
                    },
                );
                Ok(())
            },
        );
    }

    // ---- Shredding ----

    pub fn ask_shred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.targets();
        if targets.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        for target in &targets {
            if let Some(why) = apilage_vault::refuse(target) {
                self.message = Some(format!("Not shredded: {why}.").into());
                return;
            }
        }
        let synced = targets.iter().any(|target| self.in_onedrive(target));
        // Asking what kind of drive it is can wait for the drive.
        self.run_task(
            "Looking at the drive",
            None,
            window,
            cx,
            move |control| {
                (
                    apilage_vault::medium(&targets[0]),
                    measure(&targets, control),
                    targets,
                )
            },
            move |this, (medium, (files, bytes), targets), window, cx| {
                let first = targets.first().map_or(String::new(), |path| name_of(path));
                let mut lines = vec![
                    format!(
                        "{} and everything in it: {}, {}.",
                        if targets.len() == 1 {
                            first
                        } else {
                            items_text(targets.len())
                        },
                        crate::archives::files_text(files),
                        format::bytes(bytes)
                    ),
                    "They do not go to the Recycle Bin, and nothing brings them back.".into(),
                    medium.note().into(),
                ];
                if synced {
                    lines.push("Best effort: OneDrive may keep earlier versions online.".into());
                }
                if targets.iter().any(|target| is_locked(target)) {
                    lines.push(
                        "Without the locked file, its password and recovery key are useless. \
                         Copies of it in other places still open."
                            .into(),
                    );
                }
                let folders: Vec<PathBuf> = targets
                    .iter()
                    .filter_map(|path| path.parent())
                    .map(Path::to_owned)
                    .collect();
                this.confirm(
                    "Shred for good?".into(),
                    lines,
                    "Shred",
                    window,
                    cx,
                    move |this, window, cx| {
                        let shredded = targets.clone();
                        this.run_task(
                            "Shredding",
                            Some(bytes),
                            window,
                            cx,
                            move |control| apilage_vault::shred(&targets, control),
                            move |this, done, window, cx| {
                                this.refresh(&folders, cx);
                                this.forget_places(&shredded, cx);
                                this.show_shredded(done, window, cx);
                            },
                        );
                    },
                );
            },
        );
    }

    /// Passwords of archives that were typed since the start are forgotten.
    pub fn forget_passwords(&mut self) {
        lock(&self.archives.passwords).clear();
        self.message = Some("Passwords of archives are forgotten.".into());
    }
}

/// Files and bytes, for the question before shredding.
fn measure(targets: &[PathBuf], control: &Control) -> (u64, u64) {
    let mut sum = (0, 0);
    for target in targets {
        match std::fs::symlink_metadata(target) {
            Ok(data) if data.is_file() => {
                sum.0 += 1;
                sum.1 += data.len();
            }
            Ok(data) if data.is_dir() => {
                if let Some(sizes) = apilage_ops::sizes::measure(target, control) {
                    sum.0 += sizes.folders[0].files;
                    sum.1 += sizes.folders[0].size;
                }
            }
            _ => {}
        }
    }
    sum
}

/// Recovery keys are recognized by their start.
pub fn key_of(text: &str) -> Result<Key, String> {
    if text.is_empty() {
        return Err("Type the password".into());
    }
    let compact: String = text.split_whitespace().collect();
    Ok(if compact.to_uppercase().starts_with("AGE-SECRET-KEY-") {
        Key::recovery(text)
    } else {
        Key::password(text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_passwords_are_refused_and_keys_are_recognized() {
        assert!(problem_of("short", "short").is_err());
        assert!(problem_of("aaaaaaaaaaaaaaaa", "aaaaaaaaaaaaaaaa").is_err());
        assert!(problem_of("rain on the roof", "rain on the root").is_err());
        assert!(problem_of("rain on the roof", "rain on the roof").is_ok());
        assert!(problem_of("වැස්ස වහින රාත්‍රිය", "වැස්ස වහින රාත්‍රිය").is_ok());
        assert!(matches!(
            key_of("age-s ecret-key-pq-1abc"),
            Ok(Key::Recovery(_))
        ));
        assert!(matches!(key_of("my age is secret"), Ok(Key::Password(_))));
        assert!(is_locked(&Path::new("a").with_extension(old_name::LOCKED)));
        assert!(is_locked(Path::new("a.ApilageLock")) && !is_locked(Path::new("apilagelock")));
    }
}
