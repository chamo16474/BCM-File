// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Keeps the program running after the last window is closed, if the user wants that. Then the
//! next window opens at once, and the search index knows every change. See ADR 0023.
//!
//! Only the program that other starts call can do that. Without a window, everything that draws
//! is given back to Windows, and nothing wakes the program but changes of files, another
//! start, and the icon beside the clock.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use apilage_core::settings::SettingsFile;
use apilage_ops::Phase;
use apilage_search::Service;
use gpui::{
    App, AsyncApp, Context, Global, GraphicalEnvironment, QuitMode, Window, WindowingRequest,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindowAsync};

use crate::apart::{Opening, browsers, open_window};
use crate::appearance::handle_of;
use crate::browser::{Browser, Overlay, Start, lock};
use crate::instance::Calls;
use crate::language::tr;
use crate::tray::{Texts, Tray, Wish};
use crate::{load_settings, placement};

const NO_ICON: &str = "The icon beside the clock cannot be shown, so the window stays open.";

pub struct Background {
    settings: PathBuf,
    journals: PathBuf,
    calls: Calls,
    /// What the icon asks for, apart from opening a window.
    wishes: Arc<Mutex<Vec<Wish>>>,
    /// The program goes on without a window.
    stays: bool,
    /// The setup has told us that this version is replaced or removed.
    ends: bool,
    tray: Option<Tray>,
}

impl Global for Background {}

/// The search index. All windows share it, and it outlives them.
#[derive(Default)]
pub struct Index(pub Option<Arc<Service>>);

impl Global for Index {}

/// From now on this program can go on without a window. Other starts have to be followed.
pub fn start(settings: PathBuf, journals: PathBuf, calls: Calls, cx: &mut App) {
    cx.set_global(Index::default());
    cx.set_global(Background {
        settings,
        journals,
        calls,
        wishes: Arc::default(),
        stays: false,
        ends: false,
        tray: None,
    });
    cx.on_window_closed(|cx, _| {
        if !cx.windows().is_empty() {
            return;
        }
        let background = cx.global_mut::<Background>();
        if background.stays && !background.ends {
            // Asked for right after this. Otherwise the program would end now.
            cx.set_quit_mode(QuitMode::Explicit);
            cx.defer(rest);
        } else {
            background.stays = false;
            if let Some(tray) = background.tray.take() {
                tray.end();
            }
        }
    })
    .detach();
}

/// The files of this version are replaced or removed. So the program ends now if it has no
/// window, and otherwise with the last one. A hidden window finishes its work first.
pub fn end_without_window(cx: &mut App) {
    if !cx.has_global::<Background>() {
        return;
    }
    cx.global_mut::<Background>().ends = true;
    if cx.windows().is_empty() {
        end(cx);
    }
}

/// A window can be seen again, so closing it is decided again.
pub fn come_back(cx: &mut App) {
    if cx.has_global::<Background>() {
        let background = cx.global_mut::<Background>();
        background.stays = false;
        background.tray = None;
        cx.set_quit_mode(QuitMode::LastWindowClosed);
    }
}

/// Without a window, neither the graphics card nor the clock of the screen is needed.
fn rest(cx: &mut App) {
    let resting = cx.request_windowing(WindowingRequest::Headless);
    cx.spawn(async move |_| {
        if let Err(error) = resting.await {
            tracing::debug!("the graphics stay loaded: {error}");
        }
    })
    .detach();
}

/// Does this in the window that is used now, or else in a hidden one, which is visible then.
/// Gives the start back if there is none.
pub fn show(start: Start, cx: &mut App) -> Option<Start> {
    let mut windows = browsers(cx);
    // Such a window is gone as soon as its work has stopped.
    windows.retain(|(_, browser)| !browser.read(cx).quitting);
    windows.sort_by_key(|(_, browser)| browser.read(cx).hidden.is_some());
    let mut start = Some(start);
    if let Some((window, browser)) = windows.into_iter().next() {
        let done = window.update(cx, |_, window, cx| {
            browser.update(cx, |browser, cx| {
                browser.show_again(window, cx);
                if let Some(start) = start.take() {
                    browser.open_start(start, window, cx);
                }
            });
        });
        if let Err(error) = done {
            tracing::warn!("another start: {error}");
        }
    }
    start
}

