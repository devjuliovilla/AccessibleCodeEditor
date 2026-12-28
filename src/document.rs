//! Conversión entre los bytes del archivo y el texto del control.
//!
//! Contrato de posiciones: el texto se guarda en unidades UTF-16 y cada salto
//! de línea ocupa una sola unidad, CR, igual que dentro de RichEdit. Así, un
//! índice en este texto es la misma posición que usa el control.

use std::hash::Hasher;

pub const CR: u16 = 0x0D;
const LF: u16 = 0x0A;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 con BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    CrLf,
    Lf,
    Cr,
}

impl Eol {
    pub fn label(self) -> &'static str {
        match self {
            Self::CrLf => "CRLF",
            Self::Lf => "LF",
            Self::Cr => "CR",
        }
    }

    fn units(self) -> &'static [u16] {
        match self {
            Self::CrLf => &[CR, LF],
            Self::Lf => &[LF],
            Self::Cr => &[CR],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub encoding: Encoding,
    /// Salto dominante; es el que se usa al guardar.
    pub eol: Eol,
    /// El archivo mezcla saltos distintos: guardarlo exige una decisión.
    pub mixed_eol: bool,
}

impl Default for Format {
    fn default() -> Self {
        Self {
            encoding: Encoding::Utf8,
            eol: Eol::CrLf,
            mixed_eol: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Decoded {
    pub text: Vec<u16>,
    pub format: Format,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Binary,
    UnknownEncoding,
}

/// El texto tiene un par sustituto incompleto y no se puede representar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeError;

pub fn decode(bytes: &[u8]) -> Result<Decoded, DecodeError> {
    let (encoding, raw) = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (Encoding::Utf8Bom, decode_utf8(rest)?)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (Encoding::Utf16Le, decode_utf16(rest, u16::from_le_bytes)?)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (Encoding::Utf16Be, decode_utf16(rest, u16::from_be_bytes)?)
    } else {
        (Encoding::Utf8, decode_utf8(bytes)?)
    };
    if raw.contains(&0) {
        return Err(DecodeError::Binary);
    }
    let (text, eol, mixed_eol) = collapse_eols(&raw);
    Ok(Decoded {
        text,
        format: Format {
            encoding,
            eol,
            mixed_eol,
        },
    })
}

fn decode_utf8(bytes: &[u8]) -> Result<Vec<u16>, DecodeError> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.encode_utf16().collect()),
        Err(_) if bytes.contains(&0) => Err(DecodeError::Binary),
        Err(_) => Err(DecodeError::UnknownEncoding),
    }
}

fn decode_utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> Result<Vec<u16>, DecodeError> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().copied().map(read).collect();
    let valid = rest.is_empty() && char::decode_utf16(units.iter().copied()).all(|c| c.is_ok());
    if valid {
        Ok(units)
    } else {
        Err(DecodeError::UnknownEncoding)
    }
}

/// Reduce cada salto a un CR e informa cuál domina y si hay mezcla.
fn collapse_eols(raw: &[u16]) -> (Vec<u16>, Eol, bool) {
    let mut text = Vec::with_capacity(raw.len());
    let (mut crlf, mut lf, mut cr) = (0usize, 0usize, 0usize);
    let mut i = 0;
    while i < raw.len() {
        match raw[i] {
            CR if raw.get(i + 1) == Some(&LF) => {
                crlf += 1;
                i += 1;
                text.push(CR);
            }
            CR => {
                cr += 1;
                text.push(CR);
            }
            LF => {
                lf += 1;
                text.push(CR);
            }
            unit => text.push(unit),
        }
        i += 1;
    }
    let eol = if lf > crlf && lf >= cr {
        Eol::Lf
    } else if cr > crlf && cr > lf {
        Eol::Cr
    } else {
        Eol::CrLf
    };
    let kinds = [crlf, lf, cr].iter().filter(|&&n| n > 0).count();
    (text, eol, kinds > 1)
}

/// Texto pegado o recibido de fuera, con los saltos que usa el control.
pub fn normalize(raw: &[u16]) -> Vec<u16> {
    collapse_eols(raw).0
}

pub fn encode(text: &[u16], format: Format) -> Result<Vec<u8>, EncodeError> {
    let mut units = Vec::with_capacity(text.len() + text.len() / 16);
    for &unit in text {
        if unit == CR {
            units.extend_from_slice(format.eol.units());
        } else {
            units.push(unit);
        }
    }
    let valid = String::from_utf16(&units).map_err(|_| EncodeError)?;
    Ok(match format.encoding {
        Encoding::Utf8 => valid.into_bytes(),
        Encoding::Utf8Bom => [&[0xEF, 0xBB, 0xBF], valid.as_bytes()].concat(),
        Encoding::Utf16Le => utf16_bytes([0xFF, 0xFE], &units, u16::to_le_bytes),
        Encoding::Utf16Be => utf16_bytes([0xFE, 0xFF], &units, u16::to_be_bytes),
    })
}

