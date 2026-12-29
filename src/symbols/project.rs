//! Archivos de una búsqueda: se leen una vez, se analizan solo los que hacen
//! falta y se olvidan al terminar.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use tree_sitter::Node;

use super::{Language, MAX_FILE_BYTES, Role, Source, Symbol, THREADS, is_name, span};
use crate::document;

/// Lo leído que se guarda durante una búsqueda. El resto se vuelve a leer.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// Archivo analizado.
pub(super) struct File {
    pub id: usize,
    pub path: Option<PathBuf>,
    pub source: Source,
    pub symbols: Vec<Symbol>,
    /// Nombres que se ven sin calificar en C#.
    pub usings: Vec<String>,
    pub imports: HashMap<String, Import>,
}

/// Algo que en este archivo tiene un nombre propio.
#[derive(Clone, Debug)]
pub(super) enum Import {
    /// Módulo y nombre original.
    Name(String, String),
    Default(String),
    Module(String),
    /// `using X = Y;`: posición del tipo.
    Alias(Range<usize>),
}

impl File {
    pub fn new(id: usize, path: Option<PathBuf>, source: Source) -> Self {
        let symbols = source.symbols();
        let mut file = Self {
            id,
            path,
            source,
            symbols,
            usings: Vec::new(),
            imports: HashMap::new(),
        };
        if file.source.language == Language::CSharp {
            file.read_usings();
        } else {
            file.read_imports();
        }
        file
    }

    pub fn root(&self) -> Node<'_> {
        self.source.tree.root_node()
    }

    pub fn text(&self, node: Node) -> String {
        self.source.string(node)
    }

    /// Nodo que ocupa justo ese intervalo.
    pub fn node(&self, range: &Range<usize>) -> Option<Node<'_>> {
        self.root()
            .descendant_for_byte_range(range.start * 2, range.end * 2)
    }

    /// Nodo de la declaración de un símbolo.
    pub fn declaration(&self, range: &Range<usize>) -> Option<Node<'_>> {
        let mut node = self.node(range)?;
        // `x` sola ocupa lo mismo que la declaración que la contiene.
        while is_name(node)
            && let Some(parent) = node.parent()
            && span(parent) == *range
        {
            node = parent;
        }
        Some(node)
    }

    fn read_usings(&mut self) {
        let mut usings = Vec::new();
        let mut aliases = Vec::new();
        let mut pending = vec![self.root()];
        while let Some(node) = pending.pop() {
            for child in children(node) {
                match child.kind() {
                    "using_directive" => {
                        let Some(target) = children(child).pop() else {
                            continue;
                        };
                        if let Some(alias) = child.child_by_field_name("name") {
                            aliases.push((self.text(alias), Import::Alias(span(target))));
                        } else {
                            usings.push(self.text(target));
                        }
                    }
                    "namespace_declaration"
                    | "file_scoped_namespace_declaration"
                    | "declaration_list" => pending.push(child),
                    _ => {}
                }
            }
        }
        self.usings = usings;
        self.imports.extend(aliases);
    }

    fn read_imports(&mut self) {
        let mut imports = Vec::new();
        for statement in children(self.root()) {
            if statement.kind() != "import_statement" {
                continue;
            }
            let Some(module) = self.module_of(statement) else {
                continue;
            };
            let clause = children(statement)
                .into_iter()
                .find(|n| n.kind() == "import_clause");
            for part in clause.map(children).unwrap_or_default() {
                match part.kind() {
                    "identifier" => {
                        imports.push((self.text(part), Import::Default(module.clone())));
                    }
                    "namespace_import" => {
                        if let Some(name) = children(part).pop() {
                            imports.push((self.text(name), Import::Module(module.clone())));
                        }
                    }
                    _ => {
                        for item in children(part) {
                            let Some(name) = item.child_by_field_name("name") else {
                                continue;
                            };
                            let alias = item.child_by_field_name("alias").unwrap_or(name);
                            let name = self.text(name);
                            let import = if name == "default" {
                                Import::Default(module.clone())
                            } else {
                                Import::Name(module.clone(), name)
                            };
                            imports.push((self.text(alias), import));
                        }
                    }
                }
            }
        }
        self.imports.extend(imports);
    }

    /// Módulo de un `import` o un `export`, sin comillas.
    pub fn module_of(&self, statement: Node) -> Option<String> {
        let source = statement.child_by_field_name("source")?;
        Some(self.text(source).trim_matches(['"', '\'']).to_owned())
    }
}

