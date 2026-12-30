// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Everything here happens inside new temporary folders. `Sandbox` refuses other paths.

mod common;

use std::cell::Cell;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use apilage_ops::journal::recover;
use apilage_ops::{Change, Choice, Conflict, Control, Kind, Operation, Options, Report, Step, run};
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

struct Sandbox(tempfile::TempDir);

impl Sandbox {
    fn new() -> Self {
        let sandbox = Self(tempfile::tempdir().unwrap());
        for folder in ["from", "to"] {
            fs::create_dir(sandbox.path(folder)).unwrap();
        }
        sandbox
    }

    fn path(&self, name: &str) -> PathBuf {
        check(self.0.path(), name)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.path(name)).ok()
    }

    /// Relative paths of all files, sorted. Shows leftovers too.
    fn files(&self, name: &str) -> Vec<String> {
        fn walk(folder: &Path, base: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, base, out);
                } else {
                    let name = path.strip_prefix(base).unwrap().to_string_lossy();
                    out.push(name.replace('\\', "/"));
                }
            }
        }
        let (base, mut out) = (self.path(name), Vec::new());
        if base.exists() {
            walk(&base, &base, &mut out);
        }
        out.sort();
        out
    }

    fn run(&self, kind: Kind, source: &str, choice: Choice, options: &Options) -> Report {
        let mut ask = |_: &Conflict| choice;
        self.run_with(kind, source, &Control::default(), &mut ask, options)
    }

    fn run_with(
        &self,
        kind: Kind,
        source: &str,
        control: &Control,
        ask: &mut dyn FnMut(&Conflict) -> Choice,
        options: &Options,
    ) -> Report {
        let operation = Operation::new(kind, vec![self.path(source)], self.path("to"));
        run(&operation, &self.path("journal"), control, ask, options).unwrap()
    }

    /// Moves "to/tree" back to "from".
    fn run_back(&self) -> Report {
        let operation = Operation::new(Kind::Move, vec![self.path("to/tree")], self.path("from"));
        let mut ask = |_: &Conflict| Choice::Cancel;
        let control = Control::default();
        let options = Options::default();
        run(
            &operation,
            &self.path("journal"),
            &control,
            &mut ask,
            &options,
        )
        .unwrap()
    }

    fn assert_tidy(&self) {
        assert_eq!(self.files("journal"), [""; 0]);
        for file in self.files("to").iter().chain(&self.files("from")) {
            assert!(!file.contains(".apilage-"), "left behind: {file}");
        }
    }
}

fn check(root: &Path, name: &str) -> PathBuf {
    let temp = std::env::temp_dir();
    assert!(root.starts_with(&temp) && root != temp, "not a test folder");
    assert!(!name.contains("..") && !Path::new(name).is_absolute());
    root.join(name.replace('/', "\\"))
}

/// Moves between drives cannot be tested here, because tests stay in one temporary folder.
/// This takes the same path through the code.
fn like_other_drive() -> Options<'static> {
    Options {
        never_rename: true,
        ..Default::default()
    }
}

fn clean(report: &Report) {
    assert_eq!(report.failed, []);
    assert_eq!(report.warnings, []);
    assert!(!report.cancelled);
}

#[test]
fn copies_a_tree_with_dates_attributes_and_streams() {
    let sandbox = Sandbox::new();
    sandbox.write("from/tree/a.txt", "a");
    sandbox.write("from/tree/සිංහල/தமிழ் 😀.txt", "unicode");
    let special = sandbox.write("from/tree/special.txt", "main");
    fs::write(format!("{}:note", special.display()), "stream").unwrap();
    fs::create_dir(sandbox.path("from/tree/empty")).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let file = fs::File::options().write(true).open(&special).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let mut permissions = fs::metadata(&special).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&special, permissions).unwrap();

    let report = sandbox.run(Kind::Copy, "from/tree", Choice::Cancel, &Options::default());
    clean(&report);
    assert_eq!(sandbox.files("to/tree"), sandbox.files("from/tree"));
    assert!(sandbox.path("to/tree/empty").is_dir());
    let copy = sandbox.path("to/tree/special.txt");
    let (before, after) = (
        fs::metadata(&special).unwrap(),
        fs::metadata(&copy).unwrap(),
    );
    assert_eq!(after.modified().unwrap(), old);
    assert_eq!(after.created().unwrap(), before.created().unwrap());
    assert!(after.permissions().readonly());
    let stream = fs::read_to_string(format!("{}:note", copy.display())).unwrap();
    assert_eq!(stream, "stream");
    sandbox.assert_tidy();
    // The deletion must handle read-only files, also so that the sandbox can be removed.
    for tree in ["from/tree", "to/tree"] {
        clean(&sandbox.run(
            Kind::DeletePermanently,
            tree,
            Choice::Cancel,
            &Options::default(),
        ));
        assert!(!sandbox.path(tree).exists());
    }
}

#[test]
fn moves_by_renaming_and_by_copying() {
    for options in [Options::default(), like_other_drive()] {
        let sandbox = Sandbox::new();
        sandbox.write("from/tree/a.txt", "a");
        sandbox.write("from/tree/sub/b.txt", "b");
        let report = sandbox.run(Kind::Move, "from/tree", Choice::Cancel, &options);
        clean(&report);
        assert_eq!(sandbox.files("to"), ["tree/a.txt", "tree/sub/b.txt"]);
        assert!(!sandbox.path("from/tree").exists());
        sandbox.assert_tidy();
    }
}

