// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The pages that lead through the installation. They are the wizard that is part of Windows,
//! so keyboard, screen readers and sharp screens work as in other programs.
//! <https://learn.microsoft.com/windows/win32/controls/create-wizards>

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    BST_CHECKED, CheckDlgButton, EM_SETSEL, ICC_PROGRESS_CLASS, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, IsDlgButtonChecked, NMHDR, PBM_SETPOS, PROPSHEETHEADERW_V2,
    PROPSHEETPAGEW, PSH_AEROWIZARD, PSH_PROPSHEETPAGE, PSH_USEHICON, PSH_WIZARD,
    PSM_ENABLEWIZBUTTONS, PSM_SETCURSEL, PSM_SETNEXTTEXTW, PSM_SETWIZBUTTONS, PSN_QUERYCANCEL,
    PSN_SETACTIVE, PSN_WIZFINISH, PSN_WIZNEXT, PSP_DLGINDIRECT, PSP_USEHEADERTITLE, PSWIZB_BACK,
    PSWIZB_CANCEL, PSWIZB_FINISH, PSWIZB_NEXT, PropertySheetW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DWLP_MSGRESULT, GWLP_USERDATA, GetDlgItem, GetDlgItemTextW, GetParent, GetWindowLongPtrW,
    HICON, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW, MB_ICONERROR, MB_OK, MessageBoxW,
    PostMessageW, SendDlgItemMessageW, SetDlgItemTextW, SetWindowLongPtrW, WINDOW_LONG_PTR_INDEX,
    WM_APP, WM_COMMAND, WM_INITDIALOG, WM_NOTIFY,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use apilage_core::old_name;

use crate::files;

/// What the user has chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub folder: PathBuf,
    /// Also make a shortcut on the desktop.
    pub desktop: bool,
}

/// Gets a function that takes the progress in percent.
pub type Install =
    Arc<dyn Fn(&Choice, &dyn Fn(u32)) -> std::result::Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub struct Wizard {
    pub version: &'static str,
    pub author: &'static str,
    /// Used unless the user chooses others.
    pub choice: Choice,
    /// There is a version already, so the folder stays the same.
    pub is_update: bool,
    pub license: String,
    /// What the installed program needs.
    pub bytes: u64,
    /// Something the user has to know first.
    pub note: Option<String>,
    /// The version with the old name is installed, and this one takes its place.
    pub replaces_old_name: bool,
    pub install: Install,
}

struct State {
    wizard: Wizard,
    choice: Choice,
    result: Arc<Mutex<Option<std::result::Result<(), String>>>>,
    is_running: bool,
    is_installed: bool,
    start: bool,
}

const TEXT: u32 = 100;
const FOLDER: u32 = 101;
const BROWSE: u32 = 102;
const DESKTOP: u32 = 103;
const BAR: u32 = 104;
const START: u32 = 105;
const LINES: u32 = 106;

/// The numbers of the pages.
const LICENSE: usize = 1;
const WHERE: usize = 2;
const WORK: usize = 3;
const END: usize = 4;

/// With the progress in percent.
const PROGRESS: u32 = WM_APP + 1;
const FINISHED: u32 = WM_APP + 2;

const BUTTON: u16 = 0x80;
const EDIT: u16 = 0x81;
const STATIC: u16 = 0x82;

const VISIBLE: u32 = 0x5000_0000;
const TAB: u32 = 0x0001_0000;
const BORDER: u32 = 0x0080_0000;
const SCROLL: u32 = 0x0020_0000;
const CHECKBOX: u32 = 0x0003;
const READ_ONLY_LINES: u32 = 0x0804;
const SIDEWAYS: u32 = 0x0080;
/// "&" is part of a folder name, not a mark for a key.
const PLAIN: u32 = 0x0080;

const WIDE: i16 = 330;
const HIGH: i16 = 160;

/// A dialog in the documented form `DLGTEMPLATEEX`.
struct Template {
    words: Vec<u16>,
    count: u16,
}

impl Template {
    fn new() -> Self {
        const CHILD: u32 = 0x4000_0000;
        const SET_FONT: u32 = 0x40;
        let mut this = Self {
            words: vec![1, 0xffff],
            count: 0,
        };
        // Help, extended style, and style.
        for value in [0, 0, CHILD | SET_FONT] {
            this.long(value);
        }
        this.words.extend([0, 0, 0, WIDE as u16, HIGH as u16]);
        // No menu, the usual class, and no title. Then the font: size, weight, and charset.
        this.words.extend([0, 0, 0, 9, 400, 0x0100]);
        this.text("Segoe UI");
        this
    }

