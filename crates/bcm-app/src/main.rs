// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

// Without this, Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod appearance;
mod archives;
mod browser;
mod clipboard;
mod context;
mod details;
mod dialogs;
mod drag;
mod form;
mod format;
mod group;
mod history;
mod images;
mod launch;
mod marks;
mod media;
mod operations;
mod pages;
mod picture;
mod preview;
mod repository;
mod search;
mod settings_page;
mod tab;
mod tasks;
mod toolbar;
mod tools;
mod ui;
mod vault;
#[cfg(test)]
mod window_tests;

use std::path::PathBuf;
use std::process::ExitCode;

use bcm_core::provenance::AUTHOR;
use bcm_core::settings::{Settings, SettingsFile};
use gpui::{
    App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
    transparent_black,
};
use gpui_component::{Root, Theme, ThemeRegistry};

use crate::browser::Browser;

const USAGE: &str = "Usage: bcm-files [--about] [--settings <file>] [folder]";

#[derive(Debug, Default, PartialEq, Eq)]
struct Arguments {
    about: bool,
    settings: Option<PathBuf>,
    folder: Option<PathBuf>,
}

impl Arguments {
    fn parse(mut values: impl Iterator<Item = std::ffi::OsString>) -> Option<Self> {
        let mut arguments = Self::default();
        while let Some(value) = values.next() {
            if value == "--about" {
                arguments.about = true;
            } else if value == "--settings" {
                arguments.settings = Some(values.next()?.into());
            } else if value.to_string_lossy().starts_with("--") || arguments.folder.is_some() {
                return None;
            } else {
                arguments.folder = Some(value.into());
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
    if arguments.about {
        attach_console();
        println!("{}", about());
        return ExitCode::SUCCESS;
    }
    // Set BCM_LOG=debug to see more.
    let filter = tracing_subscriber::EnvFilter::try_from_env("BCM_LOG")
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
        None => default_paths(),
    };
    let Some((path, journals)) = paths else {
        eprintln!("APPDATA or LOCALAPPDATA is not set. Use --settings <file>.");
        return ExitCode::FAILURE;
    };
    let mut file = SettingsFile::new(path);
    let (settings, problem) = match file.load() {
        Ok(settings) => (settings, None),
        Err(error) => (
            Settings::default(),
            Some(format!("Settings not loaded, using defaults. {error}")),
        ),
    };
    let folder = arguments.folder;

    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            init_components(cx);
            ui::bind_keys(&settings, cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(760.)),
                    cx,
                ))),
                window_min_size: Some(size(px(480.), px(320.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("BCM Files".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let view = cx
                    .new(|cx| Browser::new(settings, file, folder, problem, journals, window, cx));
                // Root paints an opaque background, which would hide Mica.
                cx.new(|cx| Root::new(view, window, cx).bg(transparent_black()))
            })
            .detach_and_log_err(cx);
        });
    ExitCode::SUCCESS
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

/// The settings file, and the folder for journals. Settings may follow the user to other
/// computers. Journals describe files on this one, so they stay here.
fn default_paths() -> Option<(PathBuf, PathBuf)> {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    Some((
        folder("APPDATA")?.join(r"BCM Files\settings.toml"),
        folder("LOCALAPPDATA")?.join(r"BCM Files\Journal"),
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
        "BCM Files {}\nCopyright (c) 2026 {AUTHOR}. All rights reserved.",
        env!("CARGO_PKG_VERSION")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_names_the_author_but_not_the_birthday() {
        let text = about();
        assert!(text.contains("Buddhimal Chamod Madagedara"));
        assert!(!text.contains("2000"));
    }

    #[test]
    fn arguments_are_checked() {
        let parse = |values: &[&str]| Arguments::parse(values.iter().map(|v| (*v).into()));
        assert_eq!(parse(&[]), Some(Arguments::default()));
        let both = parse(&["--settings", "s.toml", r"C:\"]).unwrap();
        assert_eq!(both.settings, Some("s.toml".into()));
        assert_eq!(both.folder, Some(r"C:\".into()));
        for bad in [&["--settings"][..], &["--nope"], &["a", "b"]] {
            assert_eq!(parse(bad), None);
        }
    }
}