fn utf16_bytes(bom: [u8; 2], units: &[u16], write: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len() * 2 + 2);
    out.extend_from_slice(&bom);
    out.extend(units.iter().copied().flat_map(write));
    out
}

/// Huella del texto guardado. Evita conservar una segunda copia en memoria
/// para saber si el documento difiere de lo que hay en disco.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub len: usize,
    hash: u64,
}

impl Fingerprint {
    pub fn of(text: &[u16]) -> Self {
        let mut hasher = std::hash::DefaultHasher::new();
        // SAFETY: cualquier patrón de bits de u16 es válido visto como bytes.
        let bytes = unsafe { text.align_to::<u8>().1 };
        hasher.write(bytes);
        Self {
            len: text.len(),
            hash: hasher.finish(),
        }
    }
}

/// Columna desde 1. Cuenta caracteres Unicode; un tabulador cuenta como uno.
pub fn column(line_before_caret: &[u16]) -> usize {
    char::decode_utf16(line_before_caret.iter().copied()).count() + 1
}

/// Espacios y tabuladores al inicio de la línea.
pub fn indentation(line: &[u16]) -> (usize, usize) {
    let lead = line
        .iter()
        .take_while(|&&u| u == u16::from(b' ') || u == u16::from(b'\t'));
    lead.fold((0, 0), |(spaces, tabs), &u| {
        if u == u16::from(b' ') {
            (spaces + 1, tabs)
        } else {
            (spaces, tabs + 1)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRICKY: &str = "á e\u{301} 😀 漢字\tfin  \r\n\r\núltima";

    fn utf16(text: &str, le: bool) -> Vec<u8> {
        let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
        units
            .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
            .collect()
    }

    fn assert_exact(bytes: &[u8], encoding: Encoding, eol: Eol) {
        let decoded = decode(bytes).unwrap();
        assert_eq!(decoded.format.encoding, encoding);
        assert_eq!(decoded.format.eol, eol);
        assert!(!decoded.format.mixed_eol);
        assert_eq!(encode(&decoded.text, decoded.format).unwrap(), bytes);
    }

    #[test]
    fn every_supported_format_keeps_its_bytes() {
        for (text, eol) in [
            (TRICKY.to_owned(), Eol::CrLf),
            (TRICKY.replace("\r\n", "\n"), Eol::Lf),
            (TRICKY.replace("\r\n", "\r"), Eol::Cr),
            (format!("{TRICKY}\r\n"), Eol::CrLf),
        ] {
            assert_exact(text.as_bytes(), Encoding::Utf8, eol);
            assert_exact(format!("\u{FEFF}{text}").as_bytes(), Encoding::Utf8Bom, eol);
            assert_exact(&utf16(&text, true), Encoding::Utf16Le, eol);
            assert_exact(&utf16(&text, false), Encoding::Utf16Be, eol);
        }
        assert_exact(b"", Encoding::Utf8, Eol::CrLf);
    }

    #[test]
    fn mixed_line_endings_are_reported() {
        let decoded = decode(b"a\nb\nc\r\nd").unwrap();
        assert!(decoded.format.mixed_eol);
        assert_eq!(decoded.format.eol, Eol::Lf);
        assert!(decode(b"a\r\nb\rc").unwrap().format.mixed_eol);
    }

    #[test]
    fn undecodable_content_is_rejected() {
        assert_eq!(decode(b"a\0b"), Err(DecodeError::Binary));
        assert_eq!(decode(&[0x89, 0, 0xFF]), Err(DecodeError::Binary));
        assert_eq!(decode(b"ni\xF1o"), Err(DecodeError::UnknownEncoding));
        assert_eq!(
            decode(&[0xFF, 0xFE, 0x41]),
            Err(DecodeError::UnknownEncoding)
        );
        assert_eq!(
            decode(&[0xFF, 0xFE, 0x00, 0xD8]),
            Err(DecodeError::UnknownEncoding)
        );
    }

    #[test]
    fn half_a_surrogate_pair_is_never_written() {
        assert_eq!(encode(&[0xD83D], Format::default()), Err(EncodeError));
    }

    #[test]
    fn fingerprint_tracks_content() {
        let a: Vec<u16> = "abc".encode_utf16().collect();
        let b: Vec<u16> = "abd".encode_utf16().collect();
        assert_eq!(Fingerprint::of(&a), Fingerprint::of(&a.clone()));
        assert_ne!(Fingerprint::of(&a), Fingerprint::of(&b));
    }

    #[test]
    fn column_counts_characters_not_units() {
        let line: Vec<u16> = "\t😀ñ".encode_utf16().collect();
        assert_eq!(column(&line), 4);
        assert_eq!(column(&[]), 1);
    }

    #[test]
    fn indentation_separates_spaces_and_tabs() {
        let line: Vec<u16> = "\t  x ".encode_utf16().collect();
        assert_eq!(indentation(&line), (2, 1));
    }
}
