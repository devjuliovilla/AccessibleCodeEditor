//! Bloques por delimitadores, por palabras, por sangría y por títulos.

use super::{Block, Kind, LF, is_space};

/// Cadena de texto de un lenguaje.
pub(super) struct Quote {
    open: &'static str,
    close: &'static str,
    /// Carácter que anula al siguiente; cero si no hay.
    escape: u8,
    /// Puede ocupar varias líneas. Si no, termina con la línea.
    multiline: bool,
}

const fn quote(open: &'static str, close: &'static str, escape: u8, multiline: bool) -> Quote {
    Quote {
        open,
        close,
        escape,
        multiline,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Words {
    None,
    Sql,
    Shell,
}

pub(super) struct Syntax {
    line_comments: &'static [&'static str],
    /// `#` solo es un comentario al empezar una palabra.
    comment_needs_space: bool,
    block_comments: &'static [(&'static str, &'static str)],
    nested_comments: bool,
    /// Las más largas primero.
    quotes: &'static [Quote],
    /// `'x'` es un carácter; cualquier otro apóstrofo no abre nada.
    characters: bool,
    pairs: &'static [(u8, u8)],
    words: Words,
    /// Cada línea es una instrucción, sin `;`.
    by_lines: bool,
}

const BRACES: &[(u8, u8)] = &[(b'{', b'}')];
const SQUARE: &[(u8, u8)] = &[(b'{', b'}'), (b'[', b']')];
const ALL: &[(u8, u8)] = &[(b'{', b'}'), (b'[', b']'), (b'(', b')')];
const ROUND: &[(u8, u8)] = &[(b'(', b')')];
const DOUBLE: Quote = quote("\"", "\"", b'\\', false);
const SINGLE: Quote = quote("'", "'", b'\\', false);
const C_COMMENT: &[(&str, &str)] = &[("/*", "*/")];

const BASE: Syntax = Syntax {
    line_comments: &["//"],
    comment_needs_space: false,
    block_comments: C_COMMENT,
    nested_comments: false,
    quotes: &[quote("\"\"\"", "\"\"\"", b'\\', true), DOUBLE],
    characters: true,
    pairs: BRACES,
    words: Words::None,
    by_lines: false,
};
pub(super) const JSON: Syntax = Syntax {
    by_lines: true,
    quotes: &[DOUBLE],
    characters: false,
    pairs: SQUARE,
    ..BASE
};
const CSS: Syntax = Syntax {
    line_comments: &[],
    quotes: &[DOUBLE, SINGLE],
    characters: false,
    ..BASE
};
pub(super) const SCSS: Syntax = Syntax {
    line_comments: &["//"],
    ..CSS
};
const RUST: Syntax = Syntax {
    nested_comments: true,
    quotes: &[
        quote("r##\"", "\"##", 0, true),
        quote("r#\"", "\"#", 0, true),
        quote("r\"", "\"", 0, true),
        quote("\"", "\"", b'\\', true),
    ],
    ..BASE
};
const GO: Syntax = Syntax {
    by_lines: true,
    quotes: &[quote("`", "`", 0, true), DOUBLE],
    ..BASE
};
const LINES: Syntax = Syntax {
    by_lines: true,
    ..BASE
};
const CPP: Syntax = Syntax {
    // Las órdenes del preprocesador tampoco cuentan.
    line_comments: &["//", "#"],
    comment_needs_space: true,
    quotes: &[quote("R\"(", ")\"", 0, true), DOUBLE],
    ..BASE
};
const PHP: Syntax = Syntax {
    line_comments: &["//", "#"],
    comment_needs_space: true,
    quotes: &[DOUBLE, SINGLE],
    characters: false,
    ..BASE
};
const POWERSHELL: Syntax = Syntax {
    by_lines: true,
    line_comments: &["#"],
    comment_needs_space: true,
    block_comments: &[("<#", "#>")],
    quotes: &[
        quote("@\"\n", "\n\"@", 0, true),
        quote("@'\n", "\n'@", 0, true),
        quote("\"", "\"", b'`', true),
        quote("'", "'", 0, true),
    ],
    characters: false,
    pairs: ALL,
    ..BASE
};
const BICEP: Syntax = Syntax {
    by_lines: true,
    quotes: &[quote("'''", "'''", 0, true), SINGLE],
    characters: false,
    pairs: SQUARE,
    ..BASE
};
const BATCH: Syntax = Syntax {
    by_lines: true,
    line_comments: &["::", "rem ", "REM ", "Rem "],
    comment_needs_space: true,
    block_comments: &[],
    quotes: &[quote("\"", "\"", 0, false)],
    characters: false,
    pairs: ROUND,
    ..BASE
};
const SQL: Syntax = Syntax {
    by_lines: true,
    line_comments: &["--"],
    nested_comments: true,
    quotes: &[
        quote("'", "'", 0, true),
        quote("[", "]", 0, false),
        quote("\"", "\"", 0, false),
        quote("`", "`", 0, false),
    ],
    characters: false,
    pairs: ROUND,
    words: Words::Sql,
    ..BASE
};
const SHELL: Syntax = Syntax {
    by_lines: true,
    line_comments: &["#"],
    comment_needs_space: true,
    block_comments: &[],
    quotes: &[
        quote("\"", "\"", b'\\', true),
        quote("'", "'", 0, true),
        quote("`", "`", b'\\', true),
    ],
    characters: false,
    words: Words::Shell,
    ..BASE
};
const PYTHON: Syntax = Syntax {
    by_lines: true,
    line_comments: &["#"],
    block_comments: &[],
    quotes: &[
        quote("\"\"\"", "\"\"\"", b'\\', true),
        quote("'''", "'''", b'\\', true),
        DOUBLE,
        SINGLE,
    ],
    characters: false,
    pairs: ALL,
    ..BASE
};
pub(super) const TOML: Syntax = Syntax {
    quotes: &[
        quote("\"\"\"", "\"\"\"", b'\\', true),
        quote("'''", "'''", 0, true),
        DOUBLE,
        quote("'", "'", 0, false),
    ],
    pairs: SQUARE,
    ..PYTHON
};
/// Código C# suelto entre el HTML de una página Razor.
pub(super) const RAZOR: Syntax = Syntax {
    by_lines: true,
    quotes: &[DOUBLE],
    ..BASE
};

pub(super) fn syntax(extension: &str) -> Option<Syntax> {
    Some(match extension {
        "json" | "jsonc" | "json5" | "webmanifest" | "bacpac" => JSON,
        "css" => CSS,
        "scss" | "less" => SCSS,
        "rs" => RUST,
        "go" => GO,
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" => CPP,
        "java" | "dart" => BASE,
        "kt" | "kts" | "swift" | "scala" => LINES,
        "php" => PHP,
        "ps1" | "psm1" | "psd1" => POWERSHELL,
        "bicep" => BICEP,
        "bat" | "cmd" => BATCH,
        "sql" => SQL,
        "sh" | "bash" | "zsh" => SHELL,
        _ => return None,
    })
}

fn is_word(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(|c| c.is_alphanumeric() || "_$@#".contains(c))
}

/// El texto empieza ahí con esa parte, que es ASCII.
pub(super) fn starts(text: &[u16], at: usize, part: &str) -> bool {
    let units = part.bytes().map(u16::from);
    text.get(at..at + part.len())
        .is_some_and(|t| t.iter().copied().eq(units))
}

/// Posición de una parte ASCII, desde otra.
pub(super) fn find(text: &[u16], from: usize, part: &str) -> Option<usize> {
    (from..text.len()).find(|&i| starts(text, i, part))
}

struct Open {
    kind: Kind,
    /// Delimitador o palabra que lo cierra.
    closer: &'static str,
    owner: usize,
    at: usize,
}

struct Scanner<'a> {
    text: &'a [u16],
    blocks: Vec<Block>,
    stack: Vec<Open>,
    /// Principio de la instrucción en curso.
    statement: Option<usize>,
}

