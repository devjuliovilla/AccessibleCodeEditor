//! A qué declaración se refiere un nombre, según el tipo de lo que lo precede.
//!
//! No es un compilador: deduce lo habitual y, cuando no puede, lo dice. Quien
//! llama decide entonces qué hacer con los nombres iguales.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tree_sitter::Node;

use super::project::{Declared, File, Import, Project, children, common};
use super::{Language, Role, Symbol, is_name, span};

/// Límites contra el código que se define en círculo.
const MAX_DEPTH: u32 = 48;
const MAX_STEPS: u32 = 20_000;
/// Límites de tiempo por nombre y por búsqueda, para el código generado. Lo que
/// no dé tiempo a deducir se muestra como posible.
const MAX_TIME: Duration = Duration::from_secs(1);
const MAX_TOTAL_TIME: Duration = Duration::from_secs(5);

pub(super) type Bound = Vec<(String, Type)>;

#[derive(Clone)]
pub(super) enum Type {
    Named(Named),
    Array(Box<Type>),
    /// Tipo escrito por sus miembros, objeto literal o tupla.
    Shape(Arc<File>, Range<usize>, Bound),
    /// Algo que se puede llamar, con lo que devuelve.
    Function(Box<Type>),
    AnyOf(Vec<Type>),
    Module(Arc<File>),
}

#[derive(Clone)]
pub(super) struct Named {
    pub name: String,
    pub args: Vec<Type>,
    /// Dónde está escrito. `None` es de una biblioteca.
    pub place: Option<(Arc<File>, usize)>,
}

#[derive(Clone)]
pub(super) struct Found {
    pub file: Arc<File>,
    pub start: usize,
    /// Declaración completa.
    pub range: Range<usize>,
    pub role: Role,
    /// Tipo al que pertenece.
    pub owner: Option<Declared>,
    /// Valor de los parámetros de tipo.
    pub bound: Bound,
}

impl Found {
    pub fn key(&self) -> (usize, usize) {
        (self.file.id, self.start)
    }

    pub fn node(&self) -> Option<Node<'_>> {
        self.file.declaration(&self.range)
    }
}

#[derive(Clone)]
pub(super) enum Answer {
    Found(Vec<Found>),
    /// Es de ese tipo, que no está en la carpeta.
    Library(String),
    Unknown,
}

impl Answer {
    pub fn found(self) -> Vec<Found> {
        match self {
            Self::Found(found) => found,
            _ => Vec::new(),
        }
    }

    fn of(found: Vec<Found>) -> Self {
        if found.is_empty() {
            Self::Unknown
        } else {
            Self::Found(found)
        }
    }

    pub fn or_else(self, other: impl FnOnce() -> Self) -> Self {
        match self {
            Self::Unknown => other(),
            known => known,
        }
    }
}

pub(super) fn library(name: &str, args: Vec<Type>) -> Type {
    Type::Named(Named {
        name: name.to_owned(),
        args,
        place: None,
    })
}

/// Cambia los parámetros de tipo por su valor.
pub(super) fn substitute(ty: Type, bound: &Bound) -> Type {
    if bound.is_empty() {
        return ty;
    }
    let all = |types: Vec<Type>| types.into_iter().map(|t| substitute(t, bound)).collect();
    match ty {
        Type::Named(named) => {
            if named.args.is_empty()
                && let Some((_, value)) = bound.iter().find(|(name, _)| *name == named.name)
            {
                return value.clone();
            }
            Type::Named(Named {
                args: all(named.args),
                ..named
            })
        }
        Type::Array(item) => Type::Array(Box::new(substitute(*item, bound))),
        Type::Function(result) => Type::Function(Box::new(substitute(*result, bound))),
        Type::AnyOf(types) => Type::AnyOf(all(types)),
        Type::Shape(file, range, mut own) => {
            own.extend(bound.iter().cloned());
            Type::Shape(file, range, own)
        }
        Type::Module(file) => Type::Module(file),
    }
}

/// Archivo y nodo.
type Place = (usize, usize);

pub(super) struct Resolver<'p, 'a> {
    pub project: &'p Project<'a>,
    depth: Cell<u32>,
    steps: Cell<u32>,
    until: Cell<Instant>,
    /// Se alcanzó un límite: lo que falta puede no ser definitivo.
    cut: Cell<bool>,
    /// Tipos ya deducidos. Sin esto, una cadena larga de llamadas duplica el
    /// trabajo en cada eslabón.
    known: RefCell<HashMap<Place, Option<Type>>>,
}

/// Campo de su padre que ocupa un nodo.
pub(super) fn is_field(node: Node, parent: Node, field: &str) -> bool {
    parent.child_by_field_name(field) == Some(node)
}

pub(super) fn has_token(node: Node, token: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor).any(|c| {
        c.kind() == token || c.kind() == "modifier" && c.child(0).is_some_and(|m| m.kind() == token)
    })
}

/// Primer parámetro de un método de extensión. La gramática no da texto a ese
/// modificador, y `this` es el único de cuatro letras.
pub(super) fn is_extended(parameter: Node) -> bool {
    let mut cursor = parameter.walk();
    parameter
        .children(&mut cursor)
        .any(|c| c.kind() == "modifier" && span(c).len() == 4)
}

/// Ancestros de un nodo, del padre a la raíz.
pub(super) fn above<'t>(node: Node<'t>) -> impl Iterator<Item = Node<'t>> {
    std::iter::successors(node.parent(), Node::parent)
}

/// Un nombre genérico envuelve a su identificador.
pub(super) fn whole_name(node: Node) -> Node {
    match node.parent() {
        Some(parent) if parent.kind() == "generic_name" => parent,
        _ => node,
    }
}

