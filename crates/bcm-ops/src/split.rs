// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Splits a file into numbered parts and joins them again. The parts are named like those of
//! 7-Zip and HJSplit: `film.mp4.001`, `film.mp4.002` and so on.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use crate::Control;
use crate::hash::feed;
use crate::items::{move_to_free_name, part_name};

const MOST: u64 = 999;

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

/// Removes unfinished files again.
struct Unfinished(Vec<PathBuf>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn part(path: &Path, number: u64) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{number:03}"));
    name.into()
}

/// Writes the parts beside the file and reads them back. Returns their number, or `None` if it
/// was cancelled. The file itself stays.
pub fn split(path: &Path, size: u64, control: &Control) -> io::Result<Option<u64>> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let count = length.div_ceil(size.max(1));
    if size == 0 || count < 2 {
        return Err(bad("the file is not larger than one part"));
    }
    if count > MOST {
        return Err(bad(format!(
            "that would be {count} parts. At most {MOST} are possible"
        )));
    }
    if let Some(taken) = (1..=count)
        .map(|n| part(path, n))
        .find(|part| part.exists())
    {
        return Err(bad(format!("{} exists already", taken.display())));
    }
    let mut made = Unfinished(Vec::new());
    let mut before = blake3::Hasher::new();
    for number in 1..=count {
        let target = part(path, number);
        let mut to = File::create_new(&target)?;
        made.0.push(target);
        let done = feed(&mut (&mut file).take(size), control, |bytes| {
            before.update(bytes);
            to.write_all(bytes)
        })?;
        if done.is_none() {
            return Ok(None);
        }
        to.sync_all()?;
    }
    let mut after = blake3::Hasher::new();
    for path in &made.0 {
        // Counted once only, for the progress.
        let mut reader = BufReader::new(File::open(path)?);
        after.update_reader(&mut reader)?;
        if control.is_cancelled() {
            return Ok(None);
        }
    }
    if before.finalize() != after.finalize() {
        return Err(bad("the parts differ from the file after writing"));
    }
    made.0.clear();
    Ok(Some(count))
}

/// The file name without the number, if this is a first part.
pub fn first_part(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()?.strip_suffix(".001")
}

/// The highest number that a part of this file has in its folder.
fn last_part(whole: &Path) -> io::Result<u64> {
    let start = format!("{}.", whole.file_name().unwrap_or_default().display()).to_lowercase();
    let mut last = 0;
    for entry in fs::read_dir(whole.parent().unwrap_or(whole))? {
        let name = entry?.file_name().to_string_lossy().to_lowercase();
        let number = name.strip_prefix(&start).filter(|number| number.len() == 3);
        last = last.max(number.and_then(|n| n.parse().ok()).unwrap_or(0));
    }
    Ok(last)
}

/// Joins all parts that follow the first one into a new file beside them. A part that is
/// missing between others is an error. Nobody can tell whether more should follow the last one.
pub fn join(first: &Path, control: &Control) -> io::Result<Option<PathBuf>> {
    let name = first_part(first).ok_or_else(|| bad("select the part that ends with .001"))?;
    let folder = first.parent().unwrap_or(first);
    let whole = folder.join(name);
    let parts: Vec<PathBuf> = (1..=MOST)
        .map(|number| part(&whole, number))
        .take_while(|part| part.exists())
        .collect();
    let next = parts.len() as u64 + 1;
    if last_part(&whole)? > next {
        let missing = part(Path::new(name), next);
        return Err(bad(format!("{} is missing", missing.display())));
    }
    let temporary = folder.join(part_name('j'));
    let mut to = File::create_new(&temporary)?;
    let _unfinished = Unfinished(vec![temporary.clone()]);
    for path in parts {
        let done = feed(&mut File::open(path)?, control, |bytes| to.write_all(bytes))?;
        if done.is_none() {
            return Ok(None);
        }
    }
    to.sync_all()?;
    drop(to);
    let made = move_to_free_name(&temporary, folder, name.as_ref());
    Ok(Some(made.map_err(|error| bad(error.to_string()))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_join_to_the_same_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("ශ්‍රී.bin");
        let data: Vec<u8> = (0..250_000_u32).map(|n| (n % 251) as u8).collect();
        fs::write(&file, &data).unwrap();
        let none = Control::default();
        assert!(split(&file, 300_000, &none).is_err());
        assert!(split(&file, 100, &none).is_err());
        assert_eq!(split(&file, 100_000, &none).unwrap(), Some(3));
        assert_eq!(fs::metadata(part(&file, 3)).unwrap().len(), 50_000);
        // Existing parts are never replaced.
        assert!(split(&file, 100_000, &none).is_err());
        let joined = join(&part(&file, 1), &none).unwrap().unwrap();
        assert_eq!(joined, folder.path().join("ශ්‍රී (2).bin"));
        assert_eq!(fs::read(joined).unwrap(), data);
        assert!(join(&file, &none).is_err());
        let control = Control::default();
        control.cancel();
        assert_eq!(join(&part(&file, 1), &control).unwrap(), None);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 5);
    }

    #[test]
    fn two_files_of_one_folder_are_joined_at_the_same_time() {
        let folder = tempfile::tempdir().unwrap();
        let [one, two] = ["one", "two"].map(|name| folder.path().join(name));
        for (file, number) in [(&one, 1), (&one, 2), (&two, 1), (&two, 2)] {
            fs::write(part(file, number), "x").unwrap();
        }
        let control = Control::default();
        control.set_paused(true);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| join(&part(&one, 1), &control).unwrap());
            let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while control.bytes() == 0 && std::time::Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let second = join(&part(&two, 1), &Control::default());
            control.set_paused(false);
            assert_eq!(first.join().unwrap(), Some(one.clone()));
            assert_eq!(second.unwrap(), Some(two.clone()));
        });
    }

    #[test]
    fn a_missing_part_is_named_and_nothing_is_written() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("Film [1].mkv");
        for number in [1, 2, 4] {
            fs::write(part(&file, number), "x").unwrap();
        }
        fs::write(folder.path().join("film [1].mkv.txt"), "no part").unwrap();
        let none = Control::default();
        let error = join(&part(&file, 1), &none).unwrap_err();
        assert_eq!(error.to_string(), "Film [1].mkv.003 is missing");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 4);
        fs::write(part(&file, 3), "y").unwrap();
        let joined = join(&part(&file, 1), &none).unwrap().unwrap();
        assert_eq!(fs::read_to_string(joined).unwrap(), "xxyx");
    }
}
