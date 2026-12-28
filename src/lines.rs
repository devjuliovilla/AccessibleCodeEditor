//! Órdenes sobre líneas completas. Cada una calcula una sola sustitución, que
//! el control aplica y deshace de una vez.

use crate::document::CR;
use crate::editor::Selection;

const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;

/// Sustituye `start..end` y deja la selección indicada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: Vec<u16>,
    pub selection: Selection,
}

/// Principio de la línea que contiene la posición.
fn line_start(text: &[u16], position: usize) -> usize {
    text[..position]
        .iter()
        .rposition(|&u| u == CR)
        .map_or(0, |i| i + 1)
}

/// Final de la línea, sin su salto.
fn line_end(text: &[u16], position: usize) -> usize {
    text[position..]
        .iter()
        .position(|&u| u == CR)
        .map_or(text.len(), |i| position + i)
}

/// Líneas que toca la selección. Si acaba justo al principio de una línea, esa
/// línea no cuenta.
fn block(text: &[u16], selection: Selection) -> (usize, usize) {
    let start = line_start(text, selection.start);
    let last = if selection.end > selection.start && text[selection.end - 1] == CR {
        selection.end - 1
    } else {
        selection.end
    };
    (start, line_end(text, last))
}

/// Cuántas líneas toca la selección.
pub fn count(text: &[u16], selection: Selection) -> usize {
    let (start, end) = block(text, selection);
    text[start..end].iter().filter(|&&u| u == CR).count() + 1
}

pub fn move_up(text: &[u16], selection: Selection) -> Option<Edit> {
    let (start, end) = block(text, selection);
    let previous = line_start(text, start.checked_sub(1)?);
    let shift = start - previous;
    Some(Edit {
        start: previous,
        end,
        text: [&text[start..end], &[CR], &text[previous..start - 1]].concat(),
        selection: Selection {
            start: selection.start - shift,
            end: selection.end - shift,
        },
    })
}

pub fn move_down(text: &[u16], selection: Selection) -> Option<Edit> {
    let (start, end) = block(text, selection);
    if end == text.len() {
        return None;
    }
    let next = line_end(text, end + 1);
    let shift = next - end;
    Some(Edit {
        start,
        end: next,
        text: [&text[end + 1..next], &[CR], &text[start..end]].concat(),
        selection: Selection {
            start: selection.start + shift,
            end: (selection.end + shift).min(text.len()),
        },
    })
}

pub fn duplicate(text: &[u16], selection: Selection) -> Edit {
    let (start, end) = block(text, selection);
    let shift = end - start + 1;
    Edit {
        start: end,
        end,
        text: [&[CR], &text[start..end]].concat(),
        selection: Selection {
            start: selection.start + shift,
            end: (selection.end + shift).min(text.len() + shift),
        },
    }
}

/// `None` si no hay nada que eliminar.
pub fn delete(text: &[u16], selection: Selection) -> Option<Edit> {
    let (start, end) = block(text, selection);
    let (from, to, caret) = if end < text.len() {
        (start, end + 1, start)
    } else if start > 0 {
        (start - 1, end, line_start(text, start - 1))
    } else {
        (start, end, 0)
    };
    (from < to).then(|| Edit {
        start: from,
        end: to,
        text: Vec::new(),
        selection: Selection {
            start: caret,
            end: caret,
        },
    })
}

/// Cambio dentro de una línea: posición, unidades que quita y texto que pone.
type Change = (usize, usize, Vec<u16>);

fn apply(text: &[u16], selection: Selection, changes: &[Change]) -> Option<Edit> {
    let (first, last) = (changes.first()?, changes.last()?);
    let (start, end) = (first.0, last.0 + last.1);
    let mut out = Vec::new();
    let mut copied = start;
    for (at, removed, added) in changes {
        out.extend_from_slice(&text[copied..*at]);
        out.extend_from_slice(added);
        copied = at + removed;
    }
    // El principio de una selección no salta lo que se inserta delante de ella.
    let map = |position: usize, sticky: bool| {
        let mut shifted = position as isize;
        for (at, removed, added) in changes {
            if position < *at || (sticky && position == *at) {
                break;
            }
            let taken = (*removed).min(position - at);
            shifted += added.len() as isize - taken as isize;
        }
        shifted as usize
    };
    let selected = selection.start != selection.end;
    Some(Edit {
        start,
        end,
        text: out,
        selection: Selection {
            start: map(selection.start, selected),
            end: map(selection.end, false),
        },
    })
}