/// Opens a window for this start, as if the program had just been started.
pub async fn open_again(start: Start, cx: &mut AsyncApp) {
    let paths = cx.update(|cx| {
        let background = cx.try_global::<Background>()?;
        Some((background.settings.clone(), background.journals.clone()))
    });
    let Some((file, journals)) = paths else {
        return;
    };
    let load = async move { load_settings(SettingsFile::new(file)) };
    let (settings, file, problem) = cx.background_executor().spawn(load).await;
    let windowing = cx.update(|cx| {
        let environment = GraphicalEnvironment::detect();
        cx.request_windowing(WindowingRequest::Windowed(environment))
    });
    if let Err(error) = windowing.await {
        tracing::debug!("the graphics were not loaded again: {error}");
    }
    let opening = cx.update(|cx| {
        let place = placement::restore(settings.session.window.as_ref(), cx);
        let opening = Opening {
            settings,
            file,
            start,
            problem,
            journals,
            beside: false,
        };
        open_window(opening, place, cx)
    });
    if let Err(error) = opening.await {
        // The icon is still there, so it can be tried again.
        tracing::error!("the window was not opened: {error}");
    }
}

/// What the icon has asked for.
pub fn do_wishes(cx: &mut App) {
    let Some(background) = cx.try_global::<Background>() else {
        return;
    };
    let wishes = std::mem::take(&mut *lock(&background.wishes));
    for wish in wishes {
        match wish {
            Wish::Quit => quit(cx),
            Wish::NoIcon => go_on_without_icon(cx),
            Wish::Open => {}
        }
    }
}

/// Nobody would see that the program still runs. So it is as if the setting was off.
fn go_on_without_icon(cx: &mut App) {
    if !cx.global::<Background>().stays {
        return;
    }
    let windows = browsers(cx);
    if windows.is_empty() {
        tracing::warn!("ends, because there is no icon beside the clock");
        return end(cx);
    }
    for (window, browser) in windows {
        let _ = window.update(cx, |_, window, cx| {
            browser.update(cx, |browser, cx| {
                browser.show_again(window, cx);
                browser.message = Some(NO_ICON.into());
            });
        });
    }
}

/// Closes all windows and ends the program. Windows in which something is still running ask.
pub fn quit(cx: &mut App) {
    let windows = browsers(cx);
    if windows.is_empty() {
        return end(cx);
    }
    // The last window takes the program with it.
    come_back(cx);
    for (window, browser) in windows {
        let _ = window.update(cx, |_, window, cx| {
            let closes = browser.update(cx, |browser, cx| {
                let closes = browser.quit_completely(window, cx);
                if !closes {
                    browser.show_again(window, cx);
                }
                closes
            });
            if closes {
                window.remove_window();
            }
        });
    }
}

fn end(cx: &mut App) {
    if cx.has_global::<Background>()
        && let Some(tray) = cx.global_mut::<Background>().tray.take()
    {
        tray.end();
    }
    cx.quit();
}

/// Decides that the program goes on without a window. False if it cannot.
fn stay(cx: &mut App) -> bool {
    if !cx.has_global::<Background>() {
        return false;
    }
    let background = cx.global_mut::<Background>();
    // The tests have no real icon.
    if background.tray.is_none() && !cfg!(test) {
        let texts = Texts {
            tip: "APILAGEFile".to_owned(),
            open: tr("Open APILAGEFile").to_string(),
            quit: tr("Quit APILAGEFile").to_string(),
        };
        let (calls, wishes) = (background.calls.clone(), background.wishes.clone());
        background.tray = Tray::show(texts, move |wish| match wish {
            Wish::Open => calls.call(Start::default()),
            Wish::Quit | Wish::NoIcon => {
                lock(&wishes).push(wish);
                calls.signal.ring();
            }
        });
        if background.tray.is_none() {
            return false;
        }
    }
    background.stays = true;
    true
}

/// Why a window that cannot be seen is still there.
#[derive(Clone, Copy, Debug)]
pub struct Hidden {
    /// Jobs that already had a problem before. The user has seen those.
    problems: usize,
    /// There was more than jobs, which tell in another way what went wrong.
    tasks: bool,
}

impl Browser {
    /// Whether the program can go on without this window: the user wants it, and this is the
    /// last window that can be seen.
    pub fn can_go_on(&self, window: &Window, cx: &App) -> bool {
        let ends = |cx: &App| cx.try_global().is_none_or(|own: &Background| own.ends);
        if self.completely || !self.settings.keep_running || ends(cx) {
            return false;
        }
        let this = window.window_handle();
        let mut others = browsers(cx)
            .into_iter()
            .filter(|(other, _)| **other != this);
        !others.any(|(_, browser)| browser.read(cx).hidden.is_none())
    }

