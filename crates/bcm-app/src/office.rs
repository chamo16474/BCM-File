// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The text of Word, Excel, PowerPoint, OpenDocument and EPUB files, without any installed
//! program. They are ZIP files with XML inside. Macros and links are never followed.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Seek};
use std::path::Path;

use bcm_fs::path::open_without_download;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use zip::ZipArchive;

/// One part of the file, unpacked. A small file can claim to hold endless text.
const MOST_PART: u64 = 48 << 20;
const MOST_TEXT: usize = 2 << 20;
const MOST_ROWS: usize = 2_000;
const MOST_COLUMNS: usize = 60;
const WIDEST: usize = 28;

pub fn is_office(extension: &str) -> bool {
    matches!(
        extension,
        "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "pptm" | "odt" | "ods" | "odp" | "epub"
    )
}

enum Piece<'a> {
    Start(&'a str, &'a BytesStart<'a>),
    End(&'a str),
    Text(&'a str),
}

fn bad(error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::InvalidData, error.to_string())
}

/// Reports every piece until `take` returns false. Names come without their prefix.
fn pieces(xml: impl BufRead, mut take: impl FnMut(Piece) -> bool) -> Result<()> {
    let mut reader = Reader::from_reader(xml);
    // Web pages in books are not always strict.
    reader.config_mut().check_end_names = false;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let go_on = match reader.read_event_into(&mut buffer).map_err(bad)? {
            Event::Eof => return Ok(()),
            Event::Start(tag) => take(Piece::Start(
                &String::from_utf8_lossy(tag.local_name().as_ref()),
                &tag,
            )),
            Event::Empty(tag) => {
                let name = tag.local_name();
                let name = String::from_utf8_lossy(name.as_ref());
                take(Piece::Start(&name, &tag)) && take(Piece::End(&name))
            }
            Event::End(tag) => take(Piece::End(&String::from_utf8_lossy(
                tag.local_name().as_ref(),
            ))),
            Event::Text(text) => take(Piece::Text(&text.decode().map_err(bad)?)),
            Event::CData(text) => take(Piece::Text(&text.decode().map_err(bad)?)),
            // Only the entities of XML itself, so nothing can grow without end.
            Event::GeneralRef(entity) => match entity.resolve_char_ref().map_err(bad)? {
                Some(letter) => take(Piece::Text(letter.encode_utf8(&mut [0; 4]))),
                None => {
                    let name = entity.decode().map_err(bad)?;
                    let text = resolve_predefined_entity(&name);
                    take(Piece::Text(text.unwrap_or(match &*name {
                        "nbsp" => " ",
                        _ => "",
                    })))
                }
            },
            _ => true,
        };
        if !go_on {
            return Ok(());
        }
    }
}

fn attribute(tag: &BytesStart, wanted: &str) -> Option<String> {
    let attributes = tag.attributes().filter_map(|attribute| attribute.ok());
    let mut same = attributes.filter(|a| a.key.local_name().as_ref() == wanted.as_bytes());
    let value = same.next()?;
    Some(
        value
            .normalized_value(XmlVersion::Explicit1_0)
            .ok()?
            .into_owned(),
    )
}

struct Package<R: Read + Seek>(ZipArchive<R>);

impl<R: Read + Seek> Package<R> {
    fn part(&mut self, name: &str) -> Result<impl BufRead + '_> {
        let part = self.0.by_name(name).map_err(bad)?;
        Ok(BufReader::new(part.take(MOST_PART)))
    }

    /// The parts "slide1.xml", "slide2.xml" and so on, in the order of their numbers.
    fn numbered(&self, before: &str) -> Vec<String> {
        let names = self.0.file_names().filter_map(|name| {
            let name = name.ok()?;
            let number = name.strip_prefix(before)?.strip_suffix(".xml")?;
            Some((number.parse::<u32>().ok()?, name.to_string()))
        });
        let mut names: Vec<_> = names.collect();
        names.sort();
        names.into_iter().map(|(_, name)| name).collect()
    }
}