    fn long(&mut self, value: u32) {
        self.words.extend([value as u16, (value >> 16) as u16]);
    }

    fn text(&mut self, text: &str) {
        self.words.extend(text.encode_utf16().chain([0]));
    }

    /// The place is left, top, width and height, in units of the font.
    fn add(mut self, id: u32, class: &[u16], style: u32, place: [i16; 4], text: &str) -> Self {
        self.words.resize(self.words.len().next_multiple_of(2), 0);
        for value in [0, 0, VISIBLE | style] {
            self.long(value);
        }
        self.words.extend(place.map(|value| value as u16));
        self.long(id);
        self.words.extend(class);
        self.text(text);
        self.words.push(0);
        self.count += 1;
        self
    }

    fn label(self, id: u32, top: i16, high: i16, text: &str) -> Self {
        self.add(id, &[0xffff, STATIC], PLAIN, [0, top, WIDE, high], text)
    }

    fn check(self, id: u32, top: i16, text: &str) -> Self {
        let place = [0, top, WIDE, 12];
        self.add(id, &[0xffff, BUTTON], TAB | CHECKBOX, place, text)
    }

    /// In numbers of 32 bits, because Windows wants it aligned like that.
    fn finish(mut self) -> Vec<u32> {
        // Behind the version, the mark, the help and both styles.
        self.words[8] = self.count;
        self.words.resize(self.words.len().next_multiple_of(2), 0);
        let pairs = self.words.as_chunks::<2>().0.iter();
        pairs
            .map(|[low, high]| u32::from(*low) | u32::from(*high) << 16)
            .collect()
    }
}

/// Nobody should wonder where the program with the old name has gone.
pub fn replaces() -> String {
    let old = old_name::NAME;
    format!("This is {old} with its new name. It takes the place of {old}, and your settings stay.")
}

fn pages(wizard: &Wizard) -> Vec<(String, Vec<u32>)> {
    let Wizard {
        version, author, ..
    } = wizard;
    let what = match wizard.is_update {
        true => "This updates APILAGEFile on this computer.",
        false => "This installs APILAGEFile, a file manager for Windows, on this computer.",
    };
    let mut welcome = format!(
        "{what}\n\nIt is installed only for you, so no administrator is needed. Your files and \
         settings stay as they are.\n\nClick Next to continue."
    );
    if wizard.replaces_old_name {
        welcome = format!("{welcome}\n\n{}", replaces());
    }
    if let Some(note) = &wizard.note {
        welcome = format!("{welcome}\n\nNote: {note}");
    }
    let lines = READ_ONLY_LINES | BORDER | SCROLL | TAB;
    let size = format!("{} MB", wizard.bytes.div_ceil(1 << 20));
    let folder_text = match wizard.is_update {
        true => "APILAGEFile is in this folder. To move it, uninstall it first.",
        false => "APILAGEFile goes into this folder:",
    };
    let line = [0xffff, EDIT];
    let button = [0xffff, BUTTON];
    let bar: Vec<u16> = "msctls_progress32".encode_utf16().chain([0]).collect();
    let license = wizard.license.replace("\r\n", "\n").replace('\n', "\r\n");
    vec![
        (
            format!("Welcome to APILAGEFile {version}"),
            Template::new()
                .label(TEXT, 0, 110, &welcome)
                .label(TEXT, 148, 10, &format!("\u{a9} 2026 {author}"))
                .finish(),
        ),
        (
            "License".to_owned(),
            Template::new()
                .label(TEXT, 0, 10, "Please read this before you continue:")
                .add(LINES, &line, lines, [0, 14, WIDE, HIGH - 14], &license)
                .finish(),
        ),
        (
            "Where should it be installed?".to_owned(),
            Template::new()
                .label(TEXT, 0, 10, folder_text)
                .add(FOLDER, &line, BORDER | TAB | SIDEWAYS, [0, 13, 268, 14], "")
                .add(BROWSE, &button, TAB, [274, 13, 56, 14], "B&rowse...")
                .label(TEXT, 32, 10, &format!("Space needed: {size}"))
                .check(DESKTOP, 60, "Put a shortcut on the &desktop")
                .label(TEXT, 78, 20, "APILAGEFile is also added to the Start menu.")
                .finish(),
        ),
        (
            "Installing APILAGEFile".to_owned(),
            Template::new()
                .label(TEXT, 0, 10, "Copying the files. This takes a few seconds.")
                .add(BAR, &bar, 0, [0, 18, WIDE, 10], "")
                .finish(),
        ),
        (
            "APILAGEFile is ready".to_owned(),
            Template::new()
                .label(
                    TEXT,
                    0,
                    50,
                    "The installation is complete. You find APILAGEFile in the Start menu.\n\nTo \
                     remove it later, open Windows Settings > Apps > Installed apps.",
                )
                .check(START, 60, "&Start APILAGEFile now")
                .finish(),
        ),
    ]
}