#[test]
fn conflicts_never_overwrite_without_the_choice() {
    for kind in [Kind::Copy, Kind::Move] {
        for options in [Options::default(), like_other_drive()] {
            for choice in [
                Choice::Skip,
                Choice::KeepBoth,
                Choice::Replace,
                Choice::Cancel,
            ] {
                let sandbox = Sandbox::new();
                sandbox.write("from/x.txt", "new");
                sandbox.write("to/x.txt", "old");
                let report = sandbox.run(kind, "from/x.txt", choice, &options);
                assert_eq!(report.failed, []);
                assert_eq!(report.cancelled, choice == Choice::Cancel);
                let both = sandbox.read("to/x (2).txt");
                let now = sandbox.read("to/x.txt").unwrap();
                let done = match choice {
                    Choice::Replace => {
                        assert_eq!((now.as_str(), both), ("new", None));
                        true
                    }
                    Choice::KeepBoth => {
                        assert_eq!((now.as_str(), both.as_deref()), ("old", Some("new")));
                        true
                    }
                    Choice::Skip | Choice::Cancel => {
                        assert_eq!((now.as_str(), both), ("old", None));
                        false
                    }
                };
                let source_stays = kind == Kind::Copy || !done;
                assert_eq!(sandbox.read("from/x.txt").is_some(), source_stays);
                sandbox.assert_tidy();
            }
        }
    }
}

#[test]
fn a_name_taken_during_the_copy_is_noticed() {
    let sandbox = Sandbox::new();
    sandbox.write("from/x.txt", "new");
    let target = sandbox.path("to/x.txt");
    let intrude = |name: &Path| {
        assert_eq!(name, target);
        fs::write(&target, "someone else").unwrap();
    };
    let options = Options {
        before_name: Some(&intrude),
        ..Default::default()
    };
    let report = sandbox.run(Kind::Copy, "from/x.txt", Choice::Skip, &options);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(sandbox.read("to/x.txt").unwrap(), "someone else");
    sandbox.assert_tidy();
}

#[test]
fn a_source_that_changes_is_never_deleted() {
    let sandbox = Sandbox::new();
    let source = sandbox.write("from/x.txt", "first");
    let change = |step| {
        if step == Step::Placed {
            fs::write(&source, "changed later").unwrap();
        }
    };
    let options = Options {
        never_rename: true,
        on_step: Some(&change),
        ..Options::default()
    };
    let report = sandbox.run(Kind::Move, "from/x.txt", Choice::Cancel, &options);
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(sandbox.read("from/x.txt").unwrap(), "changed later");
    assert_eq!(sandbox.read("to/x.txt").unwrap(), "first");
    sandbox.assert_tidy();
}

#[test]
fn folders_merge_and_skipped_files_stay() {
    for options in [Options::default(), like_other_drive()] {
        let sandbox = Sandbox::new();
        sandbox.write("from/tree/same.txt", "new");
        sandbox.write("from/tree/only here.txt", "x");
        sandbox.write("to/tree/same.txt", "old");
        sandbox.write("to/tree/only there.txt", "y");
        let report = sandbox.run(Kind::Move, "from/tree", Choice::Skip, &options);
        clean(&report);
        assert_eq!(sandbox.files("from"), ["tree/same.txt"]);
        assert_eq!(
            sandbox.files("to"),
            ["tree/only here.txt", "tree/only there.txt", "tree/same.txt"]
        );
        assert_eq!(sandbox.read("to/tree/same.txt").unwrap(), "old");
        sandbox.assert_tidy();
    }
}

#[test]
fn a_folder_is_not_put_into_itself() {
    let sandbox = Sandbox::new();
    sandbox.write("to/a.txt", "a");
    for kind in [Kind::Copy, Kind::Move] {
        // The destination is "to" itself.
        let report = sandbox.run(kind, "to", Choice::Cancel, &like_other_drive());
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert_eq!(sandbox.files("to"), ["a.txt"]);
    }
}

#[test]
fn copying_beside_itself_makes_a_second_one_and_moving_does_nothing() {
    let sandbox = Sandbox::new();
    sandbox.write("to/x.txt", "x");
    sandbox.write("to/tree/y.txt", "y");
    for source in ["to/x.txt", "to/tree"] {
        for options in [Options::default(), like_other_drive()] {
            let report = sandbox.run(Kind::Move, source, Choice::Replace, &options);
            clean(&report);
            assert_eq!(report.skipped.len(), 1, "{report:?}");
        }
        clean(&sandbox.run(Kind::Copy, source, Choice::Replace, &Options::default()));
    }
    assert_eq!(
        sandbox.files("to"),
        ["tree (2)/y.txt", "tree/y.txt", "x (2).txt", "x.txt"]
    );
    sandbox.assert_tidy();
}

