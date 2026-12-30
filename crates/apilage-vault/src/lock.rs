// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! A locked file starts with our header and the length of the key part. Then follow two
//! complete `age` files: the secret key, encrypted with the password, and the packed items,
//! encrypted for that key. The recovery key is the secret key itself, so any `age` program
//! that knows these keys can open the second part without APILAGEFile.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use age::secrecy::{ExposeSecret as _, SecretString};
use age::{DecryptError, Decryptor, Encryptor, pq, scrypt};
use apilage_core::file_header;
use apilage_ops::items::{move_to_free_name, part_name};
use apilage_ops::win::Item;

use crate::pack::{self, Inside, Seen, damaged, display};
use crate::shred::{Shredded, shred_file};
use crate::{Control, Error, Result};

/// The file name ending of locked items.
pub const ENDING: &str = "apilagelock";
const VERSION: u32 = 1;
/// The key part has only a few hundred bytes. This stops a hostile file.
const LONGEST_KEY: u32 = 64 * 1024;

/// Every guess of a password costs 256 MB of memory and most of a second.
const WORK: u8 = if cfg!(test) { 8 } else { 18 };
/// A hostile file could ask for hours of work.
const MOST_WORK: u8 = 20;

#[derive(Clone)]
pub enum Key {
    Password(SecretString),
    Recovery(SecretString),
}

impl Key {
    pub fn password(text: &str) -> Self {
        Self::Password(text.to_owned().into())
    }

    /// People type it from paper, so spaces and small letters are fine.
    pub fn recovery(text: &str) -> Self {
        let text: String = text.split_whitespace().collect();
        Self::Recovery(text.to_uppercase().into())
    }
}

pub struct Locked {
    pub path: PathBuf,
    /// Opens the file without the password. It is shown once and stored nowhere.
    pub recovery: SecretString,
    pub originals: Originals,
}

/// The items that are in the locked file now, as they were when it was written.
#[derive(Clone, Debug)]
pub struct Originals(Vec<Seen>);

impl Originals {
    pub fn files(&self) -> usize {
        self.0.iter().filter(|item| !item.folder).count()
    }

    pub fn bytes(&self) -> u64 {
        self.0
            .iter()
            .filter(|item| !item.folder)
            .map(|item| item.identity.size)
            .sum()
    }
}

/// Unfinished work, which disappears unless it is renamed.
struct Part(PathBuf);

impl Part {
    fn new(folder: &Path) -> Self {
        Self(folder.join(part_name('v')))
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        // It has no links, because none are ever unpacked.
        let _ = if self.0.is_dir() {
            fs::remove_dir_all(&self.0)
        } else {
            fs::remove_file(&self.0)
        };
    }
}

/// Keeps a fingerprint of everything that passes.
struct Marked<T>(T, blake3::Hasher);

impl<T: Write> Write for Marked<T> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let written = self.0.write(data)?;
        self.1.update(&data[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl<T: Read> Read for Marked<T> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.0.read(buffer)?;
        self.1.update(&buffer[..read]);
        Ok(read)
    }
}

/// Encrypts a file or folder into a new file beside it. The new file is then opened again with
/// the password and with the recovery key, and compared. The originals stay until `remove`.
pub fn lock(source: &Path, password: &str, control: &Control) -> Result<Locked> {
    let (Some(folder), Some(name)) = (source.parent(), source.file_name()) else {
        return Err(Error::Refused("a whole drive cannot be locked".into()));
    };
    let items = pack::collect(source)?;
    let secret = pq::Identity::generate();
    let recovery = secret.to_string();
    let part = Part::new(folder);

    let mut out = BufWriter::with_capacity(1 << 20, File::create_new(&part.0)?);
    write_key(&secret, password, &mut out)?;
    let public = secret.to_public();
    let encryptor = Encryptor::with_recipients(std::iter::once(&public as &dyn age::Recipient))
        .map_err(|error| Error::Refused(error.to_string()))?;
    let mut writer = Marked(encryptor.wrap_output(&mut out)?, blake3::Hasher::new());
    // Encryption works in small pieces, so many small writes would be slow.
    let mut buffered = BufWriter::with_capacity(1 << 18, &mut writer);
    pack::pack(&items, &mut buffered, control)?;
    buffered.flush()?;
    drop(buffered);
    let written = writer.1.finalize();
    writer.0.finish()?;
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);

    // Both keys must open it. They lead to the same data, so reading that once is enough.
    open(File::open(&part.0)?, &Key::Recovery(recovery.clone()))?;
    let reader = open(File::open(&part.0)?, &Key::password(password))?;
    let mut reader = Marked(reader, blake3::Hasher::new());
    pack::check(&mut reader, control)?;
    if reader.1.finalize() != written {
        return Err(Error::Damaged("the check after writing failed".into()));
    }
    let mut target = name.to_owned();
    target.push(format!(".{ENDING}"));
    let path = move_to_free_name(&part.0, folder, &target)
        .map_err(|error| Error::Refused(error.to_string()))?;
    Ok(Locked {
        path,
        recovery,
        originals: Originals(items),
    })
}

