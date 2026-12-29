//! Nombres y tipos de TypeScript y JavaScript.

use std::sync::Arc;

use tree_sitter::Node;

use super::project::{File, Import, children};
use super::resolve::{
    Answer, Bound, Found, Resolver, Type, above, has_token, is_field, last_name, library,
    parameter_nodes,
};
use super::{Role, Symbol, span};

impl Resolver<'_, '_> {
    /// Un nombre suelto: variable, algo del módulo o importado.
    pub fn script_name(&self, file: &Arc<File>, name: &str, at: usize, is_type: bool) -> Answer {
        if !is_type && let Some(local) = self.local(file, name, at) {
            return Answer::Found(vec![local]);
        }
        let is_top = |s: &Symbol| {
            let parent = s.parent.map(|p| &file.symbols[p]);
            let visible = match parent {
                None => true,
                Some(p) => p.role == Role::Namespace && p.range.contains(&at),
            };
            s.name == name && s.scope.is_none() && s.role != Role::Member && visible
        };
        let all: Vec<usize> = (0..file.symbols.len())
            .filter(|&i| is_top(&file.symbols[i]))
            .collect();
        // Una variable y un tipo pueden llamarse igual.
        let suits = |i: &&usize| (file.symbols[**i].role == Role::Type) == is_type;
        let mut own: Vec<usize> = all.iter().filter(suits).copied().collect();
        if own.is_empty() {
            own = all;
        }
        if own.is_empty() {
            // Un tipo declarado dentro de una función.
            let symbols = file.symbols.iter().enumerate();
            let inner = symbols.filter(|(_, s)| s.name == name && s.role == Role::Type);
            own = inner.map(|(i, _)| i).collect();
        }
        if !own.is_empty() {
            let found = own.into_iter().map(|i| self.found(file, i, Vec::new()));
            return Answer::Found(found.collect());
        }
        match file.imports.get(name) {
            Some(import) => {
                let answer = self.imported(file, import);
                let Answer::Found(found) = &answer else {
                    return answer;
                };
                let suits = |f: &&Found| (f.role == Role::Type) == is_type;
                let own: Vec<Found> = found.iter().filter(suits).cloned().collect();
                if own.is_empty() {
                    answer
                } else {
                    Answer::Found(own)
                }
            }
            None => Answer::Unknown,
        }
    }

