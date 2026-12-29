//! Nombres y tipos de C#.

use std::sync::Arc;

use tree_sitter::Node;

use super::project::{Declared, File, Import, children};
use super::resolve::{
    Answer, Bound, Found, Named, Resolver, Type, above, has_token, is_extended, is_field,
    last_name, library, parameter_nodes, substitute, type_parameter_names, unify, whole_name,
};
use super::{Role, span};

/// Llamada en la que un nombre es la función.
struct Call<'t> {
    args: Option<Node<'t>>,
    explicit: Vec<Type>,
}

impl Resolver<'_, '_> {
    /// Tipos con ese nombre que se ven desde una posición.
    pub fn visible_types(
        &self,
        file: &Arc<File>,
        at: usize,
        name: &str,
        arity: usize,
    ) -> Vec<Declared> {
        if arity == 0
            && let Some(Import::Alias(range)) = file.imports.get(name)
            && !range.contains(&at)
            && let Some(Type::Named(target)) = file.node(range).and_then(|n| self.written(file, n))
        {
            return self.declared(&target);
        }
        let types = self.project.types(name);
        if types.is_empty() {
            return Vec::new();
        }
        let here = namespace(file, at);
        let score = |d: &Declared| {
            let symbol = d.get();
            let outer = symbol.parent.map(|p| &d.file.symbols[p]);
            if let Some(outer) = outer.filter(|o| o.role == Role::Type) {
                // Un tipo anidado se ve sin calificar desde el que lo contiene.
                let inside = self
                    .enclosing(file, at)
                    .iter()
                    .any(|e| e.get().name == outer.name);
                return if inside { 1000 } else { 1 };
            }
            let space = namespace(&d.file, symbol.start);
            if here == space || here.starts_with(&format!("{space}.")) {
                // El más cercano tapa a los demás.
                return 100 + space.len();
            }
            if space.is_empty() {
                return 50;
            }
            let uses = |names: &[String]| {
                names.iter().any(|u| {
                    let relative = space.strip_suffix(u.as_str());
                    relative.is_some_and(|r| r.is_empty() || r.ends_with('.'))
                })
            };
            let used = uses(&file.usings) || uses(self.project.global_usings());
            if used { 40 } else { 0 }
        };
        let same = types
            .iter()
            .filter(|d| self.type_parameters(d).len() == arity);
        let ranked: Vec<(usize, &Declared)> = same.map(|d| (score(d), d)).collect();
        let best = ranked.iter().map(|r| r.0).max();
        let found = ranked.into_iter().filter(|r| Some(r.0) == best);
        self.nearest(file, found.map(|r| r.1.clone()).collect())
    }

    fn type_answer(&self, file: &Arc<File>, at: usize, name: &str, arity: usize) -> Answer {
        let types = self.visible_types(file, at, name, arity);
        if types.is_empty() {
            return Answer::Unknown;
        }
        let found = types.iter();
        Answer::Found(
            found
                .map(|d| self.found(&d.file, d.symbol, Vec::new()))
                .collect(),
        )
    }