#[test]
fn locked_files_stay_and_the_rest_continues() {
    let sandbox = Sandbox::new();
    let locked = sandbox.write("from/tree/locked.txt", "locked");
    sandbox.write("from/tree/z free.txt", "free");
    let guard = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let report = sandbox.run(Kind::Move, "from/tree", Choice::Cancel, &like_other_drive());
    assert_eq!(report.failed.len(), 1, "{report:?}");
    let report = sandbox.run(
        Kind::DeletePermanently,
        "from/tree",
        Choice::Cancel,
        &Options::default(),
    );
    assert_eq!(report.failed.len(), 2, "{report:?}");
    drop(guard);
    assert_eq!(sandbox.read("from/tree/locked.txt").unwrap(), "locked");
    assert_eq!(sandbox.files("to"), ["tree/z free.txt"]);
    sandbox.assert_tidy();
}

#[test]
fn links_are_deleted_but_never_followed() {
    let sandbox = Sandbox::new();
    sandbox.write("precious/keep.txt", "keep");
    sandbox.write("from/tree/a.txt", "a");
    // A junction needs no special permission, unlike a symlink.
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(sandbox.path("from/tree/link"))
        .arg(sandbox.path("precious"))
        .output()
        .unwrap();
    assert!(made.status.success());

    // The copy is another link to the same folder, not a copy of what is in that folder.
    let link = sandbox.path("to/tree/link");
    let report = sandbox.run(Kind::Copy, "from/tree", Choice::Cancel, &Options::default());
    clean(&report);
    assert_eq!(fs::read_link(&link).unwrap(), sandbox.path("precious"));
    let report = sandbox.run(
        Kind::DeletePermanently,
        "to/tree",
        Choice::Cancel,
        &Options::default(),
    );
    clean(&report);
    assert_eq!(sandbox.read("precious/keep.txt").unwrap(), "keep");

    // A move to another drive takes the link along.
    let report = sandbox.run(Kind::Move, "from/tree", Choice::Cancel, &like_other_drive());
    clean(&report);
    assert!(!sandbox.path("from/tree").exists());
    assert_eq!(fs::read_link(&link).unwrap(), sandbox.path("precious"));
    clean(&sandbox.run_back());

    let report = sandbox.run(
        Kind::DeletePermanently,
        "from/tree",
        Choice::Cancel,
        &Options::default(),
    );
    clean(&report);
    assert!(!sandbox.path("from/tree").exists());
    assert_eq!(sandbox.read("precious/keep.txt").unwrap(), "keep");
}

#[test]
fn long_paths_and_odd_names_work() {
    let sandbox = Sandbox::new();
    let deep = format!("from/tree/{}/{}", "d".repeat(200), "e".repeat(200));
    // The plain path is too long for older calls, and a final dot would be removed by them.
    let folder = PathBuf::from(format!(r"\\?\{}", sandbox.path(&deep).display()));
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("ends with dot."), "dot").unwrap();
    for options in [like_other_drive(), Options::default()] {
        clean(&sandbox.run(Kind::Copy, "from/tree", Choice::KeepBoth, &options));
    }
    clean(&sandbox.run(
        Kind::DeletePermanently,
        "from/tree",
        Choice::Cancel,
        &Options::default(),
    ));
    let copy = sandbox.path(&deep.replace("from", "to"));
    let copy = PathBuf::from(format!(r"\\?\{}", copy.display()));
    assert_eq!(fs::read(copy.join("ends with dot.")).unwrap(), b"dot");
}

/// More files than are prepared together, copied by several threads.
#[test]
fn many_files_are_copied_checked_and_moved() {
    const COUNT: usize = 600;
    let sandbox = Sandbox::new();
    for index in 0..COUNT {
        sandbox.write(&format!("from/tree/{index}.txt"), &"x".repeat(index * 7));
    }
    let mut operation = Operation::new(
        Kind::Copy,
        vec![sandbox.path("from/tree")],
        sandbox.path("to"),
    );
    operation.verify = true;
    let mut ask = |_: &Conflict| Choice::Cancel;
    let control = Control::default();
    let journal = sandbox.path("journal");
    let report = run(
        &operation,
        &journal,
        &control,
        &mut ask,
        &Options::default(),
    )
    .unwrap();
    clean(&report);
    assert_eq!(report.changes.len(), COUNT + 1);
    for index in 0..COUNT {
        let text = sandbox.read(&format!("to/tree/{index}.txt")).unwrap();
        assert_eq!(text.len(), index * 7);
    }
    let report = sandbox.run(Kind::Move, "from/tree", Choice::Skip, &like_other_drive());
    clean(&report);
    assert_eq!(report.skipped.len(), COUNT);
    let report = sandbox.run(
        Kind::Move,
        "from/tree",
        Choice::Replace,
        &like_other_drive(),
    );
    clean(&report);
    assert_eq!(sandbox.files("from"), [""; 0]);
    assert_eq!(sandbox.files("to").len(), COUNT);
    sandbox.assert_tidy();
}