    pub fn find_script(&self, file: &Arc<File>, node: Node) -> Answer {
        let name = file.text(node);
        let at = span(node).start;
        let Some(parent) = node.parent() else {
            return Answer::Unknown;
        };
        let in_type = |ty: Option<Type>| match ty {
            Some(ty) => self.members(&ty, &name),
            None => Answer::Unknown,
        };
        let choose = |answer: Answer, callee: Node| match answer {
            Answer::Found(found) => {
                let call = callee.parent().filter(|p| is_field(callee, *p, "function"));
                let args = call.and_then(|c| c.child_by_field_name("arguments"));
                Answer::Found(self.choose(found, file, args))
            }
            other => other,
        };
        match parent.kind() {
            "member_expression" if is_field(node, parent, "property") => {
                let object = parent.child_by_field_name("object");
                let ty = object.and_then(|o| self.infer(file, o));
                choose(in_type(ty), parent)
            }
            "pair" if is_field(node, parent, "key") => {
                let object = parent.parent();
                let ty = object.and_then(|o| self.expected_script(file, o));
                match in_type(ty) {
                    Answer::Found(found) => Answer::Found(found),
                    _ => Answer::Found(vec![Found {
                        file: file.clone(),
                        start: at,
                        range: span(parent),
                        role: Role::Member,
                        owner: None,
                        bound: Vec::new(),
                    }]),
                }
            }
            "pair_pattern" if is_field(node, parent, "key") => {
                let pattern = parent.parent();
                in_type(pattern.and_then(|p| self.pattern_type(file, p)))
            }
            "import_specifier" => {
                let original = parent.child_by_field_name("name");
                let original = original.map_or(name.clone(), |n| file.text(n));
                let module = above(parent).find_map(|n| file.module_of(n));
                module.map_or(Answer::Unknown, |module| {
                    let import = if original == "default" {
                        Import::Default(module)
                    } else {
                        Import::Name(module, original)
                    };
                    self.imported(file, &import)
                })
            }
            "import_clause" => match above(parent).find_map(|n| file.module_of(n)) {
                Some(module) => self.imported(file, &Import::Default(module)),
                None => Answer::Unknown,
            },
            "namespace_import" | "namespace_export" => Answer::Unknown,
            "export_specifier" => {
                let original = parent.child_by_field_name("name");
                let original = original.map_or(name.clone(), |n| file.text(n));
                match above(parent).take(2).find_map(|n| file.module_of(n)) {
                    Some(module) => self.imported(file, &Import::Name(module, original)),
                    None => self.script_name(file, &original, at, false),
                }
            }
            "nested_type_identifier" if is_field(node, parent, "name") => {
                let module = parent.child_by_field_name("module");
                match module.map(|m| file.text(m)) {
                    Some(module) => match file.imports.get(&module) {
                        Some(Import::Module(path)) => match self.project.module(file, path) {
                            Some(target) => self.exported(&target, &name),
                            None => Answer::Library(module),
                        },
                        _ => self.script_name(file, &name, at, true),
                    },
                    None => Answer::Unknown,
                }
            }
            "jsx_attribute" => in_type(self.component_properties(file, parent)),
            _ if node.kind() == "private_property_identifier" => {
                let class = self.enclosing(file, at).into_iter().next();
                in_type(class.map(|c| self.itself(&c)))
            }
            _ if node.kind() == "property_identifier" => Answer::Unknown,
            _ => {
                let is_type = node.kind() == "type_identifier";
                if is_type && let Some(parameter) = self.type_parameter(file, node, &name) {
                    return parameter;
                }
                choose(self.script_name(file, &name, at, is_type), node)
            }
        }
    }