    /// Called right before the window is removed.
    pub fn leave_running(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.can_go_on(window, cx) {
            stay(cx);
        }
    }

    /// Hides the window until everything that still runs in it is finished.
    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A question can have come up in the last moment. It opens by itself. And another
        // window can have been opened.
        if self.waits_for_answer() || !self.can_go_on(window, cx) {
            return;
        }
        if !stay(cx) {
            self.message = Some(NO_ICON.into());
            return;
        }
        self.hidden = Some(Hidden {
            problems: self.problems(),
            tasks: !self.tasks.is_empty(),
        });
        show_window(window, false);
        self.follow_jobs(window, cx);
    }

    /// Makes the window visible if it was only hidden.
    pub fn show_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden.take().is_some() {
            show_window(window, true);
            come_back(cx);
            cx.notify();
        }
        window.activate_window();
    }

    pub fn waits_for_answer(&self) -> bool {
        let jobs = self.queue.jobs();
        let mut phases = jobs.iter().map(|job| job.phase());
        phases.any(|phase| matches!(phase, Phase::Asking(_) | Phase::Choosing(_)))
    }

    /// Jobs without a problem leave the list as soon as they are finished.
    fn problems(&self) -> usize {
        let jobs = self.queue.jobs();
        jobs.iter().filter(|job| job.phase().is_over()).count()
    }

    /// Brings the hidden window back if it has to say something, and removes it when nothing is
    /// running any more.
    pub fn look_while_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hidden) = self.hidden else {
            return;
        };
        let problem = self.problems() > hidden.problems;
        // Tasks tell only here whether they did everything.
        let told = !self.following && hidden.tasks && self.message.is_some();
        if self.overlay != Overlay::None || problem || told {
            self.show_again(window, cx);
        } else if !self.following {
            window.remove_window();
        }
    }
}

