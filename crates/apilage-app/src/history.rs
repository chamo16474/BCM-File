// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Recycle Bin, undo and redo. Undoing something is itself recorded, which makes redo.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apilage_ops::{Change, Control, Kind, Operation, Phase, Report};
use apilage_shell_host::{Refusal, Request, Response, ShellClient};
use gpui::{Context, Window};

use crate::browser::{Browser, Overlay, POLL_LOADING, lock};
use crate::operations::items_text;
use crate::tasks::Counts;

/// Windows needs about a second for a batch, and more on slow drives.
const SHELL_TIMEOUT: Duration = Duration::from_secs(120);
const REMEMBERED: usize = 100;

/// One user action, as what is needed to take it back.
#[derive(Clone, Debug, Default)]
pub struct Action {
    pub changes: Vec<Change>,
    /// Where items are in the Recycle Bin, and where they were.
    pub recycled: Vec<(PathBuf, PathBuf)>,
    /// Items that came back from the Recycle Bin.
    pub restored: Vec<PathBuf>,
    /// It is what an undo has left, because it did not work the first time.
    pub again: bool,
}

impl Action {
    fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.recycled.is_empty() && self.restored.is_empty()
    }

    pub fn folders(&self) -> Vec<PathBuf> {
        let changed = self.changes.iter().flat_map(Change::paths);
        let recycled = self.recycled.iter().map(|(_, original)| original.as_path());
        let restored = self.restored.iter().map(PathBuf::as_path);
        let mut folders: Vec<PathBuf> = changed
            .chain(recycled)
            .chain(restored)
            .filter_map(|path| path.parent().map(Path::to_owned))
            .collect();
        folders.sort();
        folders.dedup();
        folders
    }
}

#[derive(Default)]
pub struct History {
    undo: Vec<Action>,
    redo: Vec<Action>,
    /// An undo or redo is running, so another one has to wait.
    running: bool,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

/// The answers of the shell host, sorted.
#[derive(Default)]
pub struct Outcome {
    pub recycled: Vec<(PathBuf, PathBuf)>,
    pub restored: Vec<PathBuf>,
    pub refused: Vec<Refusal>,
    pub error: Option<String>,
    pub stopped: bool,
}

/// Both programs are installed in the same folder.
pub fn host_program() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.with_file_name("apilage-shell-host.exe")
}

pub fn shell_client() -> ShellClient {
    // Tests must never reach the real Recycle Bin, which belongs to the user.
    let program = match cfg!(test) {
        true => PathBuf::from("no-recycle-bin-in-tests"),
        false => host_program(),
    };
    ShellClient::new(program, SHELL_TIMEOUT)
}

/// Counts the answers with `control`, and stops when it says so.
pub fn ask_shell(shell: &Mutex<ShellClient>, request: &Request, control: &Control) -> Outcome {
    let mut outcome = Outcome::default();
    let hear = |answer| {
        match answer {
            Response::Recycled { original, bin } => outcome.recycled.push((bin, original)),
            Response::Restored(path) => outcome.restored.push(path),
            Response::Refused(refusal) => outcome.refused.push(refusal),
            _ => {}
        }
        control.advance(1);
    };
    let result = lock(shell).call_until(request, hear, || control.is_cancelled());
    outcome.error = result.err().map(|error| error.to_string());
    outcome.stopped = control.is_cancelled();
    outcome
}

/// "Not deleted: C:\a.txt: in use, and 2 more"
pub fn problem_text(what: &str, refused: &[Refusal], error: Option<&String>) -> Option<String> {
    if let Some(error) = error {
        return Some(format!("{what}: {error}. Check the folder."));
    }
    let first = refused.first()?;
    let more = match refused.len() {
        1 => String::new(),
        count => format!(", and {} more", count - 1),
    };
    Some(format!(
        "{what}: {}: {}{more}",
        first.path.display(),
        first.message
    ))
}

/// What did not work in an undo.
fn undo_problems(report: &Report) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(first) = report.failed.first() {
        let more = match report.failed.len() {
            1 => String::new(),
            count => format!(", and {} more", count - 1),
        };
        let path = first.path.display();
        problems.push(format!("Not undone: {path}: {}{more}.", first.message));
    }
    if report.cancelled {
        problems.push("Stopped before the end.".to_owned());
    }
    problems
}