/// The folder for what the user has typed or chosen.
pub fn check_folder(text: &str) -> std::result::Result<PathBuf, String> {
    let text = text.trim().trim_matches('"');
    let path = Path::new(text);
    // Programs do not start reliably from a network, and other forms can mean several places.
    let bytes = text.as_bytes();
    let has_drive =
        bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':');
    if !has_drive || !path.is_absolute() {
        return Err(r"Enter a full path, such as C:\Programs\APILAGEFile.".to_owned());
    }
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    if path.is_file() {
        return Err(format!("{} is a file, not a folder.", path.display()));
    }
    let is_own = files::installed(&path).is_some();
    let is_used = std::fs::read_dir(&path).is_ok_and(|mut files| files.next().is_some());
    if is_own || path.parent().is_some() && !is_used {
        return Ok(path);
    }
    let inside = path.join("APILAGEFile");
    let is_used = std::fs::read_dir(&inside).is_ok_and(|mut files| files.next().is_some());
    if is_used && files::installed(&inside).is_none() {
        return Err(format!("{} has other files in it.", inside.display()));
    }
    Ok(inside)
}

/// Asks for another folder. `None` if the user has changed their mind.
fn browse(owner: HWND) -> Result<Option<PathBuf>> {
    // SAFETY: COM is initialized on this thread by `show`. The text is freed once.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        if dialog.Show(Some(owner)).is_err() {
            return Ok(None);
        }
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        Ok(path.ok().map(PathBuf::from))
    }
}

fn say(owner: HWND, text: &str) {
    // SAFETY: both texts are null-terminated and live through the call.
    unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(text),
            w!("APILAGEFile"),
            MB_OK | MB_ICONERROR,
        )
    };
}

/// Sends the frame of the pages a message after the current one was handled.
fn tell(page: HWND, message: u32, first: usize, second: isize) {
    // SAFETY: only numbers are sent.
    unsafe {
        if let Ok(frame) = GetParent(page) {
            let _ = PostMessageW(Some(frame), message, WPARAM(first), LPARAM(second));
        }
    }
}

fn set_text(page: HWND, id: u32, text: &str) {
    // SAFETY: the text is null-terminated and lives through the call.
    let _ = unsafe { SetDlgItemTextW(page, id as i32, &HSTRING::from(text)) };
}

fn is_checked(page: HWND, id: u32) -> bool {
    // SAFETY: takes only numbers.
    unsafe { IsDlgButtonChecked(page, id as i32) == BST_CHECKED.0 }
}

fn begin(page: HWND, state: &mut State) {
    state.is_running = true;
    let (install, choice) = (state.wizard.install.clone(), state.choice.clone());
    let place = state.result.clone();
    let page = page.0 as usize;
    std::thread::spawn(move || {
        let page = HWND(page as *mut _);
        let send = |message, value: u32| {
            // SAFETY: only numbers are sent, and the page stays until the work has ended.
            let _ = unsafe { PostMessageW(Some(page), message, WPARAM(value as usize), LPARAM(0)) };
        };
        let work = || install(&choice, &|percent| send(PROGRESS, percent));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err("the work ended because of a fault".to_owned()));
        *place.lock().unwrap_or_else(|lock| lock.into_inner()) = Some(result);
        send(FINISHED, 0);
    });
}