    fn type_parameter(&self, file: &Arc<File>, node: Node, name: &str) -> Option<Answer> {
        for parent in above(node) {
            let Some(list) = parent.child_by_field_name("type_parameters") else {
                continue;
            };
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
        None
    }

    /// Propiedades que admite un componente de React.
    fn component_properties(&self, file: &Arc<File>, attribute: Node) -> Option<Type> {
        let tag = attribute.parent()?.child_by_field_name("name")?;
        let name = last_name(tag)?;
        let found = self.find(file, name).found();
        let component = found.first()?;
        if let Some(ty) = self.parameter_type(component, 0, None) {
            return Some(ty);
        }
        // `const Boton: React.FC<Propiedades> = …`
        let ty = component.node()?.child_by_field_name("type")?;
        self.callback_parameter(&self.written(&component.file, ty)?, 0)
    }

    /// Función o constructor al que se pasa un argumento.
    fn script_callee(&self, file: &Arc<File>, list: Node) -> Option<Found> {
        let call = list.parent()?;
        let args = children(list);
        let explicit = self.explicit(file, call);
        if call.kind() == "new_expression" {
            let class = self.infer(file, call)?;
            let Type::Named(named) = &class else {
                return None;
            };
            for declared in self.declared(named) {
                let names = self.type_parameters(&declared).into_iter();
                let bound: Bound = names.zip(named.args.iter().cloned()).collect();
                let symbols = declared.file.symbols.iter();
                let index = symbols
                    .into_iter()
                    .position(|s| s.role == Role::Constructor && s.parent == Some(declared.symbol));
                if let Some(index) = index {
                    return Some(self.found(&declared.file, index, bound));
                }
            }
            return None;
        }
        let name = last_name(call.child_by_field_name("function")?)?;
        let mut found = self.find(file, name).found().into_iter().next()?;
        self.bind_call(&mut found, file, explicit, &args, false);
        Some(found)
    }

    fn explicit(&self, file: &Arc<File>, call: Node) -> Vec<Type> {
        let list = call.child_by_field_name("type_arguments");
        let types = list.map(children).unwrap_or_default().into_iter();
        types.filter_map(|t| self.written(file, t)).collect()
    }

    /// Tipo que pide el sitio donde está una expresión.
    fn expected_script(&self, file: &Arc<File>, node: Node) -> Option<Type> {
        self.limited(|| {
            let parent = node.parent()?;
            match parent.kind() {
                "arguments" => {
                    let index = children(parent).iter().position(|a| *a == node)?;
                    if let Some(found) = self.script_callee(file, parent) {
                        return self.parameter_type(&found, index, None);
                    }
                    // `lista.push({ … })`
                    let callee = parent.parent()?.child_by_field_name("function")?;
                    let method = file.text(callee.child_by_field_name("property")?);
                    let adds = matches!(method.as_str(), "push" | "unshift" | "concat" | "fill");
                    if !adds || node.kind() != "object" {
                        return None;
                    }
                    let owner = self.infer(file, callee.child_by_field_name("object")?)?;
                    self.element(&owner)
                }
                "variable_declarator"
                | "public_field_definition"
                | "required_parameter"
                | "optional_parameter" => self.written(file, parent.child_by_field_name("type")?),
                "pair" => {
                    let owner = self.expected_script(file, parent.parent()?)?;
                    let key = file.text(parent.child_by_field_name("key")?);
                    self.member_type(&owner, key.trim_matches(['"', '\'']))
                }
                "assignment_expression" => self.infer(file, parent.child_by_field_name("left")?),
                "parenthesized_expression" | "ternary_expression" | "spread_element" => {
                    self.expected_script(file, parent)
                }
                "array" => self.element(&self.expected_script(file, parent)?),
                "as_expression" | "satisfies_expression" => {
                    self.written(file, *children(parent).get(1)?)
                }
                "arrow_function" => {
                    if let Some(ty) = parent.child_by_field_name("return_type") {
                        return Some(self.awaited(self.written(file, ty)?));
                    }
                    let outer = self.expected_script(file, parent)?;
                    Some(self.awaited(self.returned(outer)?))
                }
                "return_statement" => {
                    let is_function = |n: &Node| {
                        n.child_by_field_name("parameters").is_some()
                            && n.child_by_field_name("body").is_some()
                    };
                    let holder = above(parent).find(is_function)?;
                    let ty = holder.child_by_field_name("return_type")?;
                    Some(self.awaited(self.written(file, ty)?))
                }
                _ => None,
            }
        })
    }

    /// Tipo de lo que se reparte en `{ a, b }` o `[a, b]`.
    fn pattern_type(&self, file: &Arc<File>, pattern: Node) -> Option<Type> {
        self.limited(|| {
            let parent = pattern.parent()?;
            match parent.kind() {
                "variable_declarator" => {
                    if let Some(ty) = parent.child_by_field_name("type") {
                        return self.written(file, ty);
                    }
                    self.infer(file, parent.child_by_field_name("value")?)
                }
                "required_parameter" | "optional_parameter" => {
                    if let Some(ty) = parent.child_by_field_name("type") {
                        return self.written(file, ty);
                    }
                    self.script_parameter(file, parent)
                }
                "for_in_statement" => {
                    self.element(&self.infer(file, parent.child_by_field_name("right")?)?)
                }
                "pair_pattern" => {
                    let owner = self.pattern_type(file, parent.parent()?)?;
                    let key = file.text(parent.child_by_field_name("key")?);
                    self.member_type(&owner, &key)
                }
                "array_pattern" => {
                    let whole = self.pattern_type(file, parent)?;
                    let index = children(parent).iter().position(|n| *n == pattern)?;
                    self.at_index(&whole, index)
                }
                "assignment_pattern" | "object_assignment_pattern" => {
                    self.pattern_type(file, parent)
                }
                _ => None,
            }
        })
    }

    fn at_index(&self, ty: &Type, index: usize) -> Option<Type> {
        match ty {
            Type::Shape(file, range, bound) => {
                let item = *children(file.node(range)?).get(index)?;
                let item = item.child_by_field_name("type").unwrap_or(item);
                let ty = self.written(file, item)?;
                Some(super::resolve::substitute(ty, bound))
            }
            Type::Array(item) => Some((**item).clone()),
            // `const [valor, cambiar] = useState<T>()`
            _ if index == 0 => self.element(ty),
            _ => None,
        }
    }

    /// Tipo de un parámetro sin tipo escrito, según a quién se pasa la función.
    fn script_parameter(&self, file: &Arc<File>, parameter: Node) -> Option<Type> {
        let is_function = |n: &Node| {
            matches!(
                n.kind(),
                "arrow_function" | "function_expression" | "method_definition"
            )
        };
        let function = if parameter.kind() == "arrow_function" {
            parameter
        } else {
            above(parameter).find(is_function)?
        };
        let start = span(parameter).start;
        let own = parameter_nodes(function);
        let index = own.iter().position(|p| span(*p).start == start)?;
        if let Some(expected) = self.expected_script(file, function) {
            return self.callback_parameter(&expected, index);
        }
        let call = function
            .parent()
            .filter(|p| p.kind() == "arguments")?
            .parent()?;
        let callee = call.child_by_field_name("function")?;
        if callee.kind() != "member_expression" {
            return None;
        }
        let owner = self.infer(file, callee.child_by_field_name("object")?)?;
        let method = file.text(callee.child_by_field_name("property")?);
        let explicit = self.explicit(file, call);
        super::library::callback_parameter(self, &owner, &method, &explicit, index)
    }

    pub fn infer_script(&self, file: &Arc<File>, node: Node) -> Option<Type> {
        let field = |name| node.child_by_field_name(name);
        let first = || children(node).first().copied();
        match node.kind() {
            "this" => {
                let class = self.enclosing(file, span(node).start).into_iter().next()?;
                Some(self.itself(&class))
            }
            "super" => {
                let class = self.enclosing(file, span(node).start).into_iter().next()?;
                self.base_class(&class)
            }
            "identifier" | "shorthand_property_identifier" => {
                let name = file.text(node);
                let is_local = self.local(file, &name, span(node).start).is_some();
                if !is_local && let Some(Import::Module(path)) = file.imports.get(&name) {
                    return Some(match self.project.module(file, path) {
                        Some(module) => Type::Module(module),
                        None => library(&name, Vec::new()),
                    });
                }
                match self.find(file, node) {
                    Answer::Found(found) => self.type_of(found.first()?),
                    // `Object`, `document` o algo de un paquete.
                    Answer::Library(_) | Answer::Unknown => Some(library(&name, Vec::new())),
                }
            }
            "member_expression" => {
                let property = field("property")?;
                match self.find(file, property) {
                    Answer::Found(found) => self.type_of(found.first()?),
                    Answer::Library(_) => {
                        let owner = self.infer(file, field("object")?)?;
                        super::library::property(self, &owner, &file.text(property))
                    }
                    Answer::Unknown => None,
                }
            }
            "subscript_expression" => {
                let owner = self.infer(file, field("object")?)?;
                let index = field("index")?;
                if index.kind() == "string" {
                    let name = file.text(index);
                    return self.member_type(&owner, name.trim_matches(['"', '\'']));
                }
                self.element(&owner)
            }
            "call_expression" => self.called(file, node),
            "new_expression" => {
                let constructor = field("constructor")?;
                let args = self.explicit(file, node);
                let class = self.infer(file, constructor)?;
                Some(match class {
                    Type::Named(mut named) => {
                        named.args = args;
                        Type::Named(named)
                    }
                    other => other,
                })
            }
            "await_expression" => Some(self.awaited(self.infer(file, first()?)?)),
            "parenthesized_expression" | "non_null_expression" => self.infer(file, first()?),
            "as_expression" | "satisfies_expression" => {
                let parts = children(node);
                match parts.get(1) {
                    Some(ty) => self.written(file, *ty),
                    None => self.infer(file, *parts.first()?),
                }
            }
            "ternary_expression" => {
                let one = field("consequence").and_then(|n| self.infer(file, n));
                one.or_else(|| self.infer(file, field("alternative")?))
            }
            "assignment_expression" => self.infer(file, field("right")?),
            "binary_expression" => {
                let (left, right) = (field("left")?, field("right")?);
                match file.text(field("operator")?).as_str() {
                    "&&" => self.infer(file, right),
                    "??" | "||" => self.infer(file, left).or_else(|| self.infer(file, right)),
                    "+" => Some(library("string", Vec::new())),
                    _ => Some(library("number", Vec::new())),
                }
            }
            "object" => Some(Type::Shape(file.clone(), span(node), Vec::new())),
            "array" => {
                let item = first()?;
                let ty = if item.kind() == "spread_element" {
                    self.element(&self.infer(file, children(item).pop()?)?)
                } else {
                    self.infer(file, item)
                };
                Some(Type::Array(Box::new(ty?)))
            }
            "arrow_function" | "function_expression" => {
                Some(Type::Function(Box::new(self.lambda_result(file, node)?)))
            }
            "string" | "template_string" => Some(library("string", Vec::new())),
            "number" => Some(library("number", Vec::new())),
            "true" | "false" => Some(library("boolean", Vec::new())),
            _ => None,
        }
    }

    fn called(&self, file: &Arc<File>, call: Node) -> Option<Type> {
        let callee = call.child_by_field_name("function")?;
        let args = children(call.child_by_field_name("arguments")?);
        let explicit = self.explicit(file, call);
        let name = match callee.kind() {
            // `import("./modulo")`
            "import" => {
                let path = file.text(*args.first()?);
                let module = self.project.module(file, path.trim_matches(['"', '\'']))?;
                return Some(library("Promise", vec![Type::Module(module)]));
            }
            "identifier" => callee,
            "member_expression" => callee.child_by_field_name("property")?,
            _ => return self.returned(self.infer(file, callee)?),
        };
        match self.find(file, name) {
            Answer::Found(mut found) => {
                let one = found.first_mut()?;
                self.bind_call(one, file, explicit, &args, true);
                self.returned(self.type_of(one)?)
            }
            _ if callee.kind() == "identifier" => {
                if explicit.is_empty() {
                    super::library::injected(self, file, &args)
                } else {
                    Some(library(&file.text(name), explicit))
                }
            }
            _ => {
                let owner = self.infer(file, callee.child_by_field_name("object")?)?;
                super::library::call(self, file, &owner, &file.text(name), &explicit, &args)
            }
        }
    }

    pub fn type_of_script(&self, file: &Arc<File>, node: Node, start: usize) -> Option<Type> {
        let explicit = || self.written(file, node.child_by_field_name("type")?);
        let value = || self.infer(file, node.child_by_field_name("value")?);
        match node.kind() {
            "class_declaration"
            | "abstract_class_declaration"
            | "interface_declaration"
            | "type_alias_declaration"
            | "enum_declaration" => {
                Some(self.named(file, node.child_by_field_name("name")?, Vec::new()))
            }
            "enum_assignment" => {
                let class = self.enclosing(file, start).into_iter().next()?;
                Some(self.itself(&class))
            }
            "method_definition"
            | "method_signature"
            | "abstract_method_signature"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_signature" => {
                if has_token(node, "set") {
                    let ty = parameter_nodes(node).first()?.child_by_field_name("type")?;
                    return self.written(file, ty);
                }
                let result = self.lambda_result(file, node)?;
                Some(if has_token(node, "get") {
                    result
                } else {
                    Type::Function(Box::new(result))
                })
            }
            "variable_declarator" | "public_field_definition" => explicit().or_else(value),
            "property_signature" => explicit(),
            "pair" => value(),
            "required_parameter" | "optional_parameter" => explicit()
                .or_else(value)
                .or_else(|| self.script_parameter(file, node)),
            "arrow_function" => self.script_parameter(file, node),
            "for_in_statement" => {
                self.element(&self.infer(file, node.child_by_field_name("right")?)?)
            }
            "shorthand_property_identifier" => self.infer(file, node),
            "shorthand_property_identifier_pattern" => {
                let mut pattern = node.parent()?;
                if pattern.kind() == "object_assignment_pattern" {
                    pattern = pattern.parent()?;
                }
                let owner = self.pattern_type(file, pattern)?;
                self.member_type(&owner, &file.text(node))
            }
            "identifier" => self.pattern_type(file, node),
            "property_identifier" => {
                let class = self.enclosing(file, start).into_iter().next()?;
                Some(self.itself(&class))
            }
            _ => None,
        }
    }
}
