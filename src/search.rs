//! Búsqueda literal sobre el texto del control, en unidades UTF-16.

use crate::document::CR;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: Vec<u16>,
    pub match_case: bool,
    pub whole_word: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

/// Resultado elegido, su número desde 1 y si hubo que dar la vuelta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub found: Match,
    pub number: usize,
    pub total: usize,
    pub wrapped: bool,
}

/// Minúscula que ocupa lo mismo, para que las posiciones no cambien.
fn fold(unit: u16) -> u16 {
    if unit < 0x80 {
        return if (0x41..=0x5A).contains(&unit) {
            unit + 0x20
        } else {
            unit
        };
    }
    let Some(character) = char::from_u32(unit.into()) else {
        return unit;
    };
    let mut lower = character.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => u16::try_from(u32::from(single)).unwrap_or(unit),
        _ => unit,
    }
}

fn is_word(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(|c| c == '_' || c.is_alphanumeric())
}

/// Hay límite de palabra entre dos unidades si no son las dos de palabra.
fn is_boundary(text: &[u16], position: usize) -> bool {
    position == 0
        || position == text.len()
        || !(is_word(text[position - 1]) && is_word(text[position]))
}

/// Todas las apariciones, en orden y sin solaparse.
pub fn find_all(text: &[u16], query: &Query) -> Vec<Match> {
    let same = |a: u16, b: u16| a == b || (!query.match_case && fold(a) == b);
    let needle: Vec<u16> = if query.match_case {
        query.text.clone()
    } else {
        query.text.iter().copied().map(fold).collect()
    };
    let mut found = Vec::new();
    if needle.is_empty() {
        return found;
    }
    let mut start = 0;
    while start + needle.len() <= text.len() {
        let end = start + needle.len();
        let matches = text[start..end]
            .iter()
            .zip(&needle)
            .all(|(&a, &b)| same(a, b))
            && (!query.whole_word || (is_boundary(text, start) && is_boundary(text, end)));
        if matches {
            found.push(Match { start, end });
            start = end;
        } else {
            start += 1;
        }
    }
    found
}

/// Siguiente o anterior aparición respecto a la selección, dando la vuelta.
pub fn step(all: &[Match], start: usize, end: usize, forward: bool) -> Option<Step> {
    let inside = if forward {
        all.iter().position(|m| m.start >= end)
    } else {
        all.iter().rposition(|m| m.end <= start)
    };
    let index = inside.unwrap_or(if forward {
        0
    } else {
        all.len().checked_sub(1)?
    });
    Some(Step {
        found: *all.get(index)?,
        number: index + 1,
        total: all.len(),
        wrapped: inside.is_none(),
    })
}