/// Runs when a page appears.
fn arrive(page: HWND, number: usize, state: &mut State) {
    let next = match (number, state.wizard.is_update) {
        (WHERE, true) => w!("&Update"),
        (WHERE, false) => w!("&Install"),
        _ => w!("&Next"),
    };
    let buttons = match number {
        0 => PSWIZB_NEXT,
        WORK => 0,
        END => PSWIZB_FINISH,
        _ => PSWIZB_BACK | PSWIZB_NEXT,
    };
    // The text is part of the program, so it is still there when the message arrives. It comes
    // first, because it also makes the button usable.
    tell(page, PSM_SETNEXTTEXTW, 0, next.0 as isize);
    tell(page, PSM_SETWIZBUTTONS, 0, buttons as isize);
    let cancel = if number < WORK { PSWIZB_CANCEL } else { 0 };
    tell(
        page,
        PSM_ENABLEWIZBUTTONS,
        cancel as usize,
        PSWIZB_CANCEL as isize,
    );
    if number == LICENSE {
        // Windows selects all of the text at first.
        // SAFETY: only numbers are sent.
        unsafe {
            if let Ok(control) = GetDlgItem(Some(page), LINES as i32) {
                let _ = PostMessageW(Some(control), EM_SETSEL, WPARAM(0), LPARAM(0));
            }
        }
    }
    if number == WORK && !state.is_running {
        begin(page, state);
    }
}

/// Handles what the frame says. Gives the answer for it.
fn notify(page: HWND, number: usize, code: u32, state: &mut State) -> Option<isize> {
    const STAY: isize = -1;
    match code {
        PSN_SETACTIVE => {
            arrive(page, number, state);
            Some(0)
        }
        PSN_WIZNEXT if number == WHERE => {
            let mut text = vec![0u16; 1024];
            // SAFETY: the buffer is given with its size.
            let length = unsafe { GetDlgItemTextW(page, FOLDER as i32, &mut text) } as usize;
            state.choice.desktop = is_checked(page, DESKTOP);
            if state.wizard.is_update {
                return Some(0);
            }
            match check_folder(&String::from_utf16_lossy(&text[..length])) {
                Ok(folder) => {
                    state.choice.folder = folder;
                    Some(0)
                }
                Err(problem) => {
                    say(page, &problem);
                    Some(STAY)
                }
            }
        }
        // Goes on by itself.
        PSN_WIZNEXT if number == WORK && !state.is_installed => Some(STAY),
        // Half an installation helps nobody, and it takes only seconds.
        PSN_QUERYCANCEL => Some(isize::from(state.is_running)),
        PSN_WIZFINISH => {
            state.start = is_checked(page, START);
            Some(0)
        }
        _ => None,
    }
}

fn prepare(page: HWND, number: usize, state: &State) {
    match number {
        WHERE => {
            set_text(page, FOLDER, &state.choice.folder.display().to_string());
            // SAFETY: takes only numbers and controls of this page.
            unsafe {
                if state.choice.desktop {
                    let _ = CheckDlgButton(page, DESKTOP as i32, BST_CHECKED);
                }
                if state.wizard.is_update {
                    for id in [FOLDER, BROWSE] {
                        if let Ok(control) = GetDlgItem(Some(page), id as i32) {
                            let _ = EnableWindow(control, false);
                        }
                    }
                }
            }
        }
        END => {
            // SAFETY: takes only numbers.
            let _ = unsafe { CheckDlgButton(page, START as i32, BST_CHECKED) };
        }
        _ => {}
    }
}

