// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Puts the program files into their folder, and takes them out again. Files that are not from
//! here are never touched, and a failure leaves the earlier version as it was.

use std::fs;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

/// Names what was installed, one file per line.
const LIST: &str = "installed.txt";
const OLD: &str = "old-version";
pub const PROGRAM: &str = "apilagefile.exe";

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Everything lies directly in the folder, so nothing can point to another place.
fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.ends_with(['.', ' '])
        && name != LIST
}

/// What is installed in this folder. `None` if it is not a folder of this program.
pub fn installed(folder: &Path) -> Option<Vec<String>> {
    let list = fs::read_to_string(folder.join(LIST)).ok()?;
    let names: Vec<String> = list.lines().map(str::to_owned).collect();
    names.iter().all(|name| is_plain(name)).then_some(names)
}

/// Undoes the steps so far, unless the work was completed.
#[derive(Default)]
struct Steps {
    moved: Vec<(PathBuf, PathBuf)>,
    complete: bool,
}

impl Steps {
    fn rename(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        // A virus scanner often holds a new program for a moment.
        const IN_USE: i32 = 32;
        let mut tries = 0;
        while let Err(error) = fs::rename(from, to) {
            tries += 1;
            if error.raw_os_error() != Some(IN_USE) || tries > 50 {
                return Err(format!("{}: {error}", to.display()));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        self.moved.push((from.to_owned(), to.to_owned()));
        Ok(())
    }
}

impl Drop for Steps {
    fn drop(&mut self) {
        if !self.complete {
            for (from, to) in self.moved.iter().rev() {
                let _ = fs::rename(to, from);
            }
        }
    }
}

/// The license in the package, and the size of all its files.
pub fn describe(package: impl Read + Seek) -> Result<(String, u64), String> {
    let mut package = ZipArchive::new(package).map_err(text)?;
    let mut license = String::new();
    let mut file = package.by_name("License.txt").map_err(text)?;
    file.read_to_string(&mut license).map_err(text)?;
    drop(file);
    let size = size_of(&mut package)?;
    Ok((license, size))
}

fn size_of(package: &mut ZipArchive<impl Read + Seek>) -> Result<u64, String> {
    let mut size = 0;
    for index in 0..package.len() {
        size += package.by_index_raw(index).map_err(text)?.size();
    }
    Ok(size)
}

/// Installs or updates. This works also while the program runs, because Windows allows new
/// names for running programs. The old files are removed the next time then.
/// `progress` gets percents.
pub fn install(
    package: impl Read + Seek,
    folder: &Path,
    progress: &dyn Fn(u32),
) -> Result<(), String> {
    let mut package = ZipArchive::new(package).map_err(text)?;
    let old = installed(folder);
    if old.is_none() && fs::read_dir(folder).is_ok_and(|mut files| files.next().is_some()) {
        return Err(format!("{} has other files in it", folder.display()));
    }
    let parent = folder.parent().ok_or("this is not a folder for programs")?;
    fs::create_dir_all(parent).map_err(text)?;
    // Beside the folder, so that the files only need a new name at the end.
    let new = parent.join(format!(".apilage-setup-{}", std::process::id()));
    fs::create_dir(&new).map_err(text)?;
    let result = unpack(&mut package, &new, progress).and_then(|names| {
        fs::create_dir_all(folder).map_err(text)?;
        swap(&new, folder, &names, &old.unwrap_or_default())
    });
    // Only what was unpacked above is in it.
    let _ = fs::remove_dir_all(&new);
    result
}

fn unpack(
    package: &mut ZipArchive<impl Read + Seek>,
    to: &Path,
    progress: &dyn Fn(u32),
) -> Result<Vec<String>, String> {
    let total = size_of(package)?.max(1);
    let mut done = 0;
    let mut buffer = vec![0; 1 << 20];
    let mut names = Vec::new();
    for index in 0..package.len() {
        let mut file = package.by_index(index).map_err(text)?;
        let name = file.name().map_err(text)?.into_owned();
        if !is_plain(&name) {
            return Err(format!("the package is damaged: {name}"));
        }
        let mut target = fs::File::create_new(to.join(&name)).map_err(text)?;
        // Also checks the content against its checksum.
        loop {
            let count = file.read(&mut buffer).map_err(text)?;
            if count == 0 {
                break;
            }
            target.write_all(&buffer[..count]).map_err(text)?;
            done += count as u64;
            progress((done * 100 / total).min(100) as u32);
        }
        target.sync_all().map_err(text)?;
        names.push(name);
    }
    if !names.iter().any(|name| name == PROGRAM) {
        return Err("the package has no program in it".to_owned());
    }
    Ok(names)
}

fn swap(new: &Path, folder: &Path, names: &[String], old: &[String]) -> Result<(), String> {
    let aside = folder.join(OLD);
    // From the last update. Stays if that version is still running.
    clear(&aside);
    let mut steps = Steps::default();
    // Its own name, because the folder of the last update may still be in use.
    let aside = aside.join(std::process::id().to_string());
    fs::create_dir_all(&aside).map_err(text)?;
    for name in old {
        if folder.join(name).exists() {
            steps.rename(&folder.join(name), &aside.join(name))?;
        }
    }
    for name in names {
        if folder.join(name).exists() {
            return Err(format!("{name} is there already, and is not from here"));
        }
        steps.rename(&new.join(name), &folder.join(name))?;
    }
    let list = names.join("\n");
    fs::write(new.join(LIST), list).map_err(text)?;
    // Replaces the old list in one step.
    fs::rename(new.join(LIST), folder.join(LIST)).map_err(text)?;
    steps.complete = true;
    drop(steps);
    clear(&folder.join(OLD));
    Ok(())
}

/// Removes old versions. The folder is made here and has nothing else in it.
fn clear(old: &Path) {
    let is_link = fs::symlink_metadata(old).is_ok_and(|details| details.is_symlink());
    if !is_link {
        let _ = fs::remove_dir_all(old);
    }
}

/// Whether a program from this folder is running.
pub fn is_running(folder: &Path) -> bool {
    let names = installed(folder).unwrap_or_default();
    let mut programs = names.iter().filter(|name| name.ends_with(".exe"));
    programs.any(|name| {
        let path = folder.join(name);
        // Windows does not let anybody write to a running program (but would let them append).
        path.exists() && fs::OpenOptions::new().write(true).open(path).is_err()
    })
}

/// Removes exactly what was installed. Returns false if other files are left in the folder.
pub fn remove(folder: &Path) -> Result<bool, String> {
    let names = installed(folder).ok_or("APILAGEFile is not installed here")?;
    let old = folder.join(OLD);
    clear(&old);
    if is_running(folder) || old.exists() {
        return Err("APILAGEFile is running. Close it first.".to_owned());
    }
    for name in &names {
        match fs::remove_file(folder.join(name)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{name}: {error}"));
            }
            _ => {}
        }
    }
    fs::remove_file(folder.join(LIST)).map_err(text)?;
    // Works only if it is empty.
    Ok(fs::remove_dir(folder).is_ok())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn install(package: Cursor<Vec<u8>>, folder: &Path) -> Result<(), String> {
        super::install(package, folder, &|_| {})
    }

    #[test]
    fn the_package_is_described_and_progress_ends_at_100() {
        let root = tempfile::tempdir().unwrap();
        let content = "x".repeat(3 << 20);
        let files = [(PROGRAM, &content[..]), ("License.txt", "mine")];
        let (license, size) = describe(package(&files)).unwrap();
        assert_eq!((&license[..], size), ("mine", (3 << 20) + 4));
        let seen = std::cell::RefCell::new(Vec::new());
        let progress = |percent| seen.borrow_mut().push(percent);
        super::install(package(&files), &root.path().join("app"), &progress).unwrap();
        let seen = seen.into_inner();
        assert!(seen.is_sorted() && seen.last() == Some(&100), "{seen:?}");
        assert!(seen.len() > 2);
    }

    /// With something in front, like the setup program itself, and a digital signature behind.
    fn package(files: &[(&str, &str)]) -> Cursor<Vec<u8>> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            let options = SimpleFileOptions::default();
            writer.start_file(*name, options).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        let zip = writer.finish().unwrap().into_inner();
        Cursor::new([b"MZ program".to_vec(), zip, vec![7; 12_000]].concat())
    }