/// Text that runs in paragraphs. `text` names the elements that hold text, or nothing if all
/// text counts. `paragraph` names those that end a line.
fn flow(xml: impl BufRead, text: Option<&str>, paragraph: &[&str], out: &mut String) -> Result<()> {
    let (mut inside, mut hidden) = (0usize, 0usize);
    pieces(xml, |piece| {
        match piece {
            Piece::Start(name, _) => match name {
                "tab" => out.push('\t'),
                "br" | "cr" | "line-break" => out.push('\n'),
                "s" if text.is_none() => out.push(' '),
                "style" | "script" | "head" => hidden += 1,
                name if Some(name) == text => inside += 1,
                _ => {}
            },
            Piece::End(name) => match name {
                "style" | "script" | "head" => hidden = hidden.saturating_sub(1),
                "table-cell" | "tc" => out.push('\t'),
                name if Some(name) == text => inside = inside.saturating_sub(1),
                name if paragraph.contains(&name) => out.push('\n'),
                _ => {}
            },
            Piece::Text(piece) if hidden == 0 => match text {
                Some(_) if inside > 0 => out.push_str(piece),
                Some(_) => {}
                // Line breaks in the file itself mean nothing here.
                // Between two words it is a space. Between paragraphs it means nothing.
                None if piece.trim().is_empty() => {
                    if out.ends_with(|last: char| !last.is_whitespace()) {
                        out.push(' ');
                    }
                }
                None => out.push_str(&piece.replace(['\r', '\n'], " ")),
            },
            Piece::Text(_) => {}
        }
        out.len() < MOST_TEXT
    })
}

/// Number formats that show a date, by position in the list of cell styles.
fn date_styles(xml: impl BufRead) -> Result<Vec<bool>> {
    let (mut own, mut styles, mut in_cells) = (Vec::new(), Vec::new(), false);
    pieces(xml, |piece| {
        match piece {
            Piece::Start("numFmt", tag) => {
                let code = attribute(tag, "formatCode")
                    .unwrap_or_default()
                    .to_lowercase();
                if code.contains("yy") || (code.contains('d') && code.contains('m')) {
                    own.extend(attribute(tag, "numFmtId"));
                }
            }
            Piece::Start("cellXfs", _) => in_cells = true,
            Piece::End("cellXfs") => in_cells = false,
            Piece::Start("xf", tag) if in_cells => {
                let id = attribute(tag, "numFmtId").unwrap_or_default();
                let built_in = id
                    .parse()
                    .is_ok_and(|id: u32| (14..=17).contains(&id) || id == 22);
                styles.push(built_in || own.contains(&id));
            }
            _ => {}
        }
        true
    })?;
    Ok(styles)
}

/// Excel counts days since the end of 1899.
fn date(days: &str) -> Option<String> {
    let days: f64 = days.parse().ok()?;
    if !(61. ..2_958_466.).contains(&days) {
        return None;
    }
    // Days since 1970 to a date, after Howard Hinnant.
    let z = days as i64 - 25_569 + 719_468;
    let era = z.div_euclid(146_097);
    let day = z.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let rest = day - (365 * year + year / 4 - year / 100);
    let part = (5 * rest + 2) / 153;
    let (d, m) = (
        rest - (153 * part + 2) / 5 + 1,
        if part < 10 { part + 3 } else { part - 9 },
    );
    let y = year + era * 400 + i64::from(m <= 2);
    let minutes = (days.fract() * 1440.).round() as u32;
    let time = match minutes {
        0 => String::new(),
        minutes => format!(" {:02}:{:02}", minutes / 60 % 24, minutes % 60),
    };
    Some(format!("{y:04}-{m:02}-{d:02}{time}"))
}

/// "C7" is column 2.
fn column(reference: &str) -> Option<usize> {
    let letters = reference.bytes().take_while(u8::is_ascii_uppercase);
    let number = letters
        .take(4)
        .fold(0, |n, letter| n * 26 + usize::from(letter - b'A') + 1);
    number.checked_sub(1)
}