/// Hijos con nombre, sin comentarios.
pub(super) fn children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect()
}

enum Text {
    Kept(Vec<u8>),
    /// Hay que volver a leerlo.
    OnDisk,
    Unsaved(Vec<u16>),
    /// Se borró tras recorrer la carpeta.
    Gone,
    Unreadable,
}

pub(super) struct Project<'a> {
    paths: Vec<PathBuf>,
    open: &'a HashMap<PathBuf, Vec<u16>>,
    cancelled: &'a AtomicBool,
    language: Language,
    texts: OnceLock<Vec<Text>>,
    parsed: Mutex<HashMap<usize, Option<Arc<File>>>>,
    /// Tipos ya buscados, por nombre.
    types: Mutex<HashMap<String, Arc<[Declared]>>>,
    global_usings: OnceLock<Vec<String>>,
    /// Ruta en minúsculas y sin extensión de cada archivo.
    modules: OnceLock<HashMap<String, usize>>,
    pub current: Arc<File>,
    pub began: Instant,
}

/// Símbolo de un archivo.
#[derive(Clone)]
pub(super) struct Declared {
    pub file: Arc<File>,
    pub symbol: usize,
}

impl Declared {
    pub fn get(&self) -> &Symbol {
        &self.file.symbols[self.symbol]
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().replace('/', "\\")
}

impl<'a> Project<'a> {
    pub fn new(
        files: &[PathBuf],
        open: &'a HashMap<PathBuf, Vec<u16>>,
        cancelled: &'a AtomicBool,
        path: Option<PathBuf>,
        current: Source,
    ) -> Self {
        let language = current.language;
        let paths: Vec<PathBuf> = files
            .iter()
            .filter(|p| language_of(p).is_some_and(|l| l.is_related(language)))
            .cloned()
            .collect();
        let known = path
            .as_ref()
            .and_then(|path| paths.iter().position(|p| p == path));
        let id = known.unwrap_or(paths.len());
        let current = Arc::new(File::new(id, path, current));
        Self {
            paths,
            open,
            cancelled,
            language,
            texts: OnceLock::new(),
            parsed: Mutex::new(HashMap::from([(id, Some(current.clone()))])),
            types: Mutex::default(),
            global_usings: OnceLock::new(),
            modules: OnceLock::new(),
            current,
            began: Instant::now(),
        }
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Archivos que no se pudieron leer o son demasiado grandes.
    pub fn skipped(&self) -> usize {
        let unreadable = |t: &&Text| matches!(t, Text::Unreadable);
        let texts = self.texts.get();
        texts.map_or(0, |t| t.iter().filter(unreadable).count())
    }

    fn texts(&self) -> &[Text] {
        self.texts.get_or_init(|| {
            let kept = AtomicUsize::new(0);
            let read = |id: usize| {
                let path = &self.paths[id];
                if let Some(text) = self.open.get(path) {
                    return Text::Unsaved(text.clone());
                }
                if self.is_cancelled() {
                    return Text::Gone;
                }
                match read_file(path) {
                    Ok(Some(bytes)) => {
                        let size = kept.fetch_add(bytes.len(), Ordering::Relaxed);
                        if size > MAX_KEPT_BYTES {
                            Text::OnDisk
                        } else {
                            Text::Kept(bytes)
                        }
                    }
                    Ok(None) => Text::Gone,
                    Err(()) => Text::Unreadable,
                }
            };
            self.each(self.paths.len(), read)
        })
    }

    /// Hace el mismo trabajo con cada número, en varios hilos y en orden.
    pub fn each<T: Send>(&self, count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
        let next = AtomicUsize::new(0);
        let done: Mutex<Vec<(usize, T)>> = Mutex::default();
        let run = || {
            let mut mine = Vec::new();
            loop {
                let id = next.fetch_add(1, Ordering::Relaxed);
                if id >= count {
                    break;
                }
                mine.push((id, work(id)));
            }
            done.lock().expect("ningún hilo falla aquí").extend(mine);
        };
        std::thread::scope(|scope| {
            for _ in 1..THREADS.min(count) {
                scope.spawn(run);
            }
            run();
        });
        let mut done = done.into_inner().expect("ningún hilo falla aquí");
        done.sort_by_key(|d| d.0);
        done.into_iter().map(|d| d.1).collect()
    }

    /// Archivos cuyo texto contiene todas las partes de alguna alternativa. El
    /// documento actual va siempre: puede no estar guardado.
    pub fn containing(&self, alternatives: &[&[&str]]) -> Vec<Arc<File>> {
        let texts = self.texts();
        let matches = |text: &str| {
            let mut any = alternatives.iter();
            any.any(|parts| parts.iter().all(|p| text.contains(p)))
        };
        let found = self.each(self.paths.len(), |id| {
            if id == self.current.id || self.is_cancelled() {
                return None;
            }
            let mentioned = match &texts[id] {
                // Lo que no es UTF-8 se analiza para no perderlo.
                Text::Kept(bytes) => std::str::from_utf8(bytes).map_or(true, matches),
                Text::OnDisk => read_file(&self.paths[id])
                    .ok()
                    .flatten()
                    .is_some_and(|b| std::str::from_utf8(&b).map_or(true, matches)),
                Text::Unsaved(text) => matches(&String::from_utf16_lossy(text)),
                Text::Gone | Text::Unreadable => false,
            };
            mentioned.then(|| self.file(id)).flatten()
        });
        let mut files = vec![self.current.clone()];
        files.extend(found.into_iter().flatten());
        files
    }

    pub fn file(&self, id: usize) -> Option<Arc<File>> {
        if let Some(file) = self.parsed.lock().ok()?.get(&id) {
            return file.clone();
        }
        let path = self.paths.get(id)?;
        let decode = |bytes: &[u8]| document::decode(bytes).ok().map(|d| d.text);
        let text = match self.texts().get(id)? {
            Text::Kept(bytes) => decode(bytes),
            Text::OnDisk => read_file(path).ok().flatten().and_then(|b| decode(&b)),
            Text::Unsaved(text) => Some(text.clone()),
            Text::Gone | Text::Unreadable => None,
        };
        let file = text
            .and_then(|text| Source::parse(language_of(path)?, &text))
            .map(|source| Arc::new(File::new(id, Some(path.clone()), source)));
        let mut parsed = self.parsed.lock().ok()?;
        // Otro hilo pudo analizarlo a la vez: todos usan el mismo.
        parsed.entry(id).or_insert(file).clone()
    }

    /// Tipos declarados con ese nombre en toda la carpeta.
    pub fn types(&self, name: &str) -> Arc<[Declared]> {
        if let Some(found) = self.types.lock().ok().and_then(|t| t.get(name).cloned()) {
            return found;
        }
        let with = |word: &str| format!("{word} {name}");
        let words: Vec<String> = match self.language {
            Language::CSharp => ["class", "struct", "interface", "record", "enum"].map(with),
            _ => ["class", "interface", "type", "enum", "abstract class"].map(with),
        }
        .into();
        let mut alternatives: Vec<Vec<&str>> = words.iter().map(|w| vec![w.as_str()]).collect();
        if self.language == Language::CSharp {
            alternatives.push(vec!["delegate ", name]);
        }
        let alternatives: Vec<&[&str]> = alternatives.iter().map(Vec::as_slice).collect();
        let mut found = Vec::new();
        for file in self.containing(&alternatives) {
            let is_type = |s: &Symbol| s.role == Role::Type && s.name == name;
            let symbols = (0..file.symbols.len()).filter(|&i| is_type(&file.symbols[i]));
            found.extend(symbols.map(|symbol| Declared {
                file: file.clone(),
                symbol,
            }));
        }
        let found: Arc<[Declared]> = found.into();
        if let Ok(mut types) = self.types.lock() {
            types.insert(name.to_owned(), found.clone());
        }
        found
    }

    pub fn global_usings(&self) -> &[String] {
        self.global_usings.get_or_init(|| {
            let mut names = Vec::new();
            for file in self.containing(&[&["global using "]]) {
                for node in children(file.root()) {
                    if node.kind() == "using_directive"
                        && node.child(0).is_some_and(|n| n.kind() == "global")
                        && let Some(target) = children(node).pop()
                    {
                        names.push(file.text(target));
                    }
                }
            }
            names
        })
    }

    /// Archivo de un módulo de TypeScript o JavaScript.
    pub fn module(&self, from: &File, name: &str) -> Option<Arc<File>> {
        let modules = self.modules.get_or_init(|| {
            let mut modules = HashMap::new();
            for (id, path) in self.paths.iter().enumerate() {
                let path = key(path);
                let stem = path
                    .strip_suffix(".d.ts")
                    .or(path.rsplit_once('.').map(|p| p.0));
                let Some(stem) = stem else { continue };
                // TypeScript gana a JavaScript, y `x.ts` a `x\index.ts`.
                let is_script = path.ends_with("js") || path.ends_with("jsx");
                let mut add = |name: &str, replace: bool| {
                    if replace {
                        modules.insert(name.to_owned(), id);
                    } else {
                        modules.entry(name.to_owned()).or_insert(id);
                    }
                };
                add(stem, !is_script);
                if let Some(folder) = stem.strip_suffix("\\index") {
                    add(folder, false);
                }
            }
            modules
        });
        let name = name.replace('/', "\\").to_lowercase();
        let known = [".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx"];
        let short = known.iter().find_map(|e| name.strip_suffix(e));
        let names = [Some(name.as_str()), short];
        let folder = from.path.as_deref().and_then(Path::parent).map(key);
        for name in names.into_iter().flatten() {
            if name.starts_with('.') {
                let mut parts: Vec<&str> = folder.as_deref()?.split('\\').collect();
                for part in name.split('\\') {
                    match part {
                        "." | "" => {}
                        ".." => {
                            parts.pop();
                        }
                        part => parts.push(part),
                    }
                }
                if let Some(&id) = modules.get(&parts.join("\\")) {
                    return self.file(id);
                }
                continue;
            }
            // Un alias como `@/x`: vale el archivo más cercano que acabe igual.
            let rest = name.split_once('\\').map(|p| p.1);
            for tail in [Some(name), rest].into_iter().flatten() {
                let tail = format!("\\{tail}");
                let near = modules.iter().filter(|(path, _)| path.ends_with(&tail));
                let here = folder.as_deref().unwrap_or_default();
                let best =
                    near.max_by_key(|(path, _)| (common(path, here), std::cmp::Reverse(*path)));
                if let Some((_, &id)) = best {
                    return self.file(id);
                }
            }
        }
        None
    }
}

/// Carpetas iguales al principio de dos rutas.
pub(super) fn common(a: &str, b: &str) -> usize {
    let pairs = a.split('\\').zip(b.split('\\'));
    pairs.take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()
}

fn language_of(path: &Path) -> Option<Language> {
    Language::of(&path.file_name()?.to_string_lossy())
}

/// `None` si ya no existe.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>, ()> {
    let missing = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => Ok(None),
        _ => Err(()),
    };
    match std::fs::metadata(path) {
        Ok(data) if data.len() > MAX_FILE_BYTES => return Err(()),
        Ok(_) => {}
        Err(e) => return missing(e),
    }
    std::fs::read(path).map(Some).or_else(missing)
}
