//! Contenido de carpetas y búsqueda de archivos por nombre.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Límite para no agotar la memoria si se abre, por ejemplo, un disco entero.
const MAX_FILES: usize = 100_000;

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    /// Vínculo simbólico o unión.
    pub is_link: bool,
}

/// Carpetas primero y después archivos, por orden alfabético.
pub fn list(folder: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            let path = entry.path();
            let is_dir = if kind.is_symlink() {
                path.is_dir()
            } else {
                kind.is_dir()
            };
            Some(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_link: kind.is_symlink(),
                is_dir,
                path,
            })
        })
        .collect();
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
    Ok(entries)
}

/// Archivo encontrado al recorrer la carpeta abierta.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    /// Nombre y carpeta, en ese orden para oír antes lo importante.
    pub label: String,
    name: String,
    relative: String,
}

impl Found {
    fn new(root: &Path, path: PathBuf) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let folder = relative.parent().unwrap_or(Path::new(""));
        let label = if folder.as_os_str().is_empty() {
            name.clone().into_owned()
        } else {
            format!("{name}, {}", folder.display())
        };
        Self {
            label,
            name: name.to_lowercase(),
            relative: relative.to_string_lossy().to_lowercase(),
            path,
        }
    }
}

/// Todos los archivos, sin seguir vínculos ni entrar en las carpetas ignoradas,
/// que suelen tener miles de archivos generados. Indica también si se llegó al
/// límite y faltan archivos.
pub fn walk(root: &Path, ignored: &[String], cancelled: &AtomicBool) -> (Vec<Found>, bool) {
    let ignored: Vec<String> = ignored.iter().map(|n| n.to_lowercase()).collect();
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        // Una carpeta sin permiso no impide buscar en las demás.
        for entry in list(&folder).unwrap_or_default() {
            if cancelled.load(Ordering::Relaxed) {
                return (found, true);
            }
            if entry.is_link && entry.is_dir {
                continue;
            }
            if entry.is_dir {
                let name = entry.name.to_lowercase();
                if !ignored.contains(&name) {
                    pending.push(entry.path);
                }
            } else if found.len() == MAX_FILES {
                return (found, true);
            } else {
                found.push(Found::new(root, entry.path));
            }
        }
    }
    found.sort_by(|a, b| (&a.name, &a.relative).cmp(&(&b.name, &b.relative)));
    (found, false)
}

/// Archivos que contienen todos los fragmentos escritos, mejores primero.
pub fn search(files: &[Found], query: &str) -> Vec<usize> {
    let query = query.to_lowercase().replace('/', "\\");
    let terms: Vec<&str> = query.split_whitespace().collect();
    let rank = |file: &Found| {
        if !terms.iter().all(|t| file.relative.contains(t)) {
            return None;
        }
        let Some(first) = terms.first() else {
            return Some(0);
        };
        Some(if file.name == *first {
            0
        } else if file.name.starts_with(first) {
            1
        } else if terms.iter().all(|t| file.name.contains(t)) {
            2
        } else {
            3
        })
    };
    let mut matches: Vec<(usize, usize)> = files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((rank(f)?, i)))
        .collect();
    // La lista de origen ya está en orden alfabético.
    matches.sort_unstable();
    matches.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, files: &[&str]) -> Self {
            let root = std::env::temp_dir().join(format!("ace-{name}-{}", std::process::id()));
            for file in files {
                let path = root.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"x").unwrap();
            }
            Self(root)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn lists_folders_first_in_alphabetical_order() {
        let folder = Folder::new("lista", &["b.txt", "A.txt", "z\\1", "Ñ\\1", "c\\1"]);
        let names: Vec<_> = list(&folder.0)
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.is_dir))
            .collect();
        let expected = [
            ("c", true),
            ("z", true),
            ("Ñ", true),
            ("A.txt", false),
            ("b.txt", false),
        ];
        assert_eq!(names, expected.map(|(n, d)| (n.to_owned(), d)));
        assert!(list(&folder.0.join("no existe")).is_err());
    }

    #[test]
    fn walks_without_generated_folders_or_links() {
        let files = [
            "uno.rs",
            "src\\dos.rs",
            "target\\no.rs",
            ".git\\no",
            "Bin\\no",
        ];
        let folder = Folder::new("recorrer", &files);
        let ignored = [".git", "bin", "target"].map(str::to_owned);
        // Una unión que apunta a su propia carpeta sería un ciclo.
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(folder.0.join("ciclo"))
            .arg(&folder.0)
            .output()
            .unwrap();
        assert!(made.status.success());
        let (found, partial) = walk(&folder.0, &ignored, &AtomicBool::new(false));
        let labels: Vec<_> = found.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(labels, ["dos.rs, src", "uno.rs"]);
        assert!(!partial);
        let entries = list(&folder.0).unwrap();
        let cycle = entries.iter().find(|e| e.name == "ciclo").unwrap();
        assert!(cycle.is_link && cycle.is_dir);
        fs::remove_dir(folder.0.join("ciclo")).unwrap();
        assert!(walk(&folder.0, &ignored, &AtomicBool::new(true)).1);
    }

    #[test]
    fn ranks_names_before_folders() {
        let root = Path::new("C:\\x");
        let files: Vec<Found> = ["app\\z.rs", "myapp.rs", "app.rs", "app", "src\\Año.rs"]
            .iter()
            .map(|f| Found::new(root, root.join(f)))
            .collect();
        let names = |query: &str| -> Vec<_> {
            search(&files, query)
                .into_iter()
                .map(|i| files[i].relative.as_str())
                .collect()
        };
        assert_eq!(names("APP"), ["app", "app.rs", "myapp.rs", "app\\z.rs"]);
        assert_eq!(names("app z"), ["app\\z.rs"]);
        assert_eq!(names("src/año"), ["src\\año.rs"]);
        assert_eq!(names("").len(), 5);
        assert!(names("nada").is_empty());
    }
}
