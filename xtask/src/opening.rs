// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Measures the time from pressing Enter on a folder to its content on the screen, in APILAGEFile
//! and in File Explorer. Both are only looked at from the outside, in the same way: pictures of
//! the screen are taken as fast as Windows makes new ones, and compared afterwards. So nothing
//! has to be believed that a program says about itself.
//!
//! ADR 0024 tells what the numbers mean and where the comparison is not fair.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hasher};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_DOWN, VK_LEFT, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW, SW_MINIMIZE, SW_RESTORE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow, WM_CLOSE,
};
use windows::core::BOOL;

const USAGE: &str = "Usage: cargo xtask measure-opening [options]

  --files 1000,10000    How many files the folders have. Otherwise 1000,10000,100000
  --runs 5              How many new windows are opened for each number
  --program <file>      Another apilagefile.exe than the release build
  --pictures <folder>   Keep a picture of each opened folder in a new folder, to check them
  --without-explorer    Measure only APILAGEFile

Windows open and close, and keys are pressed. Do not use the computer in the meantime, and keep
the mouse at the edge of the screen.";

const SIZES: [usize; 3] = [1_000, 10_000, 100_000];
const PLACE: (i32, i32, i32, i32) = (60, 60, 1200, 800);
/// Leaves out the round corners of the window and what shines through at its edge.
const EDGE: i32 = 12;
/// The picture is the last one if nothing changes for so long after opening a folder.
const DONE: Duration = Duration::from_secs(4);
/// The same before a key is pressed.
const QUIET: Duration = Duration::from_millis(1500);
/// How long the new window may take to come to the front.
const FRONT: Duration = Duration::from_secs(5);
const NOT_IN_FRONT: &str = "another window is in front, so no key was pressed. Start this from a \
                            window that is in front, and do not use the computer in the meantime";
const LONGEST: Duration = Duration::from_secs(120);
const START: Duration = Duration::from_secs(30);

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    files: Vec<usize>,
    runs: usize,
    program: Option<PathBuf>,
    pictures: Option<PathBuf>,
    explorer: bool,
}

impl Options {
    fn parse(arguments: &[&str]) -> Option<Self> {
        let mut options = Self {
            files: SIZES.to_vec(),
            runs: 5,
            program: None,
            pictures: None,
            explorer: true,
        };
        let mut arguments = arguments.iter();
        while let Some(argument) = arguments.next() {
            let mut value = || arguments.next().copied();
            match *argument {
                "--files" => {
                    let numbers = value()?.split(',').map(|number| number.parse().ok());
                    options.files = numbers.collect::<Option<_>>()?;
                }
                "--runs" => options.runs = value()?.parse().ok()?,
                "--program" => options.program = Some(value()?.into()),
                "--pictures" => options.pictures = Some(value()?.into()),
                "--without-explorer" => options.explorer = false,
                _ => return None,
            }
        }
        let sensible = options.runs > 0
            && !options.files.is_empty()
            && options
                .files
                .iter()
                .all(|count| (100..=1_000_000).contains(count));
        sensible.then_some(options)
    }
}