fn handle(number: usize, page: HWND, message: u32, first: WPARAM, second: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        // SAFETY: Windows gives the description of the page, whose `lParam` is our state.
        let state = unsafe {
            let state = (*(second.0 as *const PROPSHEETPAGEW)).lParam.0;
            SetWindowLongPtrW(page, GWLP_USERDATA, state);
            &*(state as *const State)
        };
        prepare(page, number, state);
        return 1;
    }
    // SAFETY: zero, or the state from above, which lives longer than all pages. A page handles
    // one message at a time on one thread, and the parts below that show a dialog are done with
    // the state by then.
    let state = unsafe { (GetWindowLongPtrW(page, GWLP_USERDATA) as *mut State).as_mut() };
    let Some(state) = state else { return 0 };
    match message {
        WM_NOTIFY => {
            // SAFETY: this message always comes with such a header.
            let code = unsafe { (*(second.0 as *const NMHDR)).code };
            let Some(answer) = notify(page, number, code, state) else {
                return 0;
            };
            // SAFETY: the documented place for the answer of a dialog.
            unsafe {
                SetWindowLongPtrW(page, WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as i32), answer)
            };
            1
        }
        WM_COMMAND if first.0 as u32 == BROWSE => {
            match browse(page) {
                Ok(Some(folder)) => match check_folder(&folder.display().to_string()) {
                    Ok(folder) => set_text(page, FOLDER, &folder.display().to_string()),
                    Err(problem) => say(page, &problem),
                },
                Ok(None) => {}
                Err(error) => say(page, &error.message()),
            }
            1
        }
        PROGRESS => {
            // SAFETY: takes only numbers.
            unsafe { SendDlgItemMessageW(page, BAR as i32, PBM_SETPOS, first, LPARAM(0)) };
            1
        }
        FINISHED => {
            let result = state
                .result
                .lock()
                .unwrap_or_else(|lock| lock.into_inner())
                .take();
            state.is_running = false;
            match result {
                Some(Err(problem)) => {
                    say(
                        page,
                        &format!("APILAGEFile was not installed.\n\n{problem}"),
                    );
                    tell(page, PSM_SETCURSEL, WHERE, 0);
                }
                _ => {
                    state.is_installed = true;
                    tell(page, PSM_SETCURSEL, END, 0);
                }
            }
            1
        }
        _ => 0,
    }
}

