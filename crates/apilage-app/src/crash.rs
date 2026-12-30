// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Writes a report when the program has a fault. It stays on this computer. Only the user can
//! send it, after reading it.

use std::backtrace::Backtrace;
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{Context, Window};

use crate::browser::Browser;
use crate::form::Tone;
use crate::pages::{Lines, Page};
use crate::{format, launch};

const ENDING: &str = "crash.txt";
/// Reports that the user has seen.
const SEEN: &str = "seen.txt";
const KEPT: usize = 5;
/// A fault that comes again and again must not fill the disk.
const MOST: u32 = 3;
const ISSUES: &str = "https://github.com/chamo16474/BCM-File/issues/new";

thread_local! {
    static EXPECTED: Cell<bool> = const { Cell::new(false) };
}

/// Runs work in which a fault is expected and handled, such as reading damaged files.
pub fn expected<T>(work: impl FnOnce() -> T) -> T {
    EXPECTED.set(true);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    EXPECTED.set(false);
    result.unwrap_or_else(|fault| std::panic::resume_unwind(fault))
}

/// Takes out everything that looks like a path, because names can be private.
fn without_paths(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(at) = start_of_path(rest) {
        result.push_str(&rest[..at]);
        result.push_str("<path>");
        let end = rest[at..].find(['"', '\'', '`', '\n', '\r']);
        rest = end.map_or("", |end| &rest[at + end..]);
    }
    result + rest
}

/// Like `C:\` or `\\server`, also with the doubled backslashes of debug texts.
fn start_of_path(text: &str) -> Option<usize> {
    let drive = text.char_indices().find(|(at, c)| {
        let after = text.get(at + 1..).unwrap_or_default();
        c.is_ascii_alphabetic() && (after.starts_with(":\\") || after.starts_with(":/"))
    });
    let server = text.find(r"\\");
    match (drive.map(|(at, _)| at), server) {
        (Some(drive), Some(server)) => Some(drive.min(server)),
        (drive, server) => drive.or(server),
    }
}

fn report(message: &str, place: &str, thread: &str, stack: &str) -> String {
    // Only the names of functions: the lines between them can have paths of the computer on
    // which the program was built.
    let functions = stack.lines().map(str::trim).filter(|line| {
        let number = line.split(':').next().unwrap_or_default();
        !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
    });
    let functions: Vec<&str> = functions.take(80).collect();
    format!(
        "APILAGEFile {}\nWindows build {}\n{}\nThread: {thread}\nPlace: {place}\n\n{}\n\n{}\n",
        env!("CARGO_PKG_VERSION"),
        crate::appearance::Conditions::read().build,
        format::date(apilage_fs::entry::now_and_midnight().0),
        without_paths(message),
        functions.join("\n"),
    )
}

/// From now on, faults are written into this folder.
pub fn watch(folder: PathBuf) {
    static WRITTEN: AtomicU32 = AtomicU32::new(0);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |fault| {
        before(fault);
        if EXPECTED.get() || WRITTEN.fetch_add(1, Ordering::Relaxed) >= MOST {
            return;
        }
        let payload = fault.payload();
        let text = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned());
        let message = text.or_else(|| payload.downcast_ref::<String>().cloned());
        let place = fault.location().map(|place| {
            // The part inside the source code.
            let file = place.file().replace('\\', "/");
            let short = file.rsplit("/src/").next().unwrap_or_default().to_owned();
            format!("{short}:{}", place.line())
        });
        let thread = std::thread::current();
        let text = report(
            message.as_deref().unwrap_or("no message"),
            place.as_deref().unwrap_or("unknown"),
            thread.name().unwrap_or("without a name"),
            &Backtrace::force_capture().to_string(),
        );
        let number = WRITTEN.load(Ordering::Relaxed);
        let name = format!("{}-{number}.{ENDING}", std::process::id());
        let _ = fs::create_dir_all(&folder);
        let _ = fs::write(folder.join(name), text);
    }));
}

/// All reports, the newest first.
fn reports(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<_> = files
        .filter(|file| {
            let name = file.file_name().to_string_lossy().into_owned();
            name.ends_with(ENDING) || name.ends_with(SEEN)
        })
        .filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file.path())))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files.into_iter().map(|(_, path)| path).collect()
}

