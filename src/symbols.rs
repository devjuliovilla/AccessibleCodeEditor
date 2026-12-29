//! Símbolos, definiciones y bloques con tree-sitter. Busca por nombre y por
//! alcance: no conoce los tipos, así que puede haber varias respuestas.
//!
//! Las posiciones son unidades UTF-16, como en el control.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tree_sitter::{Node, Parser, Tree};

use crate::document::{self, CR};

const LF: u16 = 0x0A;
/// Un archivo mayor suele ser generado y se omite al buscar en la carpeta.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LOCATIONS: usize = 500;
const THREADS: usize = 4;
const MAX_LINE_TEXT: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    CSharp,
    TypeScript,
    /// También JavaScript y JSX: esta gramática los incluye.
    Tsx,
}

impl Language {
    pub fn of(file_name: &str) -> Option<Self> {
        let extension = file_name.rsplit_once('.')?.1.to_lowercase();
        match extension.as_str() {
            "cs" => Some(Self::CSharp),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::Tsx),
            _ => None,
        }
    }

    /// Un lenguaje puede usar símbolos del otro.
    fn is_related(self, other: Self) -> bool {
        (self == Self::CSharp) == (other == Self::CSharp)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Namespace,
    Type,
    Constructor,
    Function,
    Member,
    Variable,
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    /// Posición del nombre.
    pub start: usize,
    /// Declaración completa.
    pub range: Range<usize>,
    /// Símbolo que lo contiene.
    pub parent: Option<usize>,
    role: Role,
    /// Dónde existe una variable, un parámetro o una función local.
    scope: Option<Range<usize>>,
}

impl Symbol {
    /// Las variables locales no se muestran en la lista.
    pub fn is_listed(&self) -> bool {
        self.role != Role::Variable || self.scope.is_none()
    }

    /// Clases, métodos y funciones: las paradas de siguiente y anterior.
    pub fn is_major(&self) -> bool {
        matches!(self.role, Role::Type | Role::Constructor | Role::Function)
    }
}

/// Lo que hay bajo el cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    start: usize,
    /// Va detrás de un punto.
    member: bool,
    /// Va detrás de `this.` o `base.`.
    own: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// `None` es el documento actual.
    pub path: Option<PathBuf>,
    pub start: usize,
    /// Desde 1.
    pub line: usize,
    pub text: String,
    role_rank: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search {
    Definitions,
    References,
}

pub struct Source {
    language: Language,
    text: Vec<u16>,
    /// Posición de cada salto de línea.
    breaks: Vec<usize>,
    tree: Tree,
}

fn span(node: Node) -> Range<usize> {
    node.start_byte() / 2..node.end_byte() / 2
}

fn is_name(node: Node) -> bool {
    matches!(
        node.kind(),
        "identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "type_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
    )
}

/// Recorre el árbol en orden sin recursión: el código generado anida mucho.
/// Entrega también los ancestros, del más lejano al padre: pedir el padre a un
/// nodo vuelve a buscarlo desde la raíz y es muy lento.
fn visit<'t>(tree: &'t Tree, mut each: impl FnMut(Node<'t>, &[Node<'t>])) {
    let mut cursor = tree.walk();
    let mut ancestors = Vec::new();
    loop {
        let node = cursor.node();
        each(node, &ancestors);
        if cursor.goto_first_child() {
            ancestors.push(node);
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            ancestors.pop();
        }
    }
}

/// Tipo del ancestro número `n`, donde 0 es el padre.
fn kind_above<'t>(ancestors: &[Node<'t>], n: usize) -> &'t str {
    ancestors.iter().rev().nth(n).map_or("", |a| a.kind())
}

impl Source {
    pub fn parse(language: Language, text: &[u16]) -> Option<Self> {
        let grammar = match language {
            Language::CSharp => tree_sitter_c_sharp::LANGUAGE,
            Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
        };
        // Un comentario de línea termina en LF para las gramáticas.
        let text: Vec<u16> = text.iter().map(|&u| if u == CR { LF } else { u }).collect();
        let mut parser = Parser::new();
        parser.set_language(&grammar.into()).ok()?;
        let tree = parser.parse_utf16_le(&text, None)?;
        let breaks = (0..text.len()).filter(|&i| text[i] == LF).collect();
        Some(Self {
            language,
            text,
            breaks,
            tree,
        })
    }

