// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The right-click menu: our own commands at once, then those of Windows and its extensions
//! when the shell host has read them. An extension that hangs never delays the first part.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use apilage_archive::Format;
use apilage_core::category::Category;
use apilage_core::command::Command;
use apilage_fs::places::DriveKind;
use apilage_fs::shares::is_server;
use apilage_ops::split::first_part;
use apilage_shell_host::{MenuItem, Picture, Request, Response, ShellClient};
use gpui::{
    AnyElement, Context, Div, ImageSource, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit,
    Pixels, Point, RenderImage, Role, ScrollHandle, Stateful, Window, deferred, div, img, point,
    prelude::*, px,
};
use gpui_component::ActiveTheme;

use crate::browser::{Browser, Overlay, lock};
use crate::direction::Directed as _;
use crate::format;
use crate::history;
use crate::home::is_page;
use crate::language::tr;
use crate::media::Media;
use crate::motion::Appearing as _;
use crate::naming::Naming;
use crate::network;
use crate::picture::render_image;
use crate::remote;
use crate::trash::{bin, is_bin};
use crate::ui::{command_icon, icon};
use crate::vault::is_locked;

/// Extensions that need longer are given up, and their process is restarted.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Reading a Windows menu for more items would take too long.
const MOST_ITEMS: usize = 500;
/// The mouse has to stay on a line for this long before its submenu opens or another closes,
/// so that a slanted way into a submenu does not close it.
const HOVER: Duration = Duration::from_millis(180);

const WIDTH: f32 = 310.;
const ROW: f32 = 30.;
const LINE: f32 = 9.;
/// The row of large symbols.
const TOP: f32 = 58.;
const PADDING: f32 = 5.;
/// Between the menu and the edge of the window.
const MARGIN: f32 = 8.;
/// What Windows usually adds, until a menu was seen.
pub const USUAL: f32 = 12. * ROW;

/// A line of our part of the menu.
#[derive(Clone, Copy)]
enum Part {
    One(Command),
    /// With a shorter text, where the menu itself says what it is about.
    Named(&'static str, Command),
    Sub(&'static str, &'static str, &'static [Command]),
    /// The programs for this type of file.
    OpenWith,
    /// New files of all types that Windows knows.
    New,
    /// The same without a submenu, and nothing else.
    NewHere,
}
use Part::{Named, New, NewHere, One, OpenWith, Sub};

const VIEW: Part = Sub(
    "View",
    "\u{e8fd}",
    &[
        Command::ViewExtraLarge,
        Command::ViewLarge,
        Command::ViewGrid,
        Command::ViewSmall,
        Command::ViewList,
        Command::ViewDetails,
        Command::ViewTiles,
        Command::ViewContent,
        Command::ViewGallery,
        Command::ViewColumns,
        Command::ToggleFlat,
        Command::TogglePreview,
        Command::ToggleHidden,
        Command::ToggleFolderSizes,
    ],
);
const SORT: Part = Sub(
    "Sort by",
    "\u{e8cb}",
    &[
        Command::SortByName,
        Command::SortByModified,
        Command::SortByType,
        Command::SortBySize,
        Command::SortAscending,
        Command::SortDescending,
        Command::ToggleGroups,
    ],
);
const COMPRESS: Part = Sub(
    "Compress",
    "\u{f012}",
    &[
        Command::CompressZip,
        Command::CompressSevenZip,
        Command::Compress,
    ],
);
const TOOLS: Part = Sub(
    "More tools",
    "\u{e71d}",
    &[
        Command::ConvertImages,
        Command::EditDetails,
        Command::Checksums,
        Command::CompareFiles,
        Command::CompareFolders,
        Command::OrganizeFolder,
        Command::SplitFile,
        Command::JoinParts,
        Command::RenameWithPlugin,
        Command::ReportWithPlugin,
        Command::ShowHiddenData,
        Command::Lock,
        Command::Unlock,
        Command::LookInside,
        Command::ChangeLockPassword,
        Command::Shred,
    ],
);

const ITEM_TOP: &[Command] = &[
    Command::Cut,
    Command::Copy,
    Command::Rename,
    Command::Share,
    Command::Delete,
];
const FOLDER_TOP: &[Command] = &[
    Command::Paste,
    Command::Undo,
    Command::Redo,
    Command::SelectAll,
    Command::Refresh,
];

const ITEM: &[&[Part]] = &[
    &[
        One(Command::Open),
        One(Command::OpenInNewTab),
        OpenWith,
        One(Command::OpenTerminal),
        One(Command::MapDrive),
    ],
    &[
        One(Command::ExtractHere),
        One(Command::ExtractToOtherPane),
        One(Command::TestArchive),
        COMPRESS,
        One(Command::CopyPath),
        One(Command::EditMarks),
        One(Command::MeasureSpace),
        TOOLS,
    ],
    &[One(Command::KeepOnDevice), One(Command::FreeUpSpace)],
    &[One(Command::Properties)],
];
/// Inside an archive.
const PACKED: &[&[Part]] = &[
    &[One(Command::Open)],
    &[
        One(Command::Copy),
        One(Command::ExtractHere),
        One(Command::ExtractToOtherPane),
    ],
    &[One(Command::Delete)],
    &[One(Command::SelectAll), One(Command::CopyPath)],
];
/// On a server.
const REMOTE: &[&[Part]] = &[
    &[One(Command::Open), One(Command::OpenInNewTab)],
    &[One(Command::Copy), One(Command::CopyToOtherPane)],
    &[One(Command::Rename), One(Command::Delete)],
    &[
        One(Command::NewFolder),
        One(Command::SelectAll),
        One(Command::CopyPath),
    ],
];
const FOLDER: &[&[Part]] = &[
    &[New, VIEW, SORT],
    &[
        One(Command::OpenTerminal),
        One(Command::ToggleFavorite),
        One(Command::CopyPath),
    ],
    &[One(Command::MeasureSpace), One(Command::FindDuplicates)],
    &[One(Command::Properties)],
];
const NEW: &[&[Part]] = &[&[NewHere]];
/// Below the button "View".
const VIEWS: &[&[Part]] = &[
    &[
        One(Command::ViewExtraLarge),
        One(Command::ViewLarge),
        One(Command::ViewGrid),
        One(Command::ViewSmall),
        Named("List", Command::ViewList),
        Named("Details", Command::ViewDetails),
        Named("Tiles", Command::ViewTiles),
        Named("Content", Command::ViewContent),
        Named("Gallery", Command::ViewGallery),
        Named("Columns", Command::ViewColumns),
    ],
    &[One(Command::ViewLarger), One(Command::ViewSmaller)],
    &[
        Named("Preview pane", Command::TogglePreview),
        Named("Hidden files", Command::ToggleHidden),
        Named("Folder sizes", Command::ToggleFolderSizes),
        Named("Files of all subfolders", Command::ToggleFlat),
    ],
];
/// Below the button "Sort".
const ORDERS: &[&[Part]] = &[
    &[
        Named("Name", Command::SortByName),
        Named("Date modified", Command::SortByModified),
        Named("Type", Command::SortByType),
        Named("Size", Command::SortBySize),
    ],
    &[
        Named("Ascending", Command::SortAscending),
        Named("Descending", Command::SortDescending),
    ],
    &[
        One(Command::ThenByName),
        One(Command::ThenByModified),
        One(Command::ThenByType),
        One(Command::ThenBySize),
    ],
    &[Named("In groups", Command::ToggleGroups)],
];
/// The shares of a server, and the server itself.
const SHARES: &[&[Part]] = &[
    &[One(Command::Open), One(Command::OpenInNewTab)],
    &[One(Command::MapDrive)],
    &[One(Command::CopyPath)],
];
const SERVER: &[&[Part]] = &[
    &[VIEW, SORT],
    &[
        One(Command::SignIn),
        One(Command::ToggleFavorite),
        One(Command::CopyPath),
    ],
];
const FOUND: &[&[Part]] = &[
    &[One(Command::Open), One(Command::ShowInFolder), OpenWith],
    &[One(Command::CopyPath)],
    &[One(Command::Properties)],
];
/// Deleted items, and the empty space beside them.
const DELETED: &[&[Part]] = &[
    &[Named("Restore", Command::RestoreFromBin)],
    &[One(Command::DeletePermanently), One(Command::SelectAll)],
    &[One(Command::EmptyBin)],
];
const PLACE: &[&[Part]] = &[
    &[
        One(Command::Open),
        One(Command::OpenInNewTab),
        One(Command::OpenTerminal),
    ],
    &[
        One(Command::MapDrive),
        One(Command::ReconnectDrive),
        One(Command::DisconnectDrive),
        One(Command::EjectDrive),
    ],
    &[One(Command::CopyPath), One(Command::Properties)],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// The selected items.
    Items,
    /// The shown folder itself.
    Folder,
    /// A line of the sidebar.
    Place,
    /// What can be made in the shown folder.
    New,
    /// How the shown folder looks.
    View,
    Sort,
    /// A file that was found by a search.
    FoundFile,
}

/// What a line of the menu does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// A thin line between groups.
    Separator,
    Command(Command),
    /// Opens the files with this program.
    App(String),
    /// The number and the text of an item of Windows.
    Windows(u32, String),
    Submenu(Vec<Node>),
}

/// The symbol in front of a line.
#[derive(Clone, Default)]
pub enum Sign {
    #[default]
    None,
    Glyph(&'static str),
    Image(Arc<RenderImage>),
}

#[derive(Clone)]
pub struct Node {
    pub text: String,
    sign: Sign,
    enabled: bool,
    pub does: Does,
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.does == other.does
    }
}
impl Eq for Node {}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} {:?}", self.text, self.does)
    }
}