    fn call_of<'t>(&self, file: &Arc<File>, outer: Node<'t>) -> Call<'t> {
        let mut callee = outer;
        if let Some(parent) = outer.parent()
            && matches!(
                parent.kind(),
                "member_access_expression" | "member_binding_expression"
            )
        {
            callee = parent;
        }
        let call = callee
            .parent()
            .filter(|p| p.kind() == "invocation_expression" && is_field(callee, *p, "function"));
        let types = children(outer).into_iter();
        let types = types.filter(|n| n.kind() == "type_argument_list");
        let explicit = types
            .flat_map(children)
            .filter_map(|n| self.written(file, n));
        Call {
            args: call.and_then(|c| c.child_by_field_name("arguments")),
            explicit: explicit.collect(),
        }
    }

    /// Tipo de lo que hay delante del punto.
    fn receiver(&self, file: &Arc<File>, access: Node) -> Option<Type> {
        if access.kind() == "member_access_expression" {
            return self.infer(file, access.child_by_field_name("expression")?);
        }
        // En `a?.B`, B es de `a`.
        self.infer(file, conditional_owner(access)?)
    }

    pub fn find_csharp(&self, file: &Arc<File>, node: Node) -> Answer {
        let outer = whole_name(node);
        let name = file.text(node);
        let at = span(node).start;
        let Some(parent) = outer.parent() else {
            return Answer::Unknown;
        };
        let call = self.call_of(file, outer);
        let choose = |answer: Answer| match answer {
            Answer::Found(found) => Answer::Found(self.choose(found, file, call.args)),
            other => other,
        };
        let in_type = |ty: Option<Type>| match ty {
            Some(ty) => self.members(&ty, &name),
            None => Answer::Unknown,
        };
        match parent.kind() {
            "member_access_expression" if is_field(outer, parent, "name") => {
                let ty = self.receiver(file, parent);
                let known = in_type(ty.clone());
                if let Answer::Found(_) = known {
                    return choose(known);
                }
                let extensions = self.extensions(&name, ty.as_ref());
                if !extensions.is_empty() {
                    return choose(Answer::Found(extensions));
                }
                known.or_else(|| {
                    // `Espacio.De.Nombres.Tipo`
                    let path = parent.child_by_field_name("expression");
                    match path.map(|p| file.text(p)) {
                        Some(path) if self.is_namespace(file, at, &name, &path) => {
                            self.type_answer(file, at, &name, call.explicit.len())
                        }
                        _ => Answer::Unknown,
                    }
                })
            }
            "member_binding_expression" => {
                let ty = self.receiver(file, parent);
                let known = in_type(ty.clone());
                if let Answer::Found(_) = known {
                    return choose(known);
                }
                let extensions = self.extensions(&name, ty.as_ref());
                if extensions.is_empty() {
                    known
                } else {
                    choose(Answer::Found(extensions))
                }
            }
            "qualified_name" | "alias_qualified_name" if is_field(outer, parent, "name") => {
                // En un patrón, `Estado.Nuevo` parece un nombre calificado.
                let qualifier = parent.child_by_field_name("qualifier");
                let ty = qualifier.and_then(|q| self.written(file, q));
                let member = match ty {
                    Some(ty) => Answer::or_else(self.members(&ty, &name), || Answer::Unknown),
                    None => Answer::Unknown,
                };
                match member {
                    Answer::Found(_) => member,
                    _ => self.type_answer(file, at, &name, call.explicit.len()),
                }
            }
            "assignment_expression"
                if is_field(outer, parent, "left")
                    && parent
                        .parent()
                        .is_some_and(|p| p.kind() == "initializer_expression") =>
            {
                let created = parent.parent().and_then(|p| self.created(file, p));
                in_type(created).or_else(|| self.plain_name(file, outer, node, &call))
            }
            "with_initializer" if parent.named_child(0) == Some(outer) => {
                let source = parent.parent().and_then(|p| p.named_child(0));
                in_type(source.and_then(|s| self.infer(file, s)))
            }
            "subpattern" if parent.named_child(0) == Some(outer) && has_token(parent, ":") => {
                in_type(self.matched(file, parent))
            }
            "argument" if is_field(outer, parent, "name") => {
                let callee = self.callee(file, parent, false);
                let parameter = callee.first().and_then(|f| {
                    let own = self.parameters(f).into_iter();
                    let mut names = own.filter_map(|p| p.child_by_field_name("name"));
                    let name = names.find(|n| f.file.text(*n) == name)?;
                    Some(self.find(&f.file, name))
                });
                parameter.unwrap_or(Answer::Unknown)
            }
            "attribute" => {
                let long = format!("{name}Attribute");
                self.type_answer(file, at, &long, call.explicit.len())
                    .or_else(|| self.type_answer(file, at, &name, call.explicit.len()))
                    .or_else(|| Answer::Library(name.clone()))
            }
            // `new { Nombre = … }` declara su propio miembro.
            "anonymous_object_creation_expression"
                if outer.next_sibling().is_some_and(|n| n.kind() == "=") =>
            {
                Answer::Found(vec![Found {
                    file: file.clone(),
                    start: at,
                    range: span(outer),
                    role: Role::Member,
                    owner: None,
                    bound: Vec::new(),
                }])
            }
            _ => self.plain_name(file, outer, node, &call),
        }
    }

    /// Propiedad a la que `value` da su nuevo valor.
    fn assigned_property(&self, file: &Arc<File>, node: Node) -> Option<Found> {
        above(node).find(|n| n.kind() == "accessor_declaration")?;
        let property = above(node).find(|n| n.kind() == "property_declaration")?;
        let start = span(property.child_by_field_name("name")?).start;
        let index = file.symbols.iter().position(|s| s.start == start)?;
        Some(self.found(file, index, Vec::new()))
    }

    /// Un nombre sin nada delante.
    fn plain_name(&self, file: &Arc<File>, outer: Node, node: Node, call: &Call) -> Answer {
        let name = file.text(node);
        let at = span(node).start;
        let types = || self.type_answer(file, at, &name, call.explicit.len());
        if is_type_position(outer) {
            if let Some(parameter) = type_parameter(file, node, &name) {
                return parameter;
            }
            return types().or_else(|| Answer::Library(name.clone()));
        }
        let mut primary = None;
        if let Some(local) = self.local(file, &name, at) {
            let symbols = &file.symbols;
            let symbol = symbols.iter().find(|s| s.start == local.start);
            let is_primary = symbol.is_some_and(|s| super::is_class_wide(symbols, s));
            // Dentro de un método, un miembro tapa al parámetro de la clase.
            let in_body = above(node)
                .take_while(|n| n.kind() != "declaration_list")
                .any(|n| {
                    matches!(
                        n.kind(),
                        "method_declaration" | "accessor_list" | "arrow_expression_clause"
                    )
                });
            if !(is_primary && in_body) {
                return Answer::Found(vec![local]);
            }
            primary = Some(local);
        }
        if name == "value"
            && let Some(property) = self.assigned_property(file, node)
        {
            return Answer::Found(vec![property]);
        }
        let mut from_library = None;
        for declared in self.enclosing(file, at) {
            match self.members(&self.itself(&declared), &name) {
                Answer::Found(found) => {
                    let found = self.choose(found, file, call.args);
                    // `Estado.Pagado` dentro de una clase con una propiedad
                    // `Estado` de ese mismo tipo.
                    if let Some(ty) = self.shared_name(file, outer, &found, &name) {
                        return ty;
                    }
                    return Answer::Found(found);
                }
                Answer::Library(name) => from_library = Some(name),
                Answer::Unknown => {}
            }
        }
        if let Some(primary) = primary {
            return Answer::Found(vec![primary]);
        }
        // Un programa sin clase declara sus variables en el propio archivo.
        let is_top = |s: &super::Symbol| {
            s.name == name
                && s.scope.is_none()
                && s.parent.is_none()
                && matches!(s.role, Role::Variable | Role::Function)
        };
        if let Some(index) = file.symbols.iter().position(is_top) {
            return Answer::Found(vec![self.found(file, index, Vec::new())]);
        }
        for name_space in &file.usings {
            // `using static Tipo;` se escribe como un espacio de nombres más.
            let last = name_space.rsplit('.').next().unwrap_or_default();
            if file.source.text.is_empty() || self.project.types(last).is_empty() {
                continue;
            }
            let owner = Type::Named(Named {
                name: last.to_owned(),
                args: Vec::new(),
                place: Some((file.clone(), 0)),
            });
            if let Answer::Found(found) = self.members(&owner, &name) {
                return Answer::Found(self.choose(found, file, call.args));
            }
        }
        let ty = types();
        if let (Some(library), Answer::Found(found)) = (&from_library, &ty)
            && let Some(access) = outer.parent()
            && access.kind() == "member_access_expression"
            && is_field(outer, access, "expression")
            && let Some(member) = access.child_by_field_name("name").and_then(last_name)
            && let Some(class) = found.first().and_then(|f| self.type_of(f))
            && !matches!(self.members(&class, &file.text(member)), Answer::Found(_))
        {
            // `User.Identity` en un controlador no es la clase `User` propia.
            return Answer::Library(library.clone());
        }
        ty.or_else(|| from_library.map_or(Answer::Unknown, Answer::Library))
    }

    fn shared_name(
        &self,
        file: &Arc<File>,
        outer: Node,
        found: &[Found],
        name: &str,
    ) -> Option<Answer> {
        let access = outer.parent()?;
        let member = found.first().filter(|f| f.role == Role::Member)?;
        if access.kind() != "member_access_expression" || !is_field(outer, access, "expression") {
            return None;
        }
        let ty = self.type_of(member)?;
        if !matches!(&ty, Type::Named(n) if n.name == name) {
            return None;
        }
        let accessed = last_name(access.child_by_field_name("name")?)?;
        let accessed = self.members(&ty, &file.text(accessed)).found();
        let node = accessed.first()?.node()?;
        let is_static = node.kind() == "enum_member_declaration"
            || has_token(node, "static")
            || has_token(node, "const")
            || above(node)
                .take(2)
                .any(|n| n.kind() == "field_declaration" && has_token(n, "static"));
        let answer = is_static.then(|| self.type_answer(file, span(outer).start, name, 0))?;
        matches!(answer, Answer::Found(_)).then_some(answer)
    }

    /// `path` es el espacio de nombres de un tipo con ese nombre.
    fn is_namespace(&self, file: &Arc<File>, at: usize, name: &str, path: &str) -> bool {
        let here = namespace(file, at);
        self.project.types(name).iter().any(|d| {
            let space = namespace(&d.file, d.get().start);
            space == path || space.ends_with(&format!(".{path}")) && !here.is_empty()
        })
    }

    /// Métodos de extensión para un tipo, o para cualquiera si no se conoce.
    fn extensions(&self, name: &str, owner: Option<&Type>) -> Vec<Found> {
        let (call, generic) = (format!(" {name}("), format!(" {name}<"));
        let files = self
            .project
            .containing(&[&[&call, "(this "], &[&generic, "(this "]]);
        let mut found = Vec::new();
        for file in files {
            for (index, symbol) in file.symbols.iter().enumerate() {
                if symbol.name != name || symbol.role != Role::Function {
                    continue;
                }
                let Some(first) = file
                    .declaration(&symbol.range)
                    .and_then(|n| n.child_by_field_name("parameters"))
                    .and_then(|list| list.named_child(0))
                    .filter(|p| is_extended(*p))
                else {
                    continue;
                };
                let mut candidate = self.found(&file, index, Vec::new());
                let wanted = first.child_by_field_name("type");
                let wanted = wanted.and_then(|t| self.written(&file, t));
                if let (Some(wanted), Some(owner)) = (wanted, owner) {
                    if !self.accepts(&wanted, owner) {
                        continue;
                    }
                    let node = file.declaration(&symbol.range);
                    let names = node.map(|n| type_parameter_names(&file, n));
                    let mut bound = Bound::new();
                    unify(&wanted, owner, &names.unwrap_or_default(), &mut bound);
                    candidate.bound = bound;
                }
                found.push(candidate);
            }
        }
        found
    }

    fn accepts(&self, wanted: &Type, given: &Type) -> bool {
        let (Type::Named(wanted), Type::Named(given)) = (wanted, given) else {
            return true;
        };
        let targets = self.declared(wanted);
        let own = self.declared(given);
        if targets.is_empty() {
            // De una biblioteca o un parámetro de tipo: no se puede saber.
            return true;
        }
        let family: Vec<_> = own.iter().flat_map(|d| self.family(d)).collect();
        targets
            .iter()
            .any(|t| family.contains(&(t.file.id, t.get().start)))
    }

    /// Tipo del objeto que rellena un inicializador entre llaves.
    fn created(&self, file: &Arc<File>, initializer: Node) -> Option<Type> {
        let parent = initializer.parent()?;
        match parent.kind() {
            "object_creation_expression" => self.written(file, parent.child_by_field_name("type")?),
            "implicit_object_creation_expression" => self.expected_csharp(file, parent),
            // `Direccion = { Calle = "" }`
            "assignment_expression" => self.infer(file, parent.child_by_field_name("left")?),
            _ => None,
        }
    }

    /// Tipo que examina un patrón como `{ Estado: … }`.
    fn matched(&self, file: &Arc<File>, subpattern: Node) -> Option<Type> {
        let pattern = above(subpattern).find(|n| n.kind() == "recursive_pattern")?;
        if let Some(ty) = pattern.child_by_field_name("type") {
            return self.written(file, ty);
        }
        for node in above(pattern) {
            match node.kind() {
                "is_pattern_expression" => {
                    return self.infer(file, node.child_by_field_name("expression")?);
                }
                "subpattern" => return self.infer(file, node.named_child(0)?),
                "switch_expression" | "switch_statement" => {
                    let value = node.child_by_field_name("value");
                    return self.infer(file, value.or_else(|| node.named_child(0))?);
                }
                "negated_pattern"
                | "parenthesized_pattern"
                | "and_pattern"
                | "or_pattern"
                | "switch_expression_arm"
                | "switch_section"
                | "switch_body" => {}
                _ => return None,
            }
        }
        None
    }

    /// Métodos o constructores a los que se pasa un argumento.
    fn callee(&self, file: &Arc<File>, argument: Node, lambdas: bool) -> Vec<Found> {
        let Some(list) = argument.parent() else {
            return Vec::new();
        };
        let Some(call) = list.parent() else {
            return Vec::new();
        };
        let args = children(list);
        if call.kind() == "invocation_expression" {
            let name = call.child_by_field_name("function").and_then(called_name);
            let Some(name) = name else {
                return Vec::new();
            };
            let explicit = self.call_of(file, whole_name(name)).explicit;
            let mut found = self.find(file, name).found();
            for f in &mut found {
                self.bind_call(f, file, explicit.clone(), &args, lambdas);
            }
            return found;
        }
        let ty = match call.kind() {
            "object_creation_expression" => call
                .child_by_field_name("type")
                .and_then(|t| self.written(file, t)),
            "implicit_object_creation_expression" => self.expected_csharp(file, call),
            "primary_constructor_base_type" | "base_list" => {
                children(call).first().and_then(|t| self.written(file, *t))
            }
            _ => None,
        };
        let Some(Type::Named(named)) = ty else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for declared in self.declared(&named) {
            let names = self.type_parameters(&declared).into_iter();
            let bound: Bound = names.zip(named.args.iter().cloned()).collect();
            let file = &declared.file;
            let node = file.declaration(&declared.get().range);
            if node.is_some_and(|n| !parameter_nodes(n).is_empty()) {
                found.push(self.found(file, declared.symbol, bound.clone()));
            }
            let symbols = file.symbols.iter().enumerate();
            let constructors = symbols
                .filter(|(_, s)| s.role == Role::Constructor && s.parent == Some(declared.symbol));
            found.extend(constructors.map(|(i, _)| self.found(file, i, bound.clone())));
        }
        self.choose(found, file, Some(list))
    }

    fn argument_type(&self, file: &Arc<File>, argument: Node, lambdas: bool) -> Option<Type> {
        let list = argument.parent()?;
        let index = children(list).iter().position(|a| *a == argument)?;
        let name = argument.child_by_field_name("name").map(|n| file.text(n));
        let found = self.callee(file, argument, lambdas);
        if let Some(found) = found.first() {
            return self.parameter_type(found, index, name.as_deref());
        }
        // `lista.Add(new() { … })`
        let callee = list.parent()?.child_by_field_name("function")?;
        let method = file.text(called_name(callee)?);
        let is_lambda = children(argument)
            .last()
            .is_some_and(|v| v.kind() == "lambda_expression");
        if is_lambda || !matches!(method.as_str(), "Add" | "Append" | "Insert" | "Enqueue") {
            return None;
        }
        self.element(&self.receiver(file, callee)?)
    }

    /// Tipo que pide el sitio donde está una expresión.
    fn expected_csharp(&self, file: &Arc<File>, node: Node) -> Option<Type> {
        self.limited(|| {
            let parent = node.parent()?;
            let up = || self.expected_csharp(file, parent);
            match parent.kind() {
                "argument" => self.argument_type(file, parent, false),
                "variable_declarator" => {
                    self.written(file, parent.parent()?.child_by_field_name("type")?)
                }
                "property_declaration" => self.written(file, parent.child_by_field_name("type")?),
                "assignment_expression" if is_field(node, parent, "right") => {
                    self.infer(file, parent.child_by_field_name("left")?)
                }
                "binary_expression" => self.infer(file, parent.child_by_field_name("left")?),
                "parenthesized_expression"
                | "conditional_expression"
                | "equals_value_clause"
                | "postfix_unary_expression" => up(),
                "initializer_expression" => {
                    let creation = parent.parent()?;
                    self.element(&self.infer(file, creation)?)
                }
                "collection_expression" | "collection_element" | "expression_element" => {
                    let outer = self.expected_csharp(file, parent)?;
                    self.element(&outer).or(Some(outer))
                }
                "arrow_expression_clause" | "return_statement" => {
                    let holder = above(parent).find(|n| {
                        n.child_by_field_name("returns").is_some()
                            || matches!(
                                n.kind(),
                                "property_declaration"
                                    | "local_function_statement"
                                    | "lambda_expression"
                            )
                    })?;
                    let ty = holder.child_by_field_name("returns");
                    let ty = ty.or_else(|| holder.child_by_field_name("type"))?;
                    let ty = self.written(file, ty)?;
                    Some(if has_token(holder, "async") {
                        self.awaited(ty)
                    } else {
                        ty
                    })
                }
                _ => None,
            }
        })
    }

    /// Tipo de un parámetro de una función anónima.
    fn lambda_parameter(&self, file: &Arc<File>, parameter: Node) -> Option<Type> {
        let lambda = above(parameter).find(|n| n.kind() == "lambda_expression")?;
        let start = span(parameter).start;
        let own = parameter_nodes(lambda);
        let index = own.iter().position(|p| span(*p).start == start)?;
        let parent = lambda.parent()?;
        if parent.kind() != "argument" {
            return self.callback_parameter(&self.expected_csharp(file, lambda)?, index);
        }
        if let Some(ty) = self.argument_type(file, parent, false) {
            return self.callback_parameter(&ty, index);
        }
        let call = parent.parent()?.parent()?;
        let callee = call.child_by_field_name("function")?;
        let name = called_name(callee)?;
        let method = file.text(name);
        let explicit = self.call_of(file, whole_name(name)).explicit;
        let access = whole_name(name).parent()?;
        let owner = if matches!(
            access.kind(),
            "member_access_expression" | "member_binding_expression"
        ) {
            if method == "ThenInclude" {
                return self.included(file, access);
            }
            self.receiver(file, access)?
        } else {
            // `RuleFor(x => …)` en una clase que hereda de `Validador<T>`.
            let class = self.enclosing(file, start).into_iter().next()?;
            let mut bases = self.bases(&class).into_iter();
            bases.find(|b| matches!(b, Type::Named(n) if n.args.len() == 1))?
        };
        super::library::callback_parameter(self, &owner, &method, &explicit, index)
    }

    /// Lo que incluyó el `Include` anterior.
    fn included(&self, file: &Arc<File>, access: Node) -> Option<Type> {
        let before = access.child_by_field_name("expression")?;
        let args = children(before.child_by_field_name("arguments")?);
        let lambda = children(*args.first()?).pop()?;
        let result = self.lambda_result(file, lambda)?;
        Some(self.element(&result).unwrap_or(result))
    }

    pub fn infer_csharp(&self, file: &Arc<File>, node: Node) -> Option<Type> {
        let field = |name| node.child_by_field_name(name);
        let first = || children(node).first().copied();
        match node.kind() {
            "this" | "this_expression" => {
                let class = self.enclosing(file, span(node).start).into_iter().next()?;
                Some(self.itself(&class))
            }
            "base" | "base_expression" => {
                let class = self.enclosing(file, span(node).start).into_iter().next()?;
                self.base_class(&class)
            }
            "identifier"
            | "generic_name"
            | "qualified_name"
            | "member_access_expression"
            | "member_binding_expression" => {
                let name = called_name(node)?;
                match self.find(file, name) {
                    Answer::Found(found) => self.value_of(file, name, found.first()?),
                    Answer::Library(_) | Answer::Unknown
                        if matches!(
                            node.kind(),
                            "member_access_expression" | "member_binding_expression"
                        ) =>
                    {
                        let owner = self.receiver(file, node)?;
                        super::library::property(self, &owner, &file.text(name))
                    }
                    Answer::Unknown => {
                        // `Task`, `Guid`… se usan como tipos.
                        let text = file.text(name);
                        let is_type = text.starts_with(char::is_uppercase);
                        is_type.then(|| library(&text, Vec::new()))
                    }
                    Answer::Library(_) => None,
                }
            }
            "conditional_access_expression" => {
                let next = children(node).pop()?;
                self.infer(file, next)
            }
            "element_access_expression" => self.indexed(&self.infer(file, field("expression")?)?),
            "element_binding_expression" => {
                self.indexed(&self.infer(file, conditional_owner(node)?)?)
            }
            "invocation_expression" => self.invoked(file, node),
            "object_creation_expression" => self.written(file, field("type")?),
            "implicit_object_creation_expression" => self.expected_csharp(file, node),
            "await_expression" => Some(self.awaited(self.infer(file, first()?)?)),
            "parenthesized_expression"
            | "postfix_unary_expression"
            | "with_expression"
            | "ref_expression"
            | "checked_expression" => self.infer(file, first()?),
            "cast_expression" | "default_expression" => self.written(file, field("type")?),
            "as_expression" => self.written(file, field("right")?),
            "conditional_expression" => {
                let one = field("consequence").and_then(|n| self.infer(file, n));
                one.or_else(|| self.infer(file, field("alternative")?))
            }
            "assignment_expression" => self.infer(file, field("left")?),
            "binary_expression" => {
                let operator = field("operator").map(|o| file.text(o));
                match operator.as_deref()? {
                    "??" => {
                        let one = field("left").and_then(|n| self.infer(file, n));
                        one.or_else(|| self.infer(file, field("right")?))
                    }
                    "+" | "-" | "*" | "/" | "%" => self.infer(file, field("left")?),
                    _ => Some(library("bool", Vec::new())),
                }
            }
            "anonymous_object_creation_expression" => {
                Some(Type::Shape(file.clone(), span(node), Vec::new()))
            }
            "array_creation_expression" => self.written(file, field("type")?),
            "implicit_array_creation_expression" => {
                let items = children(node).pop()?;
                let item = self.infer(file, *children(items).first()?)?;
                Some(Type::Array(Box::new(item)))
            }
            "query_expression" => {
                let mut clauses = children(node).into_iter();
                let select = clauses.find(|c| c.kind() == "select_clause")?;
                let item = self.infer(file, children(select).pop()?)?;
                Some(Type::Array(Box::new(item)))
            }
            "switch_expression" => {
                let mut pending = vec![node];
                while let Some(next) = pending.pop() {
                    if next.kind() == "switch_expression_arm" {
                        let value = children(next).pop()?;
                        if let Some(ty) = self.infer(file, value) {
                            return Some(ty);
                        }
                        continue;
                    }
                    pending.extend(children(next).into_iter().rev());
                }
                None
            }
            "lambda_expression" => Some(Type::Function(Box::new(self.lambda_result(file, node)?))),
            "predefined_type" => self.written(file, node),
            "string_literal"
            | "interpolated_string_expression"
            | "verbatim_string_literal"
            | "raw_string_literal" => Some(library("string", Vec::new())),
            "integer_literal" => Some(library("int", Vec::new())),
            "boolean_literal" => Some(library("bool", Vec::new())),
            "real_literal" => Some(library("double", Vec::new())),
            "character_literal" => Some(library("char", Vec::new())),
            _ => None,
        }
    }

    /// Valor de un nombre: si es un tipo, el propio tipo.
    fn value_of(&self, file: &Arc<File>, name: Node, found: &Found) -> Option<Type> {
        if found.role == Role::Type {
            let args = self.call_of(file, whole_name(name)).explicit;
            return Some(self.named(&found.file, last_name(found.node()?)?, args));
        }
        self.type_of(found)
    }

    /// Tipo de `a` en `var (a, b) = …`.
    fn tuple_part(&self, file: &Arc<File>, node: Node) -> Option<Type> {
        let list = node.parent()?;
        let index = children(list).iter().position(|n| *n == node)?;
        let whole = above(list).find_map(|n| match n.kind() {
            "variable_declarator" => children(n).pop().filter(|v| *v != list),
            "assignment_expression" => n.child_by_field_name("right"),
            _ => None,
        })?;
        let Type::Shape(from, range, bound) = self.infer(file, whole)? else {
            return None;
        };
        let part = *children(from.node(&range)?).get(index)?;
        let ty = self.written(&from, part.child_by_field_name("type")?)?;
        Some(substitute(ty, &bound))
    }

    fn indexed(&self, ty: &Type) -> Option<Type> {
        match ty {
            Type::Named(named) if named.args.len() == 2 => named.args.last().cloned(),
            _ => self.element(ty),
        }
    }

    fn invoked(&self, file: &Arc<File>, call: Node) -> Option<Type> {
        let callee = call.child_by_field_name("function")?;
        let name = called_name(callee)?;
        let args = children(call.child_by_field_name("arguments")?);
        let explicit = self.call_of(file, whole_name(name)).explicit;
        if let Answer::Found(mut found) = self.find(file, name) {
            let one = found.first_mut()?;
            self.bind_call(one, file, explicit, &args, true);
            return self.returned(self.type_of(one)?);
        }
        let owner = match callee.kind() {
            "member_access_expression" | "member_binding_expression" => self.receiver(file, callee),
            _ => None,
        };
        let owner = owner.unwrap_or_else(|| library("", Vec::new()));
        super::library::call(self, file, &owner, &file.text(name), &explicit, &args)
    }

    pub fn type_of_csharp(&self, file: &Arc<File>, node: Node, start: usize) -> Option<Type> {
        let explicit = |node: Node| {
            let ty = node.child_by_field_name("type")?;
            self.written(file, ty)
        };
        match node.kind() {
            "method_declaration" => {
                let result = self.written(file, node.child_by_field_name("returns")?)?;
                Some(Type::Function(Box::new(result)))
            }
            "local_function_statement" => Some(Type::Function(Box::new(explicit(node)?))),
            "variable_declarator" => explicit(node.parent()?).or_else(|| {
                let value = children(node).pop()?;
                (span(value).start != start).then(|| self.infer(file, value))?
            }),
            "foreach_statement" => explicit(node).or_else(|| {
                let list = self.infer(file, node.child_by_field_name("right")?)?;
                self.element(&list)
            }),
            "from_clause" => explicit(node).or_else(|| {
                let list = self.infer(file, children(node).pop()?)?;
                self.element(&list)
            }),
            "declaration_expression" => explicit(node).or_else(|| {
                let argument = node.parent().filter(|p| p.kind() == "argument")?;
                self.argument_type(file, argument, false).or_else(|| {
                    // `diccionario.TryGetValue(clave, out var valor)`
                    let call = argument.parent()?.parent()?;
                    let callee = call.child_by_field_name("function")?;
                    let name = file.text(called_name(callee)?);
                    if name != "TryGetValue" {
                        return None;
                    }
                    self.indexed(&self.receiver(file, callee)?)
                })
            }),
            "declaration_pattern" | "recursive_pattern" => explicit(node).or_else(|| {
                // `is { } x` y `is var x` conservan el tipo examinado.
                let whole = above(node).find(|n| n.kind() == "is_pattern_expression")?;
                self.infer(file, whole.child_by_field_name("expression")?)
            }),
            "parameter" => explicit(node).or_else(|| self.lambda_parameter(file, node)),
            "implicit_parameter" => self.lambda_parameter(file, node),
            "identifier"
                if node
                    .parent()
                    .is_some_and(|p| p.kind() == "anonymous_object_creation_expression") =>
            {
                let value = node.next_sibling().filter(|n| n.kind() == "=");
                self.infer(file, value.and_then(|n| n.next_sibling()).unwrap_or(node))
            }
            "member_access_expression" => self.infer(file, node),
            "identifier" => {
                let parent = node.parent()?;
                if parent.kind() == "parameter_list" {
                    return explicit(parent);
                }
                self.tuple_part(file, node)
            }
            "enum_member_declaration" => {
                let class = self.enclosing(file, start).into_iter().next()?;
                Some(self.itself(&class))
            }
            "class_declaration"
            | "struct_declaration"
            | "interface_declaration"
            | "record_declaration"
            | "enum_declaration"
            | "delegate_declaration" => {
                Some(self.named(file, node.child_by_field_name("name")?, Vec::new()))
            }
            _ => explicit(node),
        }
    }
}