    fn string(&self, node: Node) -> String {
        String::from_utf16_lossy(&self.text[span(node)])
    }

    pub fn language(&self) -> Language {
        self.language
    }

    /// Línea de una posición, desde 1.
    pub fn line(&self, position: usize) -> usize {
        self.breaks.partition_point(|&b| b < position) + 1
    }

    pub fn symbols(&self) -> Vec<Symbol> {
        let mut symbols: Vec<Symbol> = Vec::new();
        let mut parents: Vec<(usize, usize)> = Vec::new();
        let mut scopes: Vec<(usize, Range<usize>)> = Vec::new();
        visit(&self.tree, |node, ancestors| {
            let depth = ancestors.len();
            while parents.last().is_some_and(|p| p.0 >= depth) {
                parents.pop();
            }
            while scopes.last().is_some_and(|s| s.0 >= depth) {
                scopes.pop();
            }
            let found = match self.language {
                Language::CSharp => csharp_symbol(node, ancestors),
                _ => script_symbol(node, ancestors),
            };
            if let Some((kind, role, name)) = found {
                let scope = scopes.last().map(|s| s.1.clone());
                let local = match role {
                    Role::Variable => true,
                    // Las funciones dentro de otra solo existen en ella.
                    Role::Function => !is_member_function(node),
                    _ => false,
                };
                if !matches!(role, Role::Variable) {
                    parents.push((depth, symbols.len()));
                }
                let own = usize::from(!matches!(role, Role::Variable));
                let parent = parents.len().checked_sub(1 + own).map(|i| parents[i].1);
                symbols.push(Symbol {
                    name: self.string(name),
                    kind,
                    start: span(name).start,
                    range: span(node),
                    parent,
                    role,
                    scope: scope.filter(|_| local),
                });
            }
            if is_scope(node, kind_above(ancestors, 0)) {
                scopes.push((depth, span(node)));
            }
        });
        symbols
    }

    /// Nombre bajo el cursor o justo antes.
    pub fn target(&self, position: usize) -> Option<Target> {
        let at = |position: usize| {
            let byte = position * 2;
            let root = self.tree.root_node();
            let node = root.descendant_for_byte_range(byte, byte + 2)?;
            is_name(node).then_some(node)
        };
        let node = at(position).or_else(|| at(position.checked_sub(1)?))?;
        // En C# un nombre genérico envuelve al identificador.
        let outer = match node.parent() {
            Some(parent) if parent.kind() == "generic_name" => parent,
            _ => node,
        };
        let parent = outer.parent();
        let kind = parent.map_or("", |p| p.kind());
        let is_field = |name| {
            parent
                .and_then(|p| p.child_by_field_name(name))
                .is_some_and(|n| n == outer)
        };
        let member = match kind {
            "member_access_expression" => is_field("name"),
            "member_binding_expression" => true,
            "member_expression" => is_field("property"),
            _ => false,
        };
        let own = member
            && parent
                .and_then(|p| p.child(0))
                .is_some_and(|first| matches!(self.string(first).as_str(), "this" | "base"));
        Some(Target {
            name: self.string(node),
            start: span(node).start,
            member,
            own,
        })
    }

    /// Nombre original de algo importado con otro nombre.
    pub fn imported_name(&self, name: &str) -> Option<String> {
        let mut original = None;
        visit(&self.tree, |node, _| {
            if node.kind() == "import_specifier"
                && let Some(alias) = node.child_by_field_name("alias")
                && self.string(alias) == name
            {
                original = node.child_by_field_name("name").map(|n| self.string(n));
            }
        });
        original
    }

