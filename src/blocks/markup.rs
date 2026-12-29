//! Etiquetas de HTML, Razor y XML.

use super::scan::{self, find, starts};
use super::{Block, Kind, is_space, list};

/// Etiquetas de HTML que nunca se cierran.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Flavor {
    Html,
    Razor,
    Xml,
}

pub(super) fn html(text: &[u16]) -> Vec<Block> {
    tags(text, Flavor::Html).0
}

pub(super) fn xml(text: &[u16]) -> Vec<Block> {
    tags(text, Flavor::Xml).0
}

pub(super) fn razor(text: &[u16]) -> Vec<Block> {
    let (mut blocks, skipped) = tags(text, Flavor::Razor);
    // Lo demás puede tener código C# entre llaves.
    let mut code = text.to_vec();
    for range in skipped {
        code[range]
            .iter_mut()
            .filter(|u| !is_space(**u))
            .for_each(|u| *u = 0x20);
    }
    blocks.extend(scan::pairs(&code, &scan::RAZOR));
    blocks
}

struct Tag {
    name: String,
    attributes: String,
    /// Tras el `>`.
    end: usize,
    is_closed: bool,
}

fn is_name(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(|c| c.is_alphanumeric() || "_-.:".contains(c))
}

/// Lee una etiqueta de apertura desde su `<`.
fn read_tag(text: &[u16], at: usize) -> Option<Tag> {
    let start = at + 1;
    let first = char::from_u32((*text.get(start)?).into())?;
    if !first.is_alphabetic() && first != '_' {
        return None;
    }
    let mut i = start;
    while text.get(i).copied().is_some_and(is_name) {
        i += 1;
    }
    let name = String::from_utf16_lossy(&text[start..i]);
    let attributes = i;
    let mut quote = None;
    while i < text.len() {
        let unit = text[i];
        match quote {
            Some(q) if unit == q => quote = None,
            Some(_) => {}
            None if unit == u16::from(b'>') => {
                return Some(Tag {
                    name,
                    attributes: String::from_utf16_lossy(&text[attributes..i]),
                    end: i + 1,
                    is_closed: text[i - 1] == u16::from(b'/'),
                });
            }
            // Otra etiqueta antes de cerrar: no lo era.
            None if unit == u16::from(b'<') => return None,
            None if b"\"'".map(u16::from).contains(&unit) => {
                // Solo es un valor si va tras un igual.
                let before = text[attributes..i].iter().rev().find(|u| !is_space(**u));
                if before == Some(&u16::from(b'=')) {
                    quote = Some(unit);
                }
            }
            None => {}
        }
        i += 1;
    }
    None
}

/// Bloques entre etiquetas, y tramos que no son texto de la página.
fn tags(text: &[u16], flavor: Flavor) -> (Vec<Block>, Vec<std::ops::Range<usize>>) {
    let is_xml = flavor == Flavor::Xml;
    let mut blocks = Vec::new();
    let mut skipped = Vec::new();
    let mut stack: Vec<(String, usize)> = Vec::new();
    let block = |open: usize, close: std::ops::Range<usize>| Block {
        owner: open,
        open,
        close,
        kind: Kind::Tag,
    };
    let mut i = 0;
    while i < text.len() {
        let mut long = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("@*", "*@")].into_iter();
        let long = long
            .find(|(open, _)| starts(text, i, open) && (*open != "@*" || flavor == Flavor::Razor));
        if let Some((open, close)) = long {
            let Some(end) = find(text, i + open.len(), close) else {
                break;
            };
            blocks.push(block(i, end..end + close.len()));
            skipped.push(i..end + close.len());
            i = end + close.len();
            continue;
        }
        if text[i] != u16::from(b'<') {
            i += 1;
            continue;
        }
        if starts(text, i, "</") {
            let mut end = i + 2;
            while text.get(end).copied().is_some_and(is_name) {
                end += 1;
            }
            let mut name = String::from_utf16_lossy(&text[i + 2..end]);
            if !is_xml {
                name.make_ascii_lowercase();
            }
            let end = find(text, end, ">").map_or(end, |e| e + 1);
            // Lo que quedó sin cerrar dentro, como un `<li>`, se descarta.
            if let Some(index) = stack.iter().rposition(|s| s.0 == name) {
                blocks.push(block(stack[index].1, i..end));
                stack.truncate(index);
            }
            i = end;
            continue;
        }
        let Some(tag) = read_tag(text, i) else {
            i += 1;
            continue;
        };
        let mut name = tag.name;
        if !is_xml {
            name.make_ascii_lowercase();
        }
        if tag.is_closed {
            // Una etiqueta con sus atributos en varias líneas.
            blocks.push(block(i, tag.end - 2..tag.end));
        } else if !is_xml && matches!(name.as_str(), "script" | "style") {
            let close = format!("</{name}");
            let lower = |u: u16| u8::try_from(u).map_or(u, |b| b.to_ascii_lowercase().into());
            let end = (tag.end..text.len()).find(|&e| {
                let part = text.get(e..e + close.len());
                part.is_some_and(|p| p.iter().map(|&u| lower(u)).eq(close.encode_utf16()))
            });
            let Some(end) = end else { break };
            let closed = find(text, end, ">").map_or(text.len(), |e| e + 1);
            blocks.push(block(i, end..closed));
            let inside = list(content_of(&name, &tag.attributes), &text[tag.end..end]);
            let inside = inside.unwrap_or_default().into_iter();
            blocks.extend(inside.map(|b| b.shift(tag.end)));
            skipped.push(tag.end..end);
            i = closed;
            continue;
        } else if is_xml || !VOID.contains(&name.as_str()) {
            stack.push((name, i));
        }
        i = tag.end;
    }
    (blocks, skipped)
}

/// Nombre de archivo que representa lo que hay dentro de `script` o `style`.
fn content_of(name: &str, attributes: &str) -> &'static str {
    let attributes = attributes.to_lowercase();
    let has = |part: &str| attributes.contains(part);
    if name == "style" {
        "a.scss"
    } else if has("json") || has("importmap") {
        "a.json"
    } else if has("text/template") || has("text/html") || has("x-handlebars") {
        "a.html"
    } else if has("lang=\"ts") || has("lang='ts") {
        "a.ts"
    } else {
        "a.js"
    }
}