impl Scanner<'_> {
    fn close(&mut self, closer: &str, at: usize, end: usize) {
        // Lo que quedó sin cerrar dentro se descarta.
        let Some(index) = self.stack.iter().rposition(|o| o.closer == closer) else {
            return;
        };
        self.stack.truncate(index + 1);
        if let Some(open) = self.stack.pop() {
            self.blocks.push(Block {
                owner: open.owner,
                open: open.at,
                close: at..end,
                kind: open.kind,
            });
        }
    }

    fn open(&mut self, closer: &'static str, at: usize) {
        self.stack.push(Open {
            kind: Kind::Pair,
            closer,
            owner: self.statement.unwrap_or(at),
            at,
        });
    }

    /// Un comentario o una cadena de varias líneas también se contrae.
    fn long_text(&mut self, start: usize, close: usize, end: usize) {
        if self.text[start..close].contains(&LF) {
            self.blocks.push(Block {
                owner: start,
                open: start,
                close: close..end,
                kind: Kind::Tag,
            });
        }
    }

    fn sql_word(&mut self, word: &str, at: usize, end: usize) {
        // Lo que sigue en la misma línea.
        let rest = &self.text[end..];
        let line = rest.split(|&u| u == LF).next().unwrap_or(&[]);
        let line = String::from_utf16_lossy(line).to_uppercase();
        let next = line.split_whitespace().next().unwrap_or("");
        let next = next.trim_end_matches(';');
        match word {
            "BEGIN" if !matches!(next, "TRAN" | "TRANSACTION" | "DISTRIBUTED" | "DIALOG") => {
                self.stack.push(Open {
                    kind: Kind::Tag,
                    closer: "END",
                    owner: at,
                    at,
                });
            }
            "CASE" => self.stack.push(Open {
                kind: Kind::Tag,
                closer: "END",
                owner: at,
                at,
            }),
            // En PostgreSQL y MySQL cierran un IF o un LOOP, no un BEGIN.
            "END" if matches!(next, "IF" | "LOOP" | "WHILE" | "REPEAT" | "FOR") => {}
            "END" => {
                let extra = if matches!(next, "TRY" | "CATCH" | "CASE") {
                    line.find(next).unwrap_or(0) + next.len()
                } else {
                    0
                };
                self.close("END", at, end + extra);
            }
            _ => {}
        }
    }

    fn shell_word(&mut self, word: &str, at: usize, end: usize) {
        let before = self.text[..at].iter().rposition(|&u| u != 0x20 && u != 9);
        let is_command = before.is_none_or(|i| {
            let word_start = self.text[..=i].iter().rposition(|&u| !is_word(u));
            let previous = &self.text[word_start.map_or(0, |s| s + 1)..=i];
            b"\n;&|({)!".map(u16::from).contains(&self.text[i])
                || ["then", "do", "else", "in"]
                    .iter()
                    .any(|w| previous.iter().copied().eq(w.encode_utf16()))
        });
        if !is_command {
            return;
        }
        let line = |s: &Self| {
            let start = s.text[..at].iter().rposition(|&u| u == LF);
            let start = start.map_or(0, |i| i + 1);
            s.text[start..at]
                .iter()
                .position(|&u| !is_space(u))
                .map_or(at, |i| start + i)
        };
        let closer = match word {
            "if" => "fi",
            "do" => "done",
            "case" => "esac",
            "fi" | "done" | "esac" => {
                self.close(word, at, end);
                return;
            }
            _ => return,
        };
        let owner = line(self);
        self.stack.push(Open {
            kind: Kind::Pair,
            closer,
            owner,
            at,
        });
    }
}