fn sheet(xml: impl BufRead, texts: &[String], dates: &[bool]) -> Result<Vec<Vec<String>>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut at, mut kind, mut is_date) = (0, String::new(), false);
    let (mut value, mut reading) = (String::new(), false);
    pieces(xml, |piece| {
        match piece {
            Piece::Start("row", _) => {
                rows.push(Vec::new());
                at = 0;
            }
            Piece::Start("c", tag) => {
                at = attribute(tag, "r").and_then(|r| column(&r)).unwrap_or(at);
                kind = attribute(tag, "t").unwrap_or_default();
                let style = attribute(tag, "s").and_then(|s| s.parse::<usize>().ok());
                is_date = style.is_some_and(|s| dates.get(s) == Some(&true));
                value.clear();
            }
            Piece::Start("v" | "t", _) => reading = true,
            Piece::End("v" | "t") => reading = false,
            Piece::Text(text) if reading => value.push_str(text),
            Piece::End("c") => {
                let text = match kind.as_str() {
                    "s" => value
                        .parse()
                        .ok()
                        .and_then(|n: usize| texts.get(n).cloned()),
                    "b" => Some(if value == "1" { "TRUE" } else { "FALSE" }.to_owned()),
                    "" | "n" if is_date => date(&value),
                    _ => None,
                };
                if let Some(row) = rows.last_mut().filter(|_| at < MOST_COLUMNS) {
                    row.resize(at.max(row.len()), String::new());
                    row.push(text.unwrap_or_else(|| value.clone()));
                }
                at += 1;
            }
            _ => {}
        }
        rows.len() <= MOST_ROWS
    })?;
    rows.truncate(MOST_ROWS);
    Ok(rows)
}

fn table(rows: &[Vec<String>], out: &mut String) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |at: usize| {
        let cells = rows.iter().filter_map(|row| row.get(at));
        let widest = cells.map(|cell| cell.chars().count()).max();
        widest.unwrap_or(0).clamp(1, WIDEST)
    };
    let widths: Vec<usize> = (0..columns).map(width).collect();
    for row in rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(&widths) {
            let cell = cell.replace(['\r', '\n'], " ");
            let long = cell.chars().count() > *width;
            let mut shown: String = cell.chars().take(width - usize::from(long)).collect();
            if long {
                shown.push('…');
            }
            line += &format!("{shown:<width$}  ");
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
}

fn excel<R: Read + Seek>(package: &mut Package<R>, out: &mut String) -> Result<()> {
    let mut texts: Vec<String> = Vec::new();
    // Missing if no cell has text.
    if let Ok(part) = package.part("xl/sharedStrings.xml") {
        let (mut reading, mut size) = (false, 0);
        pieces(part, |piece| {
            match piece {
                Piece::Start("si", _) => texts.push(String::new()),
                Piece::Start("t", _) => reading = true,
                Piece::End("t") => reading = false,
                Piece::Text(text) if reading => {
                    size += text.len();
                    if let Some(last) = texts.last_mut() {
                        last.push_str(text);
                    }
                }
                _ => {}
            }
            size < 16 * MOST_TEXT
        })?;
    }
    let dates = match package.part("xl/styles.xml") {
        Ok(part) => date_styles(part)?,
        Err(_) => Vec::new(),
    };
    let mut targets = HashMap::new();
    pieces(package.part("xl/_rels/workbook.xml.rels")?, |piece| {
        if let Piece::Start("Relationship", tag) = piece
            && let (Some(id), Some(target)) = (attribute(tag, "Id"), attribute(tag, "Target"))
        {
            let target = match target.strip_prefix('/') {
                Some(full) => full.to_owned(),
                None => format!("xl/{target}"),
            };
            targets.insert(id, target);
        }
        true
    })?;
    let mut sheets = Vec::new();
    pieces(package.part("xl/workbook.xml")?, |piece| {
        if let Piece::Start("sheet", tag) = piece
            && let (Some(name), Some(id)) = (attribute(tag, "name"), attribute(tag, "id"))
        {
            sheets.push((name, id));
        }
        true
    })?;
    for (name, id) in sheets {
        let Some(target) = targets.get(&id) else {
            continue;
        };
        // Charts have no cells.
        let Ok(part) = package.part(target) else {
            continue;
        };
        out.push_str(&format!("[{name}]\n"));
        table(&sheet(part, &texts, &dates)?, out);
        out.push('\n');
        if out.len() > MOST_TEXT {
            break;
        }
    }
    Ok(())
}

