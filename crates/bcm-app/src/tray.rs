// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The icon beside the clock, while the program runs without a window.
//!
//! It has a thread and a hidden window of its own, because Explorer can hang, and because the
//! thread of the interface should sleep. The window is a normal one that is never shown:
//! windows that only get messages do not hear that the taskbar was created again.
//! <https://learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw>
//! <https://learn.microsoft.com/windows/win32/shell/taskbar#taskbar-creation-notification>

use std::cell::{Cell, OnceCell};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETFOCUS, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CW_USEDEFAULT, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics, HICON, IMAGE_ICON, KillTimer,
    LR_SHARED, LoadImageW, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SM_MENUDROPALIGNMENT, SetForegroundWindow,
    SetMenuDefaultItem, SetTimer, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTALIGN,
    TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_NULL, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};

const CLASS: PCWSTR = w!("BCM Files tray");
/// What the icon sends to its window.
const FROM_ICON: u32 = WM_APP + 1;
const ICON: u32 = 1;
const TIMER: usize = 1;
/// How often the icon is offered to a taskbar that does not take it, once in a second.
const TRIES: u32 = 5;
/// The one that the build script puts into the program.
const PICTURE: usize = 1;
/// `NIN_SELECT | NINF_KEY`: the icon was chosen with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Open = 1,
    Quit,
    /// Not chosen by the user: Windows does not show the icon.
    NoIcon,
}

/// Already in the language of the user.
pub struct Texts {
    pub tip: String,
    pub open: String,
    pub quit: String,
}

struct State {
    texts: Texts,
    /// Sent to all windows when Explorer has started again.
    taskbar_created: u32,
    /// How often the taskbar has not taken the icon.
    failed: Cell<u32>,
    wished: Box<dyn Fn(Wish)>,
}

thread_local! {
    /// Set once, before the window exists. The menu lets other messages in while it is open,
    /// so nothing here can be borrowed for changes.
    static STATE: OnceCell<State> = const { OnceCell::new() };
}

/// The icon is there until this is dropped.
pub struct Tray {
    window: isize,
    /// Gets nothing, but ends together with the thread.
    gone: Receiver<()>,
}

impl Tray {
    /// Returns when the window for the icon exists. `None` if Windows does not allow one.
    /// Whether the taskbar takes the icon is known later.
    pub fn show(texts: Texts, wished: impl Fn(Wish) + Send + 'static) -> Option<Self> {
        let (made, window) = channel();
        let (here, gone) = channel();
        std::thread::spawn(move || {
            let _here = here;
            // SAFETY: the name is a constant text.
            let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
            let state = State {
                texts,
                taskbar_created,
                failed: Cell::new(0),
                wished: Box::new(wished),
            };
            STATE.with(|own| _ = own.set(state));
            match create_window() {
                Ok(window) => {
                    let _ = made.send(Some(window.0 as isize));
                    add(window);
                    follow();
                }
                Err(error) => {
                    tracing::warn!("no icon beside the clock: {error}");
                    let _ = made.send(None);
                }
            }
        });
        let window = window.recv().ok().flatten()?;
        Some(Self { window, gone })
    }

    /// For the end of the program: without this, the icon stays until the mouse touches it.
    /// Does not wait long, because Explorer can hang.
    pub fn end(self) {
        self.close();
        let _ = self.gone.recv_timeout(Duration::from_secs(1));
    }

    fn close(&self) {
        let window = HWND(self.window as *mut _);
        // SAFETY: takes no pointers. If the window is gone already, this is only an error.
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.close();
    }
}

fn create_window() -> windows::core::Result<HWND> {
    // SAFETY: the class and its procedure live as long as the program. Registering it again
    // fails, which changes nothing.
    unsafe {
        let program = HINSTANCE(GetModuleHandleW(None)?.0);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: program,
            lpszClassName: CLASS,
            ..Default::default()
        });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("BCM Files"),
            WS_OVERLAPPED,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            None,
            None,
            Some(program),
            None,
        )
    }
}

/// Sleeps until there is a message, and ends with the window.
fn follow() {
    let mut message = MSG::default();
    // SAFETY: the message is valid for writing. An error is -1, which must end this, too.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // SAFETY: Windows has just filled it.
        unsafe { DispatchMessageW(&message) };
    }
}

fn icon(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON,
        ..Default::default()
    }
}

fn picture() -> Option<HICON> {
    // SAFETY: takes no pointers, only the number of a resource. Windows owns shared pictures.
    unsafe {
        let program = GetModuleHandleW(None).ok()?;
        let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let number = PCWSTR(PICTURE as *const u16);
        let picture = LoadImageW(
            Some(HINSTANCE(program.0)),
            number,
            IMAGE_ICON,
            width,
            height,
            LR_SHARED,
        );
        picture.ok().map(|picture| HICON(picture.0))
    }
}

