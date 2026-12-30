// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Opens folders and Win+E with this program instead of Explorer, only for this user and only
//! after a question. Going back removes exactly what was added here.
//!
//! Only the classes for real folders and drives are changed. "Folder" would also cover places
//! such as the Control Panel, which only Explorer can show.

use std::path::Path;

use apilage_core::old_name;
use gpui::{Context, Window};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows_registry::{CURRENT_USER, Key};

use crate::browser::Browser;

const CLASSES: [&str; 2] = ["Directory", "Drive"];
const VERB: &str = "apilagefile";
/// All that are ours. The second one is from the version with the old name.
const VERBS: [&str; 2] = [VERB, old_name::VERB];
/// What Windows runs for Win+E.
const NEW_WINDOW: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow";
const PROGRAM: &str = r#"\apilagefile.exe""#;

/// The default value of a key, or an empty text.
fn text(classes: &Key, path: &str) -> String {
    let key = classes.open(path);
    key.and_then(|key| key.get_string("")).unwrap_or_default()
}

/// Whether a command starts this program, from any folder, also under its old name.
fn is_own(command: &str) -> bool {
    let command = command.to_lowercase();
    command.contains(PROGRAM) || command.contains(&format!("\\{}\"", old_name::PROGRAM))
}

fn is_set(classes: &Key, program: &Path) -> bool {
    let command = text(classes, &format!(r"{NEW_WINDOW}\command"));
    command == format!("\"{}\"", program.display())
}

/// The setting of another program, which is never replaced.
fn conflict(classes: &Key) -> Option<String> {
    let win_e = text(classes, &format!(r"{NEW_WINDOW}\command"));
    let folders = CLASSES.map(|class| text(classes, &format!(r"{class}\shell")));
    let other =
        |verb: &String| !verb.is_empty() && !VERBS.contains(&verb.as_str()) && verb != "none";
    match folders.into_iter().find(other) {
        _ if !win_e.is_empty() && !is_own(&win_e) => Some(win_e),
        found => found,
    }
}

fn set(classes: &Key, program: &Path) -> Result<(), String> {
    if let Some(other) = conflict(classes) {
        return Err(format!("another program is set for this already: {other}"));
    }
    // Text that cannot be exact would start something else.
    let program = program
        .to_str()
        .ok_or("the path of this program is unusual")?;
    // What the version with the old name has written would stay otherwise.
    unset(classes)?;
    let write = || {
        for class in CLASSES {
            let verb = classes.create(format!(r"{class}\shell\{VERB}"))?;
            verb.set_string("", "Open in APILAGEFile")?;
            verb.set_string("Icon", format!("\"{program}\""))?;
            let command = verb.create("command")?;
            command.set_string("", format!("\"{program}\" \"%1\""))?;
            classes
                .create(format!(r"{class}\shell"))?
                .set_string("", VERB)?;
        }
        let command = classes.create(format!(r"{NEW_WINDOW}\command"))?;
        command.set_string("DelegateExecute", "")?;
        command.set_string("", format!("\"{program}\""))
    };
    write().map_err(|error: windows::core::Error| {
        // Not half of it.
        let _ = unset(classes);
        error.message()
    })
}

fn unset(classes: &Key) -> Result<(), String> {
    let exists = |path: &str| classes.open(path).is_ok();
    let mut result = Ok(());
    for class in CLASSES {
        let shell = format!(r"{class}\shell");
        if VERBS.contains(&text(classes, &shell).as_str()) {
            let removed = classes.create(&shell).and_then(|key| key.remove_value(""));
            result = result.and(removed);
        }
        for verb in VERBS {
            let verb = format!(r"{shell}\{verb}");
            if exists(&verb) {
                result = result.and(classes.remove_tree(&verb));
            }
        }
    }
    if is_own(&text(classes, &format!(r"{NEW_WINDOW}\command"))) {
        result = result.and(classes.remove_tree(NEW_WINDOW));
    }
    result.map_err(|error| error.message())
}

fn user_classes() -> Result<Key, String> {
    let key = CURRENT_USER.create(r"Software\Classes");
    key.map_err(|error| error.message())
}

/// For the program that removes this one. Changes nothing if nothing was changed before.
pub fn back_to_explorer() -> Result<(), String> {
    unset(&user_classes()?)
}

/// For the setup program, if folders have opened with the version that it replaces.
pub fn instead_of_explorer() -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    set(&user_classes()?, &program)?;
    tell_windows();
    Ok(())
}

