// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Hidden data streams and permissions of an item, and the details inside photos and music.

use std::ffi::OsString;
use std::io::Read as _;
use std::path::PathBuf;

use bcm_fs::security::{Permissions, permissions};
use bcm_ops::win;
use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::browser::Browser;
use crate::form::{Ask, Tone};
use crate::format;
use crate::media::{self, Media};
use crate::operations::items_text;
use crate::pages::{Lines, Page, cell, row, tool};
use crate::tab::name_of;
use crate::ui::{button, icon};

pub struct Hidden {
    path: PathBuf,
    /// Names such as ":Zone.Identifier:$DATA", with their size.
    streams: Vec<(OsString, i64)>,
    permissions: Result<Permissions, String>,
}

/// ":Zone.Identifier:$DATA" is shown as "Zone.Identifier".
fn short(stream: &OsString) -> String {
    let name = stream.to_string_lossy();
    let name = name.strip_prefix(':').unwrap_or(&name);
    name.strip_suffix(":$DATA").unwrap_or(name).to_owned()
}

fn stream_path(path: &std::path::Path, stream: &OsString) -> PathBuf {
    let mut whole = path.as_os_str().to_owned();
    whole.push(stream);
    whole.into()
}

impl Browser {
    pub fn show_hidden_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut targets = self.targets();
        let path = match targets.len() {
            0 => self.tab().path.clone(),
            1 => targets.remove(0),
            _ => {
                self.message = Some("Select one file or folder.".into());
                return;
            }
        };
        self.read_hidden(path, window, cx);
    }

    fn read_hidden(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.run_task(
            format!("Reading {}", name_of(&path)),
            None,
            window,
            cx,
            move |_| {
                let streams = win::streams(&path);
                let permissions = permissions(&path).map_err(|error| error.message());
                (streams, permissions, path)
            },
            |this, (streams, permissions, path), window, cx| match streams {
                Ok(streams) => {
                    let page = Hidden {
                        path,
                        streams,
                        permissions,
                    };
                    this.open_page(Page::Hidden(page), window, cx);
                }
                Err(error) => {
                    this.message = Some(format!("Not read: {}.", error.message()).into());
                }
            },
        );
    }

    pub fn hidden_title(page: &Hidden) -> String {
        format!("Hidden data and permissions of {}", name_of(&page.path))
    }

    pub fn render_hidden(&self, page: &Hidden, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let head = |text: &'static str| {
            div()
                .px_2()
                .pt_3()
                .pb_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let note = |text: String| div().px_2().text_sm().text_color(muted).child(text);
        let streams = page.streams.iter().enumerate().map(|(at, (name, size))| {
            let meaning = match short(name).as_str() {
                "Zone.Identifier" => "Says that the file came from the internet",
                _ => "",
            };
            row(("stream", at), cx)
                .child(div().flex_1().min_w_0().truncate().child(short(name)))
                .child(cell(meaning.to_owned(), px(300.), cx))
                .child(cell(
                    format::bytes(u64::try_from(*size).unwrap_or(0)),
                    px(80.),
                    cx,
                ))
                .child(
                    button(("show-stream", at), "Show its content", cx)
                        .size(px(24.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_stream(at, window, cx);
                        }))
                        .child(icon("\u{e890}")),
                )
                .child(
                    button(("remove-stream", at), format!("Remove {}", short(name)), cx)
                        .size(px(24.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_remove_stream(at, window, cx);
                        }))
                        .child(icon("\u{e74d}")),
                )
        });
        let mut body = div()
            .id("hidden")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2()
            .pb_4()
            .child(head("Extra data streams"));
        if page.streams.is_empty() {
            body = body.child(note("There are none.".into()));
        }
        body = body.children(streams).child(head("Permissions"));
        body = match &page.permissions {
            Err(error) => body.child(note(format!("They cannot be read: {error}."))),
            Ok(permissions) => {
                let rules = permissions.rules.iter().flatten().enumerate();
                let rules = rules.map(|(at, rule)| {
                    let kind = if rule.allowed { "Allowed" } else { "Denied" };
                    let color = if rule.allowed {
                        muted
                    } else {
                        cx.theme().danger
                    };
                    let from = if rule.inherited {
                        "From the folder above"
                    } else {
                        "Set here"
                    };
                    row(("rule", at), cx)
                        .child(div().flex_1().min_w_0().truncate().child(rule.who.clone()))
                        .child(cell(kind.into(), px(80.), cx).text_color(color))
                        .child(cell(rule.what.clone(), px(200.), cx))
                        .child(cell(from.into(), px(180.), cx))
                });
                body.child(note(format!("Owner: {}", permissions.owner)))
                    .when(permissions.rules.is_none(), |body| {
                        body.child(note(
                            "There is no list, so everyone may do everything.".into(),
                        ))
                    })
                    .children(rules)
            }
        };
        let change = tool("change-permissions", "Change permissions in Windows...", cx).on_click(
            cx.listener(|this, _, window, cx| {
                if let Some(Page::Hidden(page)) = &this.results {
                    let paths = vec![page.path.clone()];
                    this.dismiss(window, cx);
                    this.message = Some("Windows has them under \"Security\".".into());
                    this.ask_menu_host(bcm_shell_host::Request::Properties(paths), cx);
                }
            }),
        );
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.bar().child(change))
            .child(body)
            .into_any_element()
    }

    fn show_stream(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        const MOST: u64 = 64 * 1024;
        let Some(Page::Hidden(page)) = &self.results else {
            return;
        };
        let Some((name, _)) = page.streams.get(at) else {
            return;
        };
        let (path, name) = (stream_path(&page.path, name), short(name));
        self.run_task(
            format!("Reading {name}"),
            None,
            window,
            cx,
            move |_| {
                let mut bytes = Vec::new();
                let file = std::fs::File::open(path)?;
                file.take(MOST).read_to_end(&mut bytes)?;
                std::io::Result::Ok(bytes)
            },
            move |this, bytes, window, cx| match bytes {
                Ok(bytes) => {
                    let lines = lines_of(&bytes);
                    let lines = lines.into_iter().map(|line| (line, Tone::Normal)).collect();
                    let page = Lines { title: name, lines };
                    this.open_page(Page::Lines(page), window, cx);
                }
                Err(error) => this.message = Some(format!("Not read: {error}.").into()),
            },
        );
    }

    fn ask_remove_stream(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::Hidden(page)) = &self.results else {
            return;
        };
        let Some((name, _)) = page.streams.get(at) else {
            return;
        };
        let (path, stream) = (page.path.clone(), name.clone());
        let lines = vec![
            format!("{} of {}", short(name), name_of(&path)),
            "The file itself stays as it is. This cannot be undone.".to_owned(),
        ];
        self.confirm(
            "Remove this extra data?".into(),
            lines,
            "Remove",
            window,
            cx,
            move |this, window, cx| {
                let place = stream_path(&path, &stream);
                this.run_task(
                    "Removing extra data",
                    None,
                    window,
                    cx,
                    move |_| std::fs::remove_file(place),
                    move |this, result, window, cx| {
                        if let Err(error) = result {
                            this.message = Some(format!("Not removed: {error}.").into());
                        }
                        this.read_hidden(path, window, cx);
                    },
                );
            },
        );
    }

    // ---- Photos and music ----

    pub fn ask_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.targets();
        let media = files.first().and_then(|file| Media::of(file));
        let Some(media) = media.filter(|_| files.iter().all(|file| Media::of(file) == media))
        else {
            self.message = Some("Select photos (JPEG, PNG, TIFF) or music files.".into());
            return;
        };
        // Several files start with empty fields, and only filled ones are written.
        let single = files.len() == 1;
        let first = files[0].clone();
        self.run_task(
            "Reading details",
            None,
            window,
            cx,
            move |_| media::read(&first, media),
            move |this, result, window, cx| {
                let (start, place) = match result {
                    Ok(found) => found,
                    Err(error) => {
                        this.message = Some(format!("Not read: {error}.").into());
                        return;
                    }
                };
                let labels = media.labels();
                let start = if single {
                    start
                } else {
                    vec![String::new(); labels.len()]
                };
                let mut asks: Vec<Ask> = labels
                    .iter()
                    .zip(&start)
                    .map(|(label, text)| Ask::Text {
                        label,
                        start: text.clone(),
                    })
                    .collect();
                let mut lines = Vec::new();
                if !single {
                    lines.push("Only the fields that you fill are changed.".into());
                }
                if media == Media::Photo {
                    if single {
                        lines.push(match place {
                            true => "This photo says where it was taken.".into(),
                            false => "This photo does not say where it was taken.".into(),
                        });
                    }
                    lines.push(
                        "Notes that only the maker of the camera can read may get lost.".into(),
                    );
                    asks.push(Ask::Switch {
                        label: "Remove where it was taken",
                        start: false,
                    });
                }
                let count = labels.len();
                let title = match single {
                    true => format!("Details of {}", name_of(&files[0])),
                    false => format!("Details of {}", items_text(files.len())),
                };
                this.ask(
                    title,
                    lines,
                    asks,
                    "Save",
                    window,
                    cx,
                    move |this, answers, window, cx| {
                        let fields: Vec<Option<String>> = (0..count)
                            .map(|at| {
                                let text = answers.text(at).trim().to_owned();
                                (text != start[at]).then_some(text)
                            })
                            .collect();
                        let no_place = media == Media::Photo && answers.on(count);
                        if !no_place && fields.iter().all(Option::is_none) {
                            return Err("Nothing was changed".into());
                        }
                        this.write_details(files.clone(), media, fields, no_place, window, cx);
                        Ok(())
                    },
                );
            },
        );
    }

    fn write_details(
        &mut self,
        files: Vec<PathBuf>,
        media: Media,
        fields: Vec<Option<String>>,
        no_place: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = files[0].parent().unwrap_or(&files[0]).to_owned();
        self.run_task(
            "Writing details",
            None,
            window,
            cx,
            move |control| {
                let mut done = (0, Vec::new());
                for file in &files {
                    if control.is_cancelled() {
                        break;
                    }
                    match media::write(file, media, &fields, no_place) {
                        Ok(()) => done.0 += 1,
                        Err(error) => done.1.push(format!("{}: {error}", name_of(file))),
                    }
                }
                done
            },
            move |this, (count, problems), _, cx| {
                let mut text = format!("Changed {}.", items_text(count));
                if let Some(first) = problems.first() {
                    let count = items_text(problems.len());
                    text += &format!(" Not possible for {count}: {first}.");
                }
                this.message = Some(text.into());
                this.refresh(&[folder], cx);
            },
        );
    }
}

/// As text if it is text, and otherwise in hexadecimal numbers.
fn lines_of(bytes: &[u8]) -> Vec<String> {
    match std::str::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => text.lines().map(str::to_owned).collect(),
        _ => bytes
            .chunks(16)
            .enumerate()
            .map(|(at, part)| {
                let numbers: Vec<String> = part.iter().map(|byte| format!("{byte:02x}")).collect();
                let text = part.iter().map(|byte| match byte {
                    0x20..0x7f => char::from(*byte),
                    _ => '.',
                });
                format!(
                    "{:06x}  {:<47}  {}",
                    at * 16,
                    numbers.join(" "),
                    text.collect::<String>()
                )
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_are_shown_as_text_or_numbers() {
        assert_eq!(short(&":Zone.Identifier:$DATA".into()), "Zone.Identifier");
        assert_eq!(lines_of("a\r\nශ්‍රී".as_bytes()), ["a", "ශ්‍රී"]);
        let lines = lines_of(&[0, b'A', 255]);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("000000  00 41 ff") && lines[0].ends_with(".A."));
    }
}