fn add(window: HWND) {
    let mut data = icon(window);
    data.uFlags = NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = FROM_ICON;
    if let Some(picture) = picture() {
        data.uFlags |= NIF_ICON;
        data.hIcon = picture;
    }
    STATE.with(|state| {
        let tip = state.get().map_or("", |state| &state.texts.tip);
        // The last place stays zero, which ends the text.
        let room = data.szTip.len() - 1;
        for (place, unit) in data.szTip[..room].iter_mut().zip(tip.encode_utf16()) {
            *place = unit;
        }
    });
    // SAFETY: the structure has its own size in it, and lives through the calls.
    unsafe {
        // Windows also says that the taskbar is new when only its scale changed. Then the old
        // icon is still there, and a second one with the same number would fail.
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            not_taken(window);
            return;
        }
        STATE.with(|state| {
            if let Some(state) = state.get() {
                state.failed.set(0);
            }
        });
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

/// Explorer can be busy or just starting. After some tries, the program has to know that nobody
/// sees the icon.
fn not_taken(window: HWND) {
    let failed = STATE.with(|state| {
        let failed = &state.get()?.failed;
        failed.set(failed.get() + 1);
        Some(failed.get())
    });
    if failed.is_some_and(|failed| failed < TRIES) {
        // SAFETY: takes no function, so the window gets a message. It is the one of this thread.
        unsafe { SetTimer(Some(window), TIMER, 1000, None) };
    } else {
        tracing::warn!("the taskbar does not take the icon");
        wish(Wish::NoIcon);
    }
}

extern "system" fn on_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        FROM_ICON => {
            // Version 4 has the event in the lower half, and the place on the screen, also
            // for the keyboard, in the first parameter.
            match lparam.0 as u32 & 0xffff {
                NIN_SELECT | NIN_KEYSELECT => wish(Wish::Open),
                WM_CONTEXTMENU => {
                    let place = wparam.0 as u32;
                    // Negative on screens to the left of the first one.
                    let (x, y) = (place as u16 as i16, (place >> 16) as u16 as i16);
                    if let Some(chosen) = menu(window, x.into(), y.into()) {
                        wish(chosen);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER => {
            // SAFETY: the timer belongs to this window.
            let _ = unsafe { KillTimer(Some(window), TIMER) };
            add(window);
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: the structure lives through the call.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &icon(window));
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: this is the thread of the window.
            let _ = unsafe { DestroyWindow(window) };
            LRESULT(0)
        }
        _ => {
            let created = STATE.with(|state| state.get().map(|state| state.taskbar_created));
            if message != 0 && created == Some(message) {
                add(window);
            }
            // SAFETY: passes on what Windows gave us.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
    }
}

fn wish(wish: Wish) {
    STATE.with(|state| {
        if let Some(state) = state.get() {
            (state.wished)(wish);
        }
    });
}

/// Waits until something is chosen or the menu is closed.
fn menu(window: HWND, x: i32, y: i32) -> Option<Wish> {
    let (open, quit) = STATE.with(|state| {
        let texts = &state.get()?.texts;
        Some((HSTRING::from(&texts.open), HSTRING::from(&texts.quit)))
    })?;
    // SAFETY: the texts live through the calls, and the menu is destroyed at the end.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, Wish::Open as usize, &open);
        let _ = AppendMenuW(menu, MF_STRING, Wish::Quit as usize, &quit);
        // What a click on the icon does.
        let _ = SetMenuDefaultItem(menu, Wish::Open as u32, 0);
        let side = match GetSystemMetrics(SM_MENUDROPALIGNMENT) {
            0 => TPM_LEFTALIGN,
            _ => TPM_RIGHTALIGN,
        };
        // Without these two steps, a click beside the menu does not close it.
        // <https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-trackpopupmenu>
        let _ = SetForegroundWindow(window);
        let flags = side | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, x, y, None, window, None);
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match chosen.0 {
            1 => Some(Wish::Open),
            2 => Some(Wish::Quit),
            _ => {
                let _ = Shell_NotifyIconW(NIM_SETFOCUS, &icon(window));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without Explorer, as on some test computers, there is a window but no icon.
    #[test]
    fn choosing_the_icon_opens_and_dropping_it_ends_its_thread() {
        let (sender, wishes) = channel();
        let texts = Texts {
            tip: "BCM Files test ".repeat(20),
            open: "Open".into(),
            quit: "Quit".into(),
        };
        let heard = move |wish| {
            // On such a computer, this comes as well.
            if wish != Wish::NoIcon {
                let _ = sender.send(wish);
            }
        };
        let tray = Tray::show(texts, heard).unwrap();
        let window = HWND(tray.window as *mut _);
        for event in [NIN_SELECT, NIN_KEYSELECT] {
            let event = LPARAM(event as isize);
            // SAFETY: the window of this test gets what the taskbar would send.
            unsafe { PostMessageW(Some(window), FROM_ICON, WPARAM(0), event) }.unwrap();
            let wish = wishes.recv_timeout(Duration::from_secs(20));
            assert_eq!(wish, Ok(Wish::Open));
        }
        tray.end();
        // The sender belongs to the thread, so its end is the end of the wishes.
        let end = wishes.recv_timeout(Duration::from_secs(20));
        assert_eq!(end, Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    }
}
