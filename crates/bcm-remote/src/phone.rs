// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Phones, cameras and players that are connected with a cable (MTP and PTP), through the part of
//! Windows for them ("Windows Portable Devices"). They have no paths, only items with an
//! identity, a name and a parent.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use crate::storage::{Give, Item, Kind, Storage, Take, split};
use crate::{Error, Result};

/// The device itself, for Windows.
const ROOT: &str = "DEVICE";

pub struct Found {
    pub id: String,
    pub item: Item,
}

/// What a device can do. The tests have one in memory.
pub trait Device: Send {
    fn children(&self, id: &str) -> Result<Vec<Found>>;
    fn read(&self, id: &str, take: Take) -> Result<()>;
    fn make_folder(&self, parent: &str, name: &str) -> Result<()>;
    /// Must leave nothing behind if it fails.
    fn write(&self, parent: &str, name: &str, size: u64, give: Give) -> Result<()>;
    /// Fails for a folder with something in it.
    fn delete(&self, id: &str) -> Result<()>;
    fn rename(&self, id: &str, name: &str) -> Result<()>;
}

pub struct Phone<D> {
    device: D,
    /// The identity of every path that was seen.
    known: HashMap<String, String>,
}

impl<D: Device> Phone<D> {
    pub fn new(device: D) -> Self {
        Self {
            device,
            known: HashMap::new(),
        }
    }

    /// The items with a name that is there once. The number of the others is given, too.
    fn look(&mut self, folder: &str, id: &str) -> Result<(Vec<Item>, usize)> {
        let found = self.device.children(id)?;
        let count = found.len();
        let mut names = HashSet::new();
        let mut items = Vec::new();
        for Found { id, item } in found {
            // Windows sees "a" and "A" as the same.
            let usable = crate::server::is_usable(&item.name);
            if usable && names.insert(item.name.to_lowercase()) {
                self.known.insert(join(folder, &item.name), id);
                items.push(item);
            }
        }
        let unusable = count - items.len();
        Ok((items, unusable))
    }

    fn id(&mut self, path: &str) -> Result<String> {
        let path = path.trim_end_matches('/');
        if path.is_empty() {
            return Ok(ROOT.to_owned());
        }
        if let Some(id) = self.known.get(path) {
            return Ok(id.clone());
        }
        let mut at = String::new();
        let mut id = ROOT.to_owned();
        for name in path.trim_start_matches('/').split('/') {
            let next = format!("{at}/{name}");
            if !self.known.contains_key(&next) {
                self.look(&at, &id)?;
            }
            id = self.known.get(&next).ok_or(Error::NotFound)?.clone();
            at = next;
        }
        Ok(id)
    }

    /// After a change, the paths below are no longer true.
    fn forget(&mut self, path: &str) {
        let below = format!("{path}/");
        self.known
            .retain(|known, _| known != path && !known.starts_with(&below));
    }

    /// The phone itself can have changed since an identity was seen.
    fn again<T>(
        &mut self,
        path: &str,
        mut work: impl FnMut(&mut Self, &str) -> Result<T>,
    ) -> Result<T> {
        let was_known = self.known.contains_key(path);
        let id = self.id(path)?;
        match work(self, &id) {
            Err(Error::NotFound) if was_known => {
                self.known.clear();
                let id = self.id(path)?;
                work(self, &id)
            }
            result => result,
        }
    }
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

fn at_top() -> Error {
    Error::Refused("open one of the storages of the device first".to_owned())
}

impl<D: Device> Storage for Phone<D> {
    fn is_broken(&self) -> bool {
        false
    }

    fn full_path(&mut self, path: &str) -> Result<String> {
        if path == "." {
            // Asks the device, to see whether it is still there.
            self.device.children(ROOT)?;
            return Ok("/".to_owned());
        }
        Ok(path.to_owned())
    }

    fn details(&mut self, path: &str) -> Result<Item> {
        let (folder, name) = split(path);
        if name.is_empty() {
            return Ok(Item::folder(name));
        }
        let folder = folder.to_owned();
        let (items, _) = self.again(&folder, |this, id| this.look(&folder, id))?;
        let found = items.into_iter().find(|item| item.name == name);
        found.ok_or(Error::NotFound)
    }

    fn list(&mut self, folder: &str) -> Result<(Vec<Item>, usize)> {
        let folder = folder.trim_end_matches('/').to_owned();
        // Also forgets what is no longer there.
        let id = self.id(&folder)?;
        self.forget(&folder);
        if !folder.is_empty() {
            self.known.insert(folder.clone(), id);
        }
        self.again(&folder, |this, id| this.look(&folder, id))
    }

    fn make_folder(&mut self, path: &str) -> Result<()> {
        let (folder, name) = split(path);
        if folder == "/" {
            return Err(at_top());
        }
        if self.details(path).is_ok() {
            return Err(Error::Refused("this name is there already".to_owned()));
        }
        self.again(folder, |this, id| this.device.make_folder(id, name))
    }

    fn remove_folder(&mut self, path: &str) -> Result<()> {
        if split(path).0 == "/" {
            return Err(at_top());
        }
        // Not every device refuses to delete a folder with something in it.
        let (items, unusable) = self.list(path)?;
        if !items.is_empty() || unusable > 0 {
            return Err(Error::Refused("the folder is not empty".to_owned()));
        }
        self.remove_file(path)
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        if split(path).0 == "/" {
            return Err(at_top());
        }
        let id = self.id(path)?;
        let result = self.device.delete(&id);
        self.forget(path);
        result
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        if split(from).0 == "/" {
            return Err(at_top());
        }
        if split(from).0 != split(to).0 {
            return Err(Error::Refused("it cannot move files".to_owned()));
        }
        let id = self.id(from)?;
        let result = self.device.rename(&id, split(to).1);
        self.forget(from);
        result
    }