/// Final de una cadena: principio y final de lo que la cierra.
fn string_end(text: &[u16], from: usize, quote: &Quote) -> (usize, usize) {
    let mut i = from;
    while i < text.len() {
        if text[i] == LF && !quote.multiline {
            return (i, i);
        }
        if quote.escape != 0 && text[i] == u16::from(quote.escape) {
            i += 2;
        } else if starts(text, i, quote.close) {
            return (i, i + quote.close.len());
        } else {
            i += 1;
        }
    }
    (text.len(), text.len())
}

pub(super) fn pairs(text: &[u16], syntax: &Syntax) -> Vec<Block> {
    let mut scanner = Scanner {
        text,
        blocks: Vec::new(),
        stack: Vec::new(),
        statement: None,
    };
    let mut i = 0;
    while i < text.len() {
        let unit = text[i];
        let previous = i.checked_sub(1).map(|p| text[p]);
        let after_space = previous.is_none_or(is_space);
        if is_space(unit) {
            if unit == LF && syntax.by_lines {
                scanner.statement = None;
            }
            i += 1;
            continue;
        }
        // `//` tras dos puntos es una dirección web.
        let is_comment = |mark: &&&str| {
            starts(text, i, mark)
                && (!syntax.comment_needs_space || after_space || **mark == "//")
                && !(**mark == "//" && previous == Some(u16::from(b':')))
        };
        if syntax.line_comments.iter().find(is_comment).is_some() {
            i = find(text, i, "\n").unwrap_or(text.len());
            continue;
        }
        let comment = syntax.block_comments.iter();
        if let Some((open, close)) = comment.into_iter().find(|c| starts(text, i, c.0)) {
            let start = i;
            let mut depth = 1;
            i += open.len();
            while i < text.len() && depth > 0 {
                if starts(text, i, close) {
                    depth -= 1;
                    i += close.len();
                } else if syntax.nested_comments && starts(text, i, open) {
                    depth += 1;
                    i += open.len();
                } else {
                    i += 1;
                }
            }
            if depth == 0 {
                scanner.long_text(start, i - close.len(), i);
            }
            continue;
        }
        if syntax.characters && unit == u16::from(b'\'') {
            // `'{'` y `'\n'`, pero no `'a` de Rust ni un apóstrofo.
            let limit = (i + 12).min(text.len());
            let end = if text.get(i + 1) == Some(&u16::from(b'\\')) {
                (i + 3..limit).find(|&e| text[e] == unit)
            } else {
                (i + 2..(i + 4).min(text.len())).find(|&e| text[e] == unit)
            };
            i = end.map_or(i + 1, |e| e + 1);
            continue;
        }
        let quote = syntax.quotes.iter().find(|q| {
            let is_prefixed = q.open.as_bytes()[0].is_ascii_alphabetic();
            starts(text, i, q.open) && !(is_prefixed && previous.is_some_and(is_word))
        });
        if let Some(quote) = quote {
            scanner.statement.get_or_insert(i);
            let (close, end) = string_end(text, i + quote.open.len(), quote);
            if quote.multiline && end > close {
                scanner.long_text(i, close, end);
            }
            i = end;
            continue;
        }
        if syntax.words == Words::Shell && starts(text, i, "<<") && !starts(text, i, "<<<") {
            i = skip_heredoc(text, i);
            continue;
        }
        if is_word(unit) {
            let end = (i..text.len()).find(|&e| !is_word(text[e]));
            let end = end.unwrap_or(text.len());
            scanner.statement.get_or_insert(i);
            // Tras un punto o un guion es parte de otro nombre.
            let is_whole = previous.is_none_or(|p| !b".-/\\".map(u16::from).contains(&p));
            if is_whole && end - i <= 8 {
                let word = String::from_utf16_lossy(&text[i..end]);
                match syntax.words {
                    Words::Sql => scanner.sql_word(&word.to_uppercase(), i, end),
                    Words::Shell => scanner.shell_word(&word, i, end),
                    Words::None => {}
                }
            }
            i = end;
            continue;
        }
        let pair = |unit: u16, side: fn(&(u8, u8)) -> u8| {
            let mut pairs = syntax.pairs.iter();
            pairs.position(|p| u16::from(side(p)) == unit)
        };
        let closer = |index: usize| match syntax.pairs[index].1 {
            b'}' => "}",
            b']' => "]",
            _ => ")",
        };
        if let Some(index) = pair(unit, |p| p.0) {
            scanner.open(closer(index), i);
            scanner.statement = None;
        } else if let Some(index) = pair(unit, |p| p.1) {
            scanner.close(closer(index), i, i + 1);
            scanner.statement = None;
        } else if unit == u16::from(b';') || (unit == u16::from(b',') && syntax.pairs != BRACES) {
            scanner.statement = None;
        } else {
            scanner.statement.get_or_insert(i);
        }
        i += 1;
    }
    scanner.blocks
}