fn write_key(secret: &pq::Identity, password: &str, out: &mut impl Write) -> Result<()> {
    let mut recipient = scrypt::Recipient::new(password.to_owned().into());
    recipient.set_work_factor(WORK);
    let key = age::encrypt(&recipient, secret.to_string().expose_secret().as_bytes())
        .map_err(|error| Error::Refused(error.to_string()))?;
    out.write_all(&file_header::encode(VERSION))?;
    out.write_all(&(key.len() as u32).to_le_bytes())?;
    out.write_all(&key)?;
    Ok(())
}

type Input = BufReader<File>;

/// Finds the secret key. The file is then at the start of the encrypted items.
fn secret(file: &mut Input, key: &Key) -> Result<pq::Identity> {
    let mut header = [0; file_header::LEN + 4];
    file.read_exact(&mut header).map_err(damaged)?;
    match file_header::decode(&header) {
        Some(VERSION) => {}
        Some(_) => {
            return Err(Error::Refused(
                "a newer version of APILAGEFile made this file".into(),
            ));
        }
        None => return Err(Error::Refused("this is not a locked file".into())),
    }
    let mut length = [0; 4];
    length.copy_from_slice(&header[file_header::LEN..]);
    let length = u32::from_le_bytes(length);
    if length > LONGEST_KEY {
        return Err(Error::Damaged("the key part is too long".into()));
    }
    let mut encrypted = vec![0; length as usize];
    file.read_exact(&mut encrypted).map_err(damaged)?;
    let text = match key {
        Key::Recovery(text) => text.clone(),
        Key::Password(password) => {
            let mut identity = scrypt::Identity::new(password.clone());
            identity.set_max_work_factor(MOST_WORK);
            let bytes = age::decrypt(&identity, &encrypted).map_err(explain)?;
            let text = String::from_utf8(bytes);
            text.map_err(|_| Error::Damaged("the key is not text".into()))?
                .into()
        }
    };
    text.expose_secret().parse().map_err(|_| Error::WrongKey)
}

fn explain(error: DecryptError) -> Error {
    match error {
        DecryptError::NoMatchingKeys
        | DecryptError::DecryptionFailed
        | DecryptError::KeyDecryptionFailed => Error::WrongKey,
        DecryptError::Io(error) => damaged(error),
        error => Error::Damaged(error.to_string()),
    }
}

fn open(file: File, key: &Key) -> Result<impl Read + use<>> {
    let mut file = BufReader::with_capacity(1 << 20, file);
    let secret = secret(&mut file, key)?;
    decrypt(file, &secret)
}

fn decrypt(file: Input, secret: &pq::Identity) -> Result<impl Read + use<>> {
    let decryptor = Decryptor::new_buffered(file).map_err(explain)?;
    let identities = std::iter::once(secret as &dyn age::Identity);
    let reader = decryptor.decrypt(identities).map_err(explain)?;
    Ok(BufReader::with_capacity(1 << 18, reader))
}

#[derive(Debug)]
pub struct Unlocked {
    pub path: PathBuf,
    pub files: u64,
    pub bytes: u64,
    /// Details that could not be restored.
    pub problems: Vec<String>,
}

/// Writes the items into a folder, under a free name. The locked file stays.
pub fn unlock(path: &Path, key: &Key, folder: &Path, control: &Control) -> Result<Unlocked> {
    write_items(&mut open(File::open(path)?, key)?, None, folder, control)
}

fn write_items(
    reader: &mut impl Read,
    only: Option<&Path>,
    folder: &Path,
    control: &Control,
) -> Result<Unlocked> {
    let part = Part::new(folder);
    fs::create_dir(&part.0)?;
    let done = pack::unpack(reader, only, &part.0, control)?;
    let ready = part.0.join(&done.name);
    let path = move_to_free_name(&ready, folder, &done.name)
        .map_err(|error| Error::Refused(error.to_string()))?;
    Ok(Unlocked {
        path,
        files: done.files,
        bytes: done.bytes,
        problems: done.problems,
    })
}

