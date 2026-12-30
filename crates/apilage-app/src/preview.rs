// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The preview pane, the quick preview and the thumbnails. The work is done in `picture`.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apilage_core::command::Command;
use apilage_core::settings::{FileIcons, ViewMode};
use apilage_fs::entry::{CloudState, Entry};
use apilage_fs::listing::Cancel;
use apilage_fs::shares::is_server;
use apilage_fs::{places, walk};
use apilage_ops::sizes::total;
use apilage_shell_host::{Request, Response};
use gpui::{
    AnyElement, App, ClipboardItem, Context, FontWeight, ImageSource, ObjectFit, Pixels,
    RenderImage, Role, SharedString, UniformListScrollHandle, Window, div, img, prelude::*, px,
    relative, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::scroll::ScrollableElement;
use gpui_component::text::TextView;
use gpui_component::tooltip::Tooltip;

use crate::browser::{Browser, Overlay, WAIT, lock};
use crate::context::menu_client;
use crate::direction::Directed as _;
use crate::format;
use crate::history::Shell;
use crate::home::is_page;
use crate::language::tr;
use crate::motion::{self, CALM};
use crate::operations::items_text;
use crate::picture::{self, Content, Key, Studio, Want, Way};
use crate::remote::is_remote;
use crate::signal::Signal;
use crate::tab::{LoadState, Pick};
use crate::ui::{button, command_icon, icon};
use crate::{sizes, symbols};

/// The selection has to stay for a moment, so that moving through a list reads nothing.
const REST: Duration = Duration::from_millis(70);
/// A folder has to stay for longer until it is added up, because that keeps the disk busy.
const STAY: Duration = Duration::from_millis(500);
/// Larger than the pane, for the quick preview and for screens with a high resolution.
const LARGEST: u32 = 1920;
/// Thumbnails and icons that are kept, and how much memory they may take.
const KEPT: usize = 2000;
const MOST_BYTES: usize = 128 << 20;
/// Those that were used last stay in any case, because they can be on the screen.
const ALWAYS: usize = 200;
/// Decoding a larger picture takes longer than asking Windows.
const LARGE: u64 = 150_000;

pub struct Preview {
    key: Option<Key>,
    page: u32,
    content: Content,
    /// Changes with every load, so results of an older one are ignored.
    generation: u64,
    shell: Shell,
    scroll: UniformListScrollHandle,
    pub known: Known,
    /// Stops the work for the item before.
    cancel: Cancel,
    /// The folder that is open, while nothing in it is selected.
    folder: Option<Entry>,
    /// Of the item that is shown, if the user asked for it.
    download: Option<Download>,
    /// The file that was downloaded that way last, as it is known afterwards.
    downloaded: Option<Key>,
}

/// Ends when it is dropped, at the latest after the part that is being read.
struct Download {
    cancel: Cancel,
    /// Bytes.
    done: Arc<AtomicU64>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Preview {
    pub fn new() -> Self {
        Self {
            key: None,
            page: 0,
            content: Content::Empty,
            generation: 0,
            shell: Arc::new(Mutex::new(menu_client())),
            scroll: UniformListScrollHandle::new(),
            known: Known::default(),
            cancel: Cancel::default(),
            folder: None,
            download: None,
            downloaded: None,
        }
    }

    /// Whether this is the file that was just downloaded, and the list does not know it yet.
    fn has_downloaded(&self, key: &Key) -> bool {
        let known = self.downloaded.as_ref();
        key.online && known.is_some_and(|known| *known == key.clone().after_download())
    }

    #[cfg(test)]
    pub fn content(&self) -> &Content {
        &self.content
    }

    #[cfg(test)]
    pub fn folder(&self) -> Option<&Entry> {
        self.folder.as_ref()
    }
}

/// What was found out about the selected item, for the list of details.
#[derive(Default)]
pub struct Known {
    /// Names and values from Windows, in its language.
    facts: Vec<(SharedString, SharedString)>,
    /// The number of files and folders directly in a folder.
    pub inside: Option<(usize, usize)>,
    /// The size of a folder with everything in it.
    pub size: Option<u64>,
}

enum News {
    Content(Content),
    Facts(Vec<(SharedString, SharedString)>),
    Inside(usize, usize),
    Size(u64),
    /// The times and attributes of the open folder.
    Folder(Entry),
}

/// Reads everything about one item, the quickest first. Runs on its own thread, because a
/// share can hang and a document can take long.
struct Look {
    key: Key,
    entry: Entry,
    page: u32,
    /// Another page of the same document needs no new details.
    details: bool,
    /// Adding up a folder on a server would take long and load the network.
    network: bool,
    /// It is the folder that is open, and not an item in it.
    is_open: bool,
    shell: Shell,
    cancel: Cancel,
}

impl Look {
    fn run(self, tell: &Sender<News>, ready: &Signal) {
        let path = &self.key.path;
        // The receiver is gone if something else was selected meanwhile.
        let say = |news| {
            let heard = tell.send(news).is_ok();
            ready.ring();
            heard && !self.cancel.is_cancelled()
        };
        if self.is_open {
            match Entry::of_folder(path) {
                Ok(folder) => {
                    let name = self.entry.name.clone();
                    if !say(News::Folder(Entry { name, ..folder })) {
                        return;
                    }
                }
                Err(error) => tracing::debug!("the open folder: {error}"),
            }
        }
        if self.entry.is_dir() {
            let Ok(entries) = walk::read_until(path, &self.cancel) else {
                return;
            };
            let folders = entries.iter().filter(|entry| entry.is_dir()).count();
            if !say(News::Inside(entries.len() - folders, folders)) || self.network {
                return;
            }
            // Opening a drive must not read all of it.
            if self.is_open && path.parent().is_none() {
                return;
            }
            if !self.stays() {
                return;
            }
            if let Some(size) = total(path, 2, || self.cancel.is_cancelled()) {
                say(News::Size(size));
            }
            return;
        }
        let read = std::panic::AssertUnwindSafe(|| {
            picture::preview(path, &self.entry, self.page, LARGEST, &self.shell)
        });
        let damaged = |_| Content::Note("This file is damaged.".to_owned());
        let content = std::panic::catch_unwind(read).unwrap_or_else(damaged);
        if !say(News::Content(content)) || !self.details {
            return;
        }
        let mut facts = Vec::new();
        let request = Request::Facts(path.clone());
        let result = lock(&self.shell).call(&request, |answer| {
            if let Response::Fact(name, value) = answer {
                facts.push((name.into(), value.into()));
            }
        });
        // Without them, the pane still shows what the list of files knows.
        if let Err(error) = result {
            tracing::debug!("details: {error}");
        }
        say(News::Facts(facts));
    }

    /// Waits a little. Returns false if something else is shown then.
    fn stays(&self) -> bool {
        const STEPS: u32 = 20;
        (0..STEPS).all(|_| {
            std::thread::sleep(STAY / STEPS);
            !self.cancel.is_cancelled()
        })
    }
}

enum Slot {
    Waiting,
    None,
    Ready(Picture),
}

/// A finished thumbnail.
#[derive(Clone)]
pub struct Picture {
    image: Arc<RenderImage>,
    /// When it took the place of the icon.
    since: Instant,
}

impl Slot {
    fn bytes(&self) -> usize {
        match self {
            Self::Ready(picture) => picture.image.as_bytes(0).map_or(0, <[u8]>::len),
            Self::Waiting | Self::None => 0,
        }
    }
}

/// All thumbnails, with the time each was last on the screen.
pub struct Thumbnails {
    slots: HashMap<Key, (Slot, u64)>,
    now: u64,
    waiting: usize,
    local: Studio,
    /// A share that hangs must not hold up the local drives.
    network: Studio,
    /// Rings when one is finished.
    ready: Signal,
    following: bool,
    frame: u64,
}

impl Thumbnails {
    pub fn new() -> Self {
        let ready = Signal::default();
        Self {
            slots: HashMap::new(),
            now: 0,
            waiting: 0,
            local: Studio::new(4, ready.clone()),
            network: Studio::new(1, ready.clone()),
            ready,
            following: false,
            frame: 0,
        }
    }

    /// The thumbnail, if it is ready. Orders it otherwise.
    fn get(&mut self, key: Key, way: Way, network: bool) -> Option<Picture> {
        self.now += 1;
        if let Some((slot, used)) = self.slots.get_mut(&key) {
            *used = self.now;
            return match slot {
                Slot::Ready(picture) => Some(picture.clone()),
                Slot::Waiting | Slot::None => None,
            };
        }
        self.slots.insert(key.clone(), (Slot::Waiting, self.now));
        self.waiting += 1;
        let studio = match network {
            true => &mut self.network,
            false => &mut self.local,
        };
        studio.order(Want {
            windows_first: !network && key.size > LARGE,
            frame: self.frame,
            key,
            way,
        });
        None
    }

    /// Takes over finished ones. Returns whether there are any, and the pictures to release.
    fn collect(&mut self, now: Instant) -> (bool, Vec<Arc<RenderImage>>) {
        let mut news = false;
        for studio in [&self.local, &self.network] {
            let (done, dropped) = studio.collect();
            self.waiting -= done.len() + dropped.len();
            news |= !done.is_empty() || !dropped.is_empty();
            for (key, picture) in done {
                if let Some((slot, _)) = self.slots.get_mut(&key) {
                    *slot = picture.map_or(Slot::None, |image| {
                        Slot::Ready(Picture { image, since: now })
                    });
                }
            }
            // Ordered again if they are still on the screen.
            for key in dropped {
                self.slots.remove(&key);
            }
        }
        let mut unused = Vec::new();
        let bytes: usize = self.slots.values().map(|(slot, _)| slot.bytes()).sum();
        if self.slots.len() > KEPT + KEPT / 4 || bytes > MOST_BYTES + MOST_BYTES / 4 {
            let finished = self.slots.iter();
            let finished = finished.filter(|(_, (slot, _))| !matches!(slot, Slot::Waiting));
            let mut ages: Vec<(u64, usize, Key)> = finished
                .map(|(key, (slot, used))| (*used, slot.bytes(), key.clone()))
                .collect();
            ages.sort_unstable_by_key(|(used, ..)| std::cmp::Reverse(*used));
            let mut kept = 0;
            for (at, (_, bytes, key)) in ages.into_iter().enumerate() {
                kept += bytes;
                if at < ALWAYS || (at < KEPT && kept <= MOST_BYTES) {
                    continue;
                }
                if let Some((Slot::Ready(picture), _)) = self.slots.remove(&key) {
                    unused.push(picture.image);
                }
            }
        }
        (news, unused)
    }

    /// Asks for the icons of programs again, and for all pictures that were missing. Windows can
    /// have stored some since then. Returns the pictures to release.
    fn forget_programs(&mut self) -> Vec<Arc<RenderImage>> {
        let done = |key: &Key, slot: &Slot| match slot {
            Slot::Waiting => false,
            Slot::None => true,
            Slot::Ready(_) => key.is_type(),
        };
        let old = self.slots.extract_if(|key, (slot, _)| done(key, slot));
        old.filter_map(|(_, (slot, _))| match slot {
            Slot::Ready(picture) => Some(picture.image),
            _ => None,
        })
        .collect()
    }
}

/// There can be a picture of it. `picture::way` says how to get it without a download.
fn has_content(entry: &Entry) -> bool {
    !entry.is_dir() && !entry.is_link() && entry.size > 0
}

impl Browser {
    /// The picture of a file in the grid, if it is ready.
    pub fn thumbnail(&self, folder: &Path, entry: &Entry, size: f32) -> Option<Picture> {
        // Sharp on a screen with twice the points, up to a size that is still quick to make.
        let pixels = match size as u32 {
            ..=96 => picture::THUMBNAIL_SIZE,
            97..=160 => 320,
            _ => 512,
        };
        let shown = self.settings.show_thumbnails;
        shown.then(|| self.picture_of(folder, entry, pixels))?
    }

    fn picture_of(&self, folder: &Path, entry: &Entry, pixels: u32) -> Option<Picture> {
        // Windows knows nothing about files on a server that only this program reaches.
        if !has_content(entry) || is_remote(folder) || self.archive_at(folder).is_some() {
            return None;
        }
        let way = picture::way(entry);
        if matches!(way, Way::Markdown | Way::Text | Way::Unknown) {
            return None;
        }
        let network = places::is_network(folder, &self.drives);
        let key = Key::new(folder, entry).sized(pixels);
        self.thumbnails.borrow_mut().get(key, way, network)
    }

    /// The icon of the program that opens this file, if it is ready. Reads no file.
    fn program_icon(&self, entry: &Entry, pixels: u32) -> Option<Picture> {
        // Programs and shortcuts are not opened by another program.
        if entry.is_dir() || picture::way(entry) == Way::Icon {
            return None;
        }
        let ending = entry.extension()?.to_string_lossy();
        let key = Key::of_type(&ending).sized(pixels);
        self.thumbnails.borrow_mut().get(key, Way::Program, false)
    }

    /// As if Windows had answered. Tests have no shell host.
    #[cfg(test)]
    pub fn set_program_icon(&self, ending: &str, pixels: u32) {
        let image = picture::render_image(8, 8, vec![255; 8 * 8 * 4]).unwrap();
        let key = Key::of_type(ending).sized(pixels);
        let mut thumbnails = self.thumbnails.borrow_mut();
        let since = Instant::now();
        let picture = Slot::Ready(Picture { image, since });
        thumbnails.slots.insert(key, (picture, u64::MAX));
    }

    pub fn forget_program_icons(&mut self) {
        let old = self.thumbnails.get_mut().forget_programs();
        self.unused_images.extend(old);
    }

    /// The icon of a file or folder in any list, as the settings want it. Until the icon of
    /// the program is ready, and where there is none, the drawn picture stands there.
    pub fn item_symbol(&self, folder: &Path, entry: &Entry, size: f32) -> AnyElement {
        match self.windows_symbol(folder, entry, size) {
            Some(picture) => img(ImageSource::Render(picture.image))
                .debug_selector(|| format!("program-{}", entry.name.to_string_lossy()))
                .flex_none()
                .size(px(size))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => symbols::symbol(&self.symbol_name(folder, entry), size)
                .debug_selector(|| format!("symbol-{}", entry.name.to_string_lossy()))
                .into_any_element(),
        }
    }

    /// A shared folder of a server and the storage of a phone are more than folders.
    fn symbol_name(&self, folder: &Path, entry: &Entry) -> String {
        let special = (is_server(folder) || is_remote(folder)) && entry.is_dir();
        let look = special.then(|| self.special_look(&folder.join(&entry.name)));
        look.flatten()
            .map_or_else(|| symbols::name_of(entry), str::to_owned)
    }

    /// The icon that Windows has, if the settings want it and it is ready.
    fn windows_symbol(&self, folder: &Path, entry: &Entry, size: f32) -> Option<Picture> {
        // Twice the size is sharp on every usual screen.
        let pixels = (size * 2.).ceil() as u32;
        match self.settings.file_icons {
            FileIcons::Drawn => None,
            FileIcons::Programs if picture::way(entry) == Way::Icon => {
                self.picture_of(folder, entry, pixels)
            }
            FileIcons::Programs => self.program_icon(entry, pixels),
        }
    }

    /// What the grid shows: the content with the icon of the program in its corner, or
    /// only an icon. `on_name` is for pictures that stand on the name of the item. The others are
    /// centered.
    pub fn grid_picture(
        &self,
        folder: &Path,
        entry: &Entry,
        size: f32,
        on_name: bool,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let symbol = || {
            let size = sizes::symbol(size, on_name);
            let is_drawn = self.windows_symbol(folder, entry, size).is_none();
            // The free edge below what is drawn would be a second gap above the name.
            let edge = match on_name && is_drawn {
                true => size * symbols::edge_below(entry),
                false => 0.,
            };
            let symbol = self.item_symbol(folder, entry, size);
            div().flex_none().mb(px(-edge)).child(symbol)
        };
        let Some(Picture { image, since }) = self.thumbnail(folder, entry, size) else {
            return symbol().into_any_element();
        };
        // Not again when it is scrolled into view later.
        let done = motion::progress(Some(since), CALM, window, cx);
        let sides = image.size(0);
        let sides = (sides.width.0 as f32, sides.height.0 as f32);
        // Small pictures are not enlarged.
        let scale = (size / sides.0.max(sides.1).max(1.)).min(1.);
        let (width, height) = (sides.0 * scale, sides.1 * scale);
        let badge = sizes::badge(size);
        let program = (self.settings.program_badge && picture::way(entry) != Way::Icon)
            .then(|| self.program_icon(entry, (badge * 2.) as u32))
            .flatten();
        div()
            .relative()
            .row()
            .flex_none()
            .map(|place| match on_name {
                true => place.items_end(),
                false => place.items_center(),
            })
            .justify_center()
            // The corner is that of the picture. Beside a tiny one, the icon needs some room.
            .w(px(width.max(badge * 1.6)))
            .h(px(height.max(badge * 1.6)))
            // The icon goes while the picture comes.
            .children((done < 1.).then(|| {
                let place = div().absolute().inset_0().row().justify_center();
                let place = match on_name {
                    true => place.items_end(),
                    false => place.items_center(),
                };
                place.opacity(1. - done).child(symbol())
            }))
            .child(
                img(ImageSource::Render(image))
                    .opacity(done)
                    .debug_selector(|| format!("thumbnail-{}", entry.name.to_string_lossy()))
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(4.)),
            )
            .children(program.map(|program| {
                img(ImageSource::Render(program.image))
                    .opacity(done)
                    .debug_selector(|| format!("badge-{}", entry.name.to_string_lossy()))
                    .absolute()
                    .bottom(px(-3.))
                    .at_end(px(-3.))
                    .size(px(badge))
                    .object_fit(ObjectFit::Contain)
            }))
            .into_any_element()
    }

    /// Shows thumbnails as they are finished. Runs only while some are being made.
    pub fn follow_thumbnails(&self, cx: &mut Context<Self>) {
        let mut thumbnails = self.thumbnails.borrow_mut();
        thumbnails.frame += 1;
        if thumbnails.waiting == 0 || std::mem::replace(&mut thumbnails.following, true) {
            return;
        }
        let ready = thumbnails.ready.clone();
        cx.spawn(async move |this, cx| {
            loop {
                ready.wait(WAIT, cx).await;
                let more = this.update(cx, |this, cx| {
                    let mut thumbnails = this.thumbnails.borrow_mut();
                    let now = cx.background_executor().now();
                    let (news, unused) = thumbnails.collect(now);
                    thumbnails.following = thumbnails.waiting > 0;
                    let more = thumbnails.following;
                    drop(thumbnails);
                    this.unused_images.extend(unused);
                    if news {
                        cx.notify();
                    }
                    more
                });
                if !more.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// With nothing selected, the pane is about the folder that is open, as in File Explorer.
    fn open_folder(&self) -> Option<Key> {
        let tab = self.tab();
        let selected = tab.selected.is_some() || !tab.marked.is_empty();
        let special = tab.archive.is_some()
            || is_page(&tab.path)
            || is_remote(&tab.path)
            || is_server(&tab.path);
        if !self.settings.show_preview || selected || special {
            return None;
        }
        match tab.state {
            LoadState::Ready => Some(Key {
                path: tab.path.clone(),
                // No item has this time, so the folder is never mistaken for one.
                modified: -1,
                // Read again when something was added or removed.
                size: tab.entries.len() as u64,
                pixels: 0,
                online: false,
            }),
            // A refresh changes nothing before its end.
            LoadState::Loading => {
                let before = self.preview.key.as_ref();
                before
                    .filter(|key| self.preview.folder.is_some() && key.path == tab.path)
                    .cloned()
            }
            LoadState::Slow | LoadState::Failed(_) => None,
        }
    }

    /// Called for every frame. Loads the preview of what is selected now.
    pub fn follow_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for image in std::mem::take(&mut self.unused_images) {
            cx.drop_image(image, Some(window));
        }
        if self.tab().view.mode == ViewMode::Gallery && self.tab().selected.is_none() {
            // Does nothing while the list is empty.
            self.tab_mut().pick(0, Pick::Only);
        }
        let tab = self.tab();
        let shown = self.settings.show_preview
            || self.overlay == Overlay::Preview
            || matches!(tab.view.mode, ViewMode::Gallery | ViewMode::Columns);
        let entry = tab.selected.filter(|_| shown).and_then(|at| tab.entry(at));
        let mut just_downloaded = false;
        let key = match entry {
            Some(entry) => {
                let key = Key::new(&tab.path, entry);
                just_downloaded = self.preview.has_downloaded(&key);
                match just_downloaded {
                    true => Some(key.after_download()),
                    false => Some(key),
                }
            }
            None => self.open_folder(),
        };
        if key != self.preview.key {
            let is_open = entry.is_none() && key.is_some();
            let folder = is_open.then(|| Entry::folder(tab.title().into()));
            let entry = entry.cloned().or(folder.clone());
            self.preview.folder = folder;
            self.preview.key = key;
            self.preview.page = 0;
            self.preview.download = None;
            self.load_preview(entry, true, cx);
        }
        if !just_downloaded {
            // The list knows it now, or something else is selected. If OneDrive frees the
            // space later, the file is only online again.
            self.preview.downloaded = None;
        }
    }

    /// Downloads the selected file, because the user pressed the button for it. Its preview
    /// follows.
    pub fn download_for_preview(&mut self, cx: &mut Context<Self>) {
        const PROGRESS: Duration = Duration::from_millis(100);
        let key = self.preview.key.clone().filter(|key| key.online);
        let (Some(key), false) = (key, is_remote(&self.tab().path)) else {
            return;
        };
        let (cancel, done) = (Cancel::default(), Arc::<AtomicU64>::default());
        self.preview.download = Some(Download {
            cancel: cancel.clone(),
            done: done.clone(),
        });
        let (tell, hear) = channel();
        let (path, stop) = (key.path.clone(), cancel.clone());
        // Its own thread, because the first part can take as long as the whole file.
        std::thread::spawn(move || tell.send(picture::download(&path, &stop, &done)));
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS).await;
                let go_on = this.update(cx, |this, cx| {
                    // Stopped, or something else is selected.
                    if cancel.is_cancelled() {
                        return false;
                    }
                    cx.notify();
                    let result = match hear.try_recv() {
                        Ok(result) => result,
                        Err(TryRecvError::Empty) => return true,
                        Err(TryRecvError::Disconnected) => Ok(false),
                    };
                    this.preview.download = None;
                    match result {
                        Ok(true) => {
                            this.preview.downloaded = Some(key.clone().after_download());
                            let folder = this.tab().path.clone();
                            this.refresh(&[folder], cx);
                        }
                        Ok(false) => {}
                        Err(error) => {
                            this.message = Some(format!("Not downloaded: {error}").into());
                        }
                    }
                    false
                });
                if !go_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// The line below the picture of a file that is only online. Nothing is downloaded without
    /// a press on its button.
    fn render_online(&self, entry: &Entry, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.preview.key.as_ref().filter(|key| key.online)?;
        if !has_content(entry) || is_remote(&self.tab().path) {
            return None;
        }
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let (text, label) = match &self.preview.download {
            None => ("Only online".to_owned(), "Download and show preview"),
            Some(download) => {
                let done = download.done.load(Ordering::Relaxed).min(key.size);
                let percent = u128::from(done) * 100 / u128::from(key.size.max(1));
                (format!("Downloading {percent}%"), "Stop")
            }
        };
        Some(
            div()
                .row()
                .flex_none()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap_3()
                .p_2()
                .text_sm()
                .debug_selector(|| "only-online".to_owned())
                .child(div().text_color(muted).child(tr(text)))
                .child(
                    button("download-for-preview", label, cx)
                        .px_3()
                        .py_1()
                        .border_color(border)
                        .on_click(cx.listener(|this, _, window, cx| {
                            // The button goes away, and the keys would go with it.
                            this.focus_list(window, cx);
                            match this.preview.download.take() {
                                Some(_) => cx.notify(),
                                None => this.download_for_preview(cx),
                            }
                        }))
                        .child(tr(label)),
                )
                .into_any_element(),
        )
    }

    fn set_preview(&mut self, content: Content) {
        let old = std::mem::replace(&mut self.preview.content, content);
        if let Content::Picture { image, .. } | Content::Facts(Some(image), _) = old {
            self.unused_images.push(image);
        }
    }

    fn load_preview(&mut self, entry: Option<Entry>, details: bool, cx: &mut Context<Self>) {
        self.preview.generation += 1;
        std::mem::take(&mut self.preview.cancel).cancel();
        if details {
            self.preview.known = Known::default();
        }
        self.preview.scroll = UniformListScrollHandle::new();
        self.set_preview(Content::Empty);
        let (Some(mut entry), Some(key)) = (entry, self.preview.key.clone()) else {
            return;
        };
        if self.preview.downloaded.as_ref() == Some(&key) {
            entry = entry.after_download();
        }
        if self.tab().archive.is_some() {
            let note = "Open the file to see it. It is unpacked only then.";
            self.set_preview(Content::Note(note.to_owned()));
            return;
        }
        let online = entry.is_online_only();
        if online && is_remote(&self.tab().path) {
            let note = "This file is only online. Open it to download it.";
            self.set_preview(Content::Note(note.to_owned()));
            return;
        }
        // The contents of a folder are only for the list of details.
        let folder = entry.is_dir() && !entry.is_link() && !online && self.settings.show_preview;
        if !folder && !has_content(&entry) {
            return;
        }
        let generation = self.preview.generation;
        let look = Look {
            network: places::is_network(&key.path, &self.drives),
            is_open: self.preview.folder.is_some(),
            key,
            entry,
            page: self.preview.page,
            // Windows would read the file for them.
            details: details && !online,
            shell: self.preview.shell.clone(),
            cancel: self.preview.cancel.clone(),
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let is_current = |this: &mut Self| this.preview.generation == generation;
            if !this.update(cx, |this, _| is_current(this)).unwrap_or(false) {
                return;
            }
            let (tell, hear) = channel();
            let ready = Signal::default();
            let end = ready.at_end();
            let ring = ready.clone();
            std::thread::spawn(move || {
                // Rings after the sender is gone, so that the wait ends too.
                let _end = end;
                let tell = tell;
                look.run(&tell, &ring);
            });
            loop {
                ready.wait(WAIT, cx).await;
                let go_on = this.update(cx, |this, cx| {
                    if !is_current(this) {
                        return false;
                    }
                    loop {
                        match hear.try_recv() {
                            Ok(News::Content(content)) => this.set_preview(content),
                            Ok(News::Facts(facts)) => this.preview.known.facts = facts,
                            Ok(News::Inside(files, folders)) => {
                                this.preview.known.inside = Some((files, folders));
                            }
                            Ok(News::Size(size)) => this.preview.known.size = Some(size),
                            Ok(News::Folder(folder)) => this.preview.folder = Some(folder),
                            Err(TryRecvError::Empty) => return true,
                            Err(TryRecvError::Disconnected) => return false,
                        }
                        cx.notify();
                    }
                });
                if !go_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Goes to another page of a document. Returns false if there is none.
    pub fn turn_page(&mut self, step: i32, cx: &mut Context<Self>) -> bool {
        let Content::Picture {
            pages: Some(pages), ..
        } = self.preview.content
        else {
            return false;
        };
        let page = self.preview.page.saturating_add_signed(step);
        if page < pages && page != self.preview.page {
            self.preview.page = page;
            let tab = self.tab();
            let entry = tab.selected.and_then(|at| tab.entry(at)).cloned();
            self.load_preview(entry, false, cx);
            cx.notify();
        }
        true
    }

    pub fn toggle_quick_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == Overlay::Preview {
            self.dismiss(window, cx);
        } else if self.tab().selected.is_some() {
            self.overlay = Overlay::Preview;
            // The arrow keys still move through the list.
            self.focus_list(window, cx);
            cx.notify();
        }
    }

    pub fn set_preview_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.settings.preview_width = f32::from(width.clamp(px(200.), px(900.))) as u32;
        cx.notify();
    }

    /// Also used for the quick preview, where it fills most of the window.
    pub fn render_preview(&self, large: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let tab = self.tab();
        let entry = tab.selected.and_then(|at| tab.entry(at));
        if let (None, Some(folder), false) = (entry, &self.preview.folder, large) {
            return self.render_details(folder, cx);
        }
        let Some(entry) = entry else {
            return div()
                .row()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(muted)
                // Not for the moment until a folder is listed.
                .when(tab.state != LoadState::Loading, |pane| {
                    pane.child(tr("Select something to see it here."))
                })
                .into_any_element();
        };
        if !large {
            return self.render_details(entry, cx);
        }
        let name = format::name(entry, true);
        let mut details = vec![crate::language::tr(format::kind(entry)).to_string()];
        if !entry.is_dir() {
            details.push(format::size(entry));
        }
        details.push(format!("Changed {}", format::date(entry.modified)));
        if let Content::Picture {
            size: Some((width, height)),
            ..
        } = self.preview.content
        {
            details.push(format!("{width} x {height}"));
        }
        let more = tab.marked.len();
        if more > 1 {
            details.push(format!("{more} items selected"));
        }
        div()
            .id("preview")
            .debug_selector(|| "preview".to_owned())
            .role(Role::Region)
            .aria_label(format!("Preview of {name}"))
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(details.join("  |  ")),
                    ),
            )
            .child(self.render_content(entry, large, cx))
            .children(self.render_pages(cx))
            .into_any_element()
    }

    /// Everything that is known about the selected item, with the quickest answers first.
    pub fn details(&self, entry: &Entry) -> Vec<(SharedString, SharedString)> {
        let tab = self.tab();
        let known = &self.preview.known;
        let mut list: Vec<(SharedString, SharedString)> = Vec::new();
        let mut add = |name: &'static str, value: String| {
            if !value.is_empty() {
                list.push((tr(name), value.into()));
            }
        };
        let size = |bytes: u64| match bytes {
            0..1024 => format::bytes(bytes),
            _ => format!(
                "{} ({} bytes)",
                format::bytes(bytes),
                format::grouped(bytes)
            ),
        };
        if tab.marked.len() > 1 {
            let files = tab.marked_entries().filter(|entry| !entry.is_dir());
            let sizes: Vec<u64> = files.map(|entry| entry.size).collect();
            add("Selected", items_text(tab.marked.len()));
            add("Size of the files", size(sizes.iter().sum()));
            add("Last selected", format::name(entry, true));
        }
        add("Type", tr(format::kind(entry)).to_string());
        match entry.is_dir() {
            false => add("Size", size(entry.size)),
            true => {
                if let Some((files, folders)) = known.inside {
                    add("Contains", format!("{files} files, {folders} folders"));
                }
                add("Size", known.size.map(size).unwrap_or_default());
            }
        }
        let place = match self.preview.folder {
            Some(_) => tab.path.parent().unwrap_or(&tab.path),
            None => &tab.path,
        };
        add("Location", place.display().to_string());
        add("Date modified", format::date(entry.modified));
        add("Date created", format::date(entry.created));
        add("Attributes", entry.attribute_names().join(", "));
        if self.in_onedrive(&tab.path) {
            add(
                "Kept in sync",
                match entry.cloud_state() {
                    CloudState::OnlineOnly => "Only online".to_owned(),
                    CloudState::AlwaysKept => "Always kept on this device".to_owned(),
                    CloudState::OnThisDevice => "On this device".to_owned(),
                },
            );
        }
        if let Content::Picture { size, pages, .. } = &self.preview.content {
            // Windows says it in the language of the user.
            if let Some((width, height)) = size
                && known.facts.is_empty()
            {
                add("Dimensions", format!("{width} x {height}"));
            }
            add(
                "Pages",
                pages.map(|pages| pages.to_string()).unwrap_or_default(),
            );
        }
        if let Content::Facts(_, facts) = &self.preview.content {
            facts
                .iter()
                .for_each(|(name, value)| add(name, value.to_string()));
        }
        for fact in &known.facts {
            // Our own list and Windows can both know the title of a song.
            if !list.iter().any(|(_, value)| *value == fact.1) {
                list.push(fact.clone());
            }
        }
        list
    }

    /// The pane: the picture above, and below it everything that is known.
    fn render_details(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border, hover) = (theme.muted_foreground, theme.border, theme.list_hover);
        let name = format::name(entry, true);
        let shows = match &self.preview.content {
            Content::Picture { .. } | Content::Text(_) | Content::Markdown(_) => true,
            Content::Facts(cover, _) => cover.is_some(),
            Content::Empty | Content::Note(_) => false,
        };
        let action = |command: Command| {
            let title = command.short_title();
            button(title, title, cx)
                .size(px(32.))
                .border_color(border)
                .on_click(cx.listener(move |this, _, window, cx| this.run(command, window, cx)))
                .children(command_icon(command).map(icon))
        };
        let mut actions = vec![Command::Open];
        if !entry.is_dir() {
            actions.extend([Command::OpenWith, Command::Share]);
        }
        actions.extend([Command::CopyPath, Command::EditMarks, Command::Properties]);
        if self.preview.folder.is_some() {
            // It is open already, and only these two work without a selection.
            actions = vec![Command::CopyPath, Command::Properties];
        }
        let actions: Vec<_> = actions.into_iter().map(action).collect();
        let rows = self.details(entry).into_iter().enumerate();
        let row = |(at, (label, value)): (usize, (SharedString, SharedString))| {
            let copy = value.clone();
            div()
                .id(("detail", at))
                .debug_selector(|| format!("detail-{label}"))
                .role(Role::Button)
                .aria_label(format!("{label}: {value}"))
                .row()
                .gap_2()
                .px_1()
                .py(px(3.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .tooltip(|window, cx| Tooltip::new(tr("Click to copy")).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                    this.message = Some(tr("Copied to the clipboard."));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_none()
                        .w(relative(0.36))
                        .text_color(muted)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let rows: Vec<_> = rows.map(row).collect();
        self.follow_thumbnails(cx);
        let note = match &self.preview.content {
            Content::Note(note) => Some(tr(note.clone())),
            _ => None,
        };
        div()
            .id("preview")
            .debug_selector(|| "preview".to_owned())
            .role(Role::Region)
            .aria_label(format!("Preview of {name}"))
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .child(match shows {
                true => div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .h(relative(0.45))
                    .border_b_1()
                    .border_color(border)
                    .child(self.render_content(entry, false, cx))
                    .children(self.render_pages(cx)),
                false => div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .pt_6()
                    .px_3()
                    .child(
                        div()
                            .row()
                            .items_center()
                            .justify_center()
                            .size(px(96.))
                            .child(self.item_symbol(&self.tab().path, entry, 80.)),
                    )
                    .children(note.map(|note| div().text_sm().text_color(muted).child(note)))
                    .children(self.render_online(entry, cx)),
            })
            .child(
                div()
                    .id("details")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .row()
                            .flex_none()
                            .items_center()
                            .gap_2()
                            .when(shows, |title| {
                                title.child(
                                    div().flex_none().size(px(28.)).child(self.item_symbol(
                                        &self.tab().path,
                                        entry,
                                        28.,
                                    )),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            ),
                    )
                    .child(
                        div()
                            .row()
                            .flex_none()
                            .flex_wrap()
                            .gap_1()
                            .children(actions),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_col()
                            .text_sm()
                            .child(
                                div()
                                    .px_1()
                                    .pb_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr("Details")),
                            )
                            .children(rows),
                    ),
            )
            .into_any_element()
    }

    /// The picture or text, or else the icon.
    pub fn render_content(&self, entry: &Entry, large: bool, cx: &mut Context<Self>) -> AnyElement {
        let content = self.render_only_content(entry, large, cx);
        let Some(online) = self.render_online(entry, cx) else {
            return content;
        };
        div()
            .flex()
            .flex_1()
            .flex_col()
            .min_h_0()
            .child(content)
            .child(online)
            .into_any_element()
    }

    fn render_only_content(
        &self,
        entry: &Entry,
        large: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let center = || {
            div()
                .flex()
                .flex_1()
                .flex_col()
                .min_h_0()
                .items_center()
                .justify_center()
                .gap_3()
                .p_3()
        };
        let symbol = || self.item_symbol(&self.tab().path, entry, 80.);
        match &self.preview.content {
            Content::Empty => center().child(symbol()).into_any_element(),
            Content::Note(note) => center()
                .child(symbol())
                .child(div().text_sm().text_color(muted).child(note.clone()))
                .into_any_element(),
            Content::Picture { image, .. } => center()
                .child(
                    img(ImageSource::Render(image.clone()))
                        .debug_selector(|| "preview-picture".to_owned())
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown),
                )
                .into_any_element(),
            Content::Facts(cover, facts) => center()
                .child(match cover {
                    Some(cover) => img(ImageSource::Render(cover.clone()))
                        .debug_selector(|| "cover".to_owned())
                        .flex_1()
                        .min_h_0()
                        .max_w_full()
                        .rounded(px(8.))
                        .object_fit(ObjectFit::ScaleDown)
                        .into_any_element(),
                    None => symbol().into_any_element(),
                })
                // In the pane, they are in the list below.
                .when(large, |center| {
                    center.child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_sm()
                            .children(facts.iter().map(|(name, text)| {
                                div()
                                    .row()
                                    .gap_3()
                                    .child(
                                        div().w(px(90.)).flex_none().text_color(muted).child(*name),
                                    )
                                    .child(div().min_w_0().child(text.clone()))
                            })),
                    )
                })
                .into_any_element(),
            Content::Markdown(text) => div()
                .flex_1()
                .min_h_0()
                .p_3()
                .child(
                    TextView::markdown("preview-markdown", text.clone())
                        .selectable(true)
                        .scrollable(true)
                        // A document must not be able to start a program.
                        .on_link_click(|url, _, _, cx| {
                            if url.starts_with("https://") || url.starts_with("http://") {
                                cx.open_url(url);
                            }
                        }),
                )
                .into_any_element(),
            Content::Text(lines) => {
                let (count, digits) = (lines.len(), lines.len().to_string().len());
                let rows = uniform_list(
                    "preview-text",
                    count,
                    cx.processor(move |this, range: Range<usize>, _, _| {
                        let Content::Text(lines) = &this.preview.content else {
                            return Vec::new();
                        };
                        let lines = range.filter_map(|at| Some((at, lines.get(at)?.clone())));
                        lines
                            .map(|(at, line)| {
                                div()
                                    .row()
                                    .gap_3()
                                    .h(px(19.))
                                    .whitespace_nowrap()
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(muted)
                                            .child(format!("{:>digits$}", at + 1)),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().child(line))
                            })
                            .collect()
                    }),
                );
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .p_2()
                    .font_family("Cascadia Mono")
                    .text_size(px(if large { 13. } else { 12. }))
                    .child(rows.track_scroll(&self.preview.scroll).size_full())
                    .vertical_scrollbar(&self.preview.scroll)
                    .into_any_element()
            }
        }
    }

    fn render_pages(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Content::Picture {
            pages: Some(pages), ..
        } = self.preview.content
        else {
            return None;
        };
        let turn = |id: &'static str, label: &'static str, glyph, step| {
            button(id, label, cx)
                .size(px(28.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.turn_page(step, cx);
                }))
                .child(icon(glyph))
        };
        Some(
            div()
                .row()
                .flex_none()
                .items_center()
                .justify_center()
                .gap_3()
                .p_1()
                .text_sm()
                .child(turn("page-back", "Previous page", "\u{e76b}", -1))
                .child(format!("Page {} of {pages}", self.preview.page + 1))
                .child(turn("page-on", "Next page", "\u{e76c}", 1))
                .into_any_element(),
        )
    }
}