    fn names(folder: &Path) -> Vec<String> {
        let files = fs::read_dir(folder).unwrap();
        let mut names: Vec<String> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn installs_updates_and_removes_only_its_own_files() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Programs/APILAGEFile");
        install(package(&[(PROGRAM, "1"), ("gone.txt", "1")]), &folder).unwrap();
        assert_eq!(names(&folder), [PROGRAM, "gone.txt", LIST]);
        fs::write(folder.join("mine.txt"), "mine").unwrap();

        install(package(&[(PROGRAM, "2"), ("new.txt", "2")]), &folder).unwrap();
        assert_eq!(names(&folder), [PROGRAM, LIST, "mine.txt", "new.txt"]);
        assert_eq!(fs::read_to_string(folder.join(PROGRAM)).unwrap(), "2");
        assert_eq!(names(&root.path().join("Programs")), ["APILAGEFile"]);

        assert_eq!(remove(&folder), Ok(false));
        assert_eq!(names(&folder), ["mine.txt"]);
        assert!(remove(&folder).is_err());
        fs::remove_file(folder.join("mine.txt")).unwrap();
        install(package(&[(PROGRAM, "3")]), &folder).unwrap();
        assert_eq!(remove(&folder), Ok(true));
        assert!(!folder.exists());
    }