/// Un solo tramo que sustituye todas las apariciones: así se deshace de una vez.
pub fn replace_all(text: &[u16], all: &[Match], with: &[u16]) -> Option<(Match, Vec<u16>)> {
    let span = Match {
        start: all.first()?.start,
        end: all.last()?.end,
    };
    let mut out = Vec::new();
    let mut copied = span.start;
    for found in all {
        out.extend_from_slice(&text[copied..found.start]);
        out.extend_from_slice(with);
        copied = found.end;
    }
    Some((span, out))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoToError {
    NotANumber,
    OutOfRange,
}

/// Posición de una línea, o de línea y columna separadas por dos puntos. La
/// columna cuenta caracteres, igual que la que se anuncia.
pub fn go_to(text: &[u16], input: &str) -> Result<usize, GoToError> {
    let (line, column) = match input.trim().split_once(':') {
        Some((line, column)) => (line.trim(), Some(column.trim())),
        None => (input.trim(), None),
    };
    let number = |s: &str| s.parse::<usize>().map_err(|_| GoToError::NotANumber);
    let line = number(line)?;
    let column = column.map_or(Ok(1), number)?;
    if line == 0 || column == 0 {
        return Err(GoToError::OutOfRange);
    }
    let start = if line == 1 {
        0
    } else {
        text.iter()
            .enumerate()
            .filter(|&(_, &u)| u == CR)
            .nth(line - 2)
            .map(|(i, _)| i + 1)
            .ok_or(GoToError::OutOfRange)?
    };
    let rest = &text[start..];
    let content = &rest[..rest.iter().position(|&u| u == CR).unwrap_or(rest.len())];
    // Una columna más allá del final deja el cursor al final de la línea.
    let offset: usize = char::decode_utf16(content.iter().copied())
        .take(column - 1)
        .map(|c| c.map_or(1, char::len_utf16))
        .sum();
    Ok(start + offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn starts(text: &str, needle: &str, match_case: bool, whole_word: bool) -> Vec<usize> {
        let query = Query {
            text: units(needle),
            match_case,
            whole_word,
        };
        find_all(&units(text), &query)
            .iter()
            .map(|m| m.start)
            .collect()
    }

    #[test]
    fn finds_text_with_and_without_case() {
        assert_eq!(starts("Año año AÑO", "año", false, false), [0, 4, 8]);
        assert_eq!(starts("Año año AÑO", "año", true, false), [4]);
        assert_eq!(starts("Año", "AÑO", false, false), [0]);
        assert_eq!(starts("aaaa", "aa", true, false), [0, 2]);
        assert_eq!(starts("😀x", "x", false, false), [2]);
        assert!(starts("abc", "", false, false).is_empty());
        assert!(starts("a", "abc", false, false).is_empty());
        // Letras cuya minúscula ocupa más no deben mover posiciones.
        assert_eq!(starts("İa", "a", false, false), [1]);
    }

    #[test]
    fn whole_word_respects_letters_digits_and_underscore() {
        assert_eq!(starts("sol sola _sol sol.", "sol", true, true), [0, 14]);
        assert_eq!(starts("ñsol sol", "sol", true, true), [5]);
        assert_eq!(starts("a(b) (b)", "(b)", true, true), [1, 5]);
    }

    #[test]
    fn steps_forward_and_back_and_wraps() {
        let query = Query {
            text: units("a"),
            ..Default::default()
        };
        let all = find_all(&units("a.a.a"), &query);
        let go = |s, e, f| step(&all, s, e, f).map(|r| (r.number, r.wrapped));
        assert_eq!(go(0, 0, true), Some((1, false)));
        assert_eq!(go(0, 1, true), Some((2, false)));
        assert_eq!(go(4, 5, true), Some((1, true)));
        assert_eq!(go(4, 5, false), Some((2, false)));
        assert_eq!(go(0, 1, false), Some((3, true)));
        assert_eq!(step(&[], 0, 0, true), None);
        assert_eq!(step(&[], 0, 0, false), None);
    }

    #[test]
    fn replaces_everything_in_one_piece() {
        let text = units("x uno y uno z");
        let query = Query {
            text: units("uno"),
            ..Default::default()
        };
        let (span, out) = replace_all(&text, &find_all(&text, &query), &units("dos!")).unwrap();
        assert_eq!((span.start, span.end), (2, 11));
        assert_eq!(out, units("dos! y dos!"));
        assert!(replace_all(&text, &[], &[]).is_none());
    }

    #[test]
    fn goes_to_line_and_column() {
        let text = units("uno\r😀dos\r");
        assert_eq!(go_to(&text, "1"), Ok(0));
        assert_eq!(go_to(&text, " 2 "), Ok(4));
        assert_eq!(go_to(&text, "2:2"), Ok(6));
        assert_eq!(go_to(&text, "2:99"), Ok(9));
        assert_eq!(go_to(&text, "3"), Ok(10));
        assert_eq!(go_to(&text, "4"), Err(GoToError::OutOfRange));
        assert_eq!(go_to(&text, "0"), Err(GoToError::OutOfRange));
        assert_eq!(go_to(&text, "x"), Err(GoToError::NotANumber));
        assert_eq!(go_to(&text, ""), Err(GoToError::NotANumber));
    }
}