    /// Definiciones que el propio archivo deja claras. Vacío si hay que buscar
    /// en los demás.
    pub fn local_definitions(&self, target: &Target) -> Vec<Location> {
        let symbols = self.symbols();
        let named = || symbols.iter().filter(|s| s.name == target.name);
        let at = target.start;
        let narrowest = |found: Vec<(&Symbol, Range<usize>)>| {
            let size = found.iter().map(|(_, r)| r.len()).min();
            let same = found.into_iter().filter(|(_, r)| Some(r.len()) == size);
            same.map(|(s, _)| self.location(s.start, s.role))
                .collect::<Vec<_>>()
        };
        if !target.member {
            let locals = named().filter_map(|s| {
                let scope = s.scope.clone()?;
                scope.contains(&at).then_some((s, scope))
            });
            let found = narrowest(locals.collect());
            if !found.is_empty() {
                return found;
            }
        }
        if !target.member || target.own {
            let siblings = named().filter_map(|s| {
                if s.scope.is_some() || matches!(s.role, Role::Namespace | Role::Constructor) {
                    return None;
                }
                let range = match s.parent {
                    Some(parent) if symbols[parent].role != Role::Namespace => {
                        symbols[parent].range.clone()
                    }
                    // Lo declarado en un módulo solo se ve ahí. En C# puede
                    // haber otra parte del mismo tipo en otro archivo.
                    _ if self.language != Language::CSharp => 0..self.text.len() + 1,
                    _ => return None,
                };
                range.contains(&at).then_some((s, range))
            });
            // Un miembro necesita `this.` en TypeScript y JavaScript.
            let visible = siblings.filter(|(s, _)| {
                self.language == Language::CSharp || target.own || s.role != Role::Member
            });
            return narrowest(visible.collect());
        }
        Vec::new()
    }

    /// El cursor ya está en el nombre de una declaración.
    pub fn is_definition(&self, target: &Target) -> bool {
        self.symbols().iter().any(|s| s.start == target.start)
    }

    fn definitions(&self, name: &str) -> Vec<Location> {
        let symbols = self.symbols();
        // En C#, `[Ruta]` usa la clase `RutaAttribute`.
        let is_named = |s: &Symbol| {
            let short = s.name.strip_suffix("Attribute");
            s.name == name || self.language == Language::CSharp && short == Some(name)
        };
        let found: Vec<&Symbol> = symbols
            .iter()
            .filter(|s| is_named(s) && s.scope.is_none() && s.role != Role::Namespace)
            .collect();
        let has_type = found.iter().any(|s| s.role == Role::Type);
        found
            .iter()
            // El constructor se llama como su clase: basta con la clase.
            .filter(|s| !(has_type && s.role == Role::Constructor))
            .map(|s| self.location(s.start, s.role))
            .collect()
    }

    fn references(&self, name: &str) -> Vec<Location> {
        let mut found = Vec::new();
        visit(&self.tree, |node, _| {
            if is_name(node)
                && self.text[span(node)]
                    .iter()
                    .copied()
                    .eq(name.encode_utf16())
            {
                found.push(self.location(span(node).start, Role::Variable));
            }
        });
        found
    }

    /// Referencias de una variable local, que solo existe en este archivo.
    pub fn local_references(&self, target: &Target) -> Option<Vec<Location>> {
        if target.member {
            return None;
        }
        let symbols = self.symbols();
        let scopes = symbols.iter().filter(|s| s.name == target.name);
        let scope = scopes
            .filter_map(|s| s.scope.clone())
            .filter(|scope| scope.contains(&target.start))
            .min_by_key(std::iter::ExactSizeIterator::len)?;
        let mut found = self.references(&target.name);
        found.retain(|l| scope.contains(&l.start));
        Some(found)
    }

    fn location(&self, start: usize, role: Role) -> Location {
        let line = self.line(start);
        let line_start = line.checked_sub(2).map_or(0, |i| self.breaks[i] + 1);
        let rest = self.text[line_start..].split(|&u| u == LF).next();
        let text = String::from_utf16_lossy(rest.unwrap_or(&[]));
        Location {
            path: None,
            start,
            line,
            text: text.trim().chars().take(MAX_LINE_TEXT).collect(),
            role_rank: match role {
                Role::Type | Role::Function => 0,
                _ => 1,
            },
        }
    }

