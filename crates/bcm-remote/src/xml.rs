// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Answers of servers in XML, as a small tree. Prefixes of names are left out.

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::{Error, Result};

const DEEPEST: usize = 64;

#[derive(Debug, Default)]
pub struct Node {
    pub name: String,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// The text of a child, or nothing.
    pub fn get(&self, name: &str) -> &str {
        self.child(name).map_or("", |child| child.text.trim())
    }
}

/// The outermost element.
pub fn parse(text: &str) -> Result<Node> {
    fn bad<E>(_: E) -> Error {
        Error::NotUnderstood
    }
    let mut reader = Reader::from_str(text);
    // The first one only holds the outermost element.
    let mut open = vec![Node::default()];
    let node = |name: &[u8]| Node {
        name: String::from_utf8_lossy(name).into_owned(),
        ..Node::default()
    };
    loop {
        let event = reader.read_event().map_err(bad)?;
        let last = open.len() - 1;
        match event {
            Event::Start(start) if open.len() < DEEPEST => {
                open.push(node(start.local_name().as_ref()));
            }
            Event::Empty(start) => open[last].children.push(node(start.local_name().as_ref())),
            Event::End(_) if last > 0 => {
                if let Some(done) = open.pop() {
                    open[last - 1].children.push(done);
                }
            }
            Event::Text(text) => open[last].text.push_str(&text.decode().map_err(bad)?),
            Event::CData(text) => open[last].text.push_str(&text.decode().map_err(bad)?),
            Event::GeneralRef(entity) => match entity.resolve_char_ref().map_err(bad)? {
                Some(letter) => open[last].text.push(letter),
                None => match &entity.decode().map_err(bad)?[..] {
                    "amp" => open[last].text.push('&'),
                    "lt" => open[last].text.push('<'),
                    "gt" => open[last].text.push('>'),
                    "quot" => open[last].text.push('"'),
                    "apos" => open[last].text.push('\''),
                    _ => return Err(Error::NotUnderstood),
                },
            },
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::Eof if last == 0 => break,
            _ => return Err(Error::NotUnderstood),
        }
    }
    let root = open.pop().and_then(|mut outer| outer.children.pop());
    root.ok_or(Error::NotUnderstood)
}

/// For text inside XML.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_is_read_without_prefixes() {
        let text = "<?xml version=\"1.0\"?><D:a xmlns:D=\"DAV:\"><D:b>1 &amp; &#50;</D:b><c/>\
                    <D:b><![CDATA[<x>]]></D:b></D:a>";
        let tree = parse(text).unwrap();
        assert_eq!((tree.name.as_str(), tree.get("b")), ("a", "1 & 2"));
        assert_eq!(tree.all("b").count(), 2);
        assert_eq!(tree.children[2].text, "<x>");
        assert!(tree.child("c").is_some());
    }

    #[test]
    fn dangerous_or_damaged_text_is_refused() {
        let bomb = "<!DOCTYPE a [<!ENTITY x \"yyyy\">]><a>&x;</a>";
        for bad in ["", "<a>", "<a></b>", "x", bomb, &"<a>".repeat(100_000)] {
            assert!(parse(bad).is_err());
        }
        assert_eq!(
            parse(&format!("<a>{}</a>", escape("<&>"))).unwrap().text,
            "<&>"
        );
    }
}
