// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The preview pane, the quick preview and the thumbnails. The work is done in `picture`.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bcm_core::settings::ViewMode;
use bcm_fs::entry::Entry;
use bcm_fs::places;
use gpui::{
    AnyElement, Context, FontWeight, ImageSource, ObjectFit, Pixels, RenderImage, Role,
    UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::scroll::ScrollableElement;
use gpui_component::text::TextView;

use crate::browser::{Browser, Overlay, lock};
use crate::context::menu_client;
use crate::format;
use crate::history::Shell;
use crate::picture::{self, Content, Key, Studio, Want, Way};
use crate::tab::Pick;
use crate::ui::{button, icon, item_icon};

/// The selection has to stay for a moment, so that moving through a list reads nothing.
const REST: Duration = Duration::from_millis(70);
const LOOK: Duration = Duration::from_millis(15);
/// Larger than the pane, for the quick preview and for screens with a high resolution.
const LARGEST: u32 = 1920;
/// About 90 MB at the size of a thumbnail.
const KEPT: usize = 600;

pub struct Preview {
    key: Option<Key>,
    page: u32,
    content: Content,
    /// Changes with every load, so results of an older one are ignored.
    generation: u64,
    shell: Shell,
    scroll: UniformListScrollHandle,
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
        }
    }

    #[cfg(test)]
    pub fn content(&self) -> &Content {
        &self.content
    }
}

enum Slot {
    Waiting,
    None,
    Ready(Arc<RenderImage>),
}

/// All thumbnails, with the time each was last on the screen.
pub struct Thumbnails {
    slots: HashMap<Key, (Slot, u64)>,
    now: u64,
    waiting: usize,
    local: Studio,
    /// A share that hangs must not hold up the local drives.
    network: Studio,
    following: bool,
}

impl Thumbnails {
    pub fn new() -> Self {
        let shell: Shell = Arc::new(Mutex::new(menu_client()));
        Self {
            slots: HashMap::new(),
            now: 0,
            waiting: 0,
            local: Studio::new(4, shell.clone()),
            network: Studio::new(1, shell),
            following: false,
        }
    }

    /// The thumbnail, if it is ready. Orders it otherwise.
    pub fn get(&mut self, key: Key, way: Way, network: bool) -> Option<Arc<RenderImage>> {
        self.now += 1;
        if let Some((slot, used)) = self.slots.get_mut(&key) {
            *used = self.now;
            return match slot {
                Slot::Ready(image) => Some(image.clone()),
                Slot::Waiting | Slot::None => None,
            };
        }
        self.slots.insert(key.clone(), (Slot::Waiting, self.now));
        self.waiting += 1;
        let studio = match network {
            true => &mut self.network,
            false => &mut self.local,
        };
        studio.order(Want { key, way });
        None
    }

    /// Takes over finished ones. Returns whether there are any, and the pictures to release.
    fn collect(&mut self) -> (bool, Vec<Arc<RenderImage>>) {
        let mut news = false;
        for studio in [&self.local, &self.network] {
            let (done, dropped) = studio.collect();
            self.waiting -= done.len() + dropped.len();
            news |= !done.is_empty() || !dropped.is_empty();
            for (key, picture) in done {
                if let Some((slot, _)) = self.slots.get_mut(&key) {
                    *slot = picture.map_or(Slot::None, Slot::Ready);
                }
            }
            // Ordered again if they are still on the screen.
            for key in dropped {
                self.slots.remove(&key);
            }
        }
        let mut unused = Vec::new();
        if self.slots.len() > KEPT + KEPT / 4 {
            let finished = self.slots.iter();
            let finished = finished.filter(|(_, (slot, _))| !matches!(slot, Slot::Waiting));
            let mut ages: Vec<(u64, Key)> = finished
                .map(|(key, (_, used))| (*used, key.clone()))
                .collect();
            ages.sort_unstable_by_key(|(used, _)| *used);
            for (_, key) in ages.into_iter().take(self.slots.len() - KEPT) {
                if let Some((Slot::Ready(image), _)) = self.slots.remove(&key) {
                    unused.push(image);
                }
            }
        }
        (news, unused)
    }
}

/// Reading it is quick and downloads nothing.
fn may_read(entry: &Entry) -> bool {
    !entry.is_dir() && !entry.is_link() && !entry.is_online_only() && entry.size > 0
}

