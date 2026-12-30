// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Git in the lists and in the status bar. Git runs only in repositories that the user trusts,
//! because the settings of a repository can start any program.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use apilage_fs::places::DriveKind;
use apilage_ops::git::{self, Status};
use gpui::{AnyElement, App, Context, Hsla, Role, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::form::Ask;
use crate::operations::items_text;
use crate::pages::{Page, cell, check, row, tool};
use crate::tab::name_of;
use crate::ui::button;

/// What is known about the repository of a folder.
#[derive(PartialEq)]
pub struct Repository {
    root: PathBuf,
    branch: String,
    /// `None` until the user trusts it.
    status: Option<Status>,
    /// Letters for the items of the folder, by name in lower case.
    letters: HashMap<String, char>,
}

/// The page with all changed files.
pub struct Changes {
    root: PathBuf,
    status: Status,
}

/// A folder shows the letter of what is in it, or a dot if there are different ones.
fn letters(root: &Path, folder: &Path, status: &Status) -> HashMap<String, char> {
    let mut letters: HashMap<String, char> = HashMap::new();
    let Ok(below) = folder.strip_prefix(root) else {
        return letters;
    };
    for file in &status.files {
        let Ok(rest) = file.path.strip_prefix(below) else {
            continue;
        };
        let Some(name) = rest.components().next() else {
            continue;
        };
        let name = name.as_os_str().to_string_lossy().to_lowercase();
        let letter = file.letter();
        letters
            .entry(name)
            .and_modify(|known| {
                if *known != letter {
                    *known = '\u{2022}';
                }
            })
            .or_insert(letter);
    }
    letters
}

pub fn letter_color(letter: char, cx: &App) -> Hsla {
    match letter {
        '?' | 'A' => cx.theme().green,
        'D' | '!' => cx.theme().red,
        _ => gpui::rgb(0x00d9_8e04).into(),
    }
}

impl Browser {
    /// Looks whether a folder belongs to a repository, and asks Git if the user trusts it.
    pub fn look_at_git(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        // A silent server would block a shared thread.
        let known = self
            .drives
            .iter()
            .find(|drive| folder.starts_with(&drive.root));
        if known.is_none_or(|drive| drive.kind == DriveKind::Network) {
            return;
        }
        let trusted = self.settings.git_folders.clone();
        let place = folder.clone();
        cx.spawn(async move |this, cx| {
            // Several changes often come together, and Git itself writes files.
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let work = cx.background_executor().spawn(async move {
                let root = git::root_of(&place)?;
                let branch = git::branch(&root)?;
                let status = trusted
                    .contains(&root)
                    .then(|| git::status(&root).ok())
                    .flatten();
                let letters = status.as_ref().map(|status| letters(&root, &place, status));
                Some(Repository {
                    root,
                    branch,
                    status,
                    letters: letters.unwrap_or_default(),
                })
            });
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.git.get(&folder) == found.as_ref() {
                    return;
                }
                match found {
                    Some(found) => this.git.insert(folder, found),
                    None => this.git.remove(&folder),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_letter(&self, folder: &Path, name: &str) -> Option<char> {
        let letters = &self.git.get(folder)?.letters;
        if letters.is_empty() {
            return None;
        }
        letters.get(&name.to_lowercase()).copied()
    }

    /// The branch, at the end of the status bar.
    pub fn render_branch(&self, folder: &Path, cx: &mut Context<Self>) -> Option<AnyElement> {
        let found = self.git.get(folder)?;
        let mut text = format!("\u{2387} {}", found.branch);
        if let Some(status) = &found.status {
            for (count, sign) in [(status.ahead, "\u{2191}"), (status.behind, "\u{2193}")] {
                if count > 0 {
                    text += &format!(" {sign}{count}");
                }
            }
            if !status.files.is_empty() {
                text += &format!("  {} changed", status.files.len());
            }
        }
        Some(
            button("branch", "Git: changes and commits", cx)
                .px_2()
                .on_click(cx.listener(|this, _, window, cx| this.show_changes(window, cx)))
                .child(text)
                .into_any_element(),
        )
    }

    pub fn show_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.git.get(&self.tab().path) else {
            self.message = Some("This folder does not belong to a Git repository.".into());
            return;
        };
        if !git::is_installed() {
            self.message = Some("Git is not installed on this computer.".into());
            return;
        }
        let root = found.root.clone();
        if self.settings.git_folders.contains(&root) {
            self.read_changes(root, window, cx);
            return;
        }
        self.confirm(
            "Use Git in this repository?".into(),
            vec![
                root.display().to_string(),
                "The settings inside a repository can start programs. Say yes only if you know \
                 where this folder comes from."
                    .into(),
            ],
            "I trust it",
            window,
            cx,
            move |this, window, cx| {
                this.settings.git_folders.push(root.clone());
                this.save(cx);
                this.read_changes(root, window, cx);
            },
        );
    }

    fn read_changes(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.git_work(root, window, cx, |_| Ok(()));
    }

    /// Does something in the repository and shows its state afterwards.
    fn git_work(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Path) -> std::io::Result<()> + Send + 'static,
    ) {
        let place = root.clone();
        self.run_task(
            format!("Git in {}", name_of(&root)),
            None,
            window,
            cx,
            move |_| {
                let done = work(&place);
                (done, git::status(&place))
            },
            move |this, (done, status), window, cx| {
                if let Err(error) = done {
                    this.message = Some(format!("Git: {error}").into());
                }
                match status {
                    Ok(status) => {
                        let page = Page::Changes(Changes { root, status });
                        if matches!(this.results, Some(Page::Changes(_))) {
                            // The place in the list stays.
                            this.results = Some(page);
                        } else {
                            this.open_page(page, window, cx);
                        }
                    }
                    Err(error) => this.message = Some(format!("Git: {error}").into()),
                }
                this.look_at_git(this.tab().path.clone(), cx);
                cx.notify();
            },
        );
    }

    fn stage(
        &mut self,
        files: Vec<PathBuf>,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Page::Changes(page)) = &self.results else {
            return;
        };
        self.git_work(page.root.clone(), window, cx, move |root| match on {
            true => git::stage(root, &files),
            false => git::unstage(root, &files),
        });
    }

    fn ask_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Changes(page)) = &self.results else {
            return;
        };
        let root = page.root.clone();
        let count = page
            .status
            .files
            .iter()
            .filter(|file| file.staged.is_some())
            .count();
        self.ask(
            format!("Commit {} on {}", items_text(count), page.status.branch),
            Vec::new(),
            vec![Ask::Text {
                label: "What was changed",
                start: String::new(),
            }],
            "Commit",
            window,
            cx,
            move |this, answers, window, cx| {
                let text = answers.text(0).trim().to_owned();
                if text.is_empty() {
                    return Err("Write what was changed".into());
                }
                this.git_work(root.clone(), window, cx, move |root| {
                    git::commit(root, &text)
                });
                Ok(())
            },
        );
    }

    pub fn render_changes(&self, page: &Changes, cx: &mut Context<Self>) -> AnyElement {
        let files = &page.status.files;
        let staged = files.iter().filter(|file| file.staged.is_some()).count();
        let all: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
        let none = all.clone();
        let mut text = format!("Branch {}", page.status.branch);
        if page.status.ahead > 0 {
            text += &format!(", {} commits are not on the server", page.status.ahead);
        }
        if page.status.behind > 0 {
            text += &format!(", {} are new on the server", page.status.behind);
        }
        if files.is_empty() {
            text += ". Nothing has changed.";
        }
        let bar = self
            .bar()
            .when(staged > 0, |bar| {
                bar.child(
                    tool("commit", format!("Commit {}...", items_text(staged)), cx)
                        .bg(cx.theme().primary)
                        .text_color(cx.theme().primary_foreground)
                        .on_click(cx.listener(|this, _, window, cx| this.ask_commit(window, cx))),
                )
            })
            .when(files.iter().any(|file| file.changed.is_some()), |bar| {
                bar.child(tool("stage-all", "Choose all", cx).on_click(cx.listener(
                    move |this, _, window, cx| this.stage(all.clone(), true, window, cx),
                )))
            })
            .when(staged > 0, |bar| {
                bar.child(tool("unstage-all", "Choose none", cx).on_click(cx.listener(
                    move |this, _, window, cx| this.stage(none.clone(), false, window, cx),
                )))
            })
            .child(div().text_color(cx.theme().muted_foreground).child(text));
        let list = self.page_list(files.len(), cx, |this, at, cx| {
            let Some(Page::Changes(page)) = &this.results else {
                return None;
            };
            let file = page.status.files.get(at)?;
            let on = file.staged.is_some();
            let letter = file.letter();
            let meaning = match letter {
                '?' => "New",
                'A' => "Added",
                'M' | 'T' => "Changed",
                'D' => "Deleted",
                'R' => "Renamed",
                'C' => "Copied",
                '!' => "Conflict",
                _ => "",
            };
            let both = on && file.changed.is_some();
            let path = file.path.clone();
            Some(
                row(("change", at), cx)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.stage(vec![path.clone()], !on || both, window, cx);
                    }))
                    .child(check(on, cx).when(both, |mark| mark.opacity(0.6)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(file.path.display().to_string()),
                    )
                    .when(both, |line| {
                        line.child(cell("Changed again since".into(), px(170.), cx))
                    })
                    .child(cell(meaning.into(), px(90.), cx).text_color(letter_color(letter, cx)))
                    .role(Role::CheckBox)
                    .aria_toggled(on.into())
                    .into_any_element(),
            )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use apilage_ops::git::File;

    use super::*;

    #[test]
    fn folders_show_what_changed_in_them() {
        let file = |path: &str, letter| File {
            path: path.into(),
            staged: None,
            changed: Some(letter),
            conflict: false,
        };
        let status = Status {
            files: vec![
                file(r"src\a.rs", 'M'),
                file(r"src\deep\b.rs", 'M'),
                file(r"docs\a.md", 'M'),
                file(r"docs\New.md", '?'),
            ],
            ..Default::default()
        };
        let root = Path::new(r"C:\code");
        let top = letters(root, root, &status);
        assert_eq!((top["src"], top["docs"]), ('M', '\u{2022}'));
        let docs = letters(root, &root.join("docs"), &status);
        assert_eq!((docs.len(), docs["new.md"]), (2, '?'));
    }
}