impl Node {
    fn separator() -> Self {
        Self {
            text: String::new(),
            sign: Sign::None,
            enabled: false,
            does: Does::Separator,
        }
    }

    fn command(command: Command) -> Self {
        Self {
            text: command.title().to_owned(),
            sign: command_icon(command).map_or(Sign::None, Sign::Glyph),
            enabled: true,
            does: Does::Command(command),
        }
    }

    fn height(&self) -> f32 {
        match self.does {
            Does::Separator => LINE,
            _ => ROW,
        }
    }
}

/// The part that the shell host reads.
#[derive(Default)]
pub struct Host {
    /// `None` while they are read.
    apps: Option<Vec<MenuItem>>,
    pub windows: Option<Result<Vec<MenuItem>, String>>,
    /// What "New" of Windows had the last time, until `windows` is there.
    new: Vec<MenuItem>,
}

pub struct ContextMenu {
    id: u64,
    position: Point<Pixels>,
    paths: Vec<PathBuf>,
    /// The empty space of a folder, which has another menu in Windows.
    inside: bool,
    only_new: bool,
    is_file: bool,
    elsewhere: bool,
    top: Vec<Command>,
    parts: Vec<Vec<Part>>,
    /// Commands that fit to the items. The submenus of `parts` have more.
    fitting: Vec<Command>,
    pub host: Host,
    /// The commands of the top row first, then the lines.
    pub nodes: Vec<Node>,
    /// The way to the open submenu, as positions in each menu.
    open: Vec<usize>,
    /// The chosen line in the last open menu, for the keyboard.
    chosen: Option<usize>,
    /// Where the mouse is: the level and the line.
    hovered: Option<(usize, usize)>,
    /// The upper edge. It stays when lines are added, so that nothing moves under the mouse.
    y: f32,
    /// One for each menu that is open.
    scrolls: Vec<ScrollHandle>,
}

pub fn menu_client() -> ShellClient {
    ShellClient::new(history::host_program(), TIMEOUT)
}

/// For work in which Windows can ask the user something. In a process of its own, so that
/// menus still open meanwhile.
pub fn network_client() -> ShellClient {
    ShellClient::new(history::host_program(), Duration::from_secs(30 * 60))
}

/// For copying with the progress window of Windows, which can take hours.
pub fn paste_client() -> ShellClient {
    ShellClient::new(history::host_program(), Duration::from_secs(24 * 60 * 60))
}

/// Symbols for commands of Windows that come without a picture.
fn windows_glyph(verb: &str) -> Option<&'static str> {
    Some(match verb {
        "edit" => "\u{e70f}",
        "print" | "printto" => "\u{e749}",
        "pintohome" | "pintohomefile" => "\u{e734}",
        "pintostartscreen" | "taskbarpin" => "\u{e718}",
        "previousversions" => "\u{e81c}",
        "link" => "\u{e71b}",
        "runas" | "runasuser" => "\u{e7ef}",
        "setdesktopwallpaper" => "\u{e771}",
        "rotate90" | "rotate270" => "\u{e7ad}",
        "powershell" | "wsl" | "cmd" => "\u{e756}",
        "opennewprocess" => "\u{e8a7}",
        "windows.share" => "\u{e716}",
        _ => return None,
    })
}

