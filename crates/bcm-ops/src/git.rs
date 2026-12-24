// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Asks the installed `git` about a repository. The settings of a repository can start any
//! program, so call this only for folders that the user trusts. `branch` is safe everywhere.

use std::ffi::OsStr;
use std::io::{Error, Read as _, Result, Write as _};
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Command lines have a limit, so many files are sent in parts.
const AT_ONCE: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Below the root of the repository.
    pub path: PathBuf,
    /// What the next commit has: added, modified, deleted, renamed.
    pub staged: Option<char>,
    /// What is changed, but not in the next commit yet. `?` is a new file.
    pub changed: Option<char>,
    pub conflict: bool,
}

impl File {
    /// One letter for the list.
    pub fn letter(&self) -> char {
        match (self.conflict, self.changed, self.staged) {
            (true, ..) => '!',
            (_, Some(letter), _) | (_, None, Some(letter)) => letter,
            _ => ' ',
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub branch: String,
    /// Commits that the server does not have, and the other way round.
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<File>,
}

/// `git.exe` from the path or from its usual folder. Never one from the current folder.
fn program() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    let find = || {
        let path = std::env::var_os("PATH")?;
        let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
        for base in ["ProgramFiles", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(base).map(PathBuf::from) {
                folders.push(base.join("Git\\cmd"));
                folders.push(base.join("Programs\\Git\\cmd"));
            }
        }
        let files = folders.into_iter().filter(|folder| folder.is_absolute());
        files
            .map(|folder| folder.join("git.exe"))
            .find(|file| file.is_file())
    };
    FOUND.get_or_init(find).as_deref()
}

pub fn is_installed() -> bool {
    program().is_some()
}

/// The folder with `.git` that a folder belongs to.
pub fn root_of(folder: &Path) -> Option<PathBuf> {
    let mut parents = folder.ancestors();
    parents
        .find(|folder| folder.join(".git").exists())
        .map(Path::to_owned)
}

/// Reads the name of the branch from the file, without starting anything.
pub fn branch(root: &Path) -> Option<String> {
    let mut place = root.join(".git");
    if place.is_file() {
        // Worktrees and submodules have a file that says where the folder is.
        let text = short(&place)?;
        place = root.join(text.strip_prefix("gitdir:")?.trim());
    }
    let head = short(&place.join("HEAD"))?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => branch.to_owned(),
        None => head.chars().take(8).collect(),
    })
}

fn short(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(4096)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

fn run(root: &Path, arguments: &[&OsStr], input: Option<&str>) -> Result<Vec<u8>> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let program = program().ok_or_else(|| Error::other("Git is not installed"))?;
    let mut child = Command::new(program)
        // Would start another program for every status.
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotePath=false"])
        .args(arguments)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        // File names are names, not patterns.
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(input.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let text = if text.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout)
    } else {
        text
    };
    Err(Error::other(text.trim().to_owned()))
}

pub fn status(root: &Path) -> Result<Status> {
    let arguments = [
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=all",
    ];
    let output = run(root, &arguments.map(OsStr::new), None)?;
    Ok(parse(&String::from_utf8_lossy(&output)))
}

/// Reads the format that `git help status` describes as "Porcelain Format Version 2".
fn parse(text: &str) -> Status {
    let mut status = Status::default();
    let mut lines = text.split('\0');
    while let Some(line) = lines.next() {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        // The path is the last field, and can have spaces.
        let (fields, conflict) = match kind {
            "#" => {
                if let Some(branch) = rest.strip_prefix("branch.head ") {
                    branch.clone_into(&mut status.branch);
                } else if let Some(counts) = rest.strip_prefix("branch.ab ") {
                    let mut counts = counts.split(' ').map(|n| n[1..].parse().unwrap_or(0));
                    status.ahead = counts.next().unwrap_or(0);
                    status.behind = counts.next().unwrap_or(0);
                }
                continue;
            }
            "1" => (8, false),
            "2" => (9, false),
            "u" => (10, true),
            "?" => (1, false),
            _ => continue,
        };
        let Some(path) = rest
            .splitn(fields, ' ')
            .last()
            .filter(|path| !path.is_empty())
        else {
            continue;
        };
        let mut letters = rest
            .chars()
            .map(|letter| Some(letter).filter(|l| *l != '.'));
        let (staged, changed) = match kind {
            "?" => (None, Some('?')),
            _ => (letters.next().flatten(), letters.next().flatten()),
        };
        if kind == "2" {
            // The old name follows.
            lines.next();
        }
        status.files.push(File {
            path: PathBuf::from(path.replace('/', "\\")),
            staged,
            changed,
            conflict,
        });
    }
    status
}