    fn set_modified(&mut self, _: &str, _: SystemTime) -> Result<()> {
        Err(Error::Refused("it does not keep dates".to_owned()))
    }

    fn read(&mut self, path: &str, take: Take) -> Result<()> {
        let id = self.id(path)?;
        self.device.read(&id, take)
    }

    fn write(&mut self, path: &str, size: u64, give: Give) -> Result<()> {
        let (folder, name) = split(path);
        if folder == "/" {
            return Err(at_top());
        }
        let id = self.id(folder)?;
        self.device.write(&id, name, size, give)
    }

    fn is_whole(&self) -> bool {
        true
    }
}

/// Shown for things that are neither files nor folders.
pub fn kind_of(is_folder: bool) -> Kind {
    match is_folder {
        true => Kind::Folder,
        false => Kind::File,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::Client;
    use crate::storage::fill;

    /// Identity, parent, name, and content if it is a file. Identities change like on a phone
    /// that was unplugged.
    #[derive(Default)]
    struct Fake(RefCell<(u32, Vec<Thing>)>);

    struct Thing {
        id: u32,
        parent: String,
        name: String,
        content: Option<Vec<u8>>,
    }

    impl Fake {
        fn add(&self, parent: &str, name: &str, content: Option<Vec<u8>>) -> String {
            let (last, things) = &mut *self.0.borrow_mut();
            *last += 1;
            things.push(Thing {
                id: *last,
                parent: parent.to_owned(),
                name: name.to_owned(),
                content,
            });
            last.to_string()
        }

        fn with<T>(&self, id: &str, work: impl FnOnce(&mut Thing) -> T) -> Result<T> {
            let things = &mut self.0.borrow_mut().1;
            let mut all = things.iter_mut();
            let thing = all.find(|thing| thing.id.to_string() == id);
            thing.map(work).ok_or(Error::NotFound)
        }
    }

    impl Device for Fake {
        fn children(&self, id: &str) -> Result<Vec<Found>> {
            if id != ROOT {
                self.with(id, |_| ())?;
            }
            let things = &self.0.borrow().1;
            let inside = things.iter().filter(|thing| thing.parent == id);
            Ok(inside
                .map(|thing| Found {
                    id: thing.id.to_string(),
                    item: match &thing.content {
                        Some(content) => Item::file(&thing.name, content.len() as u64, None),
                        None => Item::folder(&thing.name),
                    },
                })
                .collect())
        }

        fn read(&self, id: &str, take: Take) -> Result<()> {
            let content = self.with(id, |thing| thing.content.clone())?;
            content.unwrap().chunks(1000).try_for_each(take)
        }

        fn make_folder(&self, parent: &str, name: &str) -> Result<()> {
            self.add(parent, name, None);
            Ok(())
        }

        fn write(&self, parent: &str, name: &str, size: u64, give: Give) -> Result<()> {
            let mut content = vec![0; size as usize];
            fill(give, &mut content)?;
            self.add(parent, name, Some(content));
            Ok(())
        }

        fn delete(&self, id: &str) -> Result<()> {
            self.with(id, |_| ())?;
            let things = &mut self.0.borrow_mut().1;
            things.retain(|thing| thing.id.to_string() != id);
            Ok(())
        }

        fn rename(&self, id: &str, name: &str) -> Result<()> {
            self.with(id, |thing| thing.name = name.to_owned())
        }
    }

    #[test]
    fn a_phone_is_used_like_a_folder() {
        let fake = Fake::default();
        let storage = fake.add(ROOT, "Internal storage", None);
        let pictures = fake.add(&storage, "DCIM", None);
        fake.add(&pictures, "1.jpg", Some(vec![7; 5000]));
        // Allowed on such devices, but not in Windows.
        fake.add(&pictures, "1.JPG", Some(vec![8; 10]));
        fake.add(&pictures, "a:b", Some(vec![]));
        let mut client = Client::new(Phone::new(fake));
        assert_eq!(client.full_path(".").unwrap(), "/");
        let place = "/Internal storage/DCIM";
        let (items, unusable) = client.list(place).unwrap();
        assert_eq!((items.len(), items[0].size, unusable), (1, 5000, 2));

        let guard = tempfile::tempdir().unwrap();
        let control = bcm_ops::Control::default();
        let source = format!("{place}/1.jpg");
        let to = guard.path();
        let done = crate::download(&mut client, &[source], to, &control).unwrap();
        assert_eq!(done.results, ["1.jpg"], "{done:?}");
        let copy = guard.path().join("1.jpg");
        assert_eq!(std::fs::read(&copy).unwrap(), [7; 5000]);
        let done = crate::upload(&mut client, &[copy], place, &control).unwrap();
        assert_eq!(
            (&done.results[..], done.undated),
            (&["1 (2).jpg".to_owned()][..], 1)
        );

        client.make_folder(&format!("{place}/new")).unwrap();
        assert!(client.make_folder(&format!("{place}/new")).is_err());
        client
            .rename(&format!("{place}/1 (2).jpg"), &format!("{place}/2.jpg"))
            .unwrap();
        assert!(client.exists(&format!("{place}/2.jpg")).unwrap());
        assert!(client.remove_folder(place).is_err());
        for top in ["/Internal storage", "/new"] {
            assert!(client.remove_folder(top).is_err() && client.make_folder(top).is_err());
        }
        let done = crate::delete(&mut client, &[format!("{place}/2.jpg")], &control).unwrap();
        assert_eq!((done.files, done.problems.len()), (1, 0), "{done:?}");
        assert!(matches!(client.list("/nothing"), Err(Error::NotFound)));
    }
}