/// Principio y final de cada línea de la selección.
fn each_line(text: &[u16], selection: Selection) -> Vec<(usize, usize)> {
    let (start, end) = block(text, selection);
    let mut lines = Vec::new();
    let mut at = start;
    loop {
        let stop = line_end(text, at);
        lines.push((at, stop));
        if stop >= end {
            return lines;
        }
        at = stop + 1;
    }
}

fn leading(line: &[u16]) -> usize {
    line.iter()
        .position(|&u| u != SPACE && u != TAB)
        .unwrap_or(line.len())
}

/// Sangría que ya usa el documento: la de su primera línea sangrada. Un solo
/// espacio suele ser parte de un comentario y no cuenta.
pub fn indent_unit(text: &[u16]) -> Option<Vec<u16>> {
    for line in text.split(|&u| u == CR) {
        let lead = &line[..leading(line)];
        if lead.len() == line.len() {
            continue;
        }
        if lead.first() == Some(&TAB) {
            return Some(vec![TAB]);
        }
        let spaces = lead.iter().take_while(|&&u| u == SPACE).count();
        if (2..=8).contains(&spaces) {
            return Some(vec![SPACE; spaces]);
        }
    }
    None
}

/// Lo que inserta Tab en una columna, contada desde 0.
pub fn tab_text(unit: &[u16], column: usize) -> Vec<u16> {
    if unit.first() == Some(&TAB) {
        return vec![TAB];
    }
    let width = unit.len().max(1);
    vec![SPACE; width - column % width]
}

/// `None` si todas las líneas están vacías.
pub fn indent(text: &[u16], selection: Selection, unit: &[u16]) -> Option<Edit> {
    let changes: Vec<Change> = each_line(text, selection)
        .into_iter()
        .filter(|(start, end)| start < end)
        .map(|(start, _)| (start, 0, unit.to_vec()))
        .collect();
    apply(text, selection, &changes)
}

/// `None` si ninguna línea tiene sangría.
pub fn outdent(text: &[u16], selection: Selection, unit: &[u16]) -> Option<Edit> {
    let width = if unit[0] == TAB { 4 } else { unit.len() };
    let changes: Vec<Change> = each_line(text, selection)
        .into_iter()
        .filter_map(|(start, end)| {
            let line = &text[start..end];
            let removed = if line.first() == Some(&TAB) {
                1
            } else {
                line.iter().take(width).take_while(|&&u| u == SPACE).count()
            };
            (removed > 0).then(|| (start, removed, Vec::new()))
        })
        .collect();
    apply(text, selection, &changes)
}

/// Pone o quita el comentario de línea. Devuelve también si quedó comentado.
/// `None` si solo hay líneas en blanco.
pub fn toggle_comment(text: &[u16], selection: Selection, token: &str) -> Option<(Edit, bool)> {
    let token: Vec<u16> = token.encode_utf16().collect();
    let lines: Vec<(usize, usize, usize)> = each_line(text, selection)
        .into_iter()
        .map(|(start, end)| (start, start + leading(&text[start..end]), end))
        .filter(|(_, content, end)| content < end)
        .collect();
    let commented = lines
        .iter()
        .all(|&(_, content, end)| text[content..end].starts_with(&token));
    let column = lines
        .iter()
        .map(|(start, content, _)| content - start)
        .min()?;
    let changes: Vec<Change> = lines
        .iter()
        .map(|&(start, content, end)| {
            if commented {
                let after = content + token.len();
                let space = usize::from(after < end && text[after] == SPACE);
                (content, token.len() + space, Vec::new())
            } else {
                (start + column, 0, [token.as_slice(), &[SPACE]].concat())
            }
        })
        .collect();
    apply(text, selection, &changes).map(|edit| (edit, !commented))
}

