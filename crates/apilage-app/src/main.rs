// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

// Without this, Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod admin;
mod apart;
#[cfg(test)]
mod apart_tests;
mod appearance;
mod archives;
mod assets;
mod background;
mod browser;
mod clipboard;
mod columns;
mod conflicts;
mod context;
mod crash;
#[cfg(test)]
mod daily_tests;
mod defaults;
mod details;
mod dialogs;
mod direction;
mod drag;
mod form;
mod format;
mod frame;
mod group;
mod history;
mod home;
mod images;
mod inside;
mod instance;
mod language;
mod launch;
mod layout;
#[cfg(test)]
mod layout_tests;
mod marks;
mod media;
mod motion;
#[cfg(test)]
mod motion_tests;
mod naming;
mod network;
#[cfg(test)]
mod network_tests;
mod office;
#[cfg(test)]
mod online_tests;
mod operations;
mod organize;
#[cfg(test)]
mod organize_tests;
mod pages;
mod picture;
mod placement;
mod preview;
mod purpose;
mod quick;
mod remote;
#[cfg(test)]
mod remote_tests;
mod repository;
mod search;
mod settings_page;
mod signal;
mod sizes;
mod space;
mod spring;
#[cfg(test)]
mod spring_tests;
mod symbols;
mod tab;
mod taskbar;
mod tasks;
mod toolbar;
mod toolbar_editor;
mod tools;
#[cfg(test)]
mod transfer_tests;
mod trash;
#[cfg(test)]
mod trash_tests;
mod tray;
mod typed;
mod ui;
mod updates;
mod vault;
mod views;
mod wallpaper;
#[cfg(test)]
mod window_tests;
mod zoom;
#[cfg(test)]
mod zoom_tests;

use std::path::PathBuf;
use std::process::ExitCode;

use apilage_core::old_name;
use apilage_core::provenance::AUTHOR;
use apilage_core::settings::{Settings, SettingsFile};
use gpui::{App, TaskExt as _};
use gpui_component::{Theme, ThemeRegistry};

use crate::apart::Opening;
use crate::browser::Start;

const USAGE: &str = "\
Usage: apilagefile [options] [folder ...]

Every folder is opened in its own tab, beside those of the last time. If the program already
runs, its window does that.

  --new-window        Open another window
  --select <path>     Open the folder of a file, and select the file
  --search <text>     Search everywhere, for example \"ext:pdf modified:week\"
  --settings <file>   Use another settings file, for example on a USB drive
  --end-background    End the program if it runs without a window, or else with its last one
  --instead-of-explorer
                      Open folders and Win+E with this program, and end
  --back-to-explorer  Open folders and Win+E with File Explorer again, and end
  --about             Show the version, developer and license
  --version           Show the version
  --help              Show this text";

const PORTABLE: &str = "APILAGEFile data";

#[derive(Debug, Default, PartialEq, Eq)]
struct Arguments {
    about: bool,
    version: bool,
    help: bool,
    back_to_explorer: bool,
    instead_of_explorer: bool,
    end_background: bool,
    new_window: bool,
    settings: Option<PathBuf>,
    start: Start,
}

/// Windows turns `"C:\"` into `C:"`, because the backslash protects the quote.
fn full_path(value: std::ffi::OsString) -> Option<PathBuf> {
    let text = value.to_str().and_then(|text| text.strip_suffix('"'));
    let path = match text {
        Some(text) => PathBuf::from(format!("{text}\\")),
        None => value.into(),
    };
    std::path::absolute(path).ok()
}

impl Arguments {
    fn parse(mut values: impl Iterator<Item = std::ffi::OsString>) -> Option<Self> {
        let mut arguments = Self::default();
        while let Some(value) = values.next() {
            if value == "--about" {
                arguments.about = true;
            } else if value == "--version" {
                arguments.version = true;
            } else if value == "--help" || value == "-h" || value == "/?" {
                arguments.help = true;
            } else if value == "--new-window" {
                arguments.new_window = true;
            } else if value == "--back-to-explorer" {
                arguments.back_to_explorer = true;
            } else if value == "--instead-of-explorer" {
                arguments.instead_of_explorer = true;
            } else if value == "--end-background" {
                arguments.end_background = true;
            } else if value == "--settings" {
                arguments.settings = Some(full_path(values.next()?)?);
            } else if value == "--select" {
                arguments.start.select = Some(full_path(values.next()?)?);
            } else if value == "--search" {
                arguments.start.search = Some(values.next()?.into_string().ok()?);
            } else if value.to_string_lossy().starts_with("--") {
                return None;
            } else {
                arguments.start.folders.push(full_path(value)?);
            }
        }
        Some(arguments)
    }
}