/// Few files are looked at one by one afterwards, many with a list of their folder.
#[test]
fn copies_to_a_server_are_complete_and_keep_their_extra_data() {
    for count in [3, 60] {
        let sandbox = Sandbox::new();
        for index in 0..count {
            sandbox.write(&format!("from/tree/{index}.txt"), &"x".repeat(index * 9));
        }
        sandbox.write("from/tree/0.txt:Zone.Identifier", "[ZoneTransfer]");
        let options = Options {
            disk: Some(apilage_fs::disk::Disk::Network),
            ..Default::default()
        };
        let report = sandbox.run(Kind::Copy, "from/tree", Choice::Cancel, &options);
        clean(&report);
        assert_eq!(report.changes.len(), count + 1);
        for index in 0..count {
            let [from, to] = ["from", "to"].map(|side| {
                let path = sandbox.path(&format!("{side}/tree/{index}.txt"));
                let details = fs::metadata(&path).unwrap();
                (fs::read(&path).unwrap(), details.modified().unwrap())
            });
            assert_eq!(from, to, "{index}");
        }
        let extra = sandbox.read("to/tree/0.txt:Zone.Identifier");
        assert_eq!(extra.as_deref(), Some("[ZoneTransfer]"));
        sandbox.assert_tidy();
    }
}

/// The names at the destination are listed once then, instead of asking for each.
#[test]
fn many_chosen_files_never_replace_what_is_there() {
    const COUNT: usize = 100;
    let sandbox = Sandbox::new();
    let mut sources = Vec::new();
    for index in 0..COUNT {
        sources.push(sandbox.write(&format!("from/File {index}.txt"), "new"));
    }
    // Taken before the start, also with other letters, and taken only during the copy.
    sandbox.write("to/file 7.TXT", "old");
    sandbox.write("to/File 90.txt", "old");
    let late = sandbox.path("to/File 50.txt");
    let intrude = |name: &Path| {
        if name == late {
            fs::write(&late, "late").unwrap();
        }
    };
    let options = Options {
        before_name: Some(&intrude),
        ..Default::default()
    };
    let operation = Operation::new(Kind::Copy, sources, sandbox.path("to"));
    let plan = apilage_ops::plan::plan(&operation, &Default::default());
    assert_eq!(plan.questions.len(), 2);
    let mut asked = 0;
    let mut ask = |_: &Conflict| {
        asked += 1;
        Choice::Skip
    };
    let journal = sandbox.path("journal");
    let report = run(
        &operation,
        &journal,
        &Control::default(),
        &mut ask,
        &options,
    )
    .unwrap();
    assert_eq!((asked, report.skipped.len()), (3, 3));
    for (name, text) in [
        ("to/file 7.TXT", "old"),
        ("to/File 90.txt", "old"),
        ("to/File 50.txt", "late"),
        ("to/File 51.txt", "new"),
    ] {
        assert_eq!(sandbox.read(name).unwrap(), text, "{name}");
    }
    assert_eq!(sandbox.files("to").len(), COUNT);
    sandbox.assert_tidy();
}

#[test]
fn cancelling_many_files_leaves_no_partial_file() {
    let sandbox = Sandbox::new();
    for index in 0..300 {
        sandbox.write(&format!("from/tree/{index}.txt"), &"x".repeat(1000));
    }
    let control = Control::default();
    let placed = Cell::new(0);
    let on_step = |step| {
        if step == Step::Placed && placed.replace(placed.get() + 1) == 20 {
            control.cancel();
        }
    };
    let options = Options {
        never_rename: true,
        on_step: Some(&on_step),
        ..Default::default()
    };
    let mut ask = |_: &Conflict| Choice::Cancel;
    let report = sandbox.run_with(Kind::Move, "from/tree", &control, &mut ask, &options);
    assert!(report.cancelled);
    // Every file is in exactly one place.
    let (from, to) = (sandbox.files("from").len(), sandbox.files("to").len());
    assert_eq!(from + to, 300);
    assert!(from > 0 && to > 0, "{from} {to}");
    sandbox.assert_tidy();
}

#[test]
fn cancelling_leaves_no_partial_file() {
    let sandbox = Sandbox::new();
    let source = sandbox.path("from/big.bin");
    fs::write(&source, vec![7u8; 24 * 1024 * 1024]).unwrap();
    let control = Control::default();
    control.set_limit(8 * 1024 * 1024);
    let report = std::thread::scope(|scope| {
        scope.spawn(|| {
            while control.bytes() == 0 {
                std::thread::yield_now();
            }
            control.cancel();
        });
        let mut ask = |_: &Conflict| Choice::Cancel;
        sandbox.run_with(
            Kind::Move,
            "from/big.bin",
            &control,
            &mut ask,
            &like_other_drive(),
        )
    });
    assert!(report.cancelled);
    assert_eq!(sandbox.files("to"), [""; 0]);
    assert_eq!(fs::metadata(&source).unwrap().len(), 24 * 1024 * 1024);
    sandbox.assert_tidy();
}

#[test]
fn drives_are_refused_and_changes_are_reported() {
    let sandbox = Sandbox::new();
    let sources = vec![r"C:\".into(), sandbox.write("from/x.txt", "x")];
    let operation = Operation::new(Kind::Copy, sources, sandbox.path("to"));
    let mut ask = |_: &Conflict| Choice::Cancel;
    let report = run(
        &operation,
        &sandbox.path("journal"),
        &Control::default(),
        &mut ask,
        &Options::default(),
    )
    .unwrap();
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.changes, [Change::Created(sandbox.path("to/x.txt"))]);
}

