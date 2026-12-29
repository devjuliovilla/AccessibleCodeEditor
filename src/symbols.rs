//! Símbolos, definiciones y bloques con tree-sitter. `resolve` deduce a qué se
//! refiere cada nombre; lo que no se puede deducir se busca por nombre.
//!
//! Las posiciones son unidades UTF-16, como en el control.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use tree_sitter::{Node, Parser, Tree};

use crate::blocks::{Block, Kind, is_space};
use crate::document::CR;

use project::{Declared, Project};
use resolve::{Answer, Found, Resolver, Type};

mod csharp;
mod library;
mod project;
mod resolve;
mod script;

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
pub(crate) enum Role {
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// `None` es el documento actual.
    pub path: Option<PathBuf>,
    pub start: usize,
    /// Desde 1.
    pub line: usize,
    pub text: String,
    /// Falso si solo se sabe que se llama igual.
    pub certain: bool,
    role_rank: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search {
    Definitions,
    References,
    Implementations,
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
            if let Some((mut kind, mut role, name)) = found {
                let text = self.string(name);
                if self.language != Language::CSharp
                    && role == Role::Constructor
                    && text != "constructor"
                {
                    // La gramática los distingue solo por el nombre.
                    (kind, role) = ("método", Role::Function);
                }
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
                    name: text,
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
        Some(Target {
            name: self.string(node),
            start: span(node).start,
            member,
        })
    }

    /// Variable, parámetro o función local: el propio archivo basta.
    pub fn local_definition(&self, target: &Target) -> Option<Location> {
        if target.member {
            return None;
        }
        let symbols = self.symbols();
        let named = symbols.iter().filter(|s| s.name == target.name);
        let visible = named.filter_map(|s| {
            let scope = s.scope.as_ref()?;
            scope.contains(&target.start).then_some((s, scope.len()))
        });
        let (symbol, _) = visible.min_by_key(|v| v.1)?;
        if is_class_wide(&symbols, symbol) {
            // Un miembro heredado con ese nombre lo tapa.
            return None;
        }
        Some(self.location(symbol.start, symbol.role))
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
        let named = symbols.iter().filter(|s| s.name == target.name);
        let visible = named.filter_map(|s| {
            let scope = s.scope.clone()?;
            scope.contains(&target.start).then_some((s, scope))
        });
        let (symbol, scope) = visible.min_by_key(|v| v.1.len())?;
        if is_class_wide(&symbols, symbol) {
            return None;
        }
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
            certain: true,
            role_rank: match role {
                Role::Type | Role::Function => 0,
                _ => 1,
            },
        }
    }

    /// Bloques entre llaves o corchetes, etiquetas de JSX, comentarios largos y
    /// regiones.
    pub(crate) fn blocks(&self) -> Vec<Block> {
        let mut blocks = Vec::new();
        visit(&self.tree, |node, ancestors| {
            let tag = |open: usize, close: Range<usize>| Block {
                owner: open,
                open,
                close,
                kind: Kind::Tag,
            };
            match node.kind() {
                "comment" => {
                    let range = span(node);
                    if self.text[range.start..].starts_with(&[0x2F, 0x2A]) {
                        blocks.push(tag(range.start, range.end.saturating_sub(2)..range.end));
                    }
                    return;
                }
                "jsx_element" => {
                    let close = node.child_by_field_name("close_tag");
                    if let Some(close) = close {
                        blocks.push(tag(span(node).start, span(close)));
                    }
                    return;
                }
                "jsx_self_closing_element" => {
                    let range = span(node);
                    blocks.push(tag(range.start, range.end.saturating_sub(2)..range.end));
                    return;
                }
                "{" | "[" => {}
                _ => return,
            }
            let Some(block) = ancestors.last() else {
                return;
            };
            let wanted = if node.kind() == "{" { "}" } else { "]" };
            let close = (0..block.child_count()).rev().find_map(|i| {
                let child = block.child(i)?;
                (child.kind() == wanted && !child.is_missing()).then_some(child)
            });
            let Some(close) = close else { return };
            let open = span(node).start;
            // La declaración puede empezar varias líneas antes de la llave.
            let owner = ancestors.iter().rev().nth(1).filter(|o| {
                o.parent().is_some()
                    && o.child(0)
                        .is_none_or(|c| c.id() != block.id() && !matches!(c.kind(), "{" | "["))
            });
            blocks.push(Block {
                owner: owner.map_or(open, |o| span(*o).start),
                open,
                close: span(close),
                kind: Kind::Pair,
            });
        });
        self.regions(&mut blocks);
        // Con el código a medio escribir, un cierre puede quedar antes.
        blocks.retain(|b| b.open < b.close.start);
        blocks
    }