/// Every page has its own function, so that it knows its number from the start.
unsafe extern "system" fn page<const NUMBER: usize>(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> isize {
    handle(NUMBER, window, message, first, second)
}

/// Shows the pages until the user closes them. `None` if nothing was installed, or else whether
/// the program should start now.
pub fn show(wizard: Wizard) -> Result<Option<bool>> {
    let pages = pages(&wizard);
    let titles: Vec<HSTRING> = pages.iter().map(|(title, _)| title.into()).collect();
    let mut state = State {
        choice: wizard.choice.clone(),
        wizard,
        result: Arc::default(),
        is_running: false,
        is_installed: false,
        start: false,
    };
    let state = &raw mut state;
    let functions = [page::<0>, page::<1>, page::<2>, page::<3>, page::<4>];
    // SAFETY: everything that the structures point to lives until `PropertySheetW` returns,
    // which is after the last page was closed. The state is only used through the pointer.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_PROGRESS_CLASS,
        });
        let program = GetModuleHandleW(None)?;
        let mut sheets = Vec::new();
        for (index, (_, template)) in pages.iter().enumerate() {
            let mut sheet = PROPSHEETPAGEW {
                dwSize: size_of::<PROPSHEETPAGEW>() as u32,
                dwFlags: PSP_DLGINDIRECT | PSP_USEHEADERTITLE,
                hInstance: program.into(),
                pfnDlgProc: Some(functions[index]),
                lParam: LPARAM(state as isize),
                pszHeaderTitle: PCWSTR(titles[index].as_ptr()),
                ..Default::default()
            };
            sheet.Anonymous1.pResource = template.as_ptr().cast_mut().cast();
            sheets.push(sheet);
        }
        let mut header = PROPSHEETHEADERW_V2 {
            dwSize: size_of::<PROPSHEETHEADERW_V2>() as u32,
            dwFlags: PSH_WIZARD | PSH_AEROWIZARD | PSH_PROPSHEETPAGE,
            hInstance: program.into(),
            pszCaption: w!("APILAGEFile setup"),
            nPages: sheets.len() as u32,
            ..Default::default()
        };
        header.Anonymous3.ppsp = sheets.as_mut_ptr();
        // The icon of this program has the number 1.
        let icon = PCWSTR(std::ptr::without_provenance(1));
        let looks = LR_DEFAULTSIZE | LR_SHARED;
        if let Ok(icon) = LoadImageW(Some(program.into()), icon, IMAGE_ICON, 0, 0, looks) {
            header.dwFlags |= PSH_USEHICON;
            header.Anonymous1.hIcon = HICON(icon.0);
        }
        if PropertySheetW(&mut header) < 0 {
            return Err(windows::core::Error::from_thread());
        }
        Ok((*state).is_installed.then_some((*state).start))
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Controls::{
        PSBTN_FINISH, PSBTN_NEXT, PSM_GETCURRENTPAGEHWND, PSM_HWNDTOINDEX, PSM_PRESSBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, SendMessageW};

    use super::*;

    #[test]
    fn folders_are_checked() {
        let root = tempfile::tempdir().unwrap();
        let check = |path: &Path| check_folder(path.to_str().unwrap());
        // New and empty folders are used as they are.
        assert_eq!(check(&root.path().join("new")), Ok(root.path().join("new")));
        let quoted = format!(" \"{}\" ", root.path().display());
        assert_eq!(check_folder(&quoted), Ok(root.path().to_owned()));
        // Others get a folder in them.
        std::fs::write(root.path().join("mine.txt"), "mine").unwrap();
        let inside = root.path().join("APILAGEFile");
        assert_eq!(check(root.path()), Ok(inside.clone()));
        std::fs::create_dir(&inside).unwrap();
        std::fs::write(inside.join("mine.txt"), "mine").unwrap();
        assert!(check(root.path()).unwrap_err().contains("other files"));
        assert!(check(&root.path().join("mine.txt")).is_err());
        for bad in ["", "Tools", r"\Tools", "C:", "C:Tools", r"\\server\share\x"] {
            assert!(check_folder(bad).is_err(), "{bad}");
        }
    }

    fn sample(install: Install) -> Wizard {
        Wizard {
            version: "0.1.0",
            author: "Buddhimal Chamod Madagedara",
            choice: Choice {
                folder: r"C:\Users\me\AppData\Local\Programs\APILAGEFile".into(),
                desktop: true,
            },
            is_update: false,
            license: include_str!("../../../LICENSE").to_owned(),
            bytes: 47 << 20,
            note: None,
            replaces_old_name: false,
            install,
        }
    }

    unsafe extern "system" fn first(window: HWND, place: LPARAM) -> windows::core::BOOL {
        // SAFETY: the place is the variable of `frame`, which waits for this call.
        unsafe { *(place.0 as *mut HWND) = window };
        false.into()
    }

    fn frame(thread: u32) -> Option<HWND> {
        let mut window = HWND::default();
        // SAFETY: the function above fits, and only runs during this call.
        let _ = unsafe { EnumThreadWindows(thread, Some(first), LPARAM(&raw mut window as isize)) };
        (!window.is_invalid()).then_some(window)
    }

    /// Clicks through the real pages, but installs nothing.
    #[test]
    #[ignore = "shows a window"]
    fn the_pages_lead_to_the_end() {
        // SAFETY: takes no arguments.
        let thread = unsafe { GetCurrentThreadId() };
        let slow = std::env::var_os("APILAGE_TEST_SLOW").is_some();
        let clicks = std::thread::spawn(move || {
            let started = Instant::now();
            let mut seen = Vec::new();
            while seen.last() != Some(&END) && started.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(50));
                let Some(frame) = frame(thread) else { continue };
                // SAFETY: only numbers are sent.
                let number = unsafe {
                    let page = SendMessageW(frame, PSM_GETCURRENTPAGEHWND, None, None);
                    let page = WPARAM(page.0 as usize);
                    SendMessageW(frame, PSM_HWNDTOINDEX, Some(page), None).0 as usize
                };
                if seen.last() == Some(&number) || number > END {
                    continue;
                }
                seen.push(number);
                // Time for a picture of every page.
                std::thread::sleep(Duration::from_millis(if slow { 3000 } else { 100 }));
                let button = match number {
                    // Pressed too early, this must do nothing.
                    WORK => PSBTN_NEXT,
                    END => PSBTN_FINISH,
                    _ => PSBTN_NEXT,
                };
                // SAFETY: as above.
                let _ = unsafe {
                    PostMessageW(
                        Some(frame),
                        PSM_PRESSBUTTON,
                        WPARAM(button as usize),
                        LPARAM(0),
                    )
                };
            }
            seen
        });
        let calls = Arc::new(Mutex::new(Vec::new()));
        let list = calls.clone();
        let wizard = sample(Arc::new(move |choice: &Choice, progress: &dyn Fn(u32)| {
            for percent in (0..=100).step_by(10) {
                progress(percent);
                std::thread::sleep(Duration::from_millis(if slow { 400 } else { 10 }));
            }
            list.lock().unwrap().push(choice.clone());
            Ok(())
        }));
        let expected = wizard.choice.clone();
        assert_eq!(show(wizard).unwrap(), Some(true));
        assert_eq!(clicks.join().unwrap(), [0, 1, WHERE, WORK, END]);
        assert_eq!(*calls.lock().unwrap(), [expected]);
    }
}