fn undo(sandbox: &Sandbox, changes: Vec<Change>, options: &Options) -> Report {
    let mut ask = |_: &Conflict| Choice::Skip;
    let operation = Operation::undoing(changes);
    let control = Control::default();
    run(
        &operation,
        &sandbox.path("journal"),
        &control,
        &mut ask,
        options,
    )
    .unwrap()
}

#[test]
fn a_move_can_be_undone_and_done_again() {
    for options in [Options::default(), like_other_drive()] {
        let sandbox = Sandbox::new();
        sandbox.write("from/tree/a.txt", "a");
        sandbox.write("from/tree/sub/b.txt", "b");
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let folder = fs::File::options()
            .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
            .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
            .open(sandbox.path("from/tree"))
            .unwrap();
        folder.set_modified(old).unwrap();
        drop(folder);
        let modified = |name: &str| {
            fs::metadata(sandbox.path(name))
                .unwrap()
                .modified()
                .unwrap()
        };

        let mut report = sandbox.run(Kind::Move, "from/tree", Choice::Cancel, &options);
        for (full, empty) in [
            ("to", "from"),
            ("from", "to"),
            ("to", "from"),
            ("from", "to"),
        ] {
            clean(&report);
            assert_eq!(sandbox.files(full), ["tree/a.txt", "tree/sub/b.txt"]);
            assert_eq!(fs::read_dir(sandbox.path(empty)).unwrap().count(), 0);
            assert_eq!(modified(&format!("{full}/tree")), old);
            report = undo(&sandbox, report.changes, &options);
            assert_eq!(report.unwanted, [""; 0].map(PathBuf::from));
        }
        sandbox.assert_tidy();
    }
}

#[test]
fn undo_overwrites_nothing_and_deletes_nothing() {
    for options in [Options::default(), like_other_drive()] {
        let sandbox = Sandbox::new();
        sandbox.write("from/x.txt", "moved");
        let report = sandbox.run(Kind::Move, "from/x.txt", Choice::Cancel, &options);
        sandbox.write("from/x.txt", "new one");
        let report = undo(&sandbox, report.changes, &options);
        assert_eq!((report.failed.len(), report.changes.len()), (1, 0));
        assert_eq!(sandbox.read("from/x.txt").unwrap(), "new one");
        assert_eq!(sandbox.read("to/x.txt").unwrap(), "moved");
    }
}

#[test]
fn an_undone_copy_names_only_what_the_copy_made() {
    let sandbox = Sandbox::new();
    sandbox.write("from/tree/a.txt", "a");
    sandbox.write("from/tree/sub/b.txt", "b");
    let report = sandbox.run(Kind::Copy, "from/tree", Choice::Cancel, &Options::default());
    let whole = undo(&sandbox, report.changes.clone(), &Options::default());
    assert_eq!(whole.unwanted, [sandbox.path("to/tree")]);
    // Something of the user is in the folder now, so the folder has to stay.
    sandbox.write("to/tree/mine.txt", "mine");
    let parts = undo(&sandbox, report.changes, &Options::default());
    let expected = [sandbox.path("to/tree/sub"), sandbox.path("to/tree/a.txt")];
    assert_eq!(parts.unwanted.len(), 2);
    assert!(expected.iter().all(|path| parts.unwanted.contains(path)));
    assert_eq!(sandbox.files("to").len(), 3);
}

#[test]
fn undo_says_that_a_replaced_file_is_gone() {
    let sandbox = Sandbox::new();
    sandbox.write("from/x.txt", "new");
    sandbox.write("to/x.txt", "old");
    let report = sandbox.run(
        Kind::Move,
        "from/x.txt",
        Choice::Replace,
        &Options::default(),
    );
    let report = undo(&sandbox, report.changes, &Options::default());
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(sandbox.files("from"), ["x.txt"]);
}

const CRASH_ROOT: &str = "APILAGE_TEST_CRASH_ROOT";
const CRASH_AT: &str = "APILAGE_TEST_CRASH_AT";
const CRASH_MODE: &str = "APILAGE_TEST_CRASH_MODE";

/// Runs only as a child of the test below, and ends itself in the middle of a move.
#[test]
fn crash_child() {
    let Some(root) = std::env::var_os(CRASH_ROOT).map(PathBuf::from) else {
        return;
    };
    let number = |name| std::env::var(name).unwrap().parse::<u32>().unwrap();
    let (crash_at, never_rename) = (number(CRASH_AT), number(CRASH_MODE) == 1);
    let kind = match number(CRASH_MODE) {
        2 => Kind::Copy,
        _ => Kind::Move,
    };
    let step = Cell::new(0);
    let crash = |_| {
        if step.replace(step.get() + 1) == crash_at {
            // Like Task Manager: no cleanup of any kind runs.
            // SAFETY: ends only this process.
            unsafe { TerminateProcess(GetCurrentProcess(), 99) }.unwrap();
        }
    };
    let sources = vec![check(&root, "from/tree"), check(&root, "from/single.txt")];
    let operation = Operation::new(kind, sources, check(&root, "to"));
    let mut ask = |_: &Conflict| Choice::Replace;
    let options = Options {
        never_rename,
        on_step: Some(&crash),
        ..Default::default()
    };
    let journal = check(&root, "journal");
    run(
        &operation,
        &journal,
        &Control::default(),
        &mut ask,
        &options,
    )
    .unwrap();
}