/// Explorer reads its settings again.
fn tell_windows() {
    // SAFETY: this event has no items.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

impl Browser {
    /// Finds out in the background whether folders open with this program.
    pub fn look_at_default(&self, cx: &mut Context<Self>) {
        // The tests must not depend on the computer.
        if cfg!(test) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let look = async {
                let program = std::env::current_exe().ok()?;
                let classes = CURRENT_USER.open(r"Software\Classes").ok()?;
                Some(is_set(&classes, &program))
            };
            let found = cx.background_executor().spawn(look).await;
            let _ = this.update(cx, |this, cx| {
                this.is_default = found.unwrap_or(false);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks first, in both directions.
    pub fn ask_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let work = async {
                let program = std::env::current_exe().map_err(|error| error.to_string())?;
                Ok::<_, String>((is_set(&user_classes()?, &program), program))
            };
            let state = cx.background_executor().spawn(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (on, program) = match state {
                    Ok(state) => state,
                    Err(error) => {
                        this.message = Some(error.into());
                        cx.notify();
                        return;
                    }
                };
                let (title, lines, yes) = if on {
                    (
                        "Open folders with File Explorer again?",
                        vec!["The registry entries of APILAGEFile are removed.".to_owned()],
                        "Go back",
                    )
                } else {
                    (
                        "Open folders with APILAGEFile?",
                        vec![
                            "Win+E and a double click on a folder or drive will start APILAGEFile."
                                .to_owned(),
                            "This adds entries to your part of the Windows registry. The same \
                             command takes them out again. Do that before you delete the program."
                                .to_owned(),
                            program.display().to_string(),
                        ],
                        "Use APILAGEFile",
                    )
                };
                this.confirm(title.into(), lines, yes, window, cx, move |this, _, cx| {
                    this.change_default(!on, program, cx);
                });
            });
        })
        .detach();
    }

    fn change_default(&self, on: bool, program: std::path::PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let work = async move {
                let classes = user_classes()?;
                match on {
                    true => set(&classes, &program)?,
                    false => unset(&classes)?,
                }
                tell_windows();
                Ok::<_, String>(())
            };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    this.is_default = on;
                }
                this.message = Some(match (result, on) {
                    (Ok(()), true) => "Folders and Win+E open with APILAGEFile.".into(),
                    (Ok(()), false) => "Folders and Win+E open with File Explorer.".into(),
                    (Err(error), _) => format!("Not changed: {error}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_program_is_recognized() {
        assert!(is_own(r#""D:\Tools\APILAGEFile.exe""#));
        assert!(!is_own(r#""C:\Files\Files.App.Launcher.exe""#));
        assert!(!is_own(r#""C:\my-apilagefile.exe""#));
        let old = old_name::PROGRAM;
        assert!(is_own(&format!(r#""D:\{old}" "%1""#)));
        assert!(!is_own(&format!(r#""D:\my-{old}""#)));
    }

    #[test]
    #[ignore = "writes to the registry, so it runs only in CI"]
    fn entries_are_added_and_removed_completely() {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        const PLACE: &str = r"Software\APILAGEFile test";
        let classes = CURRENT_USER.create(PLACE).unwrap();
        let program = Path::new(r"C:\Program Files\APILAGEFile\apilagefile.exe");
        let shell = classes.create(r"Directory\shell").unwrap();
        shell.set_string("", "other").unwrap();
        assert!(set(&classes, program).unwrap_err().contains("other"));
        assert!(!is_set(&classes, program) && classes.open("Drive").is_err());
        shell.remove_value("").unwrap();

        shell.create("find").unwrap();
        // Left by the version with the old name.
        let old = shell.create(old_name::VERB).unwrap();
        old.create("command").unwrap();
        shell.set_string("", old_name::VERB).unwrap();
        let command = classes.create(format!(r"{NEW_WINDOW}\command")).unwrap();
        let started = format!(r#""C:\Old\{}""#, old_name::PROGRAM);
        command.set_string("", started).unwrap();
        set(&classes, program).unwrap();
        assert!(is_set(&classes, program));
        assert_eq!(text(&classes, r"Drive\shell"), VERB);
        assert_eq!(text(&classes, r"Directory\shell"), VERB);
        assert!(shell.open(old_name::VERB).is_err());
        assert_eq!(
            text(&classes, r"Directory\shell\apilagefile\command"),
            r#""C:\Program Files\APILAGEFile\apilagefile.exe" "%1""#
        );
        // Again after the program was moved.
        let moved = Path::new(r"D:\apilagefile.exe");
        set(&classes, moved).unwrap();
        assert!(is_set(&classes, moved));
        unset(&classes).unwrap();
        assert!(!is_set(&classes, moved));
        assert!(classes.open(NEW_WINDOW).is_err());
        assert!(classes.open(r"Drive\shell\apilagefile").is_err());
        assert_eq!(text(&classes, r"Directory\shell"), "");
        assert!(classes.open(r"Directory\shell\find").is_ok());
        CURRENT_USER.remove_tree(PLACE).unwrap();
    }
}