fn sign(icon: Option<&Picture>, verb: &str) -> Sign {
    let image = icon.and_then(|p| render_image(p.width, p.height, p.bytes.clone()));
    match image {
        Some(image) => Sign::Image(image),
        None => windows_glyph(verb).map_or(Sign::None, Sign::Glyph),
    }
}

/// Without separators at the ends or next to each other.
fn tidy(mut nodes: Vec<Node>) -> Vec<Node> {
    nodes.dedup_by(|a, b| a.does == Does::Separator && b.does == Does::Separator);
    if nodes
        .last()
        .is_some_and(|node| node.does == Does::Separator)
    {
        nodes.pop();
    }
    if nodes
        .first()
        .is_some_and(|node| node.does == Does::Separator)
    {
        nodes.remove(0);
    }
    nodes
}

/// Turns the flat list of the shell host into menus. `items` begins at this depth.
fn tree(items: &[MenuItem], depth: u32) -> Vec<Node> {
    let mut nodes = Vec::new();
    for (at, item) in items.iter().enumerate() {
        if item.depth != depth {
            continue;
        }
        let does = match item.id {
            _ if item.submenu => {
                let below = &items[at + 1..];
                let end = below.iter().position(|item| item.depth <= depth);
                Does::Submenu(tree(&below[..end.unwrap_or(below.len())], depth + 1))
            }
            Some(id) => Does::Windows(id, item.text.clone()),
            None => {
                nodes.push(Node::separator());
                continue;
            }
        };
        nodes.push(Node {
            text: item.text.clone(),
            sign: sign(item.icon.as_ref(), &item.verb),
            enabled: item.enabled,
            does,
        });
    }
    tidy(nodes)
}

/// What is in the submenu "New" of Windows.
fn new_items(items: &[MenuItem]) -> std::ops::Range<usize> {
    let mut lines = items.iter();
    let at = lines.position(|item| item.submenu && item.depth == 0 && item.verb == "new");
    let Some(at) = at else { return 0..0 };
    let end = lines.position(|item| item.depth == 0);
    at + 1..end.map_or(items.len(), |end| at + 1 + end)
}

fn build(top: &[Command], parts: &[Vec<Part>], fitting: &[Command], host: &Host) -> Vec<Node> {
    let mut windows = match &host.windows {
        Some(Ok(items)) => items.clone(),
        _ => Vec::new(),
    };
    // "New" of Windows goes into ours.
    let mut new = Vec::new();
    let mut only_new = false;
    if parts
        .iter()
        .flatten()
        .any(|part| matches!(part, New | NewHere))
    {
        only_new = parts.iter().flatten().any(|part| matches!(part, NewHere));
        new = match host.windows {
            None => host.new.clone(),
            Some(_) => match new_items(&windows) {
                found if found.is_empty() => Vec::new(),
                found => windows.drain(found.start - 1..found.end).skip(1).collect(),
            },
        };
        new.retain(|item| item.verb != "newfolder");
    }
    let fits = |command: &Command| fitting.contains(command);
    let mut lines = Vec::new();
    for group in parts {
        for part in group {
            match part {
                One(command) => {
                    lines.extend(Some(*command).filter(fits).map(Node::command));
                }
                Named(text, command) => {
                    lines.extend(fits(command).then(|| Node {
                        text: (*text).to_owned(),
                        ..Node::command(*command)
                    }));
                }
                Sub(title, glyph, commands) => {
                    let commands: Vec<Node> = commands
                        .iter()
                        .copied()
                        .filter(fits)
                        .map(Node::command)
                        .collect();
                    if !commands.is_empty() {
                        lines.push(Node {
                            text: (*title).to_owned(),
                            sign: Sign::Glyph(glyph),
                            enabled: true,
                            does: Does::Submenu(commands),
                        });
                    }
                }
                New => {
                    let mut nodes: Vec<Node> = [Command::NewFolder, Command::NewFile]
                        .map(Node::command)
                        .into();
                    nodes.push(Node::separator());
                    nodes.extend(tree(&new, 1));
                    lines.push(Node {
                        text: "New".to_owned(),
                        sign: Sign::Glyph("\u{e710}"),
                        enabled: true,
                        does: Does::Submenu(tidy(nodes)),
                    });
                }
                NewHere => {
                    let own = [
                        ("Folder", Command::NewFolder),
                        ("Text file, or any other type...", Command::NewFile),
                    ];
                    let own = own.into_iter().filter(|(_, command)| fits(command));
                    lines.extend(own.map(|(text, command)| Node {
                        text: text.to_owned(),
                        ..Node::command(command)
                    }));
                    lines.push(Node::separator());
                    lines.extend(tree(&new, 1));
                }
                OpenWith if !fits(&Command::OpenWith) => {}
                OpenWith => {
                    let apps = host.apps.as_deref().unwrap_or_default();
                    if apps.is_empty() {
                        lines.push(Node::command(Command::OpenWith));
                        continue;
                    }
                    let mut nodes: Vec<Node> = apps
                        .iter()
                        .map(|app| Node {
                            text: app.text.clone(),
                            sign: sign(app.icon.as_ref(), ""),
                            enabled: true,
                            does: Does::App(app.verb.clone()),
                        })
                        .collect();
                    nodes.push(Node::separator());
                    nodes.push(Node {
                        text: "Choose another app...".to_owned(),
                        ..Node::command(Command::OpenWith)
                    });
                    lines.push(Node {
                        text: "Open with".to_owned(),
                        does: Does::Submenu(nodes),
                        ..Node::command(Command::OpenWith)
                    });
                }
            }
        }
        lines.push(Node::separator());
    }
    if !only_new {
        lines.extend(tree(&windows, 0));
    }
    let top = top.iter().copied().map(Node::command);
    top.chain(tidy(lines)).collect()
}