pub fn run(arguments: &[&str]) -> Result<(), String> {
    let options = Options::parse(arguments).ok_or(USAGE)?;
    let program = match &options.program {
        Some(program) => program.clone(),
        None => release_program()?,
    };
    if !program.is_file() {
        return Err(format!(
            "{} is missing. Run cargo build --release -p apilage-app first.",
            program.display()
        ));
    }
    if let Some(folder) = &options.pictures {
        // Fails if it is there, so nothing is overwritten.
        fs::create_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    // SAFETY: takes no pointers. Without it, Windows would report scaled sizes.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(text)?;

    let folder = tempfile::Builder::new()
        .prefix("apilage-opening-")
        .tempdir()
        .map_err(text)?;
    let mut programs = vec![Program::Ours(program)];
    if options.explorer {
        programs.push(Program::Explorer);
    }
    println!("| Files | Program | Opened | First rows | Finished | Range of finished |");
    println!("|---|---|---|---|---|---|");
    let mut steps = Vec::new();
    // A program that failed is not started again. What the other one needed is still worth
    // knowing.
    let mut faults: Vec<Option<String>> = programs.iter().map(|_| None).collect();
    for count in &options.files {
        let place = folder.path().join(format!("apilage-opening-{count}"));
        make_files(&place.join("files"), *count)?;
        let mut results: Vec<[Vec<Times>; 2]> =
            programs.iter().map(|_| Default::default()).collect();
        for run in 0..options.runs {
            // In turn, so that a load on the computer meets both.
            for ((program, results), fault) in programs.iter().zip(&mut results).zip(&mut faults) {
                if fault.is_some() {
                    continue;
                }
                let name = program.name();
                let keep = options.pictures.as_ref().filter(|_| run == 0);
                let keep = keep.map(|folder| folder.join(format!("{count} files, {name}")));
                match open_twice(program, folder.path(), &place, keep.as_deref(), &mut steps) {
                    Ok(times) => {
                        for (list, times) in results.iter_mut().zip(times) {
                            list.push(times);
                        }
                    }
                    Err(error) => *fault = Some(format!("{name}, {count} files: {error}")),
                }
            }
        }
        for (program, results) in programs.iter().zip(&results) {
            for (kind, times) in ["for the first time", "again"].iter().zip(results) {
                // A median of fewer runs than asked for would say something else.
                if times.len() == options.runs {
                    println!("{}", row(*count, program.name(), kind, times));
                }
            }
        }
    }
    println!("\nTime between two pictures: median {} ms.", median(&steps));
    println!("Each time is up to one such step too long, and never too short.");
    let faults: Vec<String> = faults.into_iter().flatten().collect();
    match faults.is_empty() {
        true => Ok(()),
        false => Err(faults.join("\n")),
    }
}

fn release_program() -> Result<PathBuf, String> {
    // This tool is in target/debug.
    let own = std::env::current_exe().map_err(text)?;
    let target = own.ancestors().nth(2).ok_or("this program has no folder")?;
    Ok(target.join("release/apilagefile.exe"))
}

/// Empty files, because only the list is measured.
fn make_files(folder: &Path, count: usize) -> Result<(), String> {
    fs::create_dir_all(folder).map_err(text)?;
    for number in 1..=count {
        File::create_new(folder.join(format!("file {number:06}.txt"))).map_err(text)?;
    }
    Ok(())
}

fn median(times: &[u128]) -> u128 {
    let mut times = times.to_vec();
    times.sort_unstable();
    times.get(times.len() / 2).copied().unwrap_or_default()
}

/// In milliseconds after the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Times {
    /// From here on the upper rows are as at the end.
    rows: u128,
    /// From here on everything beside the sidebar is as at the end.
    all: u128,
}

fn row(count: usize, program: &str, kind: &str, times: &[Times]) -> String {
    let rows: Vec<u128> = times.iter().map(|times| times.rows).collect();
    let all: Vec<u128> = times.iter().map(|times| times.all).collect();
    let least = all.iter().min().copied().unwrap_or_default();
    let most = all.iter().max().copied().unwrap_or_default();
    format!(
        "| {count} | {program} | {kind} | {} ms | {} ms | {least} to {most} ms |",
        median(&rows),
        median(&all)
    )
}

enum Program {
    Ours(PathBuf),
    Explorer,
}