fn book<R: Read + Seek>(package: &mut Package<R>, out: &mut String) -> Result<()> {
    let mut root = String::new();
    pieces(package.part("META-INF/container.xml")?, |piece| {
        if let Piece::Start("rootfile", tag) = piece {
            root = attribute(tag, "full-path").unwrap_or_default();
        }
        root.is_empty()
    })?;
    let folder = root
        .rsplit_once('/')
        .map_or("", |(folder, _)| folder)
        .to_owned();
    let (mut files, mut order) = (HashMap::new(), Vec::new());
    pieces(package.part(&root)?, |piece| {
        match piece {
            Piece::Start("item", tag) => {
                if let (Some(id), Some(file)) = (attribute(tag, "id"), attribute(tag, "href")) {
                    files.insert(id, file);
                }
            }
            Piece::Start("itemref", tag) => order.extend(attribute(tag, "idref")),
            _ => {}
        }
        true
    })?;
    const LINES: [&str; 11] = [
        "p",
        "div",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "li",
        "tr",
        "blockquote",
    ];
    for file in order.iter().filter_map(|id| files.get(id)) {
        let name = match folder.as_str() {
            "" => file.clone(),
            folder => format!("{folder}/{file}"),
        };
        let Ok(part) = package.part(&name) else {
            continue;
        };
        // One damaged chapter does not hide the others.
        let _ = flow(part, None, &LINES, out);
        if out.len() > MOST_TEXT {
            break;
        }
    }
    Ok(())
}

/// `extension` in lower case. Fails for files with a password, which are no ZIP files.
pub fn read(path: &Path, extension: &str) -> Result<String> {
    let file = BufReader::new(open_without_download(path)?);
    let mut package = Package(ZipArchive::new(file).map_err(bad)?);
    let mut out = String::new();
    match extension {
        "docx" | "docm" => {
            let part = package.part("word/document.xml")?;
            flow(part, Some("t"), &["p"], &mut out)?;
        }
        "pptx" | "pptm" => {
            for (index, name) in package.numbered("ppt/slides/slide").iter().enumerate() {
                out.push_str(&format!("— {} —\n", index + 1));
                flow(package.part(name)?, Some("t"), &["p"], &mut out)?;
                out.push('\n');
            }
        }
        "xlsx" | "xlsm" => excel(&mut package, &mut out)?,
        "epub" => book(&mut package, &mut out)?,
        _ => {
            let part = package.part("content.xml")?;
            flow(part, None, &["p", "h", "table-row", "page"], &mut out)?;
        }
    }
    Ok(shorten(&out))
}