/// The newest report that nobody has seen, which counts as seen from now on. Removes old ones.
fn take_new(folder: &Path) -> Option<String> {
    let all = reports(folder);
    for old in all.iter().skip(KEPT) {
        let _ = fs::remove_file(old);
    }
    let mut new = all
        .iter()
        .take(KEPT)
        .filter(|path| path.to_string_lossy().ends_with(ENDING));
    let newest = new.next()?;
    let text = fs::read_to_string(newest).ok();
    for path in std::iter::once(newest).chain(new) {
        let _ = fs::rename(path, path.with_extension(SEEN));
    }
    text
}

impl Browser {
    fn crash_folder(&self) -> PathBuf {
        self.data_folder.join("Crashes")
    }

    /// Runs once after the start.
    pub fn look_for_crashes(&self, window: &Window, cx: &mut Context<Self>) {
        let folder = self.crash_folder();
        cx.spawn_in(window, async move |this, cx| {
            let work = async move { take_new(&folder) };
            let Some(text) = cx.background_executor().spawn(work).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.overlay != crate::browser::Overlay::None {
                    return;
                }
                let lines = vec![
                    "A report about it is on this computer. Nothing was sent.".to_owned(),
                    "You can read it, and then decide whether to report it.".to_owned(),
                ];
                let title = "APILAGEFile had a fault last time".to_owned();
                this.confirm(
                    title,
                    lines,
                    "Read it",
                    window,
                    cx,
                    move |this, window, cx| {
                        this.show_crash(&text, window, cx);
                    },
                );
            });
        })
        .detach();
    }

    fn show_crash(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut lines = vec![(
            "Names of files are taken out. To report it: \"Copy all\", and then the command \
             \"Report a problem\"."
                .to_owned(),
            Tone::Quiet,
        )];
        lines.extend(text.lines().map(|line| (line.to_owned(), Tone::Normal)));
        let title = "Report about a fault".to_owned();
        self.open_page(Page::Lines(Lines { title, lines }), window, cx);
    }

    /// Opens an empty form in the browser. Nothing goes with it.
    pub fn report_problem(&mut self, cx: &mut Context<Self>) {
        self.start("Cannot open the browser", cx, || launch::web_page(ISSUES));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_have_no_names_of_files() {
        let text = r#"cannot read "C:\Users\me\my secret.txt": denied for \\server\a b
next D:/x 'E:\\y' end"#;
        let expected = "cannot read \"<path>\": denied for <path>\nnext <path>'<path>' end";
        assert_eq!(without_paths(text), expected);
        let stack = "   0: apilage_app::one\n             at C:\\Users\\me\\src\\a.rs:1\n   1: two";
        let text = report("bad C:\\x", "main.rs:1", "main", stack);
        assert!(text.contains("apilage_app::one\n1: two"), "{text}");
        assert!(!text.contains("Users") && !text.contains("C:"), "{text}");
    }

    #[test]
    fn a_fault_is_written_once_and_then_seen() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Crashes");
        assert_eq!(take_new(&folder), None);
        fs::create_dir(&folder).unwrap();
        for number in 0..8 {
            fs::write(folder.join(format!("1-{number}.{ENDING}")), "report").unwrap();
        }
        fs::write(folder.join("mine.txt"), "mine").unwrap();
        assert_eq!(take_new(&folder).as_deref(), Some("report"));
        assert_eq!(take_new(&folder), None);
        assert_eq!(reports(&folder).len(), KEPT);
        assert!(folder.join("mine.txt").exists());
    }

    const CHILD: &str = "APILAGE_TEST_CRASH_FOLDER";

    /// Runs only as a child of the test below, because the hook belongs to the whole process.
    #[test]
    fn crash_child() {
        let Some(folder) = std::env::var_os(CHILD) else {
            return;
        };
        watch(folder.into());
        let handled = std::panic::catch_unwind(|| expected(|| panic!("a damaged file")));
        assert!(handled.is_err());
        let _ = std::thread::spawn(|| panic!("real fault in \"C:\\secret\"")).join();
    }

    #[test]
    fn only_real_faults_make_a_report() {
        let folder = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["crash_child", "--test-threads=1"])
            .env(CHILD, folder.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let all = reports(folder.path());
        assert_eq!(all.len(), 1);
        let text = fs::read_to_string(&all[0]).unwrap();
        assert!(text.contains("real fault in \"<path>\""), "{text}");
        assert!(text.contains("Place: crash.rs:"), "{text}");
    }
}