impl Browser {
    /// The picture of a file in the grid, if it is ready.
    pub fn thumbnail(&self, folder: &std::path::Path, entry: &Entry) -> Option<Arc<RenderImage>> {
        if !self.settings.show_thumbnails || !may_read(entry) || self.archive_at(folder).is_some() {
            return None;
        }
        let way = picture::way(entry);
        if !matches!(way, Way::Decode | Way::Pages | Way::Windows) {
            return None;
        }
        let network = places::is_network(folder, &self.drives);
        let key = Key::new(folder, entry);
        self.thumbnails.borrow_mut().get(key, way, network)
    }

    /// Shows thumbnails as they are finished. Runs only while some are being made.
    pub fn follow_thumbnails(&self, cx: &mut Context<Self>) {
        let mut thumbnails = self.thumbnails.borrow_mut();
        if thumbnails.waiting == 0 || std::mem::replace(&mut thumbnails.following, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let more = this.update(cx, |this, cx| {
                    let mut thumbnails = this.thumbnails.borrow_mut();
                    let (news, unused) = thumbnails.collect();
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
        let key = entry.map(|entry| Key::new(&tab.path, entry));
        if key != self.preview.key {
            let entry = entry.cloned();
            self.preview.key = key;
            self.preview.page = 0;
            self.load_preview(entry, cx);
        }
    }

    fn set_preview(&mut self, content: Content) {
        let old = std::mem::replace(&mut self.preview.content, content);
        if let Content::Picture { image, .. } | Content::Facts(Some(image), _) = old {
            self.unused_images.push(image);
        }
    }

    fn load_preview(&mut self, entry: Option<Entry>, cx: &mut Context<Self>) {
        self.preview.generation += 1;
        self.preview.scroll = UniformListScrollHandle::new();
        self.set_preview(Content::Empty);
        let (Some(entry), Some(key)) = (entry, self.preview.key.clone()) else {
            return;
        };
        if self.tab().archive.is_some() {
            let note = "Open the file to see it. It is unpacked only then.";
            self.set_preview(Content::Note(note.to_owned()));
            return;
        }
        if entry.is_online_only() {
            let note = "This file is only online. Open it to download it.";
            self.set_preview(Content::Note(note.to_owned()));
            return;
        }
        if !may_read(&entry) {
            return;
        }
        let (generation, page) = (self.preview.generation, self.preview.page);
        let shell = self.preview.shell.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let is_current = |this: &mut Self| this.preview.generation == generation;
            if !this.update(cx, |this, _| is_current(this)).unwrap_or(false) {
                return;
            }
            let result = Arc::new(Mutex::new(None));
            let place = result.clone();
            // Its own thread, because a share can hang and a document can take long.
            std::thread::spawn(move || {
                let read = std::panic::AssertUnwindSafe(|| {
                    picture::preview(&key.path, &entry, page, LARGEST, &shell)
                });
                let damaged = |_| Content::Note("This file is damaged.".to_owned());
                let content = std::panic::catch_unwind(read).unwrap_or_else(damaged);
                *lock(&place) = Some(content);
            });
            loop {
                cx.background_executor().timer(LOOK).await;
                let content = lock(&result).take();
                let go_on = this.update(cx, |this, cx| {
                    if !is_current(this) {
                        return false;
                    }
                    let Some(content) = content else {
                        return true;
                    };
                    this.set_preview(content);
                    cx.notify();
                    false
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
            self.load_preview(entry, cx);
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
        let Some(entry) = entry else {
            return div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(muted)
                .child("Select something to see it here.")
                .into_any_element();
        };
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

    pub fn render_content(&self, entry: &Entry, large: bool, cx: &mut Context<Self>) -> AnyElement {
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
        let symbol = || {
            let (glyph, color) = item_icon(entry, cx);
            icon(glyph).text_size(px(72.)).text_color(color)
        };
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
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_sm()
                        .children(facts.iter().map(|(name, text)| {
                            div()
                                .flex()
                                .gap_3()
                                .child(div().w(px(90.)).flex_none().text_color(muted).child(*name))
                                .child(div().min_w_0().child(text.clone()))
                        })),
                )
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
                                    .flex()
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
                .flex()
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