    #[test]
    fn a_failed_update_keeps_the_old_version() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("app");
        install(package(&[(PROGRAM, "1"), ("a.txt", "1")]), &folder).unwrap();
        // The user has a file with the name of a new one.
        fs::write(folder.join("b.txt"), "mine").unwrap();
        let new = [(PROGRAM, "2"), ("a.txt", "2"), ("b.txt", "2")];
        assert!(install(package(&new), &folder).is_err());
        for (name, content) in [(PROGRAM, "1"), ("a.txt", "1"), ("b.txt", "mine")] {
            assert_eq!(fs::read_to_string(folder.join(name)).unwrap(), content);
        }
        assert_eq!(installed(&folder).unwrap(), [PROGRAM, "a.txt"]);
        let mut damaged = package(&new).into_inner();
        let end = damaged.len() - 1;
        damaged.truncate(end - 30);
        assert!(install(Cursor::new(damaged), &folder).is_err());
        assert_eq!(fs::read_to_string(folder.join(PROGRAM)).unwrap(), "1");
    }

    #[test]
    fn other_places_and_foreign_folders_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("app");
        for bad in [r"..\x.txt", "a/b.txt", "C:x", LIST, "x.", ""] {
            let result = install(package(&[(PROGRAM, "1"), (bad, "1")]), &folder);
            assert!(result.is_err(), "{bad}");
        }
        assert!(!folder.join(PROGRAM).exists());
        let foreign = root.path().join("foreign");
        fs::create_dir(&foreign).unwrap();
        fs::write(foreign.join("letter.txt"), "mine").unwrap();
        assert!(install(package(&[(PROGRAM, "1")]), &foreign).is_err());
        // A list that was changed must not reach other folders.
        fs::write(foreign.join(LIST), "..\\app\\x").unwrap();
        assert!(remove(&foreign).is_err());
        assert_eq!(names(&foreign), [LIST, "letter.txt"]);
    }

    const CHILD: &str = "APILAGE_TEST_SETUP_CHILD";

    /// Runs only as a child of the test below, which ends it.
    #[test]
    fn waits_as_a_child() {
        if std::env::var_os(CHILD).is_some() {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }

    #[test]
    fn a_running_program_can_be_updated_but_not_removed() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("app");
        install(package(&[(PROGRAM, "1")]), &folder).unwrap();
        // This test program itself, which waits in the function above.
        fs::copy(std::env::current_exe().unwrap(), folder.join(PROGRAM)).unwrap();
        let mut program = std::process::Command::new(folder.join(PROGRAM))
            .args(["waits_as_a_child", "--test-threads=1"])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(is_running(&folder) && remove(&folder).is_err());
        install(package(&[(PROGRAM, "2")]), &folder).unwrap();
        assert_eq!(fs::read_to_string(folder.join(PROGRAM)).unwrap(), "2");
        // The old version is still running.
        assert!(remove(&folder).is_err() && folder.join(PROGRAM).exists());
        program.kill().unwrap();
        program.wait().unwrap();
        assert!(!is_running(&folder));
        assert_eq!(remove(&folder), Ok(true));
    }
}