/// Pasa por encima de `<<FIN … FIN`.
fn skip_heredoc(text: &[u16], at: usize) -> usize {
    let name: Vec<u16> = text[at + 2..]
        .iter()
        .copied()
        .skip_while(|&u| b"-~ '\"".map(u16::from).contains(&u))
        .take_while(|&u| is_word(u))
        .collect();
    let mut line = find(text, at, "\n").map_or(text.len(), |i| i + 1);
    if name.is_empty() || name[0] < u16::from(b'A') {
        return at + 2;
    }
    while line < text.len() {
        let end = find(text, line, "\n").unwrap_or(text.len());
        let content = &text[line..end];
        let content = &content[content.iter().take_while(|&&u| is_space(u)).count()..];
        if content == name.as_slice() {
            return end;
        }
        line = end + 1;
    }
    at + 2
}

/// Línea con algo escrito: principio, primer carácter y final sin espacios.
#[derive(Clone, Copy)]
struct Line {
    first: usize,
    end: usize,
    indent: usize,
}

fn written_lines(text: &[u16]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    for line in text.split(|&u| u == LF) {
        if let Some(first) = line.iter().position(|&u| !is_space(u)) {
            let last = line.iter().rposition(|&u| !is_space(u)).unwrap_or(first);
            let indent = line[..first].iter().fold(0, |width, &u| {
                if u == 9 {
                    (width / 8 + 1) * 8
                } else {
                    width + 1
                }
            });
            lines.push(Line {
                first: start + first,
                end: start + last + 1,
                indent,
            });
        }
        start += line.len() + 1;
    }
    lines
}

fn lines_block(owner: usize, open: usize, end: usize) -> Block {
    Block {
        owner,
        open,
        close: end..end,
        kind: Kind::Lines,
    }
}