/// The height of a menu with everything in it.
fn full_height(nodes: &[Node], top: usize) -> f32 {
    let lines: f32 = nodes[top..].iter().map(Node::height).sum();
    let top = if top > 0 { TOP } else { 0. };
    2. * PADDING + top + lines
}

/// Beside its line, on the side that has room, and always inside the window.
fn beside(parent: (f32, f32), row: f32, height: f32, window: (f32, f32)) -> (f32, f32, f32) {
    let (x, _) = parent;
    let right = x + WIDTH - 4.;
    let x = match right + WIDTH + MARGIN <= window.0 {
        true => right,
        false => (x - WIDTH + 4.).max(MARGIN),
    };
    let height = height.min(window.1 - 2. * MARGIN);
    let y = (row - PADDING).min(window.1 - MARGIN - height).max(MARGIN);
    (x, y, height)
}

/// The names in a folder.
fn names(folder: &Path) -> HashSet<OsString> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.file_name()).collect()
}

impl ContextMenu {
    /// Whether the lines of the last time are shown, so that nobody waits.
    fn is_known(&self) -> bool {
        self.only_new && !self.host.new.is_empty()
    }

    fn rebuild(&mut self) {
        self.nodes = build(&self.top, &self.parts, &self.fitting, &self.host);
        // Our lines come first and keep their places, but one of them can have become a
        // submenu.
        if self.level(self.open.len()).is_none() {
            self.open.clear();
            self.chosen = None;
        }
    }

    /// The lines of an open menu. Zero is the first one.
    fn level(&self, level: usize) -> Option<&[Node]> {
        let mut nodes = &self.nodes[..];
        for at in self.open.get(..level)? {
            match &nodes.get(*at)?.does {
                Does::Submenu(below) => nodes = below,
                _ => return None,
            }
        }
        Some(nodes)
    }

    fn top(&self, level: usize) -> usize {
        if level == 0 { self.top.len() } else { 0 }
    }

    /// The next line that can be chosen.
    fn step(&self, forward: bool) -> Option<usize> {
        let nodes = self.level(self.open.len())?;
        let count = nodes.len();
        let start = match (self.chosen, forward) {
            (Some(at), _) => at,
            (None, true) => count.checked_sub(1)?,
            (None, false) => 0,
        };
        let step = if forward { 1 } else { count.checked_sub(1)? };
        let mut ways = (1..=count).map(|by| (start + by * step) % count);
        ways.find(|&at| nodes[at].enabled)
    }

    fn first(&self, level: usize) -> Option<usize> {
        self.level(level)?.iter().position(|node| node.enabled)
    }

    fn images(&self) -> Vec<Arc<RenderImage>> {
        fn add(nodes: &[Node], images: &mut Vec<Arc<RenderImage>>) {
            for node in nodes {
                if let Sign::Image(image) = &node.sign {
                    images.push(image.clone());
                }
                if let Does::Submenu(below) = &node.does {
                    add(below, images);
                }
            }
        }
        let mut images = Vec::new();
        add(&self.nodes, &mut images);
        images
    }
}