/// What an undo of `action` has left, if it makes sense to try that again. Something that
/// fails twice in the same way must not block everything before it for ever.
fn left_of(action: &Action, rest: Action, stopped: bool) -> Option<Action> {
    let count = |action: &Action| action.changes.len() + action.recycled.len();
    let stuck = action.again && !stopped && count(&rest) >= count(action);
    (!rest.is_empty() && !stuck).then_some(Action {
        again: true,
        ..rest
    })
}

impl Browser {
    pub fn remember(&mut self, action: Action, cx: &mut Context<Self>) {
        self.move_marks(&action.changes, cx);
        if !action.is_empty() {
            self.history.redo.clear();
            self.history.undo.push(action);
            if self.history.undo.len() > REMEMBERED {
                self.history.undo.remove(0);
            }
        }
    }

    pub fn recycle_selection(&mut self, window: &Window, cx: &mut Context<Self>) {
        let sources = self.targets();
        if sources.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        self.recycle(sources, window, cx);
    }

    pub fn recycle(&mut self, sources: Vec<PathBuf>, window: &Window, cx: &mut Context<Self>) {
        let count = sources.len();
        let shell = self.shell.clone();
        self.run_counted(
            format!("Moving {} to the Recycle Bin", items_text(count)),
            Some(count as u64),
            Counts::Items,
            window,
            cx,
            move |control| ask_shell(&shell, &Request::Recycle(sources), control),
            Self::recycled,
        );
        self.message = Some(format!("Deleting {}...", items_text(count)).into());
    }

    fn recycled(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        let (no_bin, refused): (Vec<_>, Vec<_>) =
            outcome.refused.into_iter().partition(|item| item.no_bin);
        let count = outcome.recycled.len();
        let gone: Vec<PathBuf> = outcome
            .recycled
            .iter()
            .map(|(_, from)| from.clone())
            .collect();
        self.forget_in_page(&gone);
        let done = match (outcome.stopped, count) {
            (true, 0) => Some("Stopped. Nothing was changed.".to_owned()),
            (true, _) => Some(format!(
                "Stopped. {} went to the Recycle Bin.",
                items_text(count)
            )),
            (false, 0) => None,
            (false, _) => Some(format!("Moved {} to the Recycle Bin.", items_text(count))),
        };
        let problem = problem_text("Not deleted", &refused, outcome.error.as_ref());
        self.message = problem.or(done).map(Into::into);
        let action = Action {
            recycled: outcome.recycled,
            ..Default::default()
        };
        self.refresh(&action.folders(), cx);
        self.remember(action, cx);
        if !no_bin.is_empty() && self.overlay == Overlay::None && !outcome.stopped {
            let sources = no_bin.into_iter().map(|item| item.path).collect();
            self.pending = Some(Operation::new(
                Kind::DeletePermanently,
                sources,
                PathBuf::new(),
            ));
            self.no_bin = true;
            self.open_dialog(Overlay::Delete, window, cx);
        }
        cx.notify();
    }