/// Without more than one empty line in a row.
fn shorten(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut empty = true;
    for line in text.lines() {
        let line = line.trim_end();
        if !(line.is_empty() && empty) {
            out.push_str(line);
            out.push('\n');
        }
        empty = line.is_empty();
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
pub mod tests {
    use std::io::Write;

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    pub fn package(path: &Path, parts: &[(&str, &str)]) {
        let mut zip = ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, text) in parts {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    fn text(extension: &str, parts: &[(&str, &str)]) -> Result<String> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        package(&path, parts);
        read(&path, extension)
    }

    #[test]
    fn word_and_powerpoint_text_is_read() {
        let word = "<?xml version='1.0'?><w:document xmlns:w='w'><w:body><w:p><w:r><w:t>Tea &amp; \
                    milk</w:t><w:tab/><w:t>&#x0DB8;ල්</w:t></w:r></w:p><w:p/><w:p/><w:p><w:r>\
                    <w:instrText>PAGE</w:instrText><w:t>End</w:t></w:r></w:p></w:body></w:document>";
        let read = text("docx", &[("word/document.xml", word)]).unwrap();
        assert_eq!(read, "Tea & milk\tමල්\n\nEnd");
        let slide = |text: &str| format!("<p:sld><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:sld>");
        let (one, two, ten) = (slide("One"), slide("Two"), slide("Ten"));
        let parts = [
            ("ppt/slides/slide10.xml", ten.as_str()),
            ("ppt/slides/slide2.xml", &two),
            ("ppt/slides/slide1.xml", &one),
            ("ppt/slides/_rels/slide1.xml.rels", "<x/>"),
        ];
        let read = text("pptx", &parts).unwrap();
        assert_eq!(read, "— 1 —\nOne\n\n— 2 —\nTwo\n\n— 3 —\nTen");
    }

    #[test]
    fn excel_cells_keep_their_columns() {
        let parts = [
            (
                "xl/workbook.xml",
                "<workbook><sheets><sheet name='Money' sheetId='1' r:id='r1'/></sheets></workbook>",
            ),
            (
                "xl/_rels/workbook.xml.rels",
                "<Relationships><Relationship Id='r1' Target='worksheets/sheet1.xml'/></Relationships>",
            ),
            (
                "xl/sharedStrings.xml",
                "<sst><si><t>Name</t></si><si><r><t>Rent </t></r><r><t>office</t></r></si></sst>",
            ),
            (
                "xl/styles.xml",
                "<styleSheet><numFmts><numFmt numFmtId='170' formatCode='dd/mm/yyyy'/></numFmts>\
                 <cellXfs><xf numFmtId='0'/><xf numFmtId='14'/><xf numFmtId='170'/></cellXfs>\
                 </styleSheet>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData><row><c r='A1' t='s'><v>0</v></c><c r='C1'><v>5</v></c></row>\
                 <row><c r='A2' t='s'><v>1</v></c><c r='B2' s='1'><v>46381</v></c>\
                 <c r='C2' s='2'><v>46381.5</v></c><c r='D2' t='b'><v>1</v></c>\
                 <c r='E2' t='inlineStr'><is><t>in</t></is></c></row></sheetData></worksheet>",
            ),
        ];
        let read = text("xlsx", &parts).unwrap();
        let lines = [
            "[Money]",
            "Name                     5",
            "Rent office  2026-12-25  2026-12-25 12:00  TRUE  in",
        ];
        assert_eq!(read.lines().collect::<Vec<_>>(), lines);
        assert_eq!(
            (column("A1"), column("AB12"), column("7")),
            (Some(0), Some(27), None)
        );
    }

    #[test]
    fn open_documents_and_books_are_read() {
        let content = "<office:document-content><office:automatic-styles><style:style/>\
                       </office:automatic-styles><office:body><text:h>Title</text:h>\
                       <text:p>One<text:s/>two</text:p></office:body></office:document-content>";
        assert_eq!(
            text("odt", &[("content.xml", content)]).unwrap(),
            "Title\nOne two"
        );
        let parts = [
            (
                "META-INF/container.xml",
                "<container><rootfiles><rootfile full-path='book/a.opf'/></rootfiles></container>",
            ),
            (
                "book/a.opf",
                "<package><manifest><item id='b' href='b.xhtml'/><item id='a' href='a.xhtml'/>\
                 </manifest><spine><itemref idref='a'/><itemref idref='b'/></spine></package>",
            ),
            (
                "book/a.xhtml",
                "<html><head><title>x</title><style>p{}</style></head><body><h1>Start</h1><p>of&nbsp;it\n\
                 all</p></body></html>",
            ),
            (
                "book/b.xhtml",
                "<html><body><p><b>Next</b> <i>one</i></p></body></html>",
            ),
        ];
        assert_eq!(text("epub", &parts).unwrap(), "Start\nof it all\nNext one");
    }

    #[test]
    fn hostile_files_are_limited() {
        // Entities that would grow are not known, so they add nothing.
        let bomb = "<!DOCTYPE x [<!ENTITY a 'aaaa'><!ENTITY b '&a;&a;'>]><d><p><t>&b;x</t></p></d>";
        assert_eq!(text("docx", &[("word/document.xml", bomb)]).unwrap(), "x");
        let long = format!("<d><p><t>{}</t></p></d>", "a".repeat(3 * MOST_TEXT));
        let _ = text("docx", &[("word/document.xml", &long)]);
        let many = "<p><t>abcdefgh</t></p>".repeat(MOST_TEXT / 4);
        let read = text("docx", &[("word/document.xml", &format!("<d>{many}</d>"))]).unwrap();
        assert!(read.len() < MOST_TEXT + 100);
        assert!(text("docx", &[("other.xml", "")]).is_err());
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("locked.docx");
        std::fs::write(&path, "no zip").unwrap();
        assert!(super::read(&path, "docx").is_err());
    }
}
