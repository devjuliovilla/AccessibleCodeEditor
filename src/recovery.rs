//! Copias de los documentos con cambios cuando el programa falla.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::document::{self, Format};
use crate::{shortcuts, storage};

/// Carpeta nueva para las copias de este fallo.
pub fn new_folder() -> Option<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let name = format!("{}-{}", now.as_millis(), std::process::id());
    Some(shortcuts::folder()?.join("recuperados").join(name))
}

/// Guarda una copia sin tocar el original. El número evita que se pisen dos
/// documentos con el mismo nombre.
pub fn save(
    folder: &Path,
    number: usize,
    name: &str,
    text: &[u16],
    format: Format,
) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    // Un carácter incompleto no debe impedir recuperar el resto.
    let bytes = document::encode(text, format).unwrap_or_else(|_| {
        String::from_utf16_lossy(text)
            .replace('\r', "\r\n")
            .into_bytes()
    });
    storage::save(&folder.join(format!("{number}-{name}")), &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_never_overwrite_each_other() {
        let folder = std::env::temp_dir().join(format!("ace-copias-{}", std::process::id()));
        let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        save(&folder, 1, "a.txt", &units("uno\r"), Format::default()).unwrap();
        save(
            &folder,
            2,
            "a.txt",
            &[0x61, 0xD800, 0x0D],
            Format::default(),
        )
        .unwrap();
        assert_eq!(std::fs::read(folder.join("1-a.txt")).unwrap(), b"uno\r\n");
        let broken = std::fs::read_to_string(folder.join("2-a.txt")).unwrap();
        assert_eq!(broken, "a\u{FFFD}\r\n");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