/// A window that this tool opened. It is closed at the end, also after an error.
struct Opened {
    window: HWND,
    child: Option<Child>,
}

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: a message without pointers.
        let _ = unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            // SAFETY: takes any value.
            if !unsafe { IsWindow(Some(self.window)) }.as_bool() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(child) = &mut self.child {
            let started = Instant::now();
            while matches!(child.try_wait(), Ok(None)) {
                if started.elapsed() > Duration::from_secs(5) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

impl Program {
    fn name(&self) -> &'static str {
        match self {
            Self::Ours(_) => "APILAGEFile",
            Self::Explorer => "File Explorer",
        }
    }

    /// Opens `place` in a new window, with the folder "files" selected.
    fn start(&self, own: &Path, place: &Path) -> Result<Opened, String> {
        let files = place.join("files");
        let before = windows();
        let mut child = match self {
            Self::Ours(program) => {
                let settings = own.join("settings/settings.toml");
                write_settings(&settings, own)?;
                let mut command = Command::new(program);
                command.arg("--settings").arg(settings).arg("--select");
                command.arg(files).spawn()
            }
            Self::Explorer => {
                // Explorer has its own rules for quotes.
                let mut argument = OsString::from("/select,\"");
                argument.push(&files);
                argument.push("\"");
                Command::new("explorer.exe").raw_arg(argument).spawn()
            }
        }
        .map_err(text)?;
        let id = child.id();
        let title = place.file_name().unwrap_or_default();
        let started = Instant::now();
        while started.elapsed() < START {
            let found = windows().into_iter().find(|window| {
                !before.contains(window)
                    && match self {
                        Self::Ours(_) => process_of(*window) == id,
                        // Its windows belong to a process that was there before.
                        Self::Explorer => {
                            class_of(*window) == "CabinetWClass" && has_title(*window, title)
                        }
                    }
            });
            if let Some(window) = found {
                let child = matches!(self, Self::Ours(_)).then_some(child);
                let window = HWND(window as *mut _);
                return Ok(Opened { window, child });
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if matches!(self, Self::Ours(_)) {
            let _ = child.kill();
            let _ = child.wait();
        }
        Err(
            "no new window appeared. If the program put the folder into a window that was \
             already open, please close the tab"
                .to_owned(),
        )
    }
}

/// Everything that is not about the list is turned off. The search index stays empty. The window is
/// solid, because what moves behind it would look like a change in it.
fn write_settings(file: &Path, own: &Path) -> Result<(), String> {
    let folder = file.parent().ok_or("no folder")?;
    let nothing = own.join("nothing");
    fs::create_dir_all(&nothing).map_err(text)?;
    if folder.exists() {
        // Only ours, below the temporary folder. A new window must not know the last one.
        fs::remove_dir_all(folder).map_err(text)?;
    }
    fs::create_dir_all(folder).map_err(text)?;
    let nothing = nothing
        .to_str()
        .ok_or("the temporary folder has a strange name")?;
    let settings = format!(
        "backdrop = \"solid\"\nshow-preview = false\ncheck-updates = false\nsearch-folders = ['{nothing}']\n"
    );
    fs::write(file, settings).map_err(text)
}

/// The visible windows of all programs, as numbers.
fn windows() -> HashSet<isize> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the set below, which outlives the call of `EnumWindows`.
        let list = unsafe { &mut *(list.0 as *mut HashSet<isize>) };
        // SAFETY: takes any window.
        if unsafe { IsWindowVisible(window) }.as_bool() {
            list.insert(window.0 as isize);
        }
        true.into()
    }
    let mut list = HashSet::new();
    // SAFETY: `add` gets a pointer to `list` and runs only during this call.
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut list as isize)) };
    list
}

fn process_of(window: isize) -> u32 {
    let mut id = 0;
    // SAFETY: the pointer is valid, and any window number is allowed.
    unsafe { GetWindowThreadProcessId(HWND(window as *mut _), Some(&mut id)) };
    id
}

fn class_of(window: isize) -> String {
    let mut name = [0; 64];
    // SAFETY: Windows gets the length from the slice.
    let length = unsafe { GetClassNameW(HWND(window as *mut _), &mut name) };
    String::from_utf16_lossy(&name[..length.max(0) as usize])
}

fn has_title(window: isize, part: &OsStr) -> bool {
    let mut title = [0; 512];
    // SAFETY: Windows gets the length from the slice.
    let length = unsafe { GetWindowTextW(HWND(window as *mut _), &mut title) };
    let title = String::from_utf16_lossy(&title[..length.max(0) as usize]);
    title.contains(&*part.to_string_lossy())
}

/// Opens the folder in a new window, goes back, and opens it again.
fn open_twice(
    program: &Program,
    own: &Path,
    place: &Path,
    keep: Option<&Path>,
    steps: &mut Vec<u128>,
) -> Result<[Times; 2], String> {
    let opened = program.start(own, place)?;
    let window = opened.window;
    let (x, y, width, height) = PLACE;
    // SAFETY: only numbers are passed. The window is one of ours.
    unsafe {
        let _ = ShowWindow(window, SW_RESTORE);
        SetWindowPos(window, None, x, y, width, height, SWP_NOZORDER).map_err(text)?;
        let _ = SetForegroundWindow(window);
    }
    let started = Instant::now();
    while !is_in_front(window) {
        if started.elapsed() > FRONT {
            return Err(NOT_IN_FRONT.to_owned());
        }
        std::thread::sleep(Duration::from_millis(500));
        // Windows does not let every program put a window in front. A window that comes back
        // from the taskbar is more often allowed to.
        if !is_in_front(window) {
            // SAFETY: only numbers are passed. The window is one of ours.
            unsafe {
                let _ = ShowWindow(window, SW_MINIMIZE);
                let _ = ShowWindow(window, SW_RESTORE);
                let _ = SetForegroundWindow(window);
            }
        }
    }
    let mut screen = Screen::new(window)?;
    let mut times = Vec::new();
    for kind in ["first", "again"] {
        screen.settle()?;
        press(window, &[VK_RETURN])?;
        let pictures = screen.watch(Instant::now(), DONE)?;
        steps.extend(&screen.steps);
        // Before the times are looked at, because the picture tells what went wrong.
        if let Some(keep) = keep {
            screen.save(&keep.with_extension(format!("{kind}.bmp")))?;
        }
        times.push(evaluate(&pictures).ok_or("nothing changed on the screen")?);
        if kind == "first" {
            press(window, &[VK_MENU, VK_LEFT])?;
            screen.settle()?;
            // Selects the folder, which is the only item. Not every program does that by itself.
            press(window, &[VK_DOWN])?;
        }
    }
    let [first, again] = times[..] else {
        return Err("not opened twice".to_owned());
    };
    Ok([first, again])
}

