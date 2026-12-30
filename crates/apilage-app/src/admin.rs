// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Offers to finish with administrator rights what Windows refused. Only the helper gets
//! these rights, only for this one operation, and only after Windows has asked, too.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use apilage_ops::admin::{Order, Result as Outcome, command_line};
use apilage_ops::{Kind, Operation, Report};
use gpui::{Context, Window};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{HSTRING, PCWSTR, w};

use crate::browser::Browser;
use crate::operations::items_text;
use crate::tab::name_of;

const HELPER: &str = "apilage-admin.exe";
/// Windows accepts 32767 characters. The path of the helper needs some of them.
const LONGEST: usize = 31_000;

/// The refused items, grouped by the folder they belong to.
fn orders(operation: &Operation, report: &Report) -> Vec<Order> {
    let mut orders: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    for problem in report.failed.iter().filter(|problem| problem.denied) {
        // An item inside of a source belongs to the same place in the destination.
        let source = operation
            .sources
            .iter()
            .find(|source| problem.path.starts_with(source));
        let Some(top) = source.and_then(|source| source.parent()) else {
            continue;
        };
        let folder = problem.path.parent().unwrap_or(top);
        let inside = folder.strip_prefix(top).unwrap_or(Path::new(""));
        let to = match operation.kind {
            Kind::Copy | Kind::Move => operation.destination.join(inside),
            Kind::DeletePermanently => PathBuf::new(),
            Kind::Undo => continue,
        };
        // Joining nothing would add a backslash at the end.
        let to = if inside.as_os_str().is_empty() && operation.kind != Kind::DeletePermanently {
            operation.destination.clone()
        } else {
            to
        };
        match orders.iter_mut().find(|(folder, _)| *folder == to) {
            Some((_, sources)) => sources.push(problem.path.clone()),
            None => orders.push((to, vec![problem.path.clone()])),
        }
    }
    let orders = orders
        .into_iter()
        .map(|(destination, sources)| Order::Files {
            kind: operation.kind,
            sources,
            destination,
        });
    orders.collect()
}

fn helper() -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let helper = program.with_file_name(HELPER);
    match helper.is_file() {
        true => Ok(helper),
        false => Err(format!("{HELPER} is missing beside the program")),
    }
}

/// Starts the helper and waits for its end. `None` if the user said no to Windows.
pub fn run(helper: &Path, order: &Order) -> Result<Option<Outcome>, String> {
    let line: OsString = command_line(&order.arguments());
    let (file, line) = (HSTRING::from(helper), HSTRING::from(line.as_os_str()));
    if line.len() > LONGEST {
        return Err("these are too many items at once".to_owned());
    }
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        // Windows asks for permission.
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(line.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: all texts are null-terminated and live through the calls. The process handle is
    // ours, and is closed once.
    unsafe {
        if let Err(error) = ShellExecuteExW(&mut info) {
            return match error.code() == ERROR_CANCELLED.to_hresult() {
                true => Ok(None),
                false => Err(error.message()),
            };
        }
        let process = info.hProcess;
        if process.is_invalid() {
            return Err("the helper did not start".to_owned());
        }
        let ended = WaitForSingleObject(process, INFINITE) == WAIT_OBJECT_0;
        let mut code = u32::MAX;
        let read = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        match ended && read.is_ok() {
            true => Ok(Some(Outcome::from_code(code))),
            false => Err("the helper did not answer".to_owned()),
        }
    }
}

/// All orders, one after the other. A problem in one place does not stop the others, but it is
/// what is reported in the end.
fn run_each(
    orders: &[Order],
    mut run: impl FnMut(&Order) -> Result<Option<Outcome>, String>,
) -> Result<Option<Outcome>, String> {
    let weight = |outcome| match outcome {
        Outcome::Done => 0,
        Outcome::Skipped => 1,
        Outcome::NotUnderstood => 2,
        Outcome::Failed => 3,
    };
    let mut all = Outcome::Done;
    for order in orders {
        match run(order)? {
            Some(outcome) if weight(outcome) > weight(all) => all = outcome,
            Some(_) => {}
            // Saying no once counts for the rest.
            None => return Ok(None),
        }
    }
    Ok(Some(all))
}

/// The same with the helper, on a thread that Windows may use for its question.
fn run_all(orders: &[Order]) -> Result<Option<Outcome>, String> {
    let helper = helper()?;
    // SAFETY: the first COM call on this new thread. Undone only if it worked.
    let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let all = run_each(orders, |order| run(&helper, order));
    if ready.is_ok() {
        // SAFETY: see above.
        unsafe { CoUninitialize() };
    }
    all
}

impl Browser {
    /// Asks whether the refused items of a finished operation are done with more rights.
    pub fn offer_admin(
        &mut self,
        job: u64,
        operation: &Operation,
        report: &Report,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let orders = orders(operation, report);
        let count = report.failed.iter().filter(|p| p.denied).count();
        if orders.is_empty() || self.overlay != crate::browser::Overlay::None {
            return;
        }
        let what = match operation.kind {
            Kind::Copy => "copied",
            Kind::Move => "moved",
            Kind::DeletePermanently | Kind::Undo => "permanently deleted",
        };
        let lines = vec![
            format!(
                "Windows refused {}. They were not {what}.",
                items_text(count)
            ),
            "Windows will ask you, too. Nothing that exists is replaced.".to_owned(),
        ];
        let mut folders: Vec<PathBuf> = operation
            .sources
            .iter()
            .filter_map(|source| source.parent().map(Path::to_owned))
            .collect();
        folders.push(operation.destination.clone());
        self.ask_admin(orders, folders, lines, Some(job), window, cx);
    }

    /// The same for a new folder or a new name.
    pub fn offer_admin_for(&mut self, order: Order, window: &mut Window, cx: &mut Context<Self>) {
        let (path, name) = match &order {
            Order::NewFolder(folder, name) | Order::Rename(folder, name) => (folder, name),
            Order::Files { .. } => return,
        };
        let (line, folder) = match order {
            Order::Rename(..) => (
                format!("Windows refused to rename {}.", name_of(path)),
                path.parent().unwrap_or(path).to_owned(),
            ),
            _ => (
                format!(
                    "Windows refused to make the folder {}.",
                    name.to_string_lossy()
                ),
                path.clone(),
            ),
        };
        self.ask_admin(vec![order], vec![folder], vec![line], None, window, cx);
    }

    fn ask_admin(
        &mut self,
        orders: Vec<Order>,
        folders: Vec<PathBuf>,
        lines: Vec<String>,
        job: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = "Continue as administrator?".to_owned();
        self.confirm(title, lines, "Continue", window, cx, move |this, _, cx| {
            if let Some(job) = job {
                this.queue.forget(job);
            }
            this.message = Some("Waiting for the administrator...".into());
            cx.spawn(async move |this, cx| {
                let (send, receive) = std::sync::mpsc::channel();
                std::thread::spawn(move || send.send(run_all(&orders)));
                let result = loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    match receive.try_recv() {
                        Ok(result) => break result,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                        Err(_) => break Err("the helper failed".to_owned()),
                    }
                };
                let _ = this.update(cx, |this, cx| {
                    this.message = Some(
                        match result {
                            Ok(Some(Outcome::Done)) => {
                                "Done as administrator. This cannot be undone here.".to_owned()
                            }
                            Ok(Some(Outcome::Skipped)) => {
                                "Something with the same name exists, and stays.".to_owned()
                            }
                            Ok(Some(_)) => {
                                "Not everything worked, also as administrator.".to_owned()
                            }
                            Ok(None) => "Nothing more was changed.".to_owned(),
                            Err(error) => format!("Not done: {error}"),
                        }
                        .into(),
                    );
                    this.refresh(&folders, cx);
                    cx.notify();
                });
            })
            .detach();
        });
    }
}

