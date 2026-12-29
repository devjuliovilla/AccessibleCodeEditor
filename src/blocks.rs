//! Bloques de un archivo, para contraerlos o ir a sus extremos.
//!
//! C# y TypeScript usan el árbol de `symbols`. Los demás lenguajes solo necesitan
//! saber dónde empieza y termina cada bloque: basta con recorrer el texto sin
//! confundirse con cadenas y comentarios.
//!
//! Las posiciones son unidades UTF-16, como en el control.

use std::ops::Range;

use crate::document::CR;
use crate::symbols::{Language, Source};

mod markup;
mod scan;

const LF: u16 = 0x0A;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Entre dos delimitadores, que pueden ir en su propia línea.
    Pair,
    /// Entre etiquetas, o un comentario: empieza siempre en su cabecera.
    Tag,
    /// Líneas bajo una cabecera, sin nada que lo cierre.
    Lines,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    /// Principio de la declaración, que puede estar varias líneas antes.
    pub owner: usize,
    pub open: usize,
    /// Delimitador final. En `Lines` está vacío, tras el último carácter.
    pub close: Range<usize>,
    pub kind: Kind,
}

impl Block {
    fn shift(mut self, by: usize) -> Self {
        self.owner += by;
        self.open += by;
        self.close = self.close.start + by..self.close.end + by;
        self
    }

    /// Adonde se va desde el final.
    fn start(&self) -> usize {
        match self.kind {
            Kind::Lines => self.owner,
            _ => self.open,
        }
    }
}

/// Bloques de un texto y sus líneas.
pub struct Blocks {
    text: Vec<u16>,
    breaks: Vec<usize>,
    list: Vec<Block>,
}

impl Blocks {
    /// `None` si no se conocen los bloques de ese tipo de archivo.
    pub fn of(file_name: &str, text: &[u16]) -> Option<Self> {
        let text: Vec<u16> = text.iter().map(|&u| if u == CR { LF } else { u }).collect();
        let list = list(file_name, &text)?;
        let breaks = (0..text.len()).filter(|&i| text[i] == LF).collect();
        Some(Self { text, breaks, list })
    }

    /// Línea de una posición, desde 1.
    fn line(&self, position: usize) -> usize {
        self.breaks.partition_point(|&b| b < position) + 1
    }

    fn line_start(&self, line: usize) -> usize {
        match line {
            0 | 1 => 0,
            _ => self.breaks.get(line - 2).map_or(self.text.len(), |b| b + 1),
        }
    }

    /// Último carácter escrito de una línea.
    fn last_written(&self, line: usize) -> Option<u16> {
        let units = &self.text[self.line_start(line)..self.line_start(line + 1)];
        units.iter().rev().copied().find(|&u| !is_space(u))
    }

    /// Líneas que se contraen, sin la cabecera.
    fn hidden(&self, block: &Block) -> Option<Range<usize>> {
        let (first, last) = (self.line(block.open), self.line(block.close.start));
        if first == last {
            return None;
        }
        // Con la llave en su propia línea, la cabecera es la de encima, salvo que
        // allí termine otra cosa: por ejemplo, el objeto anterior de una lista.
        let before = &self.text[self.line_start(first)..block.open];
        let is_alone = block.kind == Kind::Pair
            && first > 1
            && before.iter().all(|&u| is_space(u))
            && self
                .last_written(first - 1)
                .is_some_and(|u| !b"{[(,;}".map(u16::from).contains(&u));
        let start = self.line_start(if is_alone { first } else { first + 1 });
        // `} else {` y similares se quedan a la vista.
        let next = self.line_start(last + 1);
        let closing = b";,)] \t\n".map(u16::from);
        let rest = &self.text[block.close.end..next.max(block.close.end)];
        let end = if rest.iter().all(|u| closing.contains(u)) {
            next
        } else {
            self.line_start(last)
        };
        (start < end).then_some(start..end)
    }