fn is_in_front(window: HWND) -> bool {
    // SAFETY: takes no arguments.
    unsafe { GetForegroundWindow() == window }
}

/// Presses the keys together. Never into a window that is not ours.
fn press(window: HWND, keys: &[VIRTUAL_KEY]) -> Result<(), String> {
    let input = |key: &VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: *key,
                // Otherwise it would be the arrow of the number pad.
                dwFlags: match *key {
                    VK_LEFT | VK_DOWN => flags | KEYEVENTF_EXTENDEDKEY,
                    _ => flags,
                },
                ..Default::default()
            },
        },
    };
    let down = keys.iter().map(|key| input(key, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|key| input(key, KEYEVENTF_KEYUP));
    let inputs: Vec<INPUT> = down.chain(up).collect();
    if !is_in_front(window) {
        return Err(NOT_IN_FRONT.to_owned());
    }
    // SAFETY: the list is complete, and the size is that of its elements.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    match sent as usize == inputs.len() {
        true => Ok(()),
        false => Err("Windows did not take the key".to_owned()),
    }
}

/// What a picture of the window looked like, and when.
#[derive(Clone, Copy, Debug)]
struct Look {
    at: Duration,
    rows: u64,
    all: u64,
}

/// From when on the rows and everything beside the sidebar stayed as they are in the last picture. The first
/// look is from before the change.
fn evaluate(looks: &[Look]) -> Option<Times> {
    let last = *looks.last()?;
    let since = |part: fn(&Look) -> u64| {
        let stays = looks
            .iter()
            .rev()
            .take_while(|look| part(look) == part(&last));
        stays.last().map(|look| look.at.as_millis())
    };
    let changed = looks.first()?.rows != last.rows;
    Some(Times {
        rows: since(|look| look.rows).filter(|_| changed)?,
        all: since(|look| look.all)?,
    })
}

/// Takes pictures of the place on the screen where the window is.
struct Screen {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    pixels: *mut u32,
    place: RECT,
    /// The times between the pictures of the last watch, in milliseconds.
    steps: Vec<u128>,
}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: all three were made in `new`, and are not used any more.
        unsafe {
            let _ = DeleteDC(self.memory);
            let _ = DeleteObject(self.bitmap.into());
            ReleaseDC(None, self.screen);
        }
    }
}

