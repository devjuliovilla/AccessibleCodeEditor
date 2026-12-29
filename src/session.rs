//! Archivos abiertos de cada carpeta, para recuperarlos al volver a ella. Solo
//! guarda rutas y posiciones, nunca texto.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Carpetas que se recuerdan, de la más reciente a la más antigua.
const MAX_FOLDERS: usize = 50;
/// Evita que una sesión enorme bloquee el arranque.
const MAX_FILES: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFile {
    pub path: PathBuf,
    /// Línea y columna del cursor, desde 0.
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub files: Vec<OpenFile>,
    pub active: usize,
}

pub fn path() -> Option<PathBuf> {
    crate::shortcuts::folder().map(|f| f.join("sesiones.json"))
}

/// Sin distinguir mayúsculas ni una barra final.
fn key(folder: &Path) -> String {
    let clean: PathBuf = folder.components().collect();
    clean.to_string_lossy().to_lowercase()
}

fn entries(json: &str) -> Vec<Value> {
    // Un archivo dañado equivale a no recordar nada: lo escribe el programa.
    let parsed: Option<Value> = serde_json::from_str(json).ok();
    let list = parsed.and_then(|v| v["carpetas"].as_array().cloned());
    list.unwrap_or_default()
}

fn is_for(entry: &Value, folder: &Path) -> bool {
    let name = entry["carpeta"].as_str();
    name.is_some_and(|name| key(Path::new(name)) == key(folder))
}

pub fn find(json: &str, folder: &Path) -> Session {
    let entries = entries(json);
    let Some(entry) = entries.iter().find(|e| is_for(e, folder)) else {
        return Session::default();
    };
    let number = |value: &Value| value.as_u64().unwrap_or(0) as usize;
    let files = entry["archivos"].as_array().into_iter().flatten();
    let files = files.filter_map(|file| {
        Some(OpenFile {
            path: file["ruta"].as_str()?.into(),
            line: number(&file["linea"]),
            column: number(&file["columna"]),
        })
    });
    Session {
        files: files.take(MAX_FILES).collect(),
        active: number(&entry["activo"]),
    }
}

/// Contenido nuevo del archivo. Una sesión sin archivos se olvida.
pub fn update(json: &str, folder: &Path, session: &Session) -> String {
    let mut entries = entries(json);
    entries.retain(|e| !is_for(e, folder));
    if !session.files.is_empty() {
        let files: Vec<Value> = session
            .files
            .iter()
            .map(|f| {
                json!({
                    "ruta": f.path.to_string_lossy(),
                    "linea": f.line,
                    "columna": f.column,
                })
            })
            .collect();
        let entry = json!({
            "carpeta": folder.to_string_lossy(),
            "activo": session.active,
            "archivos": files,
        });
        entries.insert(0, entry);
    }
    entries.truncate(MAX_FOLDERS);
    format!("{:#}\n", json!({ "carpetas": entries }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> Session {
        let file = |path: &str, line| OpenFile {
            path: path.into(),
            line,
            column: 3,
        };
        Session {
            files: vec![file(name, 7), file("C:\\otra\\ñ.txt", 0)],
            active: 1,
        }
    }

    #[test]
    fn each_folder_has_its_own_session() {
        let (a, b) = (Path::new("C:\\Uno"), Path::new("C:\\dos"));
        let json = update("", a, &session("a.txt"));
        let json = update(&json, b, &session("b.txt"));
        assert_eq!(find(&json, Path::new("c:\\uno\\")), session("a.txt"));
        assert_eq!(find(&json, b), session("b.txt"));
        assert_eq!(find(&json, Path::new("C:\\tres")), Session::default());
        // Se sustituye, y sin archivos se olvida.
        let json = update(&json, a, &session("c.txt"));
        assert_eq!(find(&json, a), session("c.txt"));
        let json = update(&json, a, &Session::default());
        assert_eq!(find(&json, a), Session::default());
        assert_eq!(find(&json, b), session("b.txt"));
    }

    #[test]
    fn a_damaged_file_is_an_empty_one() {
        let folder = Path::new("C:\\uno");
        for json in ["", "{ roto", "[]", r#"{ "carpetas": 5 }"#] {
            assert_eq!(find(json, folder), Session::default());
            let json = update(json, folder, &session("a"));
            assert_eq!(find(&json, folder), session("a"));
        }
    }

    #[test]
    fn old_folders_are_forgotten() {
        let mut json = String::new();
        for i in 0..=MAX_FOLDERS {
            json = update(&json, Path::new(&format!("C:\\{i}")), &session("a"));
        }
        assert_eq!(find(&json, Path::new("C:\\0")), Session::default());
        assert_eq!(find(&json, Path::new("C:\\1")), session("a"));
    }
}