    /// `#region` de C# y `//#region` de TypeScript.
    fn regions(&self, blocks: &mut Vec<Block>) {
        let mut open = Vec::new();
        let mut start = 0;
        for line in self.text.split(|&u| u == LF) {
            let text = String::from_utf16_lossy(line);
            let indent = text.encode_utf16().take_while(|&u| is_space(u)).count();
            let mark = text.trim();
            let mark = mark.strip_prefix("//").map_or(mark, str::trim_start);
            if mark.starts_with("#region") {
                open.push(start + indent);
            } else if mark.starts_with("#endregion")
                && let Some(open) = open.pop()
            {
                blocks.push(Block {
                    owner: open,
                    open,
                    close: start + indent..start + line.len(),
                    kind: Kind::Tag,
                });
            }
            start += line.len() + 1;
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

/// Parámetro de un constructor primario: se ve en toda la clase.
fn is_class_wide(symbols: &[Symbol], symbol: &Symbol) -> bool {
    let mut types = symbols.iter().filter(|s| s.role == Role::Type);
    types.any(|t| symbol.scope.as_ref() == Some(&t.range))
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
        | "query_expression"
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
        "from_clause" | "recursive_pattern" => ("variable", Role::Variable),
        // `var (a, b) = …` y `params string[] nombres`.
        "identifier" => {
            let parent = ancestors.last()?;
            return match parent.kind() {
                "parenthesized_variable_designation" => Some(("variable", Role::Variable, node)),
                "parameter_list" if parent.child_by_field_name("name") == Some(node) => {
                    Some(("parámetro", Role::Variable, node))
                }
                _ => None,
            };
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
            Some(if is_constructor(node, owner) {
                ("constructor", Role::Constructor, name)
            } else {
                ("método", Role::Function, name)
            })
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

/// Puede ser un constructor. Quien llama comprueba el nombre.
fn is_constructor(node: Node, owner: &str) -> bool {
    owner == "class_body"
        && node.child_by_field_name("return_type").is_none()
        && node.child(0).is_some_and(|c| {
            c.kind() == "property_identifier" || c.kind() == "accessibility_modifier"
        })
}

pub struct Request {
    pub search: Search,
    pub target: Target,
    /// Documento actual, tal como está en la ventana.
    pub source: Source,
    pub path: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct Results {
    pub locations: Vec<Location>,
    /// Había más resultados de los que se muestran.
    pub partial: bool,
    /// Archivos del lenguaje que no se pudieron leer o son demasiado grandes.
    pub skipped: usize,
    /// El nombre es de este tipo, que no está en la carpeta.
    pub library: Option<String>,
    /// Lo que hay bajo el cursor también cumplía, y no se incluye.
    pub at_target: bool,
}

/// Busca en la carpeta. `open` tiene el texto de los documentos con cambios sin
/// guardar.
pub fn search(
    request: Request,
    files: &[PathBuf],
    open: &HashMap<PathBuf, Vec<u16>>,
    cancelled: &AtomicBool,
) -> Results {
    let Request {
        search,
        target,
        source,
        path,
    } = request;
    let project = Project::new(files, open, cancelled, path, source);
    let mut results = Results::default();
    let answer = {
        let file = &project.current;
        let at = target.start * 2;
        let node = file.root().descendant_for_byte_range(at, at + 2);
        node.map_or(Answer::Unknown, |n| {
            Resolver::new(&project).resolve(file, n)
        })
    };
    let mut found = match (search, answer) {
        (Search::Definitions, Answer::Found(found)) => found.iter().map(locate).collect(),
        (Search::Definitions, Answer::Library(name)) => {
            results.library = Some(name);
            Vec::new()
        }
        (Search::Definitions, Answer::Unknown) => named_definitions(&project, &target),
        (Search::References, answer) => references(&project, &target, answer),
        (Search::Implementations, Answer::Library(name)) => {
            results.library = Some(name);
            Vec::new()
        }
        (Search::Implementations, Answer::Found(found)) => implementations(&project, &found),
        (Search::Implementations, Answer::Unknown) => named_definitions(&project, &target),
    };
    if search == Search::Implementations {
        let before = found.len();
        found.retain(|l| l.start != target.start || l.path != project.current.path);
        results.at_target = found.len() < before;
    }
    found.sort_by(|a, b| (!a.certain, &a.path, a.start).cmp(&(!b.certain, &b.path, b.start)));
    found.dedup();
    results.partial = found.len() > MAX_LOCATIONS;
    found.truncate(MAX_LOCATIONS);
    results.locations = found;
    results.skipped = project.skipped();
    results
}

fn locate(found: &Found) -> Location {
    Location {
        path: found.file.path.clone(),
        ..found.file.source.location(found.start, found.role)
    }
}

/// Todo lo que se llama igual, cuando no se puede deducir el tipo.
fn named_definitions(project: &Project, target: &Target) -> Vec<Location> {
    let files = project.containing(&[&[&target.name]]);
    let each = project.each(files.len(), |i| {
        let file = &files[i];
        let mut found = file.source.definitions(&target.name);
        for location in &mut found {
            location.path.clone_from(&file.path);
            location.certain = false;
        }
        found
    });
    let mut found: Vec<Location> = each.into_iter().flatten().collect();
    // Tras un punto interesan los miembros; si no, los tipos y funciones.
    let is_function = |l: &Location| l.role_rank == 0;
    if !target.member && found.iter().any(is_function) {
        found.retain(is_function);
    }
    found
}

/// Tiene código propio, no solo la firma.
fn is_implemented(found: &Found) -> bool {
    let Some(node) = found.node() else {
        return false;
    };
    let is_contract = |d: &Declared| matches!(d.get().kind, "interfaz" | "tipo");
    if found.owner.as_ref().is_some_and(is_contract) {
        // C# admite métodos con cuerpo en una interfaz.
        return node.child_by_field_name("body").is_some();
    }
    let is_abstract = |n: Node| n.kind() == "abstract" || found.file.text(n) == "abstract";
    let mut cursor = node.walk();
    !matches!(
        node.kind(),
        "abstract_method_signature" | "method_signature" | "function_signature"
    ) && !node
        .children(&mut cursor)
        .any(|n| matches!(n.kind(), "modifier" | "abstract") && is_abstract(n))
}

/// El tipo y todos los que heredan de él, directa o indirectamente.
fn descendants(project: &Project, resolver: &Resolver, root: &Declared) -> Vec<Declared> {
    let key = |d: &Declared| (d.file.id, d.get().start);
    // Las demás partes de una clase parcial también cuentan.
    let parts = |d: &Declared| match resolver.itself(d) {
        Type::Named(named) => resolver.declared(&named),
        _ => Vec::new(),
    };
    let mut known: HashSet<Key> = HashSet::new();
    let mut found = Vec::new();
    let mut recent = vec![root.clone()];
    recent.extend(parts(root));
    loop {
        recent.retain(|d| known.insert(key(d)));
        if recent.is_empty() || project.is_cancelled() {
            return found;
        }
        let names: HashSet<String> = recent.iter().map(|d| d.get().name.clone()).collect();
        found.append(&mut recent);
        let names: Vec<[&str; 1]> = names.iter().map(|n| [n.as_str()]).collect();
        let names: Vec<&[&str]> = names.iter().map(<[&str; 1]>::as_slice).collect();
        let files = project.containing(&names);
        let each = project.each(files.len(), |i| {
            let resolver = Resolver::new(project);
            let inherits = |d: &Declared| {
                let mut bases = resolver.bases(d).into_iter();
                bases.any(|base| match base {
                    Type::Named(named) => {
                        let declared = resolver.declared(&named);
                        declared.iter().any(|b| known.contains(&key(b)))
                    }
                    _ => false,
                })
            };
            let symbols = files[i].symbols.iter().enumerate();
            symbols
                .filter(|(_, s)| s.role == Role::Type)
                .map(|(symbol, _)| Declared {
                    file: files[i].clone(),
                    symbol,
                })
                .filter(|d| !known.contains(&key(d)) && inherits(d))
                .collect::<Vec<_>>()
        });
        for declared in each.into_iter().flatten() {
            recent.extend(parts(&declared));
            recent.push(declared);
        }
    }
}

/// Clases que implementan un tipo, o métodos y propiedades que implementan o
/// sustituyen a otro.
fn implementations(project: &Project, wanted: &[Found]) -> Vec<Location> {
    let resolver = Resolver::new(project);
    let mut locations = Vec::new();
    for target in wanted {
        let start = target.start;
        let index = target.file.symbols.iter().position(|s| s.start == start);
        let own = index.map(|symbol| Declared {
            file: target.file.clone(),
            symbol,
        });
        let is_member = matches!(target.role, Role::Function | Role::Member);
        match (own, &target.owner) {
            (Some(own), _) if target.role == Role::Type => {
                let types = descendants(project, &resolver, &own);
                let classes = types
                    .iter()
                    .filter(|d| !matches!(d.get().kind, "interfaz" | "tipo"));
                locations.extend(
                    classes.map(|d| locate(&resolver.found(&d.file, d.symbol, Vec::new()))),
                );
            }
            (Some(own), Some(owner)) if is_member => {
                let name = &own.get().name;
                let count = resolver.parameters(target).len();
                let signature = |f: &Found| -> Vec<Option<String>> {
                    let types = resolver.parameters(f).into_iter();
                    types
                        .map(|p| Some(f.file.text(p.child_by_field_name("type")?)))
                        .collect()
                };
                let is_csharp = project.language() == Language::CSharp;
                for heir in descendants(project, &resolver, owner) {
                    let mut members = resolver.members(&resolver.itself(&heir), name).found();
                    // En TypeScript se pueden omitir los últimos parámetros.
                    members.retain(|m| {
                        is_implemented(m)
                            && (!is_csharp
                                || m.role == target.role && resolver.parameters(m).len() == count)
                    });
                    // Entre sobrecargas, la que coincide si alguna lo hace.
                    let same = signature(target);
                    if members.iter().any(|m| signature(m) == same) {
                        members.retain(|m| signature(m) == same);
                    }
                    locations.extend(members.iter().map(locate));
                }
            }
            _ => locations.push(locate(target)),
        }
    }
    locations
}

/// Identifica una declaración: archivo y posición.
type Key = (usize, usize);

/// Lo que se busca al pedir referencias.
struct Wanted {
    found: Vec<Found>,
    keys: HashSet<Key>,
    /// Tipos al que pertenece y de los que hereda.
    family: HashSet<Key>,
    owners: HashSet<Key>,
}

impl Wanted {
    fn new(resolver: &Resolver, mut found: Vec<Found>) -> Self {
        // El constructor cuenta como su clase, y una clase, con todas sus partes.
        let mut types = Vec::new();
        for f in &found {
            let own = match f.role {
                Role::Constructor => f.owner.clone(),
                Role::Type => {
                    let symbols = f.file.symbols.iter();
                    let index = symbols.into_iter().position(|s| s.start == f.start);
                    index.map(|symbol| Declared {
                        file: f.file.clone(),
                        symbol,
                    })
                }
                _ => None,
            };
            types.extend(own.map(|d| resolver.itself(&d)));
        }
        for ty in types {
            if let Type::Named(named) = ty {
                let parts = resolver.declared(&named);
                let parts = parts.iter();
                found.extend(parts.map(|d| resolver.found(&d.file, d.symbol, Vec::new())));
            }
        }
        let owners: Vec<&Declared> = found
            .iter()
            .filter(|f| f.role != Role::Constructor)
            .filter_map(|f| f.owner.as_ref())
            .collect();
        Self {
            keys: found.iter().map(Found::key).collect(),
            family: owners.iter().flat_map(|d| resolver.family(d)).collect(),
            owners: owners.iter().map(|d| (d.file.id, d.get().start)).collect(),
            found,
        }
    }

    /// Es lo mismo, o el mismo miembro en una interfaz o una clase base.
    fn matches(&self, resolver: &Resolver, other: &Found) -> bool {
        if self.keys.contains(&other.key()) {
            return true;
        }
        let Some(owner) = &other.owner else {
            return false;
        };
        let key = (owner.file.id, owner.get().start);
        if other.role == Role::Constructor {
            return self.keys.contains(&key);
        }
        if !matches!(other.role, Role::Function | Role::Member) {
            return false;
        }
        // Las sobrecargas de un mismo tipo son métodos distintos.
        let count = resolver.parameters(other).len();
        let same = |f: &Found| f.role == other.role && resolver.parameters(f).len() == count;
        if self.owners.contains(&key) || !self.found.iter().any(same) {
            return false;
        }
        self.family.contains(&key)
            || resolver
                .family(owner)
                .iter()
                .any(|k| self.owners.contains(k))
    }
}

fn references(project: &Project, target: &Target, answer: Answer) -> Vec<Location> {
    let resolver = Resolver::new(project);
    let mut names = vec![target.name.clone()];
    let (wanted, library) = match answer {
        Answer::Found(found) => {
            for f in &found {
                // Pudo importarse con otro nombre.
                let start = f.start;
                let node = f
                    .file
                    .root()
                    .descendant_for_byte_range(start * 2, start * 2 + 2);
                let name = node.map(|n| f.file.text(n));
                names.extend(name.filter(|n| *n != target.name));
            }
            (Some(Wanted::new(&resolver, found)), None)
        }
        Answer::Library(name) => (None, Some(name)),
        Answer::Unknown => (None, None),
    };
    names.dedup();
    let parts: Vec<[&str; 1]> = names.iter().map(|n| [n.as_str()]).collect();
    let parts: Vec<&[&str]> = parts.iter().map(<[&str; 1]>::as_slice).collect();
    let files = project.containing(&parts);
    let units: Vec<Vec<u16>> = names.iter().map(|n| n.encode_utf16().collect()).collect();
    let each = project.each(files.len(), |i| {
        let file = &files[i];
        let resolver = Resolver::new(project);
        let mut found = Vec::new();
        visit(&file.source.tree, |node, _| {
            let range = span(node);
            if !is_name(node) || units.iter().all(|u| *u != file.source.text[range.clone()]) {
                return;
            }
            let certain = match (resolver.resolve(file, node), &wanted, &library) {
                (Answer::Found(other), Some(wanted), _) => {
                    let mut others = other.iter();
                    if !others.any(|o| wanted.matches(&resolver, o)) {
                        return;
                    }
                    true
                }
                (Answer::Library(a), None, Some(b)) => {
                    if a != *b {
                        return;
                    }
                    true
                }
                (Answer::Library(_), Some(_), _) | (Answer::Found(_), None, Some(_)) => return,
                _ => false,
            };
            found.push(Location {
                path: file.path.clone(),
                certain,
                ..file.source.location(range.start, Role::Variable)
            });
        });
        found
    });
    each.into_iter().flatten().collect()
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
        closeDialog() {}\r\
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
        let text: Vec<u16> = source.text.clone();
        let request = Request {
            search: Search::Definitions,
            target: source.target(position).unwrap(),
            source: Source::parse(source.language, &text).unwrap(),
            path: None,
        };
        let results = super::search(request, &[], &HashMap::new(), &AtomicBool::new(false));
        let certain = results.locations.iter().filter(|l| l.certain);
        certain.map(|l| l.start).collect()
    }

    /// Texto que se contrae con el cursor en `|`.
    fn folded(language: Language, text: &str) -> Option<String> {
        let at = text.find('|').unwrap();
        let text = text.replace('|', "");
        let lines = crate::blocks::Blocks::of(
            if language == Language::CSharp {
                "a.cs"
            } else {
                "a.ts"
            },
            &units(&text),
        )?
        .lines(at)?;
        Some(text[lines].to_owned())
    }

    #[test]
    fn blocks_fold_whole_lines_below_their_header() {
        let cs = |text: &str| folded(Language::CSharp, text);
        let ts = |text: &str| folded(Language::TypeScript, text);
        let body = "  {\r    a();\r  }\r";
        // Desde la cabecera, desde dentro y desde una cabecera de varias líneas.
        for text in [
            "class A\r{\r  void |F()\r  {\r    a();\r  }\r}\r",
            "class A\r{\r  void F()\r  {\r    a|();\r  }\r}\r",
            "class A\r{\r  void F()\r  {\r    a();\r  }|\r}\r",
            "class A\r{\r  [Ru|ta]\r  void F()\r  {\r    a();\r  }\r}\r",
        ] {
            assert_eq!(cs(text).as_deref(), Some(body), "{text}");
        }
        let class = cs("class |A\r{\r  void F()\r  {\r  }\r}");
        assert_eq!(class.as_deref(), Some("{\r  void F()\r  {\r  }\r}"));
        // Con la llave en la cabecera.
        let ts_if = "function f() {\r  if (a) {\r    b();\r  } else {\r    c();\r  }\r}\r";
        let at = |part: &str| ts(&ts_if.replacen(part, &format!("|{part}"), 1));
        assert_eq!(at("b()").as_deref(), Some("    b();\r"));
        assert_eq!(at("else").as_deref(), Some("    c();\r  }\r"));
        assert_eq!(at("c()").as_deref(), Some("    c();\r  }\r"));
        assert_eq!(
            ts("x|(() => {\r  a();\r});\r").as_deref(),
            Some("  a();\r});\r")
        );
        // De una sola línea, nada.
        assert_eq!(ts("|function f() { return 1; }\r"), None);
        assert_eq!(ts("|let a = 1;\r"), None);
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
            "método closeDialog < Caja",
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
            // Un documento sin guardar que usa el nombre.
            let dot = if member { "x." } else { "" };
            let code = format!("class Z {{ void F() {{ {dot}{text}(); }} }}");
            let source = source(Language::CSharp, &code);
            let target = source.target(find(&code, &format!("{text}("), 0)).unwrap();
            let request = Request {
                search,
                target,
                source,
                path: None,
            };
            let results = super::search(request, &files, &open, &AtomicBool::new(false));
            assert!(!results.partial);
            assert_eq!(results.skipped, 1, "solo el código demasiado grande");
            let found = results.locations;
            let name = |l: &Location| match &l.path {
                Some(path) => path.file_name()?.to_str().map(str::to_owned),
                None => Some("actual".into()),
            };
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
            ["actual 1", "a.cs 1", "a.cs 1", "b.cs 2", "d.cs 1"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