fn show_window(window: &Window, visible: bool) {
    let command = if visible { SW_SHOW } else { SW_HIDE };
    if let Ok(handle) = handle_of(window) {
        // Only asks for it, because GPUI cannot take the messages of Windows in the middle of our
        // own work.
        // SAFETY: takes no pointers. A window that is gone is only an error.
        let _ = unsafe { ShowWindowAsync(handle, command) };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Sender, channel};
    use std::time::{Duration, Instant};

    use apilage_core::command::Command;
    use apilage_core::settings::Settings;
    use gpui::TestAppContext;

    use super::*;
    use crate::apart::follow_calls;
    use crate::operations::Reply;
    use crate::window_tests::{Fixture, open_with};

    /// A window of the program that other starts call, with the setting switched on.
    fn open<'a>(cx: &'a mut TestAppContext) -> (Fixture<'a>, Calls) {
        let settings = Settings {
            keep_running: true,
            ..Default::default()
        };
        let mut window = open_with(cx, &["a.txt"], settings);
        let file = window.root.join("settings.toml");
        // For the next window. By default, all drives are searched.
        let text = format!(
            "keep-running = true\nsearch-folders = ['{}']\n",
            window.root.display()
        );
        std::fs::write(&file, text).unwrap();
        let journals = window.root.join("Journal");
        let (calls, browser) = (Calls::default(), window.browser.clone());
        let heard = calls.clone();
        window.update(|_, cx| {
            start(file, journals, heard.clone(), cx);
            follow_calls(heard, cx);
            // Here the window was first, so its index can be there already.
            cx.global_mut::<Index>().0 = browser.read(cx).finder.service.clone();
        });
        (window, calls)
    }

    fn close(window: &mut Fixture) -> bool {
        let browser = window.browser.clone();
        let closes = window.update(|window, cx| {
            let closes = browser.update(cx, |browser, cx| browser.quit(window, cx));
            if closes {
                window.remove_window();
            }
            closes
        });
        window.run_until_parked();
        closes
    }

    /// Closing asks as long as something runs. The answer is to go on in the background.
    fn hide(window: &mut Fixture) {
        assert!(!close(window));
        assert!(window.read(|browser| browser.hidden.is_none()));
        assert_eq!(window.read(|browser| browser.overlay), Overlay::Quit);
        window.reply(Reply::GoOnHidden);
        assert!(window.read(|browser| browser.hidden.is_some()));
    }

    /// Something that runs until it is told to end, and then says this.
    fn work(window: &mut Fixture, message: Option<&'static str>) -> Sender<()> {
        let (end, ended) = channel();
        let browser = window.browser.clone();
        window.update(|window, cx| {
            browser.update(cx, |browser, cx| {
                browser.run_task(
                    "Work",
                    None,
                    window,
                    cx,
                    move |_| ended.recv(),
                    move |browser, _, _, _| browser.message = message.map(Into::into),
                );
            });
        });
        end
    }

    fn wait(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut App) -> bool) {
        let started = Instant::now();
        while !cx.update(&done) {
            assert!(started.elapsed() < Duration::from_secs(120), "{what}");
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn stays(cx: &App) -> bool {
        cx.global::<Background>().stays
    }

    #[gpui::test]
    fn the_program_goes_on_and_another_start_opens_a_window(cx: &mut TestAppContext) {
        let (mut window, calls) = open(cx);
        let folder = window.root.join("to");
        window.wait("the index", |browser| browser.finder.service.is_some());
        assert!(close(&mut window));
        let app: &mut TestAppContext = &mut window;
        let index = app.update(|cx| {
            assert!(cx.windows().is_empty() && stays(cx));
            cx.global::<Index>().0.clone().unwrap()
        });
        calls.call(Start {
            folders: vec![folder.clone()],
            ..Default::default()
        });
        wait(app, "a new window", |cx| {
            !cx.windows().is_empty() && !stays(cx)
        });
        let browser = app.update(|cx| browsers(cx).remove(0).1);
        wait(app, "the index in the new window", |cx| {
            browser.read(cx).finder.service.is_some()
        });
        app.update(|cx| {
            let browser = browser.read(cx);
            assert_eq!(browser.tab().path, folder);
            assert!(browser.settings.keep_running);
            // Nothing was read again.
            assert!(Arc::ptr_eq(
                browser.finder.service.as_ref().unwrap(),
                &index
            ));
        });
    }

    #[gpui::test]
    fn after_an_update_nothing_goes_on_without_a_window(cx: &mut TestAppContext) {
        let (mut window, calls) = open(cx);
        let ends = Start {
            ends: true,
            ..Default::default()
        };
        // A hidden window finishes its work, and takes the program with it.
        let end = work(&mut window, None);
        hide(&mut window);
        calls.call(ends);
        wait(&mut window, "the message", |cx| {
            cx.global::<Background>().ends
        });
        assert!(window.read(|browser| browser.hidden.is_some()));
        end.send(()).unwrap();
        let app: &mut TestAppContext = &mut window;
        wait(app, "the end of the window", |cx| cx.windows().is_empty());
        assert!(!app.update(|cx| stays(cx)));
    }

    #[gpui::test]
    fn a_window_that_is_open_during_an_update_still_closes_everything(cx: &mut TestAppContext) {
        let (mut window, calls) = open(cx);
        calls.call(Start {
            ends: true,
            ..Default::default()
        });
        wait(&mut window, "the message", |cx| {
            cx.global::<Background>().ends
        });
        // Nothing happens to the window.
        assert!(window.read(|browser| browser.hidden.is_none() && !browser.quitting));
        assert!(close(&mut window));
        let app: &mut TestAppContext = &mut window;
        assert!(app.update(|cx| cx.windows().is_empty() && !stays(cx)));
    }

    #[gpui::test]
    fn a_window_with_running_work_goes_when_it_is_done(cx: &mut TestAppContext) {
        let (mut window, _calls) = open(cx);
        let end = work(&mut window, None);
        hide(&mut window);
        assert!(window.read(|browser| browser.hidden.is_some()));
        assert!(window.read(|browser| browser.overlay == Overlay::None));
        end.send(()).unwrap();
        let app: &mut TestAppContext = &mut window;
        wait(app, "the end of the window", |cx| cx.windows().is_empty());
        assert!(app.update(|cx| stays(cx)));
    }

    #[gpui::test]
    fn a_hidden_window_comes_back_with_a_message_or_another_start(cx: &mut TestAppContext) {
        let (mut window, calls) = open(cx);
        let end = work(&mut window, Some("Not everything was done."));
        hide(&mut window);
        end.send(()).unwrap();
        window.wait("the message", |browser| {
            browser.hidden.is_none() && browser.message.is_some()
        });
        assert!(!window.update(|_, cx| stays(cx)));

        let _end = work(&mut window, None);
        hide(&mut window);
        calls.call(Start::default());
        window.wait("the same window", |browser| browser.hidden.is_none());
        assert!(!window.update(|_, cx| stays(cx)));
    }

    #[gpui::test]
    fn quitting_from_the_icon_asks_while_something_runs(cx: &mut TestAppContext) {
        let (mut window, calls) = open(cx);
        let _end = work(&mut window, None);
        hide(&mut window);
        window.update(|_, cx| {
            lock(&cx.global::<Background>().wishes).push(Wish::Quit);
        });
        calls.signal.ring();
        window.wait("the question", |browser| browser.overlay == Overlay::Quit);
        assert!(window.read(|browser| browser.hidden.is_none()));
        // Without the setting, closing asks as well, and nothing is hidden.
        window.simulate_keystrokes("escape");
        let browser = window.browser.clone();
        window.update(|_, cx| browser.update(cx, |this, _| this.settings.keep_running = false));
        assert!(!close(&mut window));
        assert!(window.read(|browser| browser.overlay == Overlay::Quit));
        assert!(!window.update(|_, cx| stays(cx)));
    }

    #[gpui::test]
    fn a_job_that_waits_for_an_answer_keeps_the_window(cx: &mut TestAppContext) {
        let (mut window, _calls) = open(cx);
        std::fs::write(window.root.join("to").join("a.txt"), "old").unwrap();
        window.run(Command::SelectAll);
        window.run(Command::CopyToOtherPane);
        let asks = |browser: &Browser| {
            matches!(browser.overlay, Overlay::Question(_) | Overlay::Conflicts)
        };
        window.wait("the question", asks);
        assert!(!close(&mut window));
        assert_eq!(window.read(|browser| browser.overlay), Overlay::Quit);
        let offered = window.read(|browser| {
            let buttons = browser.dialog().unwrap().buttons;
            buttons.iter().any(|(_, reply)| *reply == Reply::GoOnHidden)
        });
        assert!(!offered);
        // Also if the question comes up just before the answer.
        window.reply(Reply::GoOnHidden);
        assert!(window.read(|browser| browser.hidden.is_none()));
        assert!(!window.update(|_, cx| stays(cx)));
        window.wait("the question again", asks);
    }

    #[gpui::test]
    fn only_the_last_window_leaves_the_program_running(cx: &mut TestAppContext) {
        let (mut window, _calls) = open(cx);
        window.run(Command::NewTab);
        window.run(Command::MoveTabToWindow);
        let (second, browser) = window.new_window();
        let shared = window.read(|browser| browser.finder.service.clone());
        window.wait_for_windows(2);
        // With another window, there is nothing to hide.
        let _end = work(&mut window, None);
        assert!(!close(&mut window));
        assert!(!window.read(|browser| browser.may_stay));
        window.reply(Reply::StopAndClose);
        drop(_end);
        window.wait_for_windows(1);
        let app: &mut TestAppContext = &mut window;
        assert!(!app.update(|cx| stays(cx)));
        wait(app, "the index", |cx| {
            browser.read(cx).finder.service.is_some()
        });
        app.update(|cx| {
            let service = browser.read(cx).finder.service.clone();
            assert!(Arc::ptr_eq(&service.unwrap(), &shared.unwrap()));
        });
        let closed = second.update(app, |_, window, cx| {
            assert!(browser.update(cx, |browser, cx| browser.quit(window, cx)));
            window.remove_window();
        });
        closed.unwrap();
        app.run_until_parked();
        assert!(app.update(|cx| cx.windows().is_empty() && stays(cx)));
    }

    #[gpui::test]
    fn quitting_closes_all_windows_and_nothing_stays(cx: &mut TestAppContext) {
        let (mut window, _calls) = open(cx);
        window.run(Command::NewTab);
        window.run(Command::MoveTabToWindow);
        window.new_window();
        window.run(Command::Quit);
        let app: &mut TestAppContext = &mut window;
        wait(app, "the end of both windows", |cx| cx.windows().is_empty());
        assert!(!app.update(|cx| stays(cx)));
    }

    #[gpui::test]
    fn a_hidden_window_comes_back_if_there_is_no_icon(cx: &mut TestAppContext) {
        let (mut window, calls) = open(cx);
        let _end = work(&mut window, None);
        hide(&mut window);
        window.update(|_, cx| lock(&cx.global::<Background>().wishes).push(Wish::NoIcon));
        calls.signal.ring();
        window.wait("the window", |browser| {
            browser.hidden.is_none() && browser.message.is_some()
        });
        assert!(!window.update(|_, cx| stays(cx)));
    }
}