    /// Takes back the last action, or the last undo if `redo` is set.
    pub fn undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        // An operation that has just ended is the last action, even if nobody has looked yet.
        self.look_at_jobs(window, cx);
        let (stack, nothing) = match redo {
            true => (&mut self.history.redo, "There is nothing to redo."),
            false => (&mut self.history.undo, "There is nothing to undo."),
        };
        if self.history.running {
            self.message = Some("The last undo is still running.".into());
            return;
        }
        let Some(action) = stack.pop() else {
            self.message = Some(nothing.into());
            return;
        };
        self.history.running = true;
        self.message = Some(if redo { "Redoing..." } else { "Undoing..." }.into());
        let shell = self.shell.clone();
        cx.spawn_in(window, async move |this, cx| {
            let folders = action.folders();
            let mut back = Action::default();
            let mut rest = Action::default();
            let mut stopped = false;
            let mut problems = Vec::new();
            if !action.recycled.is_empty() {
                let shell = shell.clone();
                let request = Request::Restore(action.recycled.clone());
                let work = async move { ask_shell(&shell, &request, &Control::default()) };
                let outcome = cx.background_executor().spawn(work).await;
                let error = outcome.error.as_ref();
                problems.extend(problem_text("Not restored", &outcome.refused, error));
                rest.recycled.clone_from(&action.recycled);
                rest.recycled
                    .retain(|(_, original)| !outcome.restored.contains(original));
                back.restored = outcome.restored;
            }
            let mut unwanted = action.restored.clone();
            if !action.changes.is_empty() {
                let operation = Operation::undoing(action.changes.clone());
                let Ok(job) = this.update_in(cx, |this, window, cx| {
                    this.add_operation(operation, window, cx)
                }) else {
                    return;
                };
                let report = loop {
                    cx.background_executor().timer(POLL_LOADING).await;
                    match job.phase() {
                        Phase::Done(report) => break Some(report),
                        Phase::Failed(error) => {
                            problems.push(format!("Not undone: {error}."));
                            rest.changes.clone_from(&action.changes);
                            break None;
                        }
                        _ => {}
                    }
                };
                if let Some(report) = report {
                    problems.extend(undo_problems(&report));
                    stopped = report.cancelled;
                    rest.changes.clone_from(&report.remaining);
                    let _ = this.update(cx, |this, cx| this.move_marks(&report.changes, cx));
                    back.changes.clone_from(&report.changes);
                    unwanted.extend(report.unwanted.iter().cloned());
                }
            }
            if !unwanted.is_empty() {
                let request = Request::Recycle(unwanted);
                let work = async move { ask_shell(&shell, &request, &Control::default()) };
                let outcome = cx.background_executor().spawn(work).await;
                let error = outcome.error.as_ref();
                problems.extend(problem_text("Not removed", &outcome.refused, error));
                back.recycled = outcome.recycled;
            }
            let _ = this.update(cx, |this, cx| {
                this.history.running = false;
                if let Some(rest) = left_of(&action, rest, stopped) {
                    let (name, stack) = match redo {
                        true => ("Redo", &mut this.history.redo),
                        false => ("Undo", &mut this.history.undo),
                    };
                    stack.push(rest);
                    problems.push(format!("{name} again to try the rest."));
                }
                let done = if redo { "Done again." } else { "Undone." };
                this.message = Some(match problems.is_empty() {
                    true => done.into(),
                    false => problems.join(" ").into(),
                });
                if !back.is_empty() {
                    match redo {
                        true => this.history.undo.push(back),
                        false => this.history.redo.push(back),
                    }
                }
                this.refresh(&folders, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

pub type Shell = Arc<Mutex<ShellClient>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_are_named() {
        let refused = |path: &str| Refusal {
            path: path.into(),
            no_bin: false,
            message: "in use".to_owned(),
        };
        assert_eq!(problem_text("X", &[], None), None);
        let two = [refused(r"C:\a"), refused(r"C:\b")];
        let text = problem_text("Not deleted", &two, None).unwrap();
        assert_eq!(text, r"Not deleted: C:\a: in use, and 1 more");
        let text = problem_text("Not deleted", &[], Some(&"it crashed".to_owned())).unwrap();
        assert!(text.contains("it crashed"));
    }

    #[test]
    fn the_rest_of_an_undo_is_offered_again_but_not_for_ever() {
        let moved = |name: &str| Change::Moved {
            from: format!(r"C:\a\{name}").into(),
            to: format!(r"C:\b\{name}").into(),
        };
        let of = |changes: Vec<Change>| Action {
            changes,
            ..Default::default()
        };
        let whole = of(vec![moved("x"), moved("y")]);
        assert!(left_of(&whole, Action::default(), false).is_none());
        let rest = left_of(&whole, of(vec![moved("y")]), false).unwrap();
        assert!(rest.again);
        // The second time nothing got better.
        assert!(left_of(&rest, of(vec![moved("y")]), false).is_none());
        // The user has stopped it, so it has not failed.
        assert!(left_of(&rest, of(vec![moved("y")]), true).is_some());
    }

    #[test]
    fn the_changed_folders_are_known() {
        let action = Action {
            changes: vec![Change::Moved {
                from: r"C:\a\x".into(),
                to: r"C:\b\x".into(),
            }],
            recycled: vec![(r"C:\bin\1".into(), r"C:\a\y".into())],
            ..Default::default()
        };
        assert_eq!(action.folders(), [Path::new(r"C:\a"), Path::new(r"C:\b")]);
    }
}