#[test]
fn a_crash_during_a_move_on_one_drive_loses_nothing() {
    crash_everywhere("0");
}

#[test]
fn a_crash_during_a_move_between_drives_loses_nothing() {
    crash_everywhere("1");
}

#[test]
fn a_crash_during_a_copy_loses_nothing() {
    crash_everywhere("2");
}

/// Copies wait for each other, so that many are fast. That must not hide a question.
#[test]
fn two_files_of_one_name_in_a_copy_are_asked_about() {
    let sandbox = Sandbox::new();
    let sources = ["one/x.txt", "two/X.txt", "two/other.txt"].map(|name| {
        sandbox.write(name, name);
        sandbox.path(name)
    });
    let to = sandbox.path("to");
    fs::create_dir_all(&to).unwrap();
    let operation = Operation::new(Kind::Copy, sources.to_vec(), to);
    let mut asked = Vec::new();
    let mut ask = |conflict: &Conflict| {
        asked.push(conflict.source.to_owned());
        Choice::KeepBoth
    };
    let journal = sandbox.path("journal");
    let report = run(
        &operation,
        &journal,
        &Control::default(),
        &mut ask,
        &Options::default(),
    );
    clean(&report.unwrap());
    assert_eq!(asked, [sandbox.path("two/X.txt")]);
    assert_eq!(sandbox.read("to/x.txt").unwrap(), "one/x.txt");
    assert_eq!(sandbox.read("to/X (2).txt").unwrap(), "two/X.txt");
    assert_eq!(sandbox.read("to/other.txt").unwrap(), "two/other.txt");
}

/// More files than are held at once, in nested folders that all keep their dates.
#[test]
fn a_large_tree_keeps_the_dates_of_its_folders() {
    let sandbox = Sandbox::new();
    for outer in 0..12 {
        for file in 0..110 {
            sandbox.write(&format!("from/t/{outer}/{file}.txt"), "x");
            if file < 5 {
                sandbox.write(&format!("from/t/{outer}/in/{file}.txt"), "y");
            }
        }
    }
    let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_400_000_000);
    let folders = (0..12).flat_map(|n| [format!("t/{n}/in"), format!("t/{n}")]);
    let folders: Vec<String> = folders.chain(["t".to_owned()]).collect();
    let open = |path: PathBuf| {
        use std::os::windows::fs::OpenOptionsExt;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::File::options()
            .write(true)
            .custom_flags(BACKUP_SEMANTICS)
            .open(path)
            .unwrap()
    };
    for folder in &folders {
        let folder = open(sandbox.path(&format!("from/{folder}")));
        folder.set_modified(time).unwrap();
    }
    let report = sandbox.run(Kind::Copy, "from/t", Choice::Cancel, &Options::default());
    clean(&report);
    assert_eq!(sandbox.files("to/t").len(), 12 * 115);
    for folder in &folders {
        let details = fs::metadata(sandbox.path(&format!("to/{folder}"))).unwrap();
        assert_eq!(details.modified().unwrap(), time, "{folder}");
    }
    sandbox.assert_tidy();
}

/// Runs what was interrupted again. Then everything must be where the user wanted it.
fn go_on(sandbox: &Sandbox, unfinished: &[Operation], context: &str) {
    let [operation] = unfinished else {
        panic!("{context}");
    };
    // Only files that were there before the first run are a reason to ask.
    let mut ask = |conflict: &Conflict| {
        let old = fs::read_to_string(conflict.existing).unwrap();
        assert!(old.starts_with("old"), "asked about {old}: {context}");
        Choice::Replace
    };
    let report = run(
        operation,
        &sandbox.path("journal"),
        &Control::default(),
        &mut ask,
        &Options::default(),
    )
    .unwrap();
    assert_eq!(report.failed, [], "{context}");
    assert_eq!(report.warnings, [], "{context}");
    for (name, new) in [
        ("tree/a.txt", "new a"),
        ("tree/sub/b.txt", "new b"),
        ("single.txt", "new single"),
    ] {
        let to = sandbox.read(&format!("to/{name}"));
        assert_eq!(to.as_deref(), Some(new), "{context}");
    }
    let left = sandbox.files("from").len();
    let expected = if operation.kind == Kind::Move { 0 } else { 3 };
    assert_eq!(left, expected, "{context}");
    assert_eq!(sandbox.files("journal"), [""; 0], "{context}");
}

#[test]
fn going_on_never_takes_another_file_for_the_copy() {
    let sandbox = Sandbox::new();
    // The same size and date, but not the same content.
    let time = std::time::SystemTime::now();
    for (name, text) in [("from/a", "right"), ("to/a", "wrong")] {
        let file = fs::File::create(sandbox.path(name)).unwrap();
        std::io::Write::write_all(&mut &file, text.as_bytes()).unwrap();
        file.set_modified(time).unwrap();
    }
    for kind in [Kind::Copy, Kind::Move] {
        let mut operation = Operation::new(kind, vec![sandbox.path("from/a")], sandbox.path("to"));
        operation.resumed = true;
        let mut asked = 0;
        let mut ask = |_: &Conflict| {
            asked += 1;
            Choice::Skip
        };
        let options = like_other_drive();
        let journal = sandbox.path("journal");
        run(
            &operation,
            &journal,
            &Control::default(),
            &mut ask,
            &options,
        )
        .unwrap();
        assert_eq!(asked, 1, "{kind:?}");
        assert_eq!(sandbox.read("from/a").unwrap(), "right");
        assert_eq!(sandbox.read("to/a").unwrap(), "wrong");
    }
}