/// Comentario de línea según el nombre del archivo.
pub fn comment_token(file_name: &str) -> Option<&'static str> {
    let name = file_name.to_lowercase();
    let extension = name.rsplit('.').next().unwrap_or_default();
    match extension {
        "cs" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "rs" | "java"
        | "c" | "h" | "cpp" | "hpp" | "cc" | "go" | "kt" | "swift" | "php" | "scss" => Some("//"),
        "py" | "ps1" | "psm1" | "psd1" | "yml" | "yaml" | "sh" | "toml" | "rb" | "dockerfile"
        | "gitignore" | "gitattributes" | "editorconfig" => Some("#"),
        "sql" | "lua" => Some("--"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` marca el cursor o los extremos de la selección.
    fn parse(marked: &str) -> (Vec<u16>, Selection) {
        let mut text = Vec::new();
        let mut marks = Vec::new();
        for unit in marked.encode_utf16() {
            if unit == u16::from(b'|') {
                marks.push(text.len());
            } else {
                text.push(if unit == 0x0A { CR } else { unit });
            }
        }
        let selection = Selection {
            start: marks[0],
            end: *marks.last().unwrap(),
        };
        (text, selection)
    }

    fn result(text: &[u16], edit: &Edit) -> String {
        let mut out = [&text[..edit.start], &edit.text, &text[edit.end..]].concat();
        out.insert(edit.selection.end, u16::from(b'|'));
        if edit.selection.start != edit.selection.end {
            out.insert(edit.selection.start, u16::from(b'|'));
        }
        String::from_utf16(&out).unwrap().replace('\r', "\n")
    }

    fn check(run: impl Fn(&[u16], Selection) -> Option<Edit>, before: &str, after: Option<&str>) {
        let (text, selection) = parse(before);
        let got = run(&text, selection).map(|edit| result(&text, &edit));
        assert_eq!(got.as_deref(), after, "{before:?}");
    }

    #[test]
    fn moves_lines() {
        check(move_up, "a\nb|b\nc", Some("b|b\na\nc"));
        check(move_up, "a\nbb|", Some("bb|\na"));
        check(move_up, "|a\nb", None);
        check(move_down, "a|a\nb", Some("b\na|a"));
        check(move_down, "|a\nb\n|c", Some("c\n|a\nb|"));
        check(move_down, "a\nb|", None);
        check(move_down, "a|\n", Some("\na|"));
    }

    #[test]
    fn duplicates_and_deletes_lines() {
        check(|t, s| Some(duplicate(t, s)), "a|b\nc", Some("ab\na|b\nc"));
        check(|t, s| Some(duplicate(t, s)), "x|", Some("x\nx|"));
        check(|t, s| Some(duplicate(t, s)), "|a\nb|", Some("a\nb\n|a\nb|"));
        check(delete, "a\nb|b\nc", Some("a\n|c"));
        check(delete, "a\nb|b", Some("|a"));
        check(delete, "solo|", Some("|"));
        check(delete, "|", None);
        check(delete, "|a\nb\n|c", Some("|c"));
    }

    #[test]
    fn tab_reaches_the_next_stop() {
        let spaces = [SPACE; 4];
        assert_eq!(tab_text(&spaces, 0).len(), 4);
        assert_eq!(tab_text(&spaces, 3).len(), 1);
        assert_eq!(tab_text(&[TAB], 3), [TAB]);
        assert_eq!(
            indent_unit(&"a\rb".encode_utf16().collect::<Vec<_>>()),
            None
        );
    }

    #[test]
    fn indents_with_the_document_style() {
        let unit = |t: &[u16]| indent_unit(t).unwrap_or(vec![TAB]);
        let indent = |t: &[u16], s| super::indent(t, s, &unit(t));
        let outdent = |t: &[u16], s| super::outdent(t, s, &unit(t));
        check(indent, "x\n  y\n|a\n\nb|", Some("x\n  y\n|  a\n\n  b|"));
        check(indent, "a|", Some("\ta|"));
        check(
            indent,
            "/*\n * x\n */\n\ty\nz|",
            Some("/*\n * x\n */\n\ty\n\tz|"),
        );
        check(indent, "|", None);
        check(outdent, "x\n    y|\n", Some("x\ny|\n"));
        check(outdent, "\t|\ta", Some("|\ta"));
        check(outdent, "  |a\n    b", Some("|a\n    b"));
        check(outdent, "|\ta\n  b\nc|", Some("|a\nb\nc|"));
        check(outdent, "a|", None);
    }

    #[test]
    fn toggles_comments() {
        let toggle = |t: &[u16], s| toggle_comment(t, s, "//").map(|r| r.0);
        check(toggle, "  a|", Some("  // a|"));
        check(toggle, "  // a|", Some("  a|"));
        check(toggle, "  /|/ a", Some("  |a"));
        check(toggle, "|  a\n\n    b|", Some("|  // a\n\n  //   b|"));
        check(toggle, "|//a\nb|", Some("|// //a\n// b|"));
        check(toggle, "  |", None);
        assert_eq!(comment_token("a.CS"), Some("//"));
        assert_eq!(comment_token("Dockerfile"), Some("#"));
        assert_eq!(comment_token(".gitignore"), Some("#"));
        assert_eq!(comment_token("a.json"), None);
    }

    #[test]
    fn counts_lines() {
        let (text, selection) = parse("|a\nb\n|c");
        assert_eq!(count(&text, selection), 2);
    }
}