fn main() -> ExitCode {
    let Some(arguments) = Arguments::parse(std::env::args_os().skip(1)) else {
        attach_console();
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let text = match &arguments {
        Arguments { help: true, .. } => Some(USAGE.to_owned()),
        Arguments { about: true, .. } => Some(about()),
        Arguments { version: true, .. } => Some(env!("CARGO_PKG_VERSION").to_owned()),
        _ => None,
    };
    if let Some(text) = text {
        attach_console();
        println!("{text}");
        return ExitCode::SUCCESS;
    }
    let defaults = match (arguments.back_to_explorer, arguments.instead_of_explorer) {
        (true, _) => Some(defaults::back_to_explorer()),
        (false, true) => Some(defaults::instead_of_explorer()),
        (false, false) => None,
    };
    if let Some(result) = defaults {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                attach_console();
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    // Set APILAGE_LOG=debug to see more.
    let filter = tracing_subscriber::EnvFilter::try_from_env("APILAGE_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let paths = match arguments.settings {
        Some(path) => {
            let journals = path.with_file_name("Journal");
            Some((path, journals))
        }
        None => portable_paths().or_else(default_paths),
    };
    let Some((path, journals)) = paths else {
        eprintln!("APPDATA or LOCALAPPDATA is not set. Use --settings <file>.");
        return ExitCode::FAILURE;
    };
    if arguments.end_background {
        return match instance::end_background(&instance::name(&path)) {
            true => ExitCode::SUCCESS,
            false => ExitCode::FAILURE,
        };
    }
    let start = arguments.start;
    let calls = match arguments.new_window {
        true => None,
        false => match instance::claim(&instance::name(&path), &start) {
            instance::Claim::HandedOver => return ExitCode::SUCCESS,
            instance::Claim::First(calls) => Some(calls),
            instance::Claim::Beside => None,
        },
    };
    // Beside the journals, where the window looks for them.
    crash::watch(journals.with_file_name("Crashes"));
    let (settings, file, problem) = load_settings(SettingsFile::new(path.clone()));

    gpui_platform::application()
        .with_assets(assets::Assets)
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            init_components(cx);
            ui::bind_keys(&settings, cx);
            let place = placement::restore(settings.session.window.as_ref(), cx);
            if let Some(calls) = calls {
                background::start(path, journals.clone(), calls.clone(), cx);
                apart::follow_calls(calls, cx);
            }
            let opening = Opening {
                settings,
                file,
                start,
                problem,
                journals,
                beside: false,
            };
            apart::open_window(opening, place, cx).detach_and_log_err(cx);
        });
    ExitCode::SUCCESS
}

/// Also returns what to tell the user if the file cannot be used.
fn load_settings(mut file: SettingsFile) -> (Settings, SettingsFile, Option<String>) {
    match file.load() {
        Ok(settings) => (settings, file, None),
        Err(error) => {
            let problem = format!("Settings not loaded, using defaults. {error}");
            (Settings::default(), file, Some(problem))
        }
    }
}

/// The component library checks at every start whether its default code font "Consolas" is
/// installed, by asking for a font that does not exist. Windows then reads all fonts again,
/// which takes a third of a second. Naming the font first skips that check. The library
/// compares names exactly, and Windows ignores case. Consolas is part of Windows.
fn init_components(cx: &mut App) {
    let mut theme = Theme::default();
    theme.mono_font_family = "consolas".into();
    cx.set_global(theme);
    gpui_component::init(cx);
    // The library sets these only when it creates the theme itself.
    let registry = ThemeRegistry::global(cx);
    let light = registry.default_light_theme().clone();
    let dark = registry.default_dark_theme().clone();
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
    });
}

/// The portable version has this folder beside the program, and keeps everything in it.
fn portable_paths() -> Option<(PathBuf, PathBuf)> {
    let program = std::env::current_exe().ok()?;
    let old = program.with_file_name(old_name::PORTABLE);
    let data = old_name::take_over(&old, program.with_file_name(PORTABLE));
    data.is_dir()
        .then(|| (data.join("settings.toml"), data.join("Journal")))
}

/// The settings file, and the folder for journals. Settings may follow the user to other
/// computers. Journals describe files on this one, so they stay here.
fn default_paths() -> Option<(PathBuf, PathBuf)> {
    let folder = |name| {
        let data = std::env::var_os(name).map(PathBuf::from)?;
        Some(old_name::take_over(
            &data.join(old_name::NAME),
            data.join("APILAGEFile"),
        ))
    };
    Some((
        folder("APPDATA")?.join("settings.toml"),
        folder("LOCALAPPDATA")?.join("Journal"),
    ))
}

/// Release builds have no console of their own, so use the one we were started from.
fn attach_console() {
    #[cfg(not(debug_assertions))]
    {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: takes no pointers. Fails harmlessly if there is no parent console, or if
        // the output is already redirected.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

pub fn about() -> String {
    format!(
        "APILAGEFile {}\nDeveloped by {AUTHOR}\nMIT License",
        env!("CARGO_PKG_VERSION")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_names_the_developer_once_but_not_the_birthday() {
        let text = about();
        assert_eq!(text.matches("Buddhimal Chamod Madagedara").count(), 1);
        assert!(text.contains("MIT License"));
        assert!(!text.contains("2000"));
    }

    #[test]
    fn arguments_are_checked() {
        let parse = |values: &[&str]| Arguments::parse(values.iter().map(|v| (*v).into()));
        assert_eq!(parse(&[]), Some(Arguments::default()));
        let both = parse(&["--settings", r"C:\s.toml", r"C:\", "C:\\a b\""]).unwrap();
        assert_eq!(both.settings, Some(r"C:\s.toml".into()));
        assert_eq!(
            both.start.folders,
            [PathBuf::from(r"C:\"), PathBuf::from(r"C:\a b")]
        );
        let start = parse(&["--select", r"C:\a\b.txt", "--search", "ext:pdf"]).unwrap();
        assert_eq!(start.start.select, Some(r"C:\a\b.txt".into()));
        assert_eq!(start.start.search.as_deref(), Some("ext:pdf"));
        assert!(parse(&["."]).unwrap().start.folders[0].is_absolute());
        assert!(parse(&["--new-window"]).unwrap().new_window);
        assert!(parse(&["--version"]).unwrap().version && parse(&["/?"]).unwrap().help);
        for bad in [&["--settings"][..], &["--nope"], &["--select"]] {
            assert_eq!(parse(bad), None);
        }
    }
}