/// Espacio de nombres de una posición.
fn namespace(file: &File, at: usize) -> String {
    let spaces = file.symbols.iter();
    let names: Vec<&str> = spaces
        .filter(|s| s.role == Role::Namespace && s.range.contains(&at))
        .map(|s| s.name.as_str())
        .collect();
    names.join(".")
}

/// En `a?.B`, lo que está antes de la interrogación.
fn conditional_owner(node: Node) -> Option<Node> {
    let mut below = node;
    for parent in above(node) {
        if parent.kind() == "conditional_access_expression" {
            let condition = parent.child_by_field_name("condition")?;
            if condition != below {
                return Some(condition);
            }
        }
        below = parent;
    }
    None
}

/// Nombre final de `a.b.C<T>`.
fn called_name(node: Node) -> Option<Node> {
    match node.kind() {
        "identifier" => Some(node),
        "generic_name" => children(node).first().copied(),
        "member_access_expression" | "member_binding_expression" | "qualified_name" => {
            called_name(node.child_by_field_name("name")?)
        }
        _ => None,
    }
}

/// Aquí solo cabe un tipo.
fn is_type_position(node: Node) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    match parent.kind() {
        "type_argument_list"
        | "base_list"
        | "nullable_type"
        | "array_type"
        | "typeof_expression"
        | "type_parameter_constraint"
        | "type_parameter_constraints_clause"
        | "primary_constructor_base_type"
        | "tuple_element"
        | "using_directive"
        | "explicit_interface_specifier"
        | "ref_type" => !is_field(node, parent, "name"),
        "as_expression" | "is_expression" => is_field(node, parent, "right"),
        "qualified_name" => is_field(node, parent, "qualifier"),
        _ => is_field(node, parent, "type") || is_field(node, parent, "returns"),
    }
}

/// Declaración de un parámetro de tipo, como la T de `Lista<T>`.
fn type_parameter(file: &Arc<File>, node: Node, name: &str) -> Option<Answer> {
    for parent in above(node) {
        for list in children(parent) {
            if list.kind() != "type_parameter_list" {
                continue;
            }
            for parameter in children(list) {
                let own = parameter.child_by_field_name("name")?;
                if file.text(own) == name {
                    return Some(Answer::Found(vec![Found {
                        file: file.clone(),
                        start: span(own).start,
                        range: span(parameter),
                        role: Role::Variable,
                        owner: None,
                        bound: Vec::new(),
                    }]));
                }
            }
        }
    }
    None
}