impl Browser {
    /// Opens the menu with the keyboard, beside the list.
    pub fn open_menu_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let about = if self.tab().marked.is_empty() {
            About::Folder
        } else {
            About::Items
        };
        let position = self.menu_place(window);
        self.open_menu(about, None, position, window, cx);
    }

    /// For a menu that is opened without the mouse.
    fn menu_place(&self, window: &Window) -> Point<Pixels> {
        let sidebar = if self.settings.show_sidebar {
            self.settings.sidebar_width as f32
        } else {
            0.
        };
        let place = self.pane_place(self.active_pane);
        let left = self.pane_width(self.active_pane, window) * place.column as f32;
        // The title bar, the navigation, the toolbar and the tabs.
        const ABOVE: f32 = 164.;
        let height = f32::from(window.viewport_size().height) - ABOVE;
        let top = ABOVE + height * place.row as f32 / place.rows as f32;
        point(px(sidebar + left + 60.), px(top))
    }

    /// The list of a toolbar button, below it. With a shortcut or without the button, the list
    /// stands where the right-click menu would.
    pub fn open_button_menu(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let about = match command {
            Command::ViewMenu => About::View,
            Command::SortMenu => About::Sort,
            _ => About::New,
        };
        let place = self.menu_places.borrow().get(&command).copied();
        let position = match place {
            Some(place) if crate::direction::is_right_to_left() => {
                point(place.right(), place.bottom() + px(4.))
            }
            Some(place) => point(place.left(), place.bottom() + px(4.)),
            None => self.menu_place(window),
        };
        self.open_menu(about, None, position, window, cx);
    }

    pub fn open_menu(
        &mut self,
        about: About,
        place: Option<&Path>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let packed = self.tab().archive.is_some() && matches!(about, About::Items | About::Folder);
        let remote = match about {
            About::Place | About::FoundFile => place.is_some_and(remote::is_remote),
            _ => remote::is_remote(&self.tab().path),
        };
        let listed = is_server(&self.tab().path) && !matches!(about, About::Place);
        let none: &[Command] = &[];
        let of_bin = is_bin(place.unwrap_or(&self.tab().path));
        let (paths, top, groups) = match about {
            About::Items if of_bin => (vec![bin()], none, DELETED),
            About::Folder | About::Place if of_bin => (vec![bin()], none, &DELETED[2..]),
            About::Items if packed => (self.tab().marked_paths(), none, PACKED),
            About::Folder if packed => (vec![self.tab().path.clone()], none, &PACKED[1..]),
            About::Items if listed => (self.tab().marked_paths(), none, SHARES),
            About::Folder if listed => (vec![self.tab().path.clone()], none, SERVER),
            About::Items if remote => (self.tab().marked_paths(), none, REMOTE),
            About::Items => (self.tab().marked_paths(), ITEM_TOP, ITEM),
            About::Folder => (vec![self.tab().path.clone()], FOLDER_TOP, FOLDER),
            About::New => (vec![self.tab().path.clone()], none, NEW),
            About::View => (vec![self.tab().path.clone()], none, VIEWS),
            About::Sort => (vec![self.tab().path.clone()], none, ORDERS),
            About::Place => (place.map(Path::to_owned).into_iter().collect(), none, PLACE),
            About::FoundFile => {
                let found = place.map(Path::to_owned).into_iter().collect();
                (found, ITEM_TOP, FOUND)
            }
        };
        if paths.is_empty() || !of_bin && paths.iter().any(|path| is_page(path)) {
            return;
        }
        let folders = match about {
            About::Items => self.tab().marked_entries().all(|entry| entry.is_dir()),
            About::FoundFile => false,
            _ => true,
        };
        let server = listed && about != About::FoundFile || paths.iter().any(|p| is_server(p));
        let archives = packed || paths.iter().all(|path| Format::of(path).is_some());
        let two_panes = self.panes.len() > 1;
        let fits = |command: &Command| match command {
            command if remote && !remote::works(*command) => false,
            command if server && !network::works(*command) => false,
            Command::CopyToOtherPane => two_panes,
            Command::ExtractHere => archives,
            Command::ExtractToOtherPane => archives && two_panes,
            Command::TestArchive => archives && paths.len() == 1,
            Command::Delete => about != About::Folder,
            Command::MeasureSpace => folders && paths.len() == 1,
            Command::OrganizeFolder => about == About::Folder,
            Command::CompareFolders => folders && paths.len() == 2,
            Command::CompareFiles => !folders && paths.len() == 2,
            Command::Checksums => !folders,
            Command::EditDetails => paths.iter().all(|path| Media::of(path).is_some()),
            Command::ShowHiddenData => paths.len() == 1,
            Command::Lock => paths.len() == 1 && !is_locked(&paths[0]),
            Command::Unlock | Command::LookInside | Command::ChangeLockPassword => {
                paths.len() == 1 && is_locked(&paths[0])
            }
            Command::Shred => about != About::Folder,
            Command::JoinParts => paths.len() == 1 && first_part(&paths[0]).is_some(),
            Command::ConvertImages => paths.iter().all(|path| {
                let ending = path.extension().and_then(|ending| ending.to_str());
                ending.is_some_and(|ending| Category::of(ending) == Category::Image)
            }),
            Command::OpenInNewTab => folders,
            Command::OpenTerminal => folders && paths.len() == 1,
            Command::OpenWith => !folders,
            Command::MapDrive => folders && paths.len() == 1 && network::can_be_drive(&paths[0]),
            Command::Share => !folders,
            // Several selected items open the batch rename.
            Command::Rename => paths.len() == 1 || about == About::Items,
            Command::KeepOnDevice | Command::FreeUpSpace => self.in_onedrive(&paths[0]),
            Command::EjectDrive => self.can_eject(&paths[0]),
            Command::ReconnectDrive | Command::DisconnectDrive => self
                .drives
                .iter()
                .any(|drive| drive.kind == DriveKind::Network && drive.root == paths[0]),
            _ => true,
        };
        let fitting = |command: &Command| fits(command);
        let top: Vec<Command> = top.iter().copied().filter(fitting).collect();
        let fitting: Vec<Command> = Command::ALL.iter().copied().filter(fitting).collect();
        let id = self.new_id();
        let too_many = paths.len() > MOST_ITEMS;
        let no_windows =
            of_bin || packed || remote || server || matches!(about, About::View | About::Sort);
        let only_new = about == About::New;
        let inside = only_new || about == About::Folder;
        // One program is started for all files, which Windows offers only for one type.
        let ending = |path: &PathBuf| path.extension().map(|e| e.to_string_lossy().to_lowercase());
        let ending = paths.first().and_then(ending).filter(|_| !folders);
        let mut menu = ContextMenu {
            id,
            position,
            paths: paths.clone(),
            inside,
            only_new,
            parts: groups.iter().map(|group| group.to_vec()).collect(),
            top,
            fitting,
            host: Host {
                apps: None,
                windows: match (no_windows, too_many) {
                    (true, _) => Some(Ok(Vec::new())),
                    (_, true) => Some(Err("Too many items for the Windows menu".to_owned())),
                    _ => None,
                },
                new: self.new_items.clone(),
            },
            nodes: Vec::new(),
            open: Vec::new(),
            chosen: None,
            hovered: None,
            y: 0.,
            scrolls: (0..8).map(|_| ScrollHandle::new()).collect(),
            is_file: about == About::FoundFile,
            elsewhere: matches!(about, About::FoundFile | About::Place),
        };
        menu.rebuild();
        let later = match menu.host.windows {
            // Room for what Windows usually has, the first time.
            None if only_new && self.new_items.is_empty() => USUAL,
            None if only_new => 0.,
            None => self.menu_extra,
            Some(_) => 0.,
        };
        let height = full_height(&menu.nodes, menu.top.len()) + later;
        let room = f32::from(window.viewport_size().height) - MARGIN - height;
        menu.y = f32::from(position.y).min(room).max(MARGIN);
        let waits = menu.host.windows.is_none();
        self.close_menu();
        self.context = Some(menu);
        self.overlay = Overlay::Menu;
        self.menu_focus.focus(window, cx);
        cx.notify();
        if !waits {
            return;
        }
        let shell = self.menu_shell.clone();
        cx.spawn(async move |this, cx| {
            let mut requests = vec![match inside {
                true => Request::FolderMenu(paths[0].clone()),
                false => Request::Menu(paths),
            }];
            if let Some(ending) = ending {
                requests.push(Request::Apps(ending));
            }
            // The programs are known sooner than the rest.
            while let Some(request) = requests.pop() {
                let shell = shell.clone();
                let is_menu = requests.is_empty();
                let work = async move {
                    let mut items = Vec::new();
                    let result = lock(&shell).call(&request, |answer| {
                        if let Response::Item(item) = answer {
                            items.push(item);
                        }
                    });
                    result.map(|()| items).map_err(|error| error.to_string())
                };
                let answer = cx.background_executor().spawn(work).await;
                let _ = this.update(cx, |this, cx| {
                    let Some(menu) = this.context.as_mut().filter(|menu| menu.id == id) else {
                        return;
                    };
                    let before = full_height(&menu.nodes, menu.top.len());
                    if let (true, Ok(items)) = (is_menu, &answer) {
                        // Where nothing may be written, Windows offers at most a folder.
                        let new = &items[new_items(items)];
                        if new.len() > 1 {
                            this.new_items = new.to_vec();
                        }
                    }
                    match is_menu {
                        true => menu.host.windows = Some(answer),
                        false => menu.host.apps = Some(answer.unwrap_or_default()),
                    }
                    let old = menu.images();
                    menu.rebuild();
                    if is_menu && !only_new {
                        let after = full_height(&menu.nodes, menu.top.len());
                        this.menu_extra = after - before;
                    }
                    this.unused_images.extend(old);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Reads a menu that nobody sees. The first one takes seconds, because Windows loads all
    /// extensions for it. Then the first real menu is complete at once.
    pub fn warm_menu(&self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        let shell = self.menu_shell.clone();
        cx.spawn(async move |_, cx| {
            // The window and the first folder come first.
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let work = async move {
                let windows = std::env::var_os("SystemRoot").map(PathBuf::from);
                let Some(windows) = windows else { return };
                let requests = [
                    Request::Apps("txt".to_owned()),
                    Request::Menu(vec![windows.join("win.ini")]),
                    Request::FolderMenu(windows),
                ];
                for request in requests {
                    // The real menu will report what is wrong.
                    let _ = lock(&shell).call(&request, |_| {});
                }
            };
            cx.background_executor().spawn(work).await;
        })
        .detach();
    }

    pub fn close_menu(&mut self) {
        if let Some(menu) = self.context.take() {
            self.unused_images.extend(menu.images());
        }
    }

    pub fn on_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.context.as_mut() else {
            return;
        };
        let level = menu.open.len();
        let in_top = menu.chosen.is_some_and(|at| at < menu.top(level));
        let chosen = menu.chosen.and_then(|at| menu.level(level)?.get(at));
        let is_submenu = chosen.is_some_and(|node| matches!(node.does, Does::Submenu(_)));
        match crate::direction::key(&event.keystroke.key) {
            "down" => menu.chosen = menu.step(true),
            "up" => menu.chosen = menu.step(false),
            "right" if in_top => menu.chosen = menu.step(true),
            "left" if in_top => menu.chosen = menu.step(false),
            "home" => menu.chosen = menu.first(level),
            "end" => {
                menu.chosen = None;
                menu.chosen = menu.step(false);
            }
            "right" | "enter" | "space" if is_submenu => {
                menu.open.extend(menu.chosen);
                menu.chosen = menu.first(level + 1);
            }
            "left" if level > 0 => menu.chosen = menu.open.pop(),
            "enter" | "space" => {
                if let Some(node) = chosen.cloned() {
                    self.choose(node, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            // A letter goes to the next line that begins with it.
            letter if letter.chars().count() == 1 => {
                let start = menu.chosen;
                let count = menu.level(level).map_or(0, <[Node]>::len);
                for _ in 0..count {
                    menu.chosen = menu.step(true);
                    let node = menu.chosen.and_then(|at| menu.level(level)?.get(at));
                    let text = node.map(|node| tr(node.text.clone()).to_lowercase());
                    if text.is_some_and(|text| text.starts_with(letter)) {
                        break;
                    }
                }
                let node = menu.chosen.and_then(|at| menu.level(level)?.get(at));
                let text = node.map(|node| tr(node.text.clone()).to_lowercase());
                if !text.is_some_and(|text| text.starts_with(letter)) {
                    menu.chosen = start;
                }
            }
            _ => return,
        }
        let level = menu.open.len();
        if let Some(at) = menu.chosen
            && let Some(row) = at.checked_sub(menu.top(level))
        {
            // The top row is the first child.
            menu.scrolls[level].scroll_to_item(row + usize::from(menu.top(level) > 0));
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Opens or closes submenus when the mouse stays on a line.
    fn hover_menu(&mut self, level: usize, at: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.context.as_mut() else {
            return;
        };
        menu.hovered = Some((level, at));
        let id = menu.id;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER).await;
            let _ = this.update(cx, |this, cx| {
                let menu = this.context.as_mut();
                let stays =
                    |menu: &&mut ContextMenu| menu.id == id && menu.hovered == Some((level, at));
                if let Some(menu) = menu.filter(stays) {
                    menu.show_level(level, at);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn choose(&mut self, node: Node, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(menu) = &self.context else {
            return;
        };
        let (paths, inside) = (menu.paths.clone(), menu.inside);
        let (is_file, elsewhere) = (menu.is_file, menu.elsewhere);
        let below = menu.open.first().and_then(|at| menu.nodes.get(*at));
        let makes = menu.only_new || inside && below.is_some_and(|node| node.text == "New");
        match node.does {
            Does::Separator | Does::Submenu(_) => {}
            Does::Command(command) => {
                self.dismiss(window, cx);
                self.acting_on = Some(paths);
                self.acting_on_file = is_file;
                self.acting_elsewhere = elsewhere;
                self.run(command, window, cx);
                self.acting_on = None;
                self.acting_on_file = false;
                self.acting_elsewhere = false;
            }
            Does::App(app) => {
                self.dismiss(window, cx);
                self.ask_menu_host(Request::OpenIn(app, paths), cx);
            }
            Does::Windows(id, text) => {
                self.dismiss(window, cx);
                let folder = paths.first().cloned().filter(|_| makes);
                let request = Request::Invoke {
                    inside,
                    paths,
                    id,
                    text,
                };
                match folder {
                    Some(folder) => self.make_with_windows(request, folder, window, cx),
                    None => self.ask_menu_host(request, cx),
                }
            }
        }
    }

    /// Lets Windows make a new file, then selects it and asks for its name, as Explorer does.
    fn make_with_windows(
        &mut self,
        request: Request,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.menu_shell.clone();
        let place = folder.clone();
        cx.spawn_in(window, async move |this, cx| {
            let work = async move {
                let before = names(&place);
                lock(&shell).call(&request, |_| {})?;
                // Windows answers before the file is there. Some entries open a dialog first.
                for _ in 0..50 {
                    std::thread::sleep(Duration::from_millis(100));
                    if let Some(name) = names(&place).difference(&before).next() {
                        return Ok(Some(name.clone()));
                    }
                }
                Ok(None)
            };
            let made = cx.background_executor().spawn(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let made: Result<Option<OsString>, apilage_shell_host::HostError> = made;
                match made {
                    Ok(Some(name)) => {
                        let path = folder.join(&name);
                        if this.tab().path == folder {
                            this.tab_mut().reselect = Some(name);
                            // A shortcut asks its own questions.
                            let link = path.extension().is_some_and(|ending| ending == "lnk");
                            if this.overlay == Overlay::None && !link {
                                this.ask_name(Naming::Item(path), window, cx);
                            }
                        }
                        this.refresh(&[folder], cx);
                    }
                    // Cancelled, or it takes longer. The list shows it when it comes.
                    Ok(None) => {}
                    Err(error) => this.message = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends a request that answers at once, such as showing a dialog of Windows.
    pub fn ask_menu_host(&mut self, request: Request, cx: &mut Context<Self>) {
        self.ask_host(self.menu_shell.clone(), request, cx, |_, _| {});
    }

    /// Runs `then` only if it worked.
    pub fn ask_host(
        &self,
        shell: history::Shell,
        request: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let work = async move { lock(&shell).call(&request, |_| {}) };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => then(this, cx),
                    Err(error) => this.message = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context.as_ref()?;
        let size = window.viewport_size();
        let size = (f32::from(size.width), f32::from(size.height));
        // From the side where the reading begins, like all places below.
        let x = crate::direction::from_start(menu.position.x, px(size.0));
        let x = f32::from(x).min(size.0 - WIDTH - MARGIN);
        let mut place = (x.max(MARGIN), menu.y);
        let done = self.motion.overlay(window, cx);
        let mut panels = Vec::new();
        for level in 0..=menu.open.len() {
            let Some(nodes) = menu.level(level) else {
                break;
            };
            let top = menu.top(level);
            let mut height = full_height(nodes, top);
            if level == 0 {
                // A line that tells about the part of Windows.
                let ready = matches!(menu.host.windows, Some(Ok(_))) || menu.is_known();
                height += if ready { 0. } else { ROW };
                height = height.min(size.1 - MARGIN - menu.y);
            } else {
                let parent = &menu.level(level - 1)?[menu.top(level - 1)..];
                let at = menu.open[level - 1] - menu.top(level - 1);
                let above: f32 = parent[..at].iter().map(Node::height).sum();
                let above = above + if menu.top(level - 1) > 0 { TOP } else { 0. };
                let scrolled = f32::from(menu.scrolls[level - 1].offset().y);
                let row = place.1 + PADDING + above + scrolled;
                let (x, y, fits) = beside(place, row, height, size);
                place = (x, y);
                height = fits;
            }
            let panel = self.render_panel(menu, level, place, height, cx);
            panels.push(panel.appearing(done, false).into_any_element());
        }
        let close = || cx.listener(|this, _: &MouseDownEvent, window, cx| this.dismiss(window, cx));
        Some(
            deferred(
                div()
                    .id("context-menu")
                    .debug_selector(|| "context-menu".to_owned())
                    .role(Role::Menu)
                    .aria_label(tr("Actions"))
                    .track_focus(&self.menu_focus)
                    .on_key_down(cx.listener(Self::on_menu_key))
                    .absolute()
                    .inset_0()
                    // A click beside the menu only closes it.
                    .occlude()
                    .on_mouse_down(MouseButton::Left, close())
                    .on_mouse_down(MouseButton::Right, close())
                    .children(panels),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn render_panel(
        &self,
        menu: &ContextMenu,
        level: usize,
        (x, y): (f32, f32),
        height: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let primary = theme.primary;
        let (hover, active, muted, border, background) = (
            theme.list_hover,
            theme.list_active,
            theme.muted_foreground,
            theme.border,
            theme.popover,
        );
        let nodes = menu.level(level).unwrap_or_default();
        let top = menu.top(level);
        let is_last = level == menu.open.len();
        let is_chosen = |at: usize| match is_last {
            true => menu.chosen == Some(at),
            false => menu.open[level] == at,
        };
        let symbol = |sign: &Sign, size: f32| match sign {
            Sign::None => div().into_any_element(),
            Sign::Glyph(glyph) => icon(glyph).text_size(px(size)).into_any_element(),
            Sign::Image(image) => img(ImageSource::Render(image.clone()))
                .size(px(16.))
                .object_fit(ObjectFit::ScaleDown)
                .into_any_element(),
        };
        let is_on = |node: &Node| match node.does {
            Does::Command(command) => self.is_on(command),
            _ => false,
        };
        // Beside the choice that counts now. The other lines keep the same distance.
        let dots = nodes[top..].iter().any(is_on);
        let item = |at: usize, node: &Node| {
            let label = tr(node.text.clone());
            let chosen = is_chosen(at);
            let clicked = node.clone();
            div()
                .id(("menu", level * 1000 + at))
                .debug_selector({
                    let text = node.text.clone();
                    move || format!("menu-{text}")
                })
                .role(Role::MenuItem)
                .aria_label(label)
                .when(chosen, |row| row.aria_active_descendant().bg(active))
                .row()
                .flex_none()
                .items_center()
                .rounded(px(4.))
                .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                    if *inside {
                        this.hover_menu(level, at, cx);
                    }
                }))
                .when(!node.enabled, |row| row.opacity(0.45))
                .when(node.enabled, |row| {
                    row.cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            match (&clicked.does, &mut this.context) {
                                (Does::Submenu(_), Some(menu)) => {
                                    menu.show_level(level, at);
                                    cx.notify();
                                }
                                _ => this.choose(clicked.clone(), window, cx),
                            }
                        }))
                })
        };
        let buttons = nodes[..top].iter().enumerate().map(|(at, node)| {
            let name = match node.does {
                Does::Command(command) => command.short_title(),
                _ => "",
            };
            item(at, node)
                .flex_1()
                .flex_col()
                .justify_center()
                .gap_1()
                .h(px(TOP - LINE))
                .child(symbol(&node.sign, 16.))
                .child(div().text_xs().child(tr(name)))
        });
        let buttons = (top > 0).then(|| {
            div()
                .row()
                .flex_none()
                .h(px(TOP - LINE / 2.))
                .mb(px(LINE / 2.))
                .border_b_1()
                .border_color(border)
                .children(buttons)
        });
        let rows = nodes.iter().enumerate().skip(top).map(|(at, node)| {
            let keys = match node.does {
                Does::Separator => {
                    return div()
                        .row()
                        .flex_none()
                        .items_center()
                        .h(px(LINE))
                        .child(div().w_full().h(px(1.)).bg(border))
                        .into_any_element();
                }
                Does::Command(Command::Open) => Some("Enter".to_owned()),
                Does::Command(command) => {
                    let keys = self.settings.keys(command);
                    keys.first().map(|keys| format::keys(keys))
                }
                _ => None,
            };
            let arrow = matches!(node.does, Does::Submenu(_));
            let on = is_on(node);
            item(at, node)
                .gap_2()
                .h(px(ROW))
                .px_2()
                .aria_selected(on)
                .when(dots, |row| {
                    let dot = div().flex_none().size(px(5.)).rounded(px(3.));
                    row.child(dot.when(on, |dot| {
                        dot.debug_selector(|| format!("on-{}", node.text))
                            .bg(primary)
                    }))
                })
                .child(
                    div()
                        .row()
                        .flex_none()
                        .justify_center()
                        .w(px(20.))
                        .child(symbol(&node.sign, 15.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(tr(node.text.clone())),
                )
                .children(keys.map(|keys| div().text_xs().text_color(muted).child(keys)))
                .children(arrow.then(|| {
                    icon(crate::direction::onward())
                        .text_size(px(10.))
                        .text_color(muted)
                }))
                .into_any_element()
        });
        let note = match &menu.host.windows {
            None if menu.is_known() => None,
            None => Some("Reading the Windows menu...".to_owned()),
            Some(Err(message)) => Some(format!("Windows menu: {message}")),
            Some(Ok(_)) => None,
        };
        let note = note.filter(|_| level == 0).map(|note| {
            div()
                .row()
                .flex_none()
                .items_center()
                .h(px(ROW))
                .px_2()
                .text_xs()
                .text_color(muted)
                .child(div().truncate().child(tr(note)))
        });
        div()
            .id(("menu-panel", level))
            .absolute()
            .at_start(px(x))
            .top(px(y))
            .w(px(WIDTH))
            .h(px(height))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .overflow_y_scroll()
            .track_scroll(&menu.scrolls[level])
            .p(px(PADDING - 1.))
            .flex()
            .flex_col()
            .text_sm()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(background)
            .shadow_lg()
            .children(buttons)
            .children(rows)
            .children(note)
    }
}

impl ContextMenu {
    /// Closes what is open beside this line, and opens it if it is a submenu.
    fn show_level(&mut self, level: usize, at: usize) {
        if self.open.get(level) == Some(&at) {
            return;
        }
        self.open.truncate(level);
        self.chosen = None;
        let node = self.level(level).and_then(|nodes| nodes.get(at));
        let opens = node.is_some_and(|node| node.enabled && matches!(node.does, Does::Submenu(_)));
        if opens && level + 1 < self.scrolls.len() {
            self.open.push(at);
            self.scrolls[level + 1] = ScrollHandle::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, depth: u32, submenu: bool) -> MenuItem {
        MenuItem {
            id: (!submenu && !text.is_empty()).then_some(1),
            depth,
            enabled: true,
            submenu,
            text: text.to_owned(),
            verb: text.to_lowercase(),
            icon: None,
        }
    }

    fn texts(nodes: &[Node]) -> Vec<&str> {
        nodes.iter().map(|node| &node.text[..]).collect()
    }

    fn below<'a>(nodes: &'a [Node], text: &str) -> &'a [Node] {
        let node = nodes.iter().find(|node| node.text == text).unwrap();
        match &node.does {
            Does::Submenu(nodes) => nodes,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn submenus_keep_their_items_and_separators_stay_tidy() {
        let items = [
            item("", 0, false),
            item("Send to", 0, true),
            item("Desktop", 1, false),
            item("More", 1, true),
            item("Mail", 2, false),
            item("Scan", 0, false),
            item("", 0, false),
            item("", 0, false),
        ];
        let nodes = tree(&items, 0);
        assert_eq!(texts(&nodes), ["Send to", "Scan"]);
        let send = below(&nodes, "Send to");
        assert_eq!(texts(send), ["Desktop", "More"]);
        assert_eq!(texts(below(send, "More")), ["Mail"]);
    }

    #[test]
    fn programs_and_new_files_go_into_our_submenus() {
        let host = Host {
            apps: Some(vec![item("Paint", 0, false)]),
            windows: Some(Ok(vec![
                item("New", 0, true),
                item("NewFolder", 1, false),
                item("Document", 1, false),
                item("Scan", 0, false),
            ])),
            new: Vec::new(),
        };
        let parts = [
            vec![New, OpenWith],
            vec![One(Command::Properties), COMPRESS],
        ];
        let fitting = [Command::OpenWith, Command::Properties, Command::Cut];
        let nodes = build(&[Command::Cut], &parts, &fitting, &host);
        // Nothing in "Compress" fits, so it is not there.
        let expected = ["Cut", "New", "Open with", "", "Properties", "", "Scan"];
        assert_eq!(texts(&nodes), expected);
        let new = below(&nodes, "New");
        assert_eq!(texts(new), ["New folder", "New file", "", "Document"]);
        let apps = below(&nodes, "Open with");
        assert_eq!(texts(apps), ["Paint", "", "Choose another app..."]);
        // The list of the button has nothing else in it.
        let own = [Command::NewFolder, Command::NewFile];
        let here = build(&[], &[vec![NewHere]], &own, &host);
        assert_eq!(
            texts(&here),
            ["Folder", "Text file, or any other type...", "", "Document"]
        );
        // Until Windows has answered, it shows what was there the last time.
        let known = Host {
            new: vec![item("Picture", 1, false)],
            ..Default::default()
        };
        let here = build(&[], &[vec![NewHere]], &own[..1], &known);
        assert_eq!(texts(&here), ["Folder", "", "Picture"]);
        let waiting = build(&[], &parts, &fitting, &Host::default());
        assert_eq!(texts(&waiting), ["New", "Open with...", "", "Properties"]);
    }

    #[test]
    fn submenus_stay_inside_the_window() {
        let window = (1000., 700.);
        // Room on the right.
        assert_eq!(beside((100., 50.), 200., 300., window), (406., 195., 300.));
        // No room on the right, and little below.
        let (x, y, height) = beside((680., 50.), 600., 300., window);
        assert_eq!((x, y, height), (374., 392., 300.));
        // Higher than the window.
        let (_, y, height) = beside((100., 50.), 200., 5000., window);
        assert_eq!((y, height), (MARGIN, 700. - 2. * MARGIN));
    }
}