impl Screen {
    fn new(window: HWND) -> Result<Self, String> {
        let mut place = RECT::default();
        // SAFETY: the pointer is valid.
        unsafe { GetWindowRect(window, &mut place) }.map_err(text)?;
        let place = RECT {
            left: place.left + EDGE,
            top: place.top + EDGE,
            right: place.right - EDGE,
            bottom: place.bottom - EDGE,
        };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: place.right - place.left,
                // Negative: the first line is at the top.
                biHeight: place.top - place.bottom,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        // SAFETY: the pointers are valid, and everything is freed in `drop`.
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let bitmap =
                CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
                    .map_err(text)?;
            SelectObject(memory, bitmap.into());
            Ok(Self {
                screen,
                memory,
                bitmap,
                pixels: pixels.cast(),
                place,
                steps: Vec::new(),
            })
        }
    }

    fn size(&self) -> (usize, usize) {
        let place = self.place;
        let (width, height) = (place.right - place.left, place.bottom - place.top);
        (width as usize, height as usize)
    }

    fn take(&mut self) -> Result<&[u32], String> {
        let (width, height) = self.size();
        let (left, top) = (self.place.left, self.place.top);
        // SAFETY: both contexts are open, and the bitmap has this size. `DwmFlush` waits until
        // Windows has put together the next picture. After `BitBlt` returns, the pixels are
        // only read until the next call.
        unsafe {
            let _ = DwmFlush();
            BitBlt(
                self.memory,
                0,
                0,
                width as i32,
                height as i32,
                Some(self.screen),
                left,
                top,
                SRCCOPY,
            )
            .map_err(text)?;
            Ok(std::slice::from_raw_parts(self.pixels, width * height))
        }
    }

    fn look(&mut self, start: Instant) -> Result<Look, String> {
        let (width, height) = self.size();
        let pixels = self.take()?;
        let at = start.elapsed();
        let (mut rows, mut all) = (DefaultHasher::new(), DefaultHasher::new());
        // In both programs the names are here, right of the sidebar and below the bars.
        let (left, right) = (width * 3 / 10, width * 6 / 10);
        for (y, line) in pixels.chunks_exact(width).enumerate() {
            // Not the sidebar: ours shows how full the drives are, which changes when any other
            // program writes.
            all.write(bytes(&line[left..]));
            if (height * 3 / 10..height * 6 / 10).contains(&y) {
                rows.write(bytes(&line[left..right]));
            }
        }
        Ok(Look {
            at,
            rows: rows.finish(),
            all: all.finish(),
        })
    }

    /// Looks until nothing has changed for a while.
    fn watch(&mut self, start: Instant, quiet: Duration) -> Result<Vec<Look>, String> {
        self.steps.clear();
        let mut looks: Vec<Look> = Vec::new();
        let (mut changed, mut before) = (Duration::ZERO, Duration::ZERO);
        while start.elapsed() < LONGEST {
            let look = self.look(start)?;
            self.steps.push((look.at - before).as_millis());
            before = look.at;
            if looks.last().is_none_or(|last| last.all != look.all) {
                changed = look.at;
                looks.push(look);
            } else if look.at - changed > quiet {
                return Ok(looks);
            }
        }
        Err("the window did not come to rest".to_owned())
    }

    fn settle(&mut self) -> Result<(), String> {
        self.watch(Instant::now(), QUIET).map(|_| ())
    }

    /// As a BMP file, which needs no compression.
    fn save(&mut self, file: &Path) -> Result<(), String> {
        const HEADERS: u32 = 14 + 40;
        let (width, height) = self.size();
        let pixels = bytes(self.take()?);
        let mut data = b"BM".to_vec();
        for value in [HEADERS + pixels.len() as u32, 0, HEADERS, 40, width as u32] {
            data.extend(value.to_le_bytes());
        }
        data.extend((-(height as i32)).to_le_bytes());
        data.extend([1, 0, 32, 0]);
        data.extend([0; 24]);
        data.extend(pixels);
        fs::write(file, data).map_err(text)
    }
}

fn bytes(pixels: &[u32]) -> &[u8] {
    // SAFETY: every number is four bytes, and any byte is valid.
    unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast(), size_of_val(pixels)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_count_from_when_nothing_changes_any_more() {
        let looks = |list: &[(u64, u64, u64)]| {
            let look = |(at, rows, all): &(u64, u64, u64)| Look {
                at: Duration::from_millis(*at),
                rows: *rows,
                all: *all,
            };
            evaluate(&list.iter().map(look).collect::<Vec<_>>())
        };
        // The old list, an empty one, the first rows, more of them, and the number of files.
        let normal = [(3, 1, 1), (20, 2, 2), (40, 3, 3), (60, 3, 4), (90, 3, 5)];
        assert_eq!(looks(&normal), Some(Times { rows: 40, all: 90 }));
        // Rows that come in another order first do not count.
        let sorted = [(3, 1, 1), (20, 3, 3), (40, 2, 4), (60, 3, 5)];
        assert_eq!(looks(&sorted), Some(Times { rows: 60, all: 60 }));
        // The folder was not opened.
        assert_eq!(looks(&[(3, 1, 1), (20, 1, 2)]), None);
        assert_eq!(looks(&[]), None);
    }

    #[test]
    fn options_are_checked() {
        let normal = Options::parse(&[]).unwrap();
        assert_eq!((normal.files.len(), normal.runs), (3, 5));
        let some = Options::parse(&["--files", "1000,2000", "--runs", "2", "--without-explorer"]);
        let some = some.unwrap();
        assert_eq!(some.files, [1000, 2000]);
        assert!(!some.explorer && some.runs == 2);
        let bad: [&[&str]; 6] = [
            &["--files"],
            &["--files", "x"],
            &["--files", "5"],
            &["--runs", "0"],
            &["--runs"],
            &["other"],
        ];
        for bad in bad {
            assert_eq!(Options::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_table_has_medians() {
        let times = |rows, all| Times { rows, all };
        let row = row(
            1000,
            "Name",
            "again",
            &[times(30, 90), times(10, 50), times(20, 70)],
        );
        assert_eq!(row, "| 1000 | Name | again | 20 ms | 70 ms | 50 to 90 ms |");
    }
}