impl<'p, 'a> Resolver<'p, 'a> {
    pub fn new(project: &'p Project<'a>) -> Self {
        Self {
            project,
            depth: Cell::new(0),
            steps: Cell::new(0),
            until: Cell::new(Instant::now() + MAX_TIME),
            cut: Cell::new(false),
            known: RefCell::default(),
        }
    }

    fn is_csharp(&self) -> bool {
        self.project.language() == Language::CSharp
    }

    /// Evita dar vueltas sin fin.
    pub fn limited<T>(&self, work: impl FnOnce() -> Option<T>) -> Option<T> {
        let (depth, steps) = (self.depth.get(), self.steps.get());
        if depth >= MAX_DEPTH
            || steps >= MAX_STEPS
            || self.project.is_cancelled()
            || Instant::now() >= self.until.get()
        {
            self.cut.set(true);
            return None;
        }
        self.depth.set(depth + 1);
        self.steps.set(steps + 1);
        let result = work();
        self.depth.set(depth);
        result
    }

    /// Definiciones del nombre de ese nodo.
    pub fn resolve(&self, file: &Arc<File>, node: Node) -> Answer {
        self.steps.set(0);
        self.cut.set(false);
        let end = self.project.began + MAX_TOTAL_TIME;
        self.until.set(end.min(Instant::now() + MAX_TIME));
        self.find(file, node)
    }

    pub fn find(&self, file: &Arc<File>, node: Node) -> Answer {
        let found = self.limited(|| {
            let start = span(node).start;
            if let Some(index) = file.symbols.iter().position(|s| s.start == start)
                && !self.is_reused_name(node)
            {
                return Some(Answer::Found(vec![self.found(file, index, Vec::new())]));
            }
            Some(if self.is_csharp() {
                self.find_csharp(file, node)
            } else {
                self.find_script(file, node)
            })
        });
        found.unwrap_or(Answer::Unknown)
    }

    /// `{ a }` declara una variable, pero en un objeto usa la que ya existe.
    fn is_reused_name(&self, node: Node) -> bool {
        node.kind() == "shorthand_property_identifier"
    }

    pub fn found(&self, file: &Arc<File>, index: usize, bound: Bound) -> Found {
        let symbol = &file.symbols[index];
        Found {
            file: file.clone(),
            start: symbol.start,
            range: symbol.range.clone(),
            role: symbol.role,
            owner: owner(file, index).map(|symbol| Declared {
                file: file.clone(),
                symbol,
            }),
            bound,
        }
    }

    /// Variable, parámetro o función local que se ve desde una posición.
    pub fn local(&self, file: &Arc<File>, name: &str, at: usize) -> Option<Found> {
        let symbols = file.symbols.iter().enumerate();
        let visible = symbols.filter_map(|(i, s)| {
            let scope = s.scope.as_ref()?;
            (s.name == name && scope.contains(&at)).then_some((i, scope.len()))
        });
        let (index, _) = visible.min_by_key(|v| v.1)?;
        Some(self.found(file, index, Vec::new()))
    }

    /// Tipos que contienen una posición, del más cercano al más lejano.
    pub fn enclosing(&self, file: &Arc<File>, at: usize) -> Vec<Declared> {
        let symbols = file.symbols.iter().enumerate();
        let mut found: Vec<(usize, usize)> = symbols
            .filter(|(_, s)| s.role == Role::Type && s.range.contains(&at))
            .map(|(i, s)| (i, s.range.len()))
            .collect();
        found.sort_by_key(|f| f.1);
        let declared = |(symbol, _)| Declared {
            file: file.clone(),
            symbol,
        };
        found.into_iter().map(declared).collect()
    }

    /// El tipo de `this`.
    pub fn itself(&self, declared: &Declared) -> Type {
        let symbol = declared.get();
        let place = Some((declared.file.clone(), symbol.start));
        let parameters = self.type_parameters(declared);
        let args = parameters.into_iter().map(|name| {
            Type::Named(Named {
                name,
                args: Vec::new(),
                place: place.clone(),
            })
        });
        Type::Named(Named {
            name: symbol.name.clone(),
            args: args.collect(),
            place: place.clone(),
        })
    }

    pub fn type_parameters(&self, declared: &Declared) -> Vec<String> {
        let node = declared.file.declaration(&declared.get().range);
        node.map_or_else(Vec::new, |n| type_parameter_names(&declared.file, n))
    }