/// A locked file that the user looks into. Its contents are only read into memory. The key is
/// kept until this is dropped, so the password is needed once.
pub struct Opened {
    path: PathBuf,
    key: Key,
    pub items: Vec<Inside>,
}

impl Opened {
    pub fn look(path: &Path, key: &Key, control: &Control) -> Result<Self> {
        let mut file = BufReader::with_capacity(1 << 20, File::open(path)?);
        let secret = secret(&mut file, key)?;
        let items = pack::list(&mut decrypt(file, &secret)?, control)?;
        Ok(Self {
            path: path.to_owned(),
            key: Key::Recovery(secret.to_string()),
            items,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn reader(&self) -> Result<impl Read + use<>> {
        open(File::open(&self.path)?, &self.key)
    }

    /// The start of one file, in memory.
    pub fn read(&self, item: &Path, most: u64, control: &Control) -> Result<Vec<u8>> {
        pack::read(&mut self.reader()?, item, most, control)
    }

    /// Writes one item, with everything in it, into a folder under a free name.
    pub fn take_out(&self, item: &Path, folder: &Path, control: &Control) -> Result<Unlocked> {
        write_items(&mut self.reader()?, Some(item), folder, control)
    }
}

/// Writes a new version of the locked file with another password. The recovery key stays valid.
pub fn change_password(path: &Path, key: &Key, password: &str, control: &Control) -> Result<()> {
    let folder = path.parent().unwrap_or(path);
    let before = Item::look(path)?.identity;
    let mut file = BufReader::with_capacity(1 << 20, File::open(path)?);
    let secret = secret(&mut file, key)?;
    let part = Part::new(folder);
    let mut out = BufWriter::with_capacity(1 << 20, File::create_new(&part.0)?);
    write_key(&secret, password, &mut out)?;
    let mut buffer = vec![0; 1 << 18];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        out.write_all(&buffer[..read])?;
        if !control.advance(read as u64) {
            return Err(Error::Cancelled);
        }
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);
    // The whole new file is read with the new password before the old one goes.
    pack::check(
        &mut open(File::open(&part.0)?, &Key::password(password))?,
        control,
    )?;
    drop(file);
    let now = Item::look(path)?.identity;
    if now != before {
        return Err(Error::Refused("another program changed the file".into()));
    }
    apilage_ops::win::replace(path, &part.0)?;
    Ok(())
}

/// Removes the originals after locking. Items that changed since then, and items that were
/// added, stay. Call this only when the user has the recovery key and agreed.
pub fn remove(originals: &Originals, overwrite: bool, control: &Control) -> Shredded {
    let mut done = Shredded::default();
    // Contents before their folders.
    for seen in originals.0.iter().rev() {
        if control.is_cancelled() {
            done.cancelled = true;
            break;
        }
        let problem = match Item::open(&seen.path) {
            Err(error) => Some(error.message()),
            Ok(item) if seen.folder => item.delete().err().map(|error| error.message()),
            Ok(item) if item.identity != seen.identity => {
                Some("changed after locking, so it stays".to_owned())
            }
            Ok(item) if overwrite => {
                drop(item);
                match shred_file(&seen.path, control) {
                    Ok(note) => {
                        done.files += 1;
                        note
                    }
                    Err(error) => Some(error.to_string()),
                }
            }
            Ok(item) => match item.delete() {
                Ok(()) => {
                    done.files += 1;
                    None
                }
                Err(error) => Some(error.message()),
            },
        };
        if let Some(problem) = problem {
            done.problems
                .push(format!("{}: {problem}", display(&seen.path)));
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::MetadataExt as _;

    use apilage_core::old_name;
    use tempfile::TempDir;

    use super::*;

    fn sample() -> (TempDir, PathBuf) {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path().join("රහස් folder");
        fs::create_dir_all(root.join("deep/empty")).unwrap();
        fs::write(root.join("secret.txt"), "my secret text").unwrap();
        fs::write(root.join("secret.txt:Zone.Identifier"), "[ZoneTransfer]").unwrap();
        fs::write(root.join("deep/large.bin"), vec![7; 1_000_000]).unwrap();
        fs::write(root.join("deep/nothing"), "").unwrap();
        // A hidden, read-only file.
        apilage_ops::win::set_attributes(&root.join("deep/nothing"), 3).unwrap();
        (guard, root)
    }

    fn describe(root: &Path) -> Vec<(PathBuf, u32, u64, u64, Vec<u8>)> {
        let mut all = Vec::new();
        for item in pack::collect(root).unwrap() {
            let data = fs::metadata(&item.path).unwrap();
            let text = if item.folder {
                Vec::new()
            } else {
                fs::read(&item.path).unwrap()
            };
            let relative = item.path.strip_prefix(pack::long(root).unwrap()).unwrap();
            all.push((
                relative.to_owned(),
                data.file_attributes(),
                data.creation_time(),
                data.last_write_time(),
                text,
            ));
        }
        all
    }

    #[test]
    fn a_folder_is_locked_removed_and_restored_exactly() {
        let (guard, root) = sample();
        let before = describe(&root);
        let none = Control::default();
        let locked = lock(&root, "correct horse", &none).unwrap();
        assert_eq!(locked.path, guard.path().join("රහස් folder.apilagelock"));
        assert_eq!(locked.originals.files(), 3);
        let bytes = fs::read(&locked.path).unwrap();
        for hidden in ["my secret", "secret.txt", "s\0e\0c\0r\0e\0t"] {
            let hidden = hidden.as_bytes();
            assert!(!bytes.windows(hidden.len()).any(|part| part == hidden));
        }
        // A file that came later stays, and so does its folder.
        fs::write(root.join("deep/later.txt"), "later").unwrap();
        let removed = remove(&locked.originals, true, &none);
        assert_eq!(
            (removed.files, removed.problems.len()),
            (3, 2),
            "{removed:?}"
        );
        assert!(root.join("deep/later.txt").exists() && !root.join("secret.txt").exists());
        fs::remove_dir_all(&root).unwrap();

        let key = Key::recovery(&locked.recovery.expose_secret().to_lowercase());
        for key in [Key::password("correct horse"), key] {
            let unlocked = unlock(&locked.path, &key, guard.path(), &none).unwrap();
            assert_eq!(unlocked.path, root);
            assert!(unlocked.problems.is_empty(), "{:?}", unlocked.problems);
            assert_eq!(describe(&root), before);
            let mark = fs::read_to_string(root.join("secret.txt:Zone.Identifier")).unwrap();
            assert_eq!(mark, "[ZoneTransfer]");
            apilage_ops::win::set_attributes(&root.join("deep/nothing"), 128).unwrap();
            fs::remove_dir_all(&root).unwrap();
        }
        let wrong = unlock(
            &locked.path,
            &Key::password("Correct horse"),
            guard.path(),
            &none,
        );
        assert!(matches!(wrong, Err(Error::WrongKey)));
        let wrong = unlock(
            &locked.path,
            &Key::recovery("AGE-SECRET"),
            guard.path(),
            &none,
        );
        assert!(matches!(wrong, Err(Error::WrongKey)));
        // Failed tries leave nothing behind.
        assert_eq!(fs::read_dir(guard.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_of_the_version_with_the_old_name_still_opens() {
        let (guard, root) = sample();
        let none = Control::default();
        let locked = lock(&root, "correct horse", &none).unwrap();
        let mut bytes = fs::read(&locked.path).unwrap();
        bytes[..4].copy_from_slice(&old_name::MAGIC);
        let old = locked.path.with_extension(old_name::LOCKED);
        fs::write(&old, bytes).unwrap();
        let out = guard.path().join("out");
        fs::create_dir(&out).unwrap();
        let unlocked = unlock(&old, &Key::password("correct horse"), &out, &none).unwrap();
        assert_eq!(describe(&unlocked.path), describe(&root));
        for folder in [root, unlocked.path] {
            apilage_ops::win::set_attributes(&folder.join("deep/nothing"), 128).unwrap();
        }
    }

    #[test]
    fn every_change_and_every_cut_is_noticed() {
        let (guard, root) = sample();
        let none = Control::default();
        let locked = lock(&root, "p", &none).unwrap();
        let good = fs::read(&locked.path).unwrap();
        let out = guard.path().join("out");
        fs::create_dir(&out).unwrap();
        let copy = guard.path().join("copy.apilagelock");
        // The untouched file opens, so the failures below come from the changes.
        fs::write(&copy, &good).unwrap();
        let whole = unlock(&copy, &Key::password("p"), &out, &none).unwrap();
        apilage_ops::win::set_attributes(&whole.path.join("deep/nothing"), 128).unwrap();
        fs::remove_dir_all(whole.path).unwrap();
        // More of the start, where the keys are, and some of the rest.
        let places = (0..700)
            .step_by(29)
            .chain((0..good.len()).step_by(good.len() / 14));
        for at in places.chain([good.len() - 1]) {
            let mut bad = good.clone();
            bad[at] ^= 1;
            fs::write(&copy, &bad).unwrap();
            assert!(
                unlock(&copy, &Key::password("p"), &out, &none).is_err(),
                "byte {at}"
            );
            fs::write(&copy, &good[..at]).unwrap();
            assert!(
                unlock(&copy, &Key::password("p"), &out, &none).is_err(),
                "cut {at}"
            );
        }
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    }

    #[test]
    fn the_password_can_be_changed_with_the_recovery_key() {
        let (guard, root) = sample();
        let none = Control::default();
        let locked = lock(&root.join("secret.txt"), "old", &none).unwrap();
        let recovery = Key::Recovery(locked.recovery);
        change_password(&locked.path, &recovery, "new", &none).unwrap();
        let old = unlock(&locked.path, &Key::password("old"), guard.path(), &none);
        assert!(matches!(old, Err(Error::WrongKey)));
        for key in [Key::password("new"), recovery] {
            let unlocked = unlock(&locked.path, &key, guard.path(), &none).unwrap();
            assert_eq!(fs::read_to_string(unlocked.path).unwrap(), "my secret text");
        }
    }

    #[test]
    fn single_items_are_read_and_taken_out() {
        let (guard, root) = sample();
        let none = Control::default();
        let before = describe(&root);
        let locked = lock(&root, "p", &none).unwrap();
        fs::write(root.join("deep/large.bin"), "changed later").unwrap();
        let wrong = Opened::look(&locked.path, &Key::password("q"), &none);
        assert!(matches!(wrong, Err(Error::WrongKey)));
        let opened = Opened::look(&locked.path, &Key::password("p"), &none).unwrap();
        let top = Path::new("රහස් folder");
        let find = |name: &str| opened.items.iter().find(|item| item.path == top.join(name));
        assert_eq!(opened.items.len(), 6);
        assert_eq!(find("deep/large.bin").unwrap().size, 1_000_000);
        assert!(find("deep/empty").unwrap().folder);
        let text = opened.read(&top.join("secret.txt"), 9, &none).unwrap();
        assert_eq!(text, b"my secret");
        for missing in ["deep", "other.txt"] {
            let result = opened.read(&top.join(missing), 9, &none);
            assert!(matches!(result, Err(Error::Refused(_))), "{missing}");
        }
        // Looking writes nothing.
        assert_eq!(fs::read_dir(guard.path()).unwrap().count(), 2);

        let out = guard.path().join("out");
        fs::create_dir(&out).unwrap();
        let take = |name: &str| opened.take_out(&top.join(name), &out, &none);
        let file = take("secret.txt").unwrap();
        assert_eq!((file.path.clone(), file.files), (out.join("secret.txt"), 1));
        let mark = fs::read_to_string(out.join("secret.txt:Zone.Identifier")).unwrap();
        assert_eq!(mark, "[ZoneTransfer]");
        let deep = take("deep").unwrap();
        assert_eq!((deep.path.clone(), deep.files), (out.join("deep"), 2));
        let part: Vec<_> = before
            .iter()
            .filter_map(|(path, a, c, m, text)| {
                let path = path.strip_prefix("deep").ok()?.to_owned();
                Some((path, *a, *c, *m, text.clone()))
            })
            .collect();
        assert_eq!(describe(&out.join("deep")), part);
        assert!(matches!(take("sec"), Err(Error::Refused(_))));
        // A second time gets a free name, and nothing else is left.
        assert_ne!(take("secret.txt").unwrap().path, file.path);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
        apilage_ops::win::set_attributes(&out.join("deep/nothing"), 128).unwrap();
    }

    #[test]
    fn changed_and_busy_files_stay() {
        let (_guard, root) = sample();
        let none = Control::default();
        let locked = lock(&root, "p", &none).unwrap();
        fs::write(root.join("secret.txt"), "newer text").unwrap();
        let removed = remove(&locked.originals, true, &none);
        assert_eq!(
            fs::read_to_string(root.join("secret.txt")).unwrap(),
            "newer text"
        );
        assert_eq!(removed.files, 2);
        // A file that another program writes cannot be locked.
        let _busy = File::options()
            .append(true)
            .open(root.join("secret.txt"))
            .unwrap();
        assert!(matches!(lock(&root, "p", &none), Err(Error::Refused(_))));
        let stop = Control::default();
        stop.cancel();
        drop(_busy);
        assert!(matches!(lock(&root, "p", &stop), Err(Error::Cancelled)));
        let left: Vec<_> = fs::read_dir(root.parent().unwrap()).unwrap().collect();
        assert_eq!(left.len(), 2, "{left:?}");
    }
}