#[test]
fn going_on_with_a_move_never_loses_extra_data() {
    let sandbox = Sandbox::new();
    let time = std::time::SystemTime::now();
    // The same file, but the one at the destination has no extra data.
    for name in ["from/a", "to/a"] {
        fs::write(sandbox.path(name), "same").unwrap();
    }
    fs::write(sandbox.path("from/a:note"), "only here").unwrap();
    for name in ["from/a", "to/a"] {
        let file = fs::File::options().write(true).open(sandbox.path(name));
        file.unwrap().set_modified(time).unwrap();
    }
    let mut operation =
        Operation::new(Kind::Move, vec![sandbox.path("from/a")], sandbox.path("to"));
    operation.resumed = true;
    let mut asked = 0;
    let mut ask = |_: &Conflict| {
        asked += 1;
        Choice::Skip
    };
    run(
        &operation,
        &sandbox.path("journal"),
        &Control::default(),
        &mut ask,
        &like_other_drive(),
    )
    .unwrap();
    assert_eq!(asked, 1);
    assert_eq!(sandbox.read("from/a:note").as_deref(), Some("only here"));
}

/// Ends the process at every step of a move in turn. Every file must still exist afterwards,
/// complete, in its old or new place.
fn crash_everywhere(mode: &str) {
    let mut steps = 0;
    loop {
        let sandbox = Sandbox::new();
        sandbox.write("from/tree/a.txt", "new a");
        sandbox.write("from/tree/sub/b.txt", "new b");
        sandbox.write("from/single.txt", "new single");
        sandbox.write("to/tree/a.txt", "old a");
        sandbox.write("to/single.txt", "old single");
        sandbox.write("to/tree/untouched.txt", "untouched");
        // The old files look like finished copies: they have the size and the date of the new ones.
        let time = std::time::SystemTime::now();
        for name in [
            "from/tree/a.txt",
            "from/single.txt",
            "to/tree/a.txt",
            "to/single.txt",
        ] {
            let file = fs::File::options().write(true).open(sandbox.path(name));
            file.unwrap().set_modified(time).unwrap();
        }
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_child", "--test-threads=1"])
            .env(CRASH_ROOT, sandbox.0.path())
            .env(CRASH_AT, steps.to_string())
            .env(CRASH_MODE, mode)
            .output()
            .unwrap()
            .status;

        let recovered = recover(&sandbox.path("journal")).unwrap();
        assert!(recovered.failed.is_empty(), "{recovered:?}");
        let context = format!("mode {mode}, step {steps}, {recovered:?}");
        for (name, new, old) in [
            ("tree/a.txt", "new a", Some("old a")),
            ("tree/sub/b.txt", "new b", None),
            ("single.txt", "new single", Some("old single")),
        ] {
            let from = sandbox.read(&format!("from/{name}"));
            let to = sandbox.read(&format!("to/{name}"));
            let arrived = to.as_deref() == Some(new);
            assert!(
                from.as_deref() == Some(new) || arrived,
                "{name} is lost: {context}"
            );
            // The old file goes only once the new one is there.
            assert!(arrived || to.as_deref() == old, "{name}: {context}");
        }
        assert_eq!(sandbox.read("to/tree/untouched.txt").unwrap(), "untouched");
        let left: Vec<_> = sandbox.files("to");
        let left = left
            .iter()
            .filter(|name| name.contains(".apilage-"))
            .count();
        assert_eq!(left, recovered.kept.len(), "{context}");
        assert_eq!(sandbox.files("journal"), [""; 0], "{context}");
        if status.success() {
            assert!(recovered.unfinished.is_empty());
            break;
        }
        assert_eq!(status.code(), Some(99), "{context}");
        go_on(&sandbox, &recovered.unfinished, &context);
        steps += 1;
        assert!(steps < 100, "the child never finishes");
    }
    println!("mode {mode}: survived a crash at each of {steps} steps");
    assert!(steps >= 8, "too few steps were tested: {steps}");
}

#[test]
fn a_file_that_changed_after_the_question_is_asked_about_again() {
    for kind in [Kind::Copy, Kind::Move] {
        for last in [Choice::Skip, Choice::Replace] {
            let sandbox = Sandbox::new();
            sandbox.write("from/x.txt", "new");
            let target = sandbox.write("to/x.txt", "old");
            // Another program saves something while the copy is made.
            let save = |step| {
                if step == Step::Copied {
                    fs::write(&target, "saved during the copy").unwrap();
                }
            };
            let options = Options {
                never_rename: true,
                on_step: Some(&save),
                ..Default::default()
            };
            let asked = Cell::new(0);
            let mut ask = |conflict: &Conflict| {
                asked.set(asked.get() + 1);
                match asked.get() {
                    1 => Choice::Replace,
                    _ => {
                        assert_eq!(conflict.existing_details.size, 21);
                        last
                    }
                }
            };
            let control = Control::default();
            let report = sandbox.run_with(kind, "from/x.txt", &control, &mut ask, &options);
            assert_eq!(asked.get(), 2);
            clean(&report);
            let expected = match last {
                Choice::Skip => "saved during the copy",
                _ => "new",
            };
            assert_eq!(sandbox.read("to/x.txt").unwrap(), expected);
            let stays = kind == Kind::Copy || last == Choice::Skip;
            assert_eq!(sandbox.read("from/x.txt").is_some(), stays);
            sandbox.assert_tidy();
        }
    }
}