/// Bloques por sangría. `long` son los tramos de varias líneas que no cuentan
/// como líneas nuevas. En YAML, una lista puede tener la sangría de su clave.
pub(super) fn indented(text: &[u16], long: &[Block], lists: bool) -> Vec<Block> {
    struct Header {
        line: Line,
        /// Final de la cabecera, que puede ocupar varias líneas.
        end: usize,
    }
    let dash = |line: &Line| lists && starts(text, line.first, "-");
    let is_continuation = |line: &Line| {
        let mut long = long.iter();
        long.any(|b| b.open < line.first && line.first <= b.close.start)
    };
    let mut blocks = Vec::new();
    let mut open: Vec<Header> = Vec::new();
    let mut last_end = 0;
    let close = |header: Header, last_end: usize, blocks: &mut Vec<Block>| {
        if last_end > header.end {
            blocks.push(lines_block(header.line.first, header.end, last_end));
        }
    };
    for line in written_lines(text) {
        if is_continuation(&line) {
            if let Some(header) = open.last_mut().filter(|h| h.end == last_end) {
                header.end = line.end;
            }
            last_end = line.end;
            continue;
        }
        if text[line.first] == u16::from(b'#') || lists && starts(text, line.first, "---") {
            continue;
        }
        let mut is_closer = false;
        while let Some(header) = open.last() {
            let belongs = line.indent > header.line.indent
                || line.indent == header.line.indent && dash(&line) && !dash(&header.line);
            if belongs {
                break;
            }
            // `end` y `endif()` se contraen con lo que cierran.
            is_closer =
                !lists && header.line.indent == line.indent && starts(text, line.first, "end");
            let end = if is_closer { line.end } else { last_end };
            if let Some(header) = open.pop() {
                close(header, end, &mut blocks);
            }
        }
        last_end = line.end;
        if !is_closer {
            open.push(Header {
                line,
                end: line.end,
            });
        }
    }
    while let Some(header) = open.pop() {
        close(header, last_end, &mut blocks);
    }
    blocks
}

pub(super) fn python(text: &[u16]) -> Vec<Block> {
    let mut blocks = pairs(text, &PYTHON);
    let has_break = |b: &Block| text[b.open..b.close.start].contains(&LF);
    blocks.retain(has_break);
    let lines = indented(text, &blocks, false);
    blocks.extend(lines);
    blocks
}

/// Cada título abarca hasta el siguiente de su nivel o de uno superior.
fn titled(text: &[u16], level: impl Fn(&Line) -> Option<usize>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut open: Vec<(usize, Line)> = Vec::new();
    let mut last_end = 0;
    for line in written_lines(text) {
        if let Some(level) = level(&line) {
            while let Some((_, title)) = open.pop_if(|o| o.0 >= level) {
                if last_end > title.end {
                    blocks.push(lines_block(title.first, title.end, last_end));
                }
            }
            open.push((level, line));
        }
        last_end = line.end;
    }
    for (_, title) in open {
        if last_end > title.end {
            blocks.push(lines_block(title.first, title.end, last_end));
        }
    }
    blocks
}

pub(super) fn sections(text: &[u16]) -> Vec<Block> {
    titled(text, |line| {
        (line.indent == 0 && starts(text, line.first, "[")).then_some(1)
    })
}

pub(super) fn requests(text: &[u16]) -> Vec<Block> {
    titled(text, |line| starts(text, line.first, "###").then_some(1))
}

pub(super) fn markdown(text: &[u16]) -> Vec<Block> {
    // Primero los bloques de código: dentro, `#` no es un título.
    let mut fences: Vec<Block> = Vec::new();
    let mut open: Option<(Line, u16, usize)> = None;
    for line in written_lines(text) {
        let mark = text[line.first];
        let count = text[line.first..line.end]
            .iter()
            .take_while(|&&u| u == mark)
            .count();
        let is_fence = count >= 3 && b"`~".map(u16::from).contains(&mark);
        match &open {
            None if is_fence => open = Some((line, mark, count)),
            Some((start, kind, length))
                if is_fence
                    && mark == *kind
                    && count >= *length
                    && line.first + count == line.end =>
            {
                fences.push(Block {
                    owner: start.first,
                    open: start.first,
                    close: line.first..line.end,
                    kind: Kind::Tag,
                });
                open = None;
            }
            _ => {}
        }
    }
    let mut blocks = titled(text, |line| {
        let mut fences = fences.iter();
        if fences.any(|f| f.open < line.first && line.first < f.close.start) {
            return None;
        }
        let units = &text[line.first..line.end];
        let level = units.iter().take_while(|&&u| u == u16::from(b'#')).count();
        let is_title = (1..=6).contains(&level) && units.get(level).is_none_or(|&u| is_space(u));
        is_title.then_some(level)
    });
    blocks.extend(fences);
    blocks
}