    /// Tipos de los que hereda.
    pub fn bases(&self, declared: &Declared) -> Vec<Type> {
        let file = &declared.file;
        let Some(node) = file.declaration(&declared.get().range) else {
            return Vec::new();
        };
        let mut bases = Vec::new();
        for part in children(node) {
            match part.kind() {
                "base_list" if node.kind() != "enum_declaration" => {
                    for base in children(part) {
                        let base = base.child_by_field_name("type").unwrap_or(base);
                        bases.extend(self.written(file, base));
                    }
                }
                "extends_type_clause" => {
                    bases.extend(
                        children(part)
                            .into_iter()
                            .filter_map(|n| self.written(file, n)),
                    );
                }
                "class_heritage" => {
                    for clause in children(part) {
                        if clause.kind() == "implements_clause" {
                            let types = children(clause).into_iter();
                            bases.extend(types.filter_map(|n| self.written(file, n)));
                        } else {
                            // En JavaScript el nombre va directamente.
                            let value = clause.child_by_field_name("value").unwrap_or(clause);
                            let args = clause.child_by_field_name("type_arguments");
                            let args = args.map_or_else(Vec::new, |a| self.written_all(file, a));
                            if let Some(name) = last_name(value) {
                                bases.push(self.named(file, name, args));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        bases
    }

    pub fn named(&self, file: &Arc<File>, name: Node, args: Vec<Type>) -> Type {
        Type::Named(Named {
            name: file.text(name),
            args,
            place: Some((file.clone(), span(name).start)),
        })
    }

    /// `modulo.Tipo` se busca en ese módulo; un nombre suelto, donde está.
    fn qualified(&self, file: &Arc<File>, node: Node, args: Vec<Type>) -> Option<Type> {
        let name = last_name(node)?;
        if node.kind() == "nested_type_identifier"
            && let Answer::Found(found) = self.find(file, name)
        {
            let found = found.first()?;
            let own = found.node()?.child_by_field_name("name")?;
            return Some(self.named(&found.file, own, args));
        }
        Some(self.named(file, name, args))
    }

    fn written_all(&self, file: &Arc<File>, list: Node) -> Vec<Type> {
        let types = children(list).into_iter();
        types
            .map(|t| {
                self.written(file, t)
                    .unwrap_or_else(|| library("", Vec::new()))
            })
            .collect()
    }

    /// El tipo escrito en un nodo.
    pub fn written(&self, file: &Arc<File>, node: Node) -> Option<Type> {
        let inner = |node: Node| {
            let last = children(node).pop()?;
            self.written(file, last)
        };
        match node.kind() {
            "identifier" | "type_identifier" => Some(self.named(file, node, Vec::new())),
            "generic_name" => {
                let parts = children(node);
                let args = parts
                    .get(1)
                    .map_or_else(Vec::new, |a| self.written_all(file, *a));
                Some(self.named(file, *parts.first()?, args))
            }
            "generic_type" => {
                let name = last_name(node.child_by_field_name("name")?)?;
                let args = node.child_by_field_name("type_arguments")?;
                let args = self.written_all(file, args);
                Some(match file.text(name).as_str() {
                    // Tienen los mismos miembros que su primer argumento.
                    "Partial" | "Required" | "Readonly" | "NonNullable" | "Pick" | "Omit"
                    | "Awaited" | "DeepPartial" | "Exclude" | "Extract" => {
                        args.into_iter().next()?
                    }
                    "ReturnType" => match args.into_iter().next()? {
                        Type::Function(result) => *result,
                        other => other,
                    },
                    "Array" | "ReadonlyArray" | "Set" | "ReadonlySet" => {
                        Type::Array(Box::new(args.into_iter().next()?))
                    }
                    _ => self.qualified(file, node.child_by_field_name("name")?, args)?,
                })
            }
            "qualified_name" | "alias_qualified_name" => {
                self.written(file, node.child_by_field_name("name")?)
            }
            "nested_type_identifier" => Some(self.qualified(file, node, Vec::new())?),
            "nullable_type" => self.written(file, node.child_by_field_name("type")?),
            "array_type" => {
                let item = node.child_by_field_name("type");
                let item = item.or_else(|| children(node).first().copied())?;
                Some(Type::Array(Box::new(self.written(file, item)?)))
            }
            "ref_type" | "scoped_type" | "type_annotation" | "readonly_type"
            | "parenthesized_type" | "constraint" | "optional_type" | "default_type" => inner(node),
            "predefined_type" => Some(library(&file.text(node), Vec::new())),
            "literal_type" | "template_literal_type" => Some(library("string", Vec::new())),
            "tuple_type" | "object_type" | "function_type" => {
                Some(Type::Shape(file.clone(), span(node), Vec::new()))
            }
            "union_type" | "intersection_type" => {
                let parts = children(node).into_iter();
                let useful = parts.filter(|n| n.kind() != "literal_type");
                let types: Vec<Type> = useful.filter_map(|n| self.written(file, n)).collect();
                (!types.is_empty()).then_some(Type::AnyOf(types))
            }
            "type_query" => self.infer(file, children(node).pop()?),
            "lookup_type" => {
                let parts = children(node);
                let owner = self.written(file, *parts.first()?)?;
                let name = file.text(*parts.get(1)?);
                if name == "number" {
                    return self.element(&owner);
                }
                self.member_type(&owner, name.trim_matches(['"', '\'']))
            }
            _ => None,
        }
    }

    /// Declaraciones de un tipo con nombre. Un parámetro de tipo no tiene.
    pub fn declared(&self, named: &Named) -> Vec<Declared> {
        let Some((file, at)) = &named.place else {
            return Vec::new();
        };
        if self.is_csharp() {
            self.visible_types(file, *at, &named.name, named.args.len())
        } else {
            let found = self.script_name(file, &named.name, *at, true);
            let found = found.found().into_iter();
            let types = found.filter_map(|f| {
                let symbols = &f.file.symbols;
                let symbol = symbols.iter().position(|s| s.start == f.start)?;
                let is_type = symbols[symbol].role == Role::Type;
                is_type.then_some(Declared {
                    file: f.file,
                    symbol,
                })
            });
            types.collect()
        }
    }

    /// Restricciones de un parámetro de tipo. `None` si no lo es.
    fn constraints(&self, named: &Named) -> Option<Vec<Type>> {
        let (file, at) = named.place.as_ref()?;
        if !named.args.is_empty() {
            return None;
        }
        let start = file.node(&(*at..*at + 1))?;
        for node in above(start) {
            if !type_parameter_names(file, node).contains(&named.name) {
                continue;
            }
            let mut types = Vec::new();
            for part in children(node) {
                if part.kind() == "type_parameter_constraints_clause" {
                    let mut parts = children(part).into_iter();
                    if parts.next().is_some_and(|n| file.text(n) == named.name) {
                        for constraint in parts {
                            let ty = constraint.child_by_field_name("type");
                            let ty = ty.or_else(|| children(constraint).pop());
                            types.extend(ty.and_then(|t| self.written(file, t)));
                        }
                    }
                }
                if part.kind() == "type_parameters" {
                    for parameter in children(part) {
                        let name = parameter.child_by_field_name("name");
                        if name.is_some_and(|n| file.text(n) == named.name)
                            && let Some(limit) = parameter.child_by_field_name("constraint")
                        {
                            types.extend(self.written(file, limit));
                        }
                    }
                }
            }
            return Some(types);
        }
        None
    }

    /// Miembros con ese nombre, propios o heredados.
    pub fn members(&self, ty: &Type, name: &str) -> Answer {
        let found = self.limited(|| {
            Some(match ty {
                Type::Array(_) => Answer::Library("Array".into()),
                Type::Function(_) => Answer::Library("Function".into()),
                Type::Module(file) => self.exported(file, name),
                Type::Shape(file, range, bound) => {
                    Answer::of(shape_members(file, range, bound, name))
                }
                Type::AnyOf(types) => {
                    let mut all: Vec<Found> = Vec::new();
                    let mut other = Answer::Unknown;
                    for ty in types {
                        match self.members(ty, name) {
                            Answer::Found(found) => {
                                for f in found {
                                    if all.iter().all(|a| a.key() != f.key()) {
                                        all.push(f);
                                    }
                                }
                            }
                            Answer::Library(name) => other = Answer::Library(name),
                            Answer::Unknown => {}
                        }
                    }
                    Answer::of(all).or_else(|| other)
                }
                Type::Named(named) => self.members_of_named(named, name),
            })
        });
        found.unwrap_or(Answer::Unknown)
    }

    fn members_of_named(&self, named: &Named, name: &str) -> Answer {
        if let Some(limits) = self.constraints(named) {
            return if limits.is_empty() {
                Answer::Unknown
            } else {
                self.members(&Type::AnyOf(limits), name)
            };
        }
        let types = self.declared(named);
        if types.is_empty() {
            return if named.name.is_empty() {
                Answer::Unknown
            } else {
                Answer::Library(named.name.clone())
            };
        }
        let mut found = Vec::new();
        let mut bases = Vec::new();
        for declared in &types {
            let names = self.type_parameters(declared).into_iter();
            let bound: Bound = names.zip(named.args.iter().cloned()).collect();
            let file = &declared.file;
            for (index, symbol) in file.symbols.iter().enumerate() {
                if symbol.name == name
                    && symbol.scope.is_none()
                    && !matches!(symbol.role, Role::Constructor | Role::Namespace)
                    && owner(file, index) == Some(declared.symbol)
                {
                    found.push(self.found(file, index, bound.clone()));
                }
            }
            let parents = self.bases(declared).into_iter();
            bases.extend(parents.map(|b| substitute(b, &bound)));
            // `type X = Y & Z`
            if let Some(value) = file
                .declaration(&declared.get().range)
                .filter(|n| n.kind() == "type_alias_declaration")
                .and_then(|n| n.child_by_field_name("value"))
                .filter(|n| n.kind() != "object_type")
            {
                bases.extend(self.written(file, value).map(|t| substitute(t, &bound)));
            }
        }
        // `string IFoo.Nombre` solo se alcanza a través de la interfaz.
        found.retain(|f| {
            let parts = f.node().map(children).unwrap_or_default();
            let mut parts = parts.iter();
            !parts.any(|n| n.kind() == "explicit_interface_specifier")
        });
        if !found.is_empty() {
            return Answer::Found(found);
        }
        let mut other = Answer::Unknown;
        for base in bases {
            match self.members(&base, name) {
                Answer::Unknown => {}
                Answer::Library(name) => other = Answer::Library(name),
                known => return known,
            }
        }
        if self.is_csharp() && is_object_member(name) {
            return Answer::Library("object".into());
        }
        other
    }

    /// Lo que significan `base` y `super`: la clase, no las interfaces.
    pub fn base_class(&self, declared: &Declared) -> Option<Type> {
        let mut bases = self.bases(declared).into_iter();
        bases.find(|base| {
            let Type::Named(named) = base else {
                return false;
            };
            let types = self.declared(named);
            let node = types
                .first()
                .and_then(|d| d.file.declaration(&d.get().range));
            node.is_none_or(|n| n.kind() != "interface_declaration")
        })
    }

    /// Tipos de los que hereda, directa o indirectamente, y él mismo.
    pub fn family(&self, declared: &Declared) -> Vec<(usize, usize)> {
        let mut family = Vec::new();
        let mut pending = vec![declared.clone()];
        while let Some(next) = pending.pop() {
            let key = (next.file.id, next.get().start);
            if family.contains(&key) || family.len() > 200 {
                continue;
            }
            family.push(key);
            let mut bases = self.bases(&next);
            // Las demás partes de una clase parcial pueden tener más bases.
            bases.push(self.itself(&next));
            for base in bases {
                if let Type::Named(named) = base {
                    pending.extend(self.declared(&named));
                }
            }
        }
        family
    }

    /// Tipo del valor de una expresión.
    pub fn infer(&self, file: &Arc<File>, node: Node) -> Option<Type> {
        let place = (file.id, node.id());
        if let Some(known) = self.known.borrow().get(&place) {
            return known.clone();
        }
        let ty = self.limited(|| {
            if self.is_csharp() {
                self.infer_csharp(file, node)
            } else {
                self.infer_script(file, node)
            }
        });
        if ty.is_some() || !self.cut.get() {
            self.known.borrow_mut().insert(place, ty.clone());
        }
        ty
    }

    /// Tipo de lo declarado, con los parámetros de tipo ya cambiados.
    pub fn type_of(&self, found: &Found) -> Option<Type> {
        self.limited(|| {
            let node = found.node()?;
            let ty = if self.is_csharp() {
                self.type_of_csharp(&found.file, node, found.start)
            } else {
                self.type_of_script(&found.file, node, found.start)
            };
            Some(substitute(ty?, &found.bound))
        })
    }

    /// Tipo de un miembro, también de los habituales de las bibliotecas.
    pub fn member_type(&self, owner: &Type, name: &str) -> Option<Type> {
        match self.members(owner, name) {
            Answer::Found(found) => self.type_of(found.first()?),
            Answer::Library(_) => super::library::property(self, owner, name),
            Answer::Unknown => None,
        }
    }

    /// Tipo de cada elemento al recorrer una colección.
    pub fn element(&self, ty: &Type) -> Option<Type> {
        self.limited(|| match ty {
            Type::Array(item) => Some((**item).clone()),
            Type::AnyOf(types) => types.iter().find_map(|t| self.element(t)),
            Type::Named(named) => {
                let types = self.declared(named);
                if types.is_empty() {
                    return super::library::element(named);
                }
                types.iter().find_map(|declared| {
                    let names = self.type_parameters(declared).into_iter();
                    let bound = names.zip(named.args.iter().cloned()).collect();
                    let bases = self.bases(declared).into_iter();
                    bases
                        .map(|b| substitute(b, &bound))
                        .find_map(|b| self.element(&b))
                })
            }
            _ => None,
        })
    }

    /// Lo que devuelve `await`.
    pub fn awaited(&self, ty: Type) -> Type {
        match ty {
            Type::Named(named)
                if matches!(
                    named.name.as_str(),
                    "Task" | "ValueTask" | "Promise" | "PromiseLike"
                ) && named.args.len() == 1 =>
            {
                named
                    .args
                    .into_iter()
                    .next()
                    .unwrap_or(Type::AnyOf(Vec::new()))
            }
            Type::AnyOf(types) => Type::AnyOf(types.into_iter().map(|t| self.awaited(t)).collect()),
            other => other,
        }
    }

    /// Entre varias sobrecargas, la que admite esos argumentos.
    pub fn choose(&self, found: Vec<Found>, file: &Arc<File>, args: Option<Node>) -> Vec<Found> {
        let Some(args) = args.filter(|_| found.len() > 1) else {
            return found;
        };
        // `F<T>()` y `F()` son métodos distintos.
        let callee = args
            .parent()
            .and_then(|c| c.child_by_field_name("function"));
        let generic = callee.is_some_and(|c| {
            let name = c.child_by_field_name("name").unwrap_or(c);
            name.kind() == "generic_name"
        });
        let is_generic = |f: &Found| {
            let names = f.node().map(|n| type_parameter_names(&f.file, n));
            names.is_some_and(|n| !n.is_empty())
        };
        let same = |f: &&Found| is_generic(f) == generic;
        let alike: Vec<Found> = found.iter().filter(same).cloned().collect();
        let args = children(args);
        let fits = |f: &Found| {
            let parameters = self.parameters(f);
            let is_optional = |n: &&Node| {
                n.kind() == "optional_parameter"
                    || n.child_by_field_name("value").is_some()
                    || has_token(**n, "=")
                    || is_rest(**n)
            };
            let needed = parameters.iter().filter(|p| !is_optional(p)).count();
            let rest = parameters.last().is_some_and(|p| is_rest(*p))
                || f.node().is_some_and(|n| {
                    let list = n.child_by_field_name("parameters");
                    list.is_some_and(|l| has_token(l, "params"))
                });
            args.len() >= needed && (rest || args.len() <= parameters.len())
        };
        let fitting: Vec<Found> = found.iter().filter(|f| fits(f)).cloned().collect();
        let found = if fitting.is_empty() { found } else { fitting };
        let same: Vec<Found> = alike
            .into_iter()
            .filter(|a| found.iter().any(|f| f.key() == a.key()))
            .collect();
        let found = if self.is_csharp() && !same.is_empty() {
            same
        } else {
            found
        };
        if found.len() == 1 {
            return found;
        }
        // Una función puede depender de esta misma elección.
        let given: Vec<Option<Type>> = args
            .iter()
            .map(|a| {
                let value = children(*a).pop().filter(|_| a.kind() == "argument");
                let value = value.unwrap_or(*a);
                let is_lambda = matches!(value.kind(), "lambda_expression" | "arrow_function");
                (!is_lambda).then(|| self.infer(file, value)).flatten()
            })
            .collect();
        let score = |f: &Found| {
            let parameters = self.parameters(f);
            let pairs = parameters.iter().zip(&given);
            let same = pairs.map(|(p, given)| {
                let wanted = p.child_by_field_name("type");
                let wanted = wanted.and_then(|t| self.written(&f.file, t));
                let wanted = wanted.map(|t| substitute(t, &f.bound));
                match (wanted, given) {
                    (Some(wanted), Some(given)) => self.fit(&wanted, given),
                    _ => 0,
                }
            });
            same.sum::<i32>()
        };
        let scores: Vec<i32> = found.iter().map(score).collect();
        let best = scores.iter().max().copied();
        let ranked = found.into_iter().zip(scores);
        let mut best: Vec<Found> = ranked
            .filter(|(_, s)| Some(*s) == best)
            .map(|(f, _)| f)
            .collect();
        if !self.is_csharp() {
            // La primera firma es la que elige TypeScript.
            best.truncate(1);
        }
        best
    }

    /// Cuánto se parece un argumento a lo que se pide.
    fn fit(&self, wanted: &Type, given: &Type) -> i32 {
        match (wanted, given) {
            (Type::Named(wanted), Type::Named(given)) => {
                if wanted.name == given.name {
                    return 3;
                }
                let targets = self.declared(wanted);
                if self.constraints(wanted).is_some() {
                    return 0;
                }
                let inherits = self.declared(given).iter().any(|g| {
                    let family = self.family(g);
                    let mut keys = targets.iter().map(|t| (t.file.id, t.get().start));
                    keys.any(|k| family.contains(&k))
                });
                if inherits { 2 } else { -3 }
            }
            (Type::Array(_), Type::Array(_)) => 3,
            (Type::Array(_), Type::Named(_)) => -1,
            _ => 0,
        }
    }

    /// Parámetros de un método, sin el `this` de una extensión.
    pub fn parameters<'f>(&self, found: &'f Found) -> Vec<Node<'f>> {
        let Some(node) = found.node() else {
            return Vec::new();
        };
        let holder = node.child_by_field_name("value").unwrap_or(node);
        parameter_nodes(if holder.child_by_field_name("parameters").is_some() {
            holder
        } else {
            node
        })
    }

    /// Tipo que una llamada da a uno de sus argumentos.
    pub fn parameter_type(&self, found: &Found, index: usize, name: Option<&str>) -> Option<Type> {
        let parameters = self.parameters(found);
        let by_name = |n: &&Node| {
            let own = n.child_by_field_name("name");
            name.is_some_and(|name| own.is_some_and(|o| found.file.text(o) == name))
        };
        let parameter = if name.is_some() {
            parameters.iter().find(by_name)?
        } else {
            parameters.get(index)?
        };
        let ty = parameter.child_by_field_name("type")?;
        Some(substitute(self.written(&found.file, ty)?, &found.bound))
    }

    /// Tipo del parámetro número `index` de una función con ese tipo.
    pub fn callback_parameter(&self, ty: &Type, index: usize) -> Option<Type> {
        match ty {
            Type::Named(named) => {
                let types = self.declared(named);
                let Some(declared) = types.first() else {
                    // `Expression<Func<T, bool>>` envuelve a la función.
                    return match named.name.as_str() {
                        "Expression" => self.callback_parameter(named.args.first()?, index),
                        _ => named.args.get(index).cloned(),
                    };
                };
                let node = declared.file.declaration(&declared.get().range)?;
                let names = self.type_parameters(declared).into_iter();
                let bound = names.zip(named.args.iter().cloned()).collect();
                let ty = if node.kind() == "type_alias_declaration" {
                    let value = self.written(&declared.file, node.child_by_field_name("value")?)?;
                    return self.callback_parameter(&substitute(value, &bound), index);
                } else {
                    parameter_nodes(node)
                        .get(index)?
                        .child_by_field_name("type")?
                };
                Some(substitute(self.written(&declared.file, ty)?, &bound))
            }
            Type::Shape(file, range, bound) => {
                let node = file.node(range)?;
                let parameter = *parameter_nodes(node).get(index)?;
                let ty = parameter.child_by_field_name("type")?;
                Some(substitute(self.written(file, ty)?, bound))
            }
            Type::AnyOf(types) => types.iter().find_map(|t| self.callback_parameter(t, index)),
            _ => None,
        }
    }

    /// Lo que devuelve algo al llamarlo.
    pub fn returned(&self, ty: Type) -> Option<Type> {
        match ty {
            Type::Function(result) => Some(*result),
            Type::Shape(file, range, bound) => {
                let node = file.node(&range)?;
                let result = node.child_by_field_name("return_type")?;
                Some(substitute(self.written(&file, result)?, &bound))
            }
            Type::Named(named) => {
                let types = self.declared(&named);
                let Some(declared) = types.first() else {
                    // `Func<A, B>` devuelve el último.
                    return (named.name == "Func").then(|| named.args.last().cloned())?;
                };
                let node = declared.file.declaration(&declared.get().range)?;
                let value = match node.kind() {
                    "type_alias_declaration" => {
                        let value = node.child_by_field_name("value")?;
                        return self.returned(self.written(&declared.file, value)?);
                    }
                    "delegate_declaration" => node.child_by_field_name("type")?,
                    _ => return None,
                };
                self.written(&declared.file, value)
            }
            Type::AnyOf(types) => types.into_iter().find_map(|t| self.returned(t)),
            _ => None,
        }
    }

    /// Deduce los parámetros de tipo de un método por sus argumentos.
    /// Al buscar el tipo de una función que es argumento, `lambdas` es falso: no
    /// puede depender de lo que ella misma devuelve.
    pub fn bind_call(
        &self,
        found: &mut Found,
        file: &Arc<File>,
        explicit: Vec<Type>,
        args: &[Node],
        lambdas: bool,
    ) {
        let names = {
            let Some(node) = found.node() else { return };
            let holder = node.child_by_field_name("value").unwrap_or(node);
            let own = type_parameter_names(&found.file, node);
            if own.is_empty() {
                type_parameter_names(&found.file, holder)
            } else {
                own
            }
        };
        if names.is_empty() {
            return;
        }
        if !explicit.is_empty() {
            found.bound.extend(names.into_iter().zip(explicit));
            return;
        }
        let mut bound = Bound::new();
        for (parameter, arg) in self.parameters(found).iter().zip(args) {
            let Some(ty) = parameter.child_by_field_name("type") else {
                continue;
            };
            let Some(wanted) = self.written(&found.file, ty) else {
                continue;
            };
            let value = children(*arg).pop().filter(|_| arg.kind() == "argument");
            let value = value.unwrap_or(*arg);
            if matches!(value.kind(), "lambda_expression" | "arrow_function") {
                // Solo interesa lo que devuelve.
                if lambdas && let Some(result) = self.lambda_result(file, value) {
                    match wanted {
                        Type::Named(f) if f.name == "Func" => {
                            if let Some(last) = f.args.last() {
                                unify(last, &result, &names, &mut bound);
                            }
                        }
                        wanted => {
                            if let Some(wanted) = self.returned(wanted) {
                                unify(&wanted, &result, &names, &mut bound);
                            }
                        }
                    }
                }
            } else if let Some(given) = self.infer(file, value) {
                unify(&wanted, &given, &names, &mut bound);
            }
        }
        found.bound.extend(bound);
    }

    /// Lo que devuelve una función sin tipo escrito.
    pub fn lambda_result(&self, file: &Arc<File>, lambda: Node) -> Option<Type> {
        if let Some(ty) = lambda.child_by_field_name("return_type") {
            return self.written(file, ty);
        }
        let body = lambda.child_by_field_name("body")?;
        let is_block = matches!(body.kind(), "block" | "statement_block");
        let value = if is_block { first_return(body)? } else { body };
        let ty = self.infer(file, value)?;
        if has_token(lambda, "async") {
            let name = if self.is_csharp() { "Task" } else { "Promise" };
            return Some(library(name, vec![self.awaited(ty)]));
        }
        Some(ty)
    }

    /// Lo que exporta un módulo con ese nombre.
    pub fn exported(&self, file: &Arc<File>, name: &str) -> Answer {
        let found = self.limited(|| {
            let is_top = |s: &Symbol| {
                let parent = s.parent.map(|p| file.symbols[p].role);
                s.name == name
                    && s.scope.is_none()
                    && s.role != Role::Member
                    && matches!(parent, None | Some(Role::Namespace))
            };
            let own: Vec<Found> = (0..file.symbols.len())
                .filter(|&i| is_top(&file.symbols[i]))
                .map(|i| self.found(file, i, Vec::new()))
                .collect();
            if !own.is_empty() {
                return Some(Answer::Found(own));
            }
            let mut everything = Vec::new();
            for statement in children(file.root()) {
                if statement.kind() != "export_statement" {
                    continue;
                }
                let module = file.module_of(statement);
                let clause = children(statement)
                    .into_iter()
                    .find(|n| matches!(n.kind(), "export_clause" | "namespace_export"));
                let Some(clause) = clause else {
                    everything.extend(module);
                    continue;
                };
                if clause.kind() == "namespace_export" {
                    if children(clause).pop().is_some_and(|n| file.text(n) == name) {
                        return Some(Answer::Unknown);
                    }
                    continue;
                }
                for item in children(clause) {
                    let original = item.child_by_field_name("name")?;
                    let alias = item.child_by_field_name("alias").unwrap_or(original);
                    if file.text(alias) != name {
                        continue;
                    }
                    let original = file.text(original);
                    let import = match module {
                        Some(module) if original == "default" => Import::Default(module),
                        Some(module) => Import::Name(module, original),
                        None => match file.imports.get(&original) {
                            Some(import) => import.clone(),
                            None => return Some(self.exported(file, &original)),
                        },
                    };
                    return Some(self.imported(file, &import));
                }
            }
            for module in everything {
                if let Some(next) = self.project.module(file, &module)
                    && let Answer::Found(found) = self.exported(&next, name)
                {
                    return Some(Answer::Found(found));
                }
            }
            None
        });
        found.unwrap_or(Answer::Unknown)
    }

    /// Lo que trae un `import`.
    pub fn imported(&self, file: &Arc<File>, import: &Import) -> Answer {
        let (module, name) = match import {
            Import::Name(module, name) => (module, Some(name)),
            Import::Default(module) => (module, None),
            Import::Module(_) | Import::Alias(_) => return Answer::Unknown,
        };
        let Some(target) = self.project.module(file, module) else {
            return Answer::Library(module.clone());
        };
        match name {
            Some(name) => self.exported(&target, name),
            None => self.default_export(&target),
        }
    }

    fn default_export(&self, file: &Arc<File>) -> Answer {
        for statement in children(file.root()) {
            if statement.kind() != "export_statement" || !has_token(statement, "default") {
                continue;
            }
            if let Some(declaration) = statement.child_by_field_name("declaration") {
                let Some(name) = declaration.child_by_field_name("name") else {
                    return Answer::Unknown;
                };
                return self.find(file, name);
            }
            return match statement.child_by_field_name("value") {
                Some(value) if value.kind() == "identifier" => self.find(file, value),
                _ => Answer::Unknown,
            };
        }
        self.exported(file, "default")
    }

    /// Entre declaraciones iguales de varios proyectos, la más cercana. Las
    /// partes de una clase parcial van todas.
    pub fn nearest(&self, from: &File, found: Vec<Declared>) -> Vec<Declared> {
        let is_partial = |d: &Declared| {
            let node = d.file.declaration(&d.get().range);
            node.is_some_and(|n| has_token(n, "partial"))
        };
        if found.len() < 2 || found.iter().all(is_partial) {
            return found;
        }
        let path = |file: &File| {
            let path = file.path.as_deref();
            path.map_or_else(String::new, |p| p.to_string_lossy().into_owned())
        };
        let here = path(from);
        let near = |d: &Declared| common(&path(&d.file), &here);
        let best = found.iter().map(near).max();
        found
            .into_iter()
            .filter(|d| Some(near(d)) == best)
            .collect()
    }
}

/// Tipo que contiene a un símbolo. Las propiedades declaradas en el constructor
/// son de la clase.
pub(super) fn owner(file: &File, index: usize) -> Option<usize> {
    let symbol = &file.symbols[index];
    let parent = symbol.parent?;
    let is_declared_in_constructor =
        symbol.role == Role::Member && file.symbols[parent].role == Role::Constructor;
    let parent = if is_declared_in_constructor {
        file.symbols[parent].parent?
    } else {
        parent
    };
    (file.symbols[parent].role == Role::Type).then_some(parent)
}

fn is_object_member(name: &str) -> bool {
    matches!(
        name,
        "ToString" | "Equals" | "GetHashCode" | "GetType" | "ReferenceEquals" | "MemberwiseClone"
    )
}

fn shape_members(file: &Arc<File>, range: &Range<usize>, bound: &Bound, name: &str) -> Vec<Found> {
    let Some(node) = file.node(range) else {
        return Vec::new();
    };
    if node.kind() == "anonymous_object_creation_expression" {
        return anonymous_member(file, node, bound, name);
    }
    let mut found = Vec::new();
    for member in children(node) {
        let own = match member.kind() {
            "pair" => member.child_by_field_name("key"),
            "shorthand_property_identifier" => Some(member),
            _ => member.child_by_field_name("name"),
        };
        if let Some(own) = own.filter(|n| file.text(*n).trim_matches(['"', '\'']) == name) {
            found.push(Found {
                file: file.clone(),
                start: span(own).start,
                range: span(member),
                role: if member.kind().starts_with("method") {
                    Role::Function
                } else {
                    Role::Member
                },
                owner: None,
                bound: bound.clone(),
            });
        }
    }
    found
}

/// Miembro de `new { A = b.C, d.E, f }`.
fn anonymous_member(file: &Arc<File>, node: Node, bound: &Bound, name: &str) -> Vec<Found> {
    let mut cursor = node.walk();
    let parts: Vec<Node> = node.children(&mut cursor).collect();
    let mut found = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let is_value = index > 0 && parts[index - 1].kind() == "=";
        if !part.is_named() || is_value {
            continue;
        }
        if let Some(own) = last_name(*part).filter(|n| file.text(*n) == name) {
            found.push(Found {
                file: file.clone(),
                start: span(own).start,
                range: span(*part),
                role: Role::Member,
                owner: None,
                bound: bound.clone(),
            });
        }
    }
    found
}

/// Último nombre de `a.b.C`.
pub(super) fn last_name(node: Node) -> Option<Node> {
    if is_name(node) {
        return Some(node);
    }
    let next = node
        .child_by_field_name("property")
        .or_else(|| node.child_by_field_name("name"));
    match next {
        Some(next) => last_name(next),
        None => children(node).into_iter().find(|n| is_name(*n)),
    }
}

pub(super) fn type_parameter_names(file: &File, node: Node) -> Vec<String> {
    let lists = children(node).into_iter();
    let list = lists
        .into_iter()
        .find(|n| matches!(n.kind(), "type_parameter_list" | "type_parameters"));
    let names = list.map(children).unwrap_or_default().into_iter();
    names
        .filter_map(|p| Some(file.text(p.child_by_field_name("name")?)))
        .collect()
}

fn is_rest(parameter: Node) -> bool {
    let pattern = parameter.child_by_field_name("pattern");
    pattern.is_some_and(|p| p.kind() == "rest_pattern")
}

/// Parámetros de cualquier declaración con parámetros.
pub(super) fn parameter_nodes(node: Node) -> Vec<Node> {
    if let Some(only) = node.child_by_field_name("parameter") {
        return vec![only];
    }
    let list = node.child_by_field_name("parameters").or_else(|| {
        let mut parts = children(node).into_iter();
        parts.find(|n| n.kind() == "parameter_list")
    });
    let Some(list) = list else {
        return Vec::new();
    };
    if list.kind() == "implicit_parameter" {
        return vec![list];
    }
    let is_parameter = |n: &Node| n.kind().ends_with("parameter");
    let mut found: Vec<Node> = children(list).into_iter().filter(is_parameter).collect();
    // El `this` de una extensión no se escribe en la llamada.
    if found
        .first()
        .is_some_and(|p| p.kind() == "parameter" && is_extended(*p))
    {
        found.remove(0);
    }
    found
}

fn first_return(body: Node) -> Option<Node> {
    let mut pending = vec![body];
    while let Some(node) = pending.pop() {
        if node.kind() == "return_statement"
            && let Some(value) = children(node).pop()
            && !matches!(value.kind(), "null_literal" | "null" | "undefined")
        {
            return Some(value);
        }
        let is_function = node != body
            && (node.kind().contains("function")
                || node.kind().contains("lambda")
                || node.kind() == "method_definition");
        if !is_function {
            pending.extend(children(node).into_iter().rev());
        }
    }
    None
}

pub(super) fn unify(wanted: &Type, given: &Type, names: &[String], bound: &mut Bound) {
    match (wanted, given) {
        (Type::Named(w), _) if w.args.is_empty() && names.contains(&w.name) => {
            if bound.iter().all(|(name, _)| *name != w.name) {
                bound.push((w.name.clone(), given.clone()));
            }
        }
        (Type::Named(w), Type::Named(g)) if w.args.len() == g.args.len() => {
            for (w, g) in w.args.iter().zip(&g.args) {
                unify(w, g, names, bound);
            }
        }
        (Type::Named(w), Type::Array(item)) if w.args.len() == 1 => {
            unify(&w.args[0], item, names, bound);
        }
        (Type::Array(w), Type::Array(g)) => unify(w, g, names, bound),
        (Type::Array(w), Type::Named(g)) if g.args.len() == 1 => {
            unify(w, &g.args[0], names, bound);
        }
        (Type::AnyOf(types), _) => {
            for w in types {
                unify(w, given, names, bound);
            }
        }
        _ => {}
    }
}
