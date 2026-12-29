//! Lo imprescindible de las bibliotecas habituales: qué tipo devuelven las
//! colecciones, las tareas y los contenedores genéricos.

use std::sync::Arc;

use tree_sitter::Node;

use super::project::{File, children};
use super::resolve::{Named, Resolver, Type, library};

/// Genéricos que no son colecciones: tienen un valor dentro.
fn is_wrapper(name: &str) -> bool {
    matches!(
        name,
        "Task" | "ValueTask" | "Promise" | "Lazy" | "Nullable" | "Func" | "Action"
    )
}

pub(super) fn element(named: &Named) -> Option<Type> {
    if is_wrapper(&named.name) {
        return None;
    }
    if named.args.len() == 2 && named.name.contains("Dictionary") {
        return Some(library("KeyValuePair", named.args.clone()));
    }
    named.args.last().cloned()
}

/// Propiedad de un tipo de biblioteca.
pub(super) fn property(resolver: &Resolver, owner: &Type, name: &str) -> Option<Type> {
    if let Type::AnyOf(types) = owner {
        return types.iter().find_map(|t| property(resolver, t, name));
    }
    let Type::Named(named) = owner else {
        return None;
    };
    match name {
        "Value" | "Result" | "Current" | "CurrentValue" | "Object" | "Entity" | "value"
        | "current" | "data" | "body" => named.args.last().cloned(),
        "Key" => named.args.first().cloned(),
        "Values" => Some(Type::Array(Box::new(named.args.last()?.clone()))),
        "Keys" => Some(Type::Array(Box::new(named.args.first()?.clone()))),
        _ => None,
    }
    .or_else(|| {
        let own = resolver.element(owner)?;
        // `x.Pedidos.Local` y parecidos conservan los elementos.
        (name == "Local").then(|| Type::Array(Box::new(own)))
    })
}

/// Lo que devuelve un método de biblioteca.
pub(super) fn call(
    resolver: &Resolver,
    file: &Arc<File>,
    owner: &Type,
    name: &str,
    explicit: &[Type],
    args: &[Node],
) -> Option<Type> {
    let (short, is_async) = match name.strip_suffix("Async") {
        Some(short) if !short.is_empty() => (short, true),
        _ => (name, false),
    };
    let item = || resolver.element(owner);
    let list = |item: Type| Type::Array(Box::new(item));
    let lambda = |index: usize| {
        let arg: &Node = args.get(index)?;
        let value = children(*arg).pop().filter(|_| arg.kind() == "argument");
        resolver.lambda_result(file, value.unwrap_or(*arg))
    };
    let result = match short {
        "First" | "FirstOrDefault" | "Single" | "SingleOrDefault" | "Last" | "LastOrDefault"
        | "ElementAt" | "ElementAtOrDefault" | "Find" | "MaxBy" | "MinBy" | "Pop" | "Peek"
        | "Dequeue" | "find" | "findLast" | "pop" | "shift" | "at" => item()?,
        "GetValueOrDefault" => match owner {
            Type::Named(named) => named.args.last()?.clone(),
            _ => return None,
        },
        "get" if explicit.is_empty() => match owner {
            Type::Named(named) if !named.args.is_empty() => named.args.last()?.clone(),
            _ => injected(resolver, file, args)?,
        },
        "Where"
        | "OrderBy"
        | "OrderByDescending"
        | "ThenBy"
        | "ThenByDescending"
        | "Order"
        | "Skip"
        | "Take"
        | "SkipLast"
        | "TakeLast"
        | "SkipWhile"
        | "TakeWhile"
        | "Distinct"
        | "DistinctBy"
        | "ToList"
        | "ToArray"
        | "ToHashSet"
        | "AsQueryable"
        | "AsEnumerable"
        | "AsNoTracking"
        | "AsTracking"
        | "AsSplitQuery"
        | "AsReadOnly"
        | "Include"
        | "ThenInclude"
        | "Concat"
        | "Union"
        | "Reverse"
        | "Append"
        | "Prepend"
        | "Except"
        | "Intersect"
        | "FindAll"
        | "GetRange"
        | "DefaultIfEmpty"
        | "AsParallel"
        | "AsSpan"
        | "FromSqlRaw"
        | "FromSql"
        | "FromSqlInterpolated"
        | "IgnoreQueryFilters"
        | "filter"
        | "slice"
        | "sort"
        | "toSorted"
        | "reverse"
        | "concat"
        | "splice"
        | "values" => list(item()?),
        "ConfigureAwait" | "WithCancellation" | "pipe" | "catch" | "finally" => owner.clone(),
        "Select" | "map" if !args.is_empty() => {
            let result = lambda(0)?;
            // `pipe(map(…))` y Observable.map no son listas, pero su elemento es igual.
            list(result)
        }
        "SelectMany" | "flatMap" => list(resolver.element(&lambda(0)?)?),
        "GroupBy" => list(library("IGrouping", vec![lambda(0)?, item()?])),
        "Chunk" => list(list(item()?)),
        "ToDictionary" => {
            let value = if args.len() > 1 { lambda(1) } else { item() };
            library("Dictionary", vec![lambda(0)?, value?])
        }
        "then" => {
            let next = lambda(0)?;
            library("Promise", vec![resolver.awaited(next)])
        }
        "OfType" | "Cast" | "Set" | "Repeat" | "Empty" if !explicit.is_empty() => {
            list(explicit[0].clone())
        }
        "GetServices" | "GetRequiredServices" => list(explicit.first()?.clone()),
        "Entity" => library("EntityTypeBuilder", explicit.to_vec()),
        "FromResult" => {
            let arg = args.first()?;
            let value = children(*arg).pop().unwrap_or(*arg);
            library("Task", vec![resolver.infer(file, value)?])
        }
        // `GetRequiredService<T>()`, `Deserialize<T>()`…
        _ if explicit.len() == 1 => {
            let is_script = name.chars().next().is_some_and(char::is_lowercase);
            if is_script {
                library(name, explicit.to_vec())
            } else {
                explicit[0].clone()
            }
        }
        _ => return None,
    };
    Some(if is_async {
        library("Task", vec![result])
    } else {
        result
    })
}

/// `inject(Servicio)`: el argumento es la clase que se obtiene.
pub(super) fn injected(resolver: &Resolver, file: &Arc<File>, args: &[Node]) -> Option<Type> {
    let first = args.first().filter(|a| a.kind() == "identifier")?;
    let name = resolver.named(file, *first, Vec::new());
    let Type::Named(named) = &name else {
        return None;
    };
    (!resolver.declared(named).is_empty()).then_some(name)
}

/// Tipo del parámetro de la función que se pasa a un método de biblioteca.
pub(super) fn callback_parameter(
    resolver: &Resolver,
    owner: &Type,
    name: &str,
    explicit: &[Type],
    index: usize,
) -> Option<Type> {
    match name {
        "then" => return Some(resolver.awaited(owner.clone())),
        "reduce" | "reduceRight" => return resolver.element(owner).filter(|_| index == 1),
        "sort" | "toSorted" | "Sort" => return resolver.element(owner),
        "Entity" => return Some(library("EntityTypeBuilder", explicit.to_vec())),
        "Aggregate" => return resolver.element(owner),
        _ => {}
    }
    if index > 0 {
        return None;
    }
    resolver
        .element(owner)
        .or_else(|| explicit.first().cloned())
}