fn with_files(root: &Path, command: &[&str], files: &[PathBuf]) -> Result<()> {
    for part in files.chunks(AT_ONCE) {
        let mut arguments: Vec<&OsStr> = command.iter().map(OsStr::new).collect();
        arguments.push(OsStr::new("--"));
        arguments.extend(part.iter().map(|file| file.as_os_str()));
        run(root, &arguments, None)?;
    }
    Ok(())
}

/// Puts the present version of files into the next commit.
pub fn stage(root: &Path, files: &[PathBuf]) -> Result<()> {
    with_files(root, &["add", "--all"], files)
}

/// Takes files out of the next commit. The files themselves stay as they are.
pub fn unstage(root: &Path, files: &[PathBuf]) -> Result<()> {
    with_files(root, &["reset", "--quiet"], files)
}

pub fn commit(root: &Path, message: &str) -> Result<()> {
    let arguments = ["commit", "--quiet", "--file=-"].map(OsStr::new);
    run(root, &arguments, Some(message)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_is_read() {
        let text = "# branch.oid 123\0# branch.head main\0# branch.upstream origin/main\0\
            # branch.ab +2 -1\0\
            1 M. N... 100644 100644 100644 aaa bbb src/two words.rs\0\
            1 .D N... 100644 100644 000000 aaa aaa gone.txt\0\
            2 R. N... 100644 100644 100644 aaa bbb R100 new.txt\0old.txt\0\
            u UU N... 100644 100644 100644 100644 a b c both.txt\0\
            ? ශ්‍රී/new file\0";
        let status = parse(text);
        assert_eq!(
            (status.branch.as_str(), status.ahead, status.behind),
            ("main", 2, 1)
        );
        let files: Vec<_> = status
            .files
            .iter()
            .map(|file| (file.path.to_str().unwrap(), file.letter(), file.staged))
            .collect();
        assert_eq!(
            files,
            [
                (r"src\two words.rs", 'M', Some('M')),
                ("gone.txt", 'D', None),
                ("new.txt", 'R', Some('R')),
                ("both.txt", '!', Some('U')),
                (r"ශ්‍රී\new file", '?', None),
            ]
        );
        assert_eq!(parse(""), Status::default());
    }

    #[test]
    fn files_are_staged_and_committed() {
        if !is_installed() {
            eprintln!("Git is not installed, so nothing was tested");
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let git = |arguments: &[&str]| {
            let arguments: Vec<&OsStr> = arguments.iter().map(OsStr::new).collect();
            run(root, &arguments, None).unwrap()
        };
        git(&["init", "--quiet", "--initial-branch=work"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::create_dir(root.join("deep")).unwrap();
        std::fs::write(root.join("deep/[a] ශ්‍රී.txt"), "one").unwrap();
        std::fs::write(root.join("b.txt"), "two").unwrap();
        assert_eq!(root_of(&root.join("deep")).as_deref(), Some(root));
        assert_eq!(branch(root).as_deref(), Some("work"));
        assert_eq!(status(root).unwrap().files.len(), 2);

        let odd = [PathBuf::from(r"deep\[a] ශ්‍රී.txt")];
        stage(root, &odd).unwrap();
        let staged = |root| {
            let files = status(root).unwrap().files.into_iter();
            files
                .filter(|file| file.staged.is_some())
                .map(|file| file.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(staged(root), odd);
        unstage(root, &odd).unwrap();
        assert!(staged(root).is_empty());
        stage(root, &odd).unwrap();
        commit(root, "First\n\nමුල් එක").unwrap();
        assert_eq!(status(root).unwrap().files.len(), 1);
        let error = commit(root, "Nothing").unwrap_err().to_string();
        assert!(!error.is_empty());
    }
}