#[cfg(test)]
mod tests {
    use apilage_ops::Problem;

    use super::*;

    #[test]
    fn only_refused_items_are_tried_again() {
        let sources = vec![r"C:\a".into(), r"C:\b.txt".into()];
        let operation = Operation::new(Kind::Copy, sources, r"D:\to".into());
        let problem = |path: &str, denied| Problem {
            path: path.into(),
            message: String::new(),
            denied,
        };
        let report = Report {
            failed: vec![
                problem(r"C:\a\in\x.txt", true),
                problem(r"C:\a\y.txt", false),
                problem(r"C:\b.txt", true),
            ],
            ..Default::default()
        };
        let files = |source: &str, to: &str| Order::Files {
            kind: Kind::Copy,
            sources: vec![source.into()],
            destination: to.into(),
        };
        let expected = [
            files(r"C:\a\in\x.txt", r"D:\to\a\in"),
            files(r"C:\b.txt", r"D:\to"),
        ];
        assert_eq!(orders(&operation, &report), expected);
    }

    #[test]
    fn a_problem_in_one_place_does_not_stop_the_others() {
        let orders = ["a", "b", "c"].map(|name| Order::NewFolder(r"C:\x".into(), name.into()));
        let all = |answers: [Result<Option<Outcome>, String>; 3]| {
            let mut answers = answers.into_iter();
            let result = run_each(&orders, |_| answers.next().unwrap());
            (result, 3 - answers.len())
        };
        let ok = |outcome| Ok(Some(outcome));
        let (done, skipped, failed) = (Outcome::Done, Outcome::Skipped, Outcome::Failed);
        assert_eq!(all([ok(skipped), ok(done), ok(done)]), (ok(skipped), 3));
        assert_eq!(all([ok(failed), ok(skipped), ok(done)]), (ok(failed), 3));
        assert_eq!(all([ok(done), ok(done), ok(done)]), (ok(done), 3));
        assert_eq!(all([ok(done), Ok(None), ok(done)]), (Ok(None), 2));
        assert_eq!(all([Err("x".into()), ok(done), ok(done)]).1, 1);
    }

    #[test]
    #[ignore = "asks for administrator rights, so it runs only in CI, where Windows agrees"]
    fn the_helper_runs_as_administrator() {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        // Beside this test program is the folder "deps", or a folder of its own.
        let test = std::env::current_exe().unwrap();
        let mut places = test.ancestors().map(|folder| folder.join(HELPER));
        let helper = places
            .find(|path| path.is_file())
            .expect("the helper is built");
        let folder = tempfile::tempdir().unwrap();
        let order = Order::NewFolder(folder.path().to_owned(), "a b".into());
        assert_eq!(run(&helper, &order), Ok(Some(Outcome::Done)));
        assert!(folder.path().join("a b").is_dir());
        assert_eq!(run(&helper, &order), Ok(Some(Outcome::Skipped)));
    }
}