    /// Bloque que interesa desde una posición: en una cabecera, el más grande que
    /// empieza en ella; si no, el más pequeño que la contiene.
    fn at(&self, position: usize) -> Option<(&Block, Range<usize>)> {
        let caret = self.line(position);
        let ranked = self.list.iter().filter_map(|block| {
            let hidden = self.hidden(block)?;
            let (first, last) = (self.line(block.open), self.line(block.close.start));
            let header = self.line(hidden.start) - 1;
            let owner = self.line(block.owner).min(header);
            // En Python, los parámetros pueden ocupar varias líneas de cabecera.
            let title = if block.kind == Kind::Lines {
                owner
            } else {
                header
            };
            let rank = if caret == title || (header..=first).contains(&caret) {
                (false, usize::MAX - (last - first.min(title)))
            } else if (owner..=last).contains(&caret) {
                (true, last - owner)
            } else {
                return None;
            };
            Some((rank, block, hidden))
        });
        ranked.min_by_key(|r| r.0).map(|(_, b, hidden)| (b, hidden))
    }

    /// Líneas que se contraen con el cursor en una posición.
    pub fn lines(&self, position: usize) -> Option<Range<usize>> {
        self.at(position).map(|(_, hidden)| hidden)
    }

    /// Desde un extremo, el otro. Desde otro sitio, el final del bloque. Devuelve
    /// la posición y si es un principio.
    pub fn edge(&self, position: usize) -> Option<(usize, bool)> {
        let smallest = |matches: &dyn Fn(&Block) -> bool| {
            let found = self.list.iter().filter(|b| matches(b));
            found.min_by_key(|b| b.close.end - b.start())
        };
        if let Some(block) = smallest(&|b| b.start() == position) {
            return Some((block.close.start, false));
        }
        let ends_here =
            |b: &Block| b.close.contains(&position) || b.close.end == position && b.open < position;
        if let Some(block) = smallest(&ends_here) {
            return Some((block.start(), true));
        }
        if let Some(block) = smallest(&|b| b.open < position && position < b.close.start) {
            return Some((block.close.start, false));
        }
        // En la cabecera, antes de la llave.
        self.at(position).map(|(b, _)| (b.close.start, false))
    }

    /// El bloque más cercano es una etiqueta de JSX o HTML.
    pub fn is_in_tag(&self, position: usize) -> bool {
        let holding = self
            .list
            .iter()
            .filter(|b| (b.start()..=b.close.end).contains(&position));
        holding
            .min_by_key(|b| b.close.end - b.start())
            .is_some_and(|b| b.kind == Kind::Tag && self.text[b.open] == u16::from(b'<'))
    }
}

pub(crate) fn is_space(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(char::is_whitespace)
}

fn list(file_name: &str, text: &[u16]) -> Option<Vec<Block>> {
    if let Some(language) = Language::of(file_name) {
        return Some(Source::parse(language, text)?.blocks());
    }
    let extension = file_name.rsplit('.').next()?.to_lowercase();
    if extension == file_name.to_lowercase() {
        // Sin punto no hay extensión.
        return None;
    }
    if let Some(syntax) = scan::syntax(&extension) {
        return Some(scan::pairs(text, &syntax));
    }
    Some(match extension.as_str() {
        "html" | "htm" | "vue" | "asax" | "aspx" | "ascx" => markup::html(text),
        "cshtml" | "razor" => markup::razor(text),
        "xml" | "xaml" | "axaml" | "svg" | "config" | "csproj" | "vbproj" | "fsproj" | "props"
        | "targets" | "slnx" | "resx" | "nuspec" | "manifest" | "appxmanifest" | "pubxml"
        | "xsd" | "xsl" | "xslt" | "plist" => markup::xml(text),
        "py" | "pyw" | "pyi" => scan::python(text),
        "yml" | "yaml" => scan::indented(text, &[], true),
        "rb" | "cmake" => scan::indented(text, &[], false),
        "ini" | "editorconfig" => scan::sections(text),
        "toml" => {
            let mut blocks = scan::sections(text);
            blocks.extend(scan::pairs(text, &scan::TOML));
            blocks
        }
        "http" | "rest" => {
            let mut blocks = scan::requests(text);
            blocks.extend(scan::pairs(text, &scan::JSON));
            blocks
        }
        "md" | "markdown" => scan::markdown(text),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