#[test]
fn what_could_not_be_undone_can_be_tried_again() {
    for options in [Options::default(), like_other_drive()] {
        let sandbox = Sandbox::new();
        sandbox.write("from/tree/a.txt", "a");
        sandbox.write("from/tree/b.txt", "b");
        // Item by item, as between drives.
        let report = sandbox.run(Kind::Move, "from/tree", Choice::Cancel, &like_other_drive());
        let mut busy = fs::File::options();
        let busy = busy.read(true).share_mode(0);
        let busy = busy.open(sandbox.path("to/tree/b.txt")).unwrap();
        let first = undo(&sandbox, report.changes, &options);
        assert!(!first.failed.is_empty() && !first.remaining.is_empty());
        assert_eq!(sandbox.files("from"), ["tree/a.txt"]);
        assert_eq!(sandbox.files("to"), ["tree/b.txt"]);
        drop(busy);
        let second = undo(&sandbox, first.remaining, &options);
        clean(&second);
        assert_eq!(second.remaining, []);
        assert_eq!(sandbox.files("from"), ["tree/a.txt", "tree/b.txt"]);
        assert!(!sandbox.path("to/tree").exists());
        sandbox.assert_tidy();
    }
}

#[test]
fn a_cancelled_undo_leaves_the_rest_for_later() {
    let sandbox = Sandbox::new();
    sandbox.write("from/tree/a.txt", "a");
    let report = sandbox.run(Kind::Copy, "from/tree", Choice::Cancel, &Options::default());
    let mut changes = report.changes;
    changes.push(Change::Moved {
        from: sandbox.path("from/x.txt"),
        to: sandbox.write("to/x.txt", "x"),
    });
    let control = Control::default();
    control.cancel();
    let mut ask = |_: &Conflict| Choice::Skip;
    let report = run(
        &Operation::undoing(changes.clone()),
        &sandbox.path("journal"),
        &control,
        &mut ask,
        &Options::default(),
    )
    .unwrap();
    assert!(report.cancelled);
    assert_eq!(report.remaining, changes);
}

/// Changes the permissions of a folder in the sandbox.
fn icacls(folder: &Path, arguments: &[&str]) {
    let done = Command::new("icacls").arg(folder).args(arguments).output();
    assert!(done.unwrap().status.success());
}

#[test]
fn a_journal_that_stays_does_not_hide_what_was_done() {
    let sandbox = Sandbox::new();
    sandbox.write("from/x.txt", "x");
    let journals = sandbox.path("journal");
    let protect = |step| {
        if step == Step::Placed {
            // Nobody (S-1-1-0 is everyone) may delete the journal.
            icacls(&journals, &["/deny", "*S-1-1-0:(OI)(CI)(DE,DC)"]);
        }
    };
    let options = Options {
        on_step: Some(&protect),
        ..Default::default()
    };
    let report = common::without_privileges(|| {
        sandbox.run(Kind::Copy, "from/x.txt", Choice::Cancel, &options)
    });
    icacls(&journals, &["/remove:d", "*S-1-1-0", "/T"]);
    assert_eq!(report.changes, [Change::Created(sandbox.path("to/x.txt"))]);
    assert_eq!(report.warnings.len(), 1);
    // The next start removes it, and nothing else.
    let recovered = recover(&journals).unwrap();
    assert_eq!((recovered.removed, recovered.failed.len()), (0, 0));
    assert_eq!(sandbox.read("to/x.txt").unwrap(), "x");
    sandbox.assert_tidy();
}

#[test]
fn a_file_that_never_stops_changing_is_not_replaced() {
    for kind in [Kind::Copy, Kind::Move] {
        let sandbox = Sandbox::new();
        sandbox.write("from/x.txt", "new");
        let target = sandbox.write("to/x.txt", "old");
        let asked = Cell::new(0);
        // Like a log that is written all the time, and "Replace" for all questions.
        let mut ask = |_: &Conflict| {
            asked.set(asked.get() + 1);
            assert!(asked.get() < 100, "it goes on for ever");
            fs::write(&target, "x".repeat(asked.get() + 3)).unwrap();
            Choice::Replace
        };
        let control = Control::default();
        let options = like_other_drive();
        let report = sandbox.run_with(kind, "from/x.txt", &control, &mut ask, &options);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.changes, []);
        assert_eq!(sandbox.read("from/x.txt").unwrap(), "new");
        assert_eq!(sandbox.read("to/x.txt").unwrap().len(), asked.get() + 3);
        sandbox.assert_tidy();
    }
}