    /// Desde un delimitador, su pareja. Desde otro sitio, el final del bloque
    /// que lo contiene. Devuelve la posición y si es un principio.
    pub fn block_edge(&self, position: usize) -> Option<(usize, bool)> {
        let root = self.tree.root_node();
        let at = |position: usize| root.descendant_for_byte_range(position * 2, position * 2 + 2);
        for place in [Some(position), position.checked_sub(1)]
            .into_iter()
            .flatten()
        {
            let Some(node) = at(place) else { continue };
            if let Some((open, close)) = node.parent().and_then(edges) {
                if node == open {
                    return Some((span(close).start, false));
                }
                if node == close {
                    return Some((span(open).start, true));
                }
            }
        }
        let mut node = at(position);
        while let Some(current) = node {
            if let Some((open, close)) = edges(current)
                && open.kind() == "{"
                && span(open).start < position
                && position <= span(close).start
            {
                return Some((span(close).start, false));
            }
            // En la cabecera de una clase, un método o un `if`, su bloque.
            let mut cursor = current.walk();
            let body = current.children(&mut cursor).filter_map(edges);
            let body = body
                .filter(|(open, _)| open.kind() == "{" && span(*open).start >= position)
                .map(|(_, close)| span(close).start)
                .next();
            if let Some(end) = body
                && current.parent().is_some()
                && span(current).contains(&position)
            {
                return Some((end, false));
            }
            node = current.parent();
        }
        None
    }
}

/// Símbolos que contienen la posición, del más cercano al más lejano.
pub fn context(symbols: &[Symbol], position: usize) -> Vec<&Symbol> {
    let inside = |s: &&Symbol| s.role != Role::Variable && s.range.contains(&position);
    let mut found: Vec<&Symbol> = symbols.iter().filter(inside).collect();
    found.sort_by_key(|s| s.range.len());
    found
}

fn is_scope(node: Node, parent: &str) -> bool {
    match node.kind() {
        "statement_block" => !matches!(parent, "internal_module" | "module"),
        "block"
        | "method_declaration"
        | "constructor_declaration"
        | "local_function_statement"
        | "lambda_expression"
        | "anonymous_method_expression"
        | "accessor_declaration"
        | "for_statement"
        | "foreach_statement"
        | "using_statement"
        | "catch_clause"
        | "switch_section"
        | "class_declaration"
        | "struct_declaration"
        | "function_declaration"
        | "generator_function_declaration"
        | "function_expression"
        | "generator_function"
        | "arrow_function"
        | "method_definition"
        | "function_signature"
        | "method_signature"
        | "abstract_method_signature"
        | "function_type"
        | "delegate_declaration"
        | "indexer_declaration"
        | "operator_declaration"
        | "for_in_statement"
        | "switch_body" => true,
        _ => false,
    }
}

fn is_member_function(node: Node) -> bool {
    matches!(
        node.kind(),
        "method_declaration"
            | "destructor_declaration"
            | "method_definition"
            | "method_signature"
            | "abstract_method_signature"
            | "public_field_definition"
    )
}

type Declaration<'t> = Option<(&'static str, Role, Node<'t>)>;

/// Primer y último delimitador directos de un nodo.
fn edges(parent: Node) -> Option<(Node, Node)> {
    let mut cursor = parent.walk();
    let children: Vec<Node> = parent.children(&mut cursor).collect();
    let open = children
        .iter()
        .find(|n| matches!(n.kind(), "{" | "(" | "["))?;
    let close = children
        .iter()
        .rfind(|n| matches!(n.kind(), "}" | ")" | "]") && !n.is_missing())?;
    Some((*open, *close))
}

fn csharp_symbol<'t>(node: Node<'t>, ancestors: &[Node<'t>]) -> Declaration<'t> {
    let (kind, role) = match node.kind() {
        "namespace_declaration" | "file_scoped_namespace_declaration" => {
            ("espacio de nombres", Role::Namespace)
        }
        "class_declaration" => ("clase", Role::Type),
        "struct_declaration" => ("estructura", Role::Type),
        "interface_declaration" => ("interfaz", Role::Type),
        "record_declaration" => ("registro", Role::Type),
        "enum_declaration" => ("enumeración", Role::Type),
        "delegate_declaration" => ("delegado", Role::Type),
        "enum_member_declaration" => ("valor", Role::Member),
        "method_declaration" => ("método", Role::Function),
        "local_function_statement" => ("función local", Role::Function),
        "constructor_declaration" => ("constructor", Role::Constructor),
        "destructor_declaration" => ("destructor", Role::Constructor),
        "property_declaration" => ("propiedad", Role::Member),
        "event_declaration" => ("evento", Role::Member),
        "variable_declarator" => match kind_above(ancestors, 1) {
            "field_declaration" => ("campo", Role::Member),
            "event_field_declaration" => ("evento", Role::Member),
            _ => ("variable", Role::Variable),
        },
        "parameter" => {
            if kind_above(ancestors, 1) == "record_declaration" {
                ("propiedad", Role::Member)
            } else {
                ("parámetro", Role::Variable)
            }
        }
        "declaration_expression" | "declaration_pattern" | "catch_declaration" => {
            ("variable", Role::Variable)
        }
        "foreach_statement" => {
            let name = node.child_by_field_name("left")?;
            return is_name(name).then_some(("variable", Role::Variable, name));
        }
        "implicit_parameter" => return Some(("parámetro", Role::Variable, node)),
        _ => return None,
    };
    Some((kind, role, node.child_by_field_name("name")?))
}

fn script_symbol<'t>(node: Node<'t>, ancestors: &[Node<'t>]) -> Declaration<'t> {
    let parent = ancestors.last();
    let owner = kind_above(ancestors, 0);
    let holds_function = |field| {
        node.child_by_field_name(field)
            .is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression"))
    };
    let named = |kind, role| Some((kind, role, node.child_by_field_name("name")?));
    let variable = |field: &str| {
        let name = node.child_by_field_name(field)?;
        is_name(name).then_some(("variable", Role::Variable, name))
    };
    match node.kind() {
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            named("función", Role::Function)
        }
        "class_declaration" | "abstract_class_declaration" => named("clase", Role::Type),
        "interface_declaration" => named("interfaz", Role::Type),
        "type_alias_declaration" => named("tipo", Role::Type),
        "enum_declaration" => named("enumeración", Role::Type),
        "internal_module" | "module" => named("espacio de nombres", Role::Namespace),
        "method_definition" | "method_signature" | "abstract_method_signature" => {
            let name = node.child_by_field_name("name")?;
            Some(
                if name.end_byte() - name.start_byte() == 22 && is_constructor(node, owner) {
                    ("constructor", Role::Constructor, name)
                } else {
                    ("método", Role::Function, name)
                },
            )
        }
        "public_field_definition" if holds_function("value") => named("método", Role::Function),
        "public_field_definition" | "property_signature" => named("propiedad", Role::Member),
        "enum_assignment" => named("valor", Role::Member),
        "property_identifier" if owner == "enum_body" => Some(("valor", Role::Member, node)),
        "variable_declarator" if holds_function("value") => named("función", Role::Function),
        "variable_declarator" => variable("name"),
        "required_parameter" | "optional_parameter" => {
            let mut cursor = node.walk();
            let is_property = node
                .children(&mut cursor)
                .any(|c| matches!(c.kind(), "accessibility_modifier" | "readonly"));
            let (_, role, name) = variable("pattern")?;
            Some(if is_property {
                ("propiedad", Role::Member, name)
            } else {
                ("parámetro", role, name)
            })
        }
        "arrow_function" | "catch_clause" => variable("parameter"),
        // Sin `const` ni `let`, la variable ya existía.
        "for_in_statement" if node.child_by_field_name("kind").is_some() => variable("left"),
        "shorthand_property_identifier_pattern" => Some(("variable", Role::Variable, node)),
        "identifier" => {
            let is_value = || parent?.child_by_field_name("value").filter(|v| *v == node);
            let bound = match owner {
                "array_pattern" | "rest_pattern" => true,
                "pair_pattern" => is_value().is_some(),
                _ => false,
            };
            bound.then_some(("variable", Role::Variable, node))
        }
        _ => None,
    }
}

/// El nombre mide lo mismo que «constructor»; falta que esté en una clase.
fn is_constructor(node: Node, owner: &str) -> bool {
    owner == "class_body"
        && node.child_by_field_name("return_type").is_none()
        && node.child(0).is_some_and(|c| {
            c.kind() == "property_identifier" || c.kind() == "accessibility_modifier"
        })
}

pub struct Request {
    pub search: Search,
    pub language: Language,
    pub target: Target,
    /// Nombre que se busca, distinto del escrito si se importó con otro.
    pub name: String,
}

#[derive(Debug, Default)]
pub struct Results {
    pub locations: Vec<Location>,
    /// Había más resultados de los que se muestran.
    pub partial: bool,
    /// Archivos del lenguaje que no se pudieron leer o son demasiado grandes.
    pub skipped: usize,
}

/// El archivo no se pudo revisar.
struct Skipped;

/// Busca en varios archivos a la vez. `open` tiene el texto de los que tienen
/// cambios sin guardar.
pub fn search(
    request: &Request,
    files: &[PathBuf],
    open: &HashMap<PathBuf, Vec<u16>>,
    cancelled: &AtomicBool,
) -> Results {
    let next = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let found: Mutex<Vec<Location>> = Mutex::default();
    let work = || {
        while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let Ok(locations) = search_file(request, path, open.get(path)) else {
                skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            if !locations.is_empty()
                && let Ok(mut found) = found.lock()
            {
                found.extend(locations);
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..THREADS {
            scope.spawn(work);
        }
        work();
    });
    let mut found = found.into_inner().unwrap_or_default();
    if request.search == Search::Definitions {
        // Tras un punto interesan los miembros; si no, los tipos y funciones.
        let is_function = |l: &Location| l.role_rank == 0;
        if !request.target.member && found.iter().any(is_function) {
            found.retain(is_function);
        }
    }
    found.sort_by(|a, b| (&a.path, a.start).cmp(&(&b.path, b.start)));
    let partial = found.len() > MAX_LOCATIONS;
    found.truncate(MAX_LOCATIONS);
    Results {
        locations: found,
        partial,
        skipped: skipped.into_inner(),
    }
}

fn search_file(
    request: &Request,
    path: &Path,
    open: Option<&Vec<u16>>,
) -> Result<Vec<Location>, Skipped> {
    let language = path
        .file_name()
        .and_then(|n| Language::of(&n.to_string_lossy()));
    let Some(language) = language.filter(|l| l.is_related(request.language)) else {
        return Ok(Vec::new());
    };
    // `None` si no menciona el nombre.
    let read = || {
        let size = match std::fs::metadata(path) {
            Ok(data) => data.len(),
            // Se borró tras recorrer la carpeta: no falta nada por revisar.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Skipped),
        };
        if size > MAX_FILE_BYTES {
            return Err(Skipped);
        }
        let bytes = std::fs::read(path).map_err(|_| Skipped)?;
        // Casi ningún archivo menciona el nombre: analizar solo los que sí.
        if std::str::from_utf8(&bytes).is_ok_and(|text| !text.contains(&request.name)) {
            return Ok(None);
        }
        let decoded = document::decode(&bytes).map_err(|_| Skipped)?;
        Ok(Some(decoded.text))
    };
    let source = match open {
        Some(text) => Source::parse(language, text),
        None => match read()? {
            Some(text) => Source::parse(language, &text),
            None => return Ok(Vec::new()),
        },
    };
    let source = source.ok_or(Skipped)?;
    let mut found = match request.search {
        Search::Definitions => source.definitions(&request.name),
        Search::References => source.references(&request.name),
    };
    for location in &mut found {
        location.path = Some(path.to_path_buf());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSHARP: &str = "namespace Ventas; // ñ 😀 {\r\
        public class Cliente\r{\r\
        private int total;\r\
        public string Nombre { get; set; }\r\
        public Cliente(string nombre) { Nombre = nombre; }\r\
        public int Sumar(int valor)\r{\r\
        var total = valor;\r\
        foreach (var x in lista) { total += x; }\r\
        return this.total + Doble(total);\r}\r\
        int Doble(int n) => n * 2;\r}\r\
        enum Color { Rojo, Verde }\r\
        record Punto(int X, int Y);\r";

    const SCRIPT: &str = "import { leer as cargar } from './leer';\r\
        const LIMITE = 3; // {\r\
        export class Caja {\r\
        ancho = 1;\r\
        constructor(private api: Api) {}\r\
        abrir(modo: string) { return this.cerrar(modo, LIMITE); }\r\
        cerrar(a: string, b: number) { const { c, d: e } = this.api; return c + e; }\r}\r\
        export const sumar = (a: number, b: number) => a + b;\r\
        function externa() { function interna() { return cargar(); } return interna(); }\r\
        interface Api { c: string }\r\
        enum Dia { Lunes, Martes = 2 }\r";

    fn source(language: Language, text: &str) -> Source {
        Source::parse(language, &units(text)).unwrap()
    }

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// Posición de la aparición número `n`, desde 0.
    fn find(text: &str, part: &str, n: usize) -> usize {
        let at = text.match_indices(part).nth(n).unwrap().0;
        text[..at].encode_utf16().count()
    }

    fn outline(source: &Source) -> Vec<String> {
        let symbols = source.symbols();
        let listed = symbols.iter().filter(|s| s.is_listed());
        let line = |s: &Symbol| {
            let parent = s.parent.map(|p| symbols[p].name.as_str());
            format!("{} {} < {}", s.kind, s.name, parent.unwrap_or("-"))
        };
        listed.map(line).collect()
    }

    fn definition(source: &Source, position: usize) -> Vec<usize> {
        let target = source.target(position).unwrap();
        let found = source.local_definitions(&target);
        found.iter().map(|l| l.start).collect()
    }

    #[test]
    fn csharp_outline() {
        assert_eq!(
            outline(&source(Language::CSharp, CSHARP)),
            [
                "espacio de nombres Ventas < -",
                "clase Cliente < Ventas",
                "campo total < Cliente",
                "propiedad Nombre < Cliente",
                "constructor Cliente < Cliente",
                "método Sumar < Cliente",
                "método Doble < Cliente",
                "enumeración Color < Ventas",
                "valor Rojo < Color",
                "valor Verde < Color",
                "registro Punto < Ventas",
                "propiedad X < Punto",
                "propiedad Y < Punto",
            ]
        );
    }

    #[test]
    fn script_outline() {
        let expected = [
            "variable LIMITE < -",
            "clase Caja < -",
            "propiedad ancho < Caja",
            "constructor constructor < Caja",
            "propiedad api < constructor",
            "método abrir < Caja",
            "método cerrar < Caja",
            "función sumar < -",
            "función externa < -",
            "función interna < externa",
            "interfaz Api < -",
            "propiedad c < Api",
            "enumeración Dia < -",
            "valor Lunes < Dia",
            "valor Martes < Dia",
        ];
        for language in [Language::TypeScript, Language::Tsx] {
            assert_eq!(outline(&source(language, SCRIPT)), expected);
        }
    }

    #[test]
    fn csharp_definitions_follow_the_scope() {
        let s = source(Language::CSharp, CSHARP);
        let at = |part, n| find(CSHARP, part, n);
        let field = at("total;", 0);
        let local = at("total = valor", 0);
        assert_eq!(definition(&s, at("total += x", 0)), [local]);
        assert_eq!(definition(&s, at("x; }", 0)), [at("x in lista", 0)]);
        assert_eq!(definition(&s, at("this.total", 0) + 5), [field]);
        assert_eq!(definition(&s, at("total);", 0)), [local]);
        assert_eq!(definition(&s, at("valor;", 0)), [at("valor)", 0)]);
        assert_eq!(definition(&s, at("Doble(total", 0)), [at("Doble(int", 0)]);
        // Con el cursor justo detrás del nombre también vale.
        assert_eq!(
            definition(&s, at("Doble(total", 0) + 5),
            [at("Doble(int", 0)]
        );
        assert!(s.is_definition(&s.target(local).unwrap()));
        assert_eq!(s.target(at("ñ", 0)), None, "un comentario");
    }

    #[test]
    fn script_definitions_follow_the_scope() {
        let s = source(Language::TypeScript, SCRIPT);
        let at = |part, n| find(SCRIPT, part, n);
        assert_eq!(definition(&s, at("cerrar(modo", 0)), [at("cerrar(a", 0)]);
        assert_eq!(definition(&s, at("modo, L", 0)), [at("modo: string", 0)]);
        assert_eq!(definition(&s, at("LIMITE);", 0)), [at("LIMITE = 3", 0)]);
        assert_eq!(definition(&s, at("c + e", 0)), [at("c, d: e", 0)]);
        assert_eq!(definition(&s, at("e; }", 0)), [at("e } =", 0)]);
        assert_eq!(definition(&s, at("interna();", 0)), [at("interna()", 0)]);
        assert_eq!(definition(&s, at("Api) {}", 0)), [at("Api { c", 0)]);
        // Lo importado se busca fuera con su nombre original.
        assert!(definition(&s, at("cargar();", 0)).is_empty());
        assert_eq!(s.imported_name("cargar").as_deref(), Some("leer"));
        let target = s.target(at("a + b", 0)).unwrap();
        assert_eq!(s.local_references(&target).unwrap().len(), 2);
    }

    #[test]
    fn blocks_and_context() {
        let s = source(Language::CSharp, CSHARP);
        let body = find(CSHARP, "{\rvar", 0);
        let end = find(CSHARP, "}\rint", 0);
        assert_eq!(
            s.block_edge(find(CSHARP, "return this", 0)),
            Some((end, false))
        );
        assert_eq!(s.block_edge(end), Some((body, true)));
        assert_eq!(s.block_edge(body), Some((end, false)));
        assert_eq!(s.block_edge(0), None);
        // Desde la cabecera, el bloque que empieza después.
        assert_eq!(s.block_edge(find(CSHARP, "Sumar", 0)), Some((end, false)));
        assert_eq!(
            s.block_edge(find(CSHARP, "foreach", 0)),
            Some((find(CSHARP, "}\rreturn", 0), false))
        );
        let symbols = s.symbols();
        let names = context(&symbols, find(CSHARP, "return this", 0));
        let names: Vec<&str> = names.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names[..2], ["Sumar", "Cliente"]);
    }

    #[test]
    fn unfinished_code_still_has_symbols() {
        let text = "class A {\r void Uno() { if (x\r}\r void Dos() { }\r";
        let names = outline(&source(Language::CSharp, text));
        assert!(names.iter().any(|n| n.contains("Uno")), "{names:?}");
        source(Language::Tsx, "class { ( [ `${");
        source(Language::CSharp, "");
        assert_eq!(source(Language::CSharp, "").target(0), None);
    }

    #[test]
    fn searches_other_files() {
        let root = std::env::temp_dir().join(format!("ace-simbolos-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let write = |name: &str, text: &str| {
            let path = root.join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let files = [
            write(
                "a.cs",
                "class Cliente { public Cliente() {} void Guardar() {} }",
            ),
            write("b.cs", "class B {\r\n Cliente Cliente;\r\n}"),
            write("c.ts", "class Cliente { }"),
            write("d.cs", "class Vieja { }"),
            write("e.cs", "[Ruta] class RutaAttribute { }"),
            write("enorme.cs", ""),
            root.join("borrado.cs"),
            write("enorme.txt", ""),
        ];
        for big in [&files[5], &files[7]] {
            let file = std::fs::File::options().write(true).open(big).unwrap();
            file.set_len(MAX_FILE_BYTES + 1).unwrap();
        }
        let open = HashMap::from([(files[3].clone(), units("class Cliente { }"))]);
        let run = |search, text: &str, member| {
            let target = Target {
                name: text.into(),
                start: 0,
                member,
                own: false,
            };
            let request = Request {
                search,
                language: Language::CSharp,
                target,
                name: text.into(),
            };
            let results = super::search(&request, &files, &open, &AtomicBool::new(false));
            assert!(!results.partial);
            assert_eq!(results.skipped, 1, "solo el código demasiado grande");
            let found = results.locations;
            let name = |l: &Location| l.path.as_ref()?.file_name()?.to_str().map(str::to_owned);
            let found = found
                .iter()
                .map(|l| format!("{} {}", name(l).unwrap(), l.line));
            found.collect::<Vec<_>>()
        };
        // Sin el constructor, el campo, TypeScript ni el texto del disco.
        assert_eq!(
            run(Search::Definitions, "Cliente", false),
            ["a.cs 1", "d.cs 1"]
        );
        assert_eq!(run(Search::Definitions, "Guardar", true), ["a.cs 1"]);
        assert_eq!(run(Search::Definitions, "Ruta", false), ["e.cs 1"]);
        assert_eq!(
            run(Search::References, "Cliente", false),
            ["a.cs 1", "a.cs 1", "b.cs 2", "b.cs 2", "d.cs 1"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
