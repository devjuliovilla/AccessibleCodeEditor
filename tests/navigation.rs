//! Navegación en los proyectos de `tests/ejemplos`, y mediciones con código real.
//! Solo lee.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use accessible_code_editor::document::decode;
use accessible_code_editor::files::walk;
use accessible_code_editor::preferences::Preferences;
use accessible_code_editor::symbols::{
    Language, Location, Request, Search, Source, search as navigate,
};

struct Example {
    root: PathBuf,
    files: Vec<PathBuf>,
}

impl Example {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests\\ejemplos")
            .join(name);
        let never = AtomicBool::new(false);
        let (files, _) = walk(&root, &Preferences::default().ignored, &never);
        let files = files.into_iter().map(|f| f.path).collect();
        Self { root, files }
    }

    /// Resultados con el cursor en `|`, que se quita del texto.
    fn search(&self, search: Search, file: &str, around: &str) -> Vec<String> {
        let path = self.root.join(file);
        let text = decode(&std::fs::read(&path).unwrap()).unwrap().text;
        let text = String::from_utf16(&text).unwrap();
        let (before, after) = around.split_once('|').unwrap();
        let whole = format!("{before}{after}");
        assert_eq!(text.matches(&whole).count(), 1, "{whole} en {file}");
        let at = text.find(&whole).unwrap() + before.len();
        let at = text[..at].encode_utf16().count();
        let units: Vec<u16> = text.encode_utf16().collect();
        let source = Source::parse(Language::of(file).unwrap(), &units).unwrap();
        let request = Request {
            search,
            target: source.target(at).unwrap(),
            source,
            path: Some(path),
        };
        let never = AtomicBool::new(false);
        let results = navigate(request, &self.files, &HashMap::new(), &never);
        let place = |l: &Location| {
            let name = l.path.as_ref().unwrap().file_stem().unwrap();
            let doubt = if l.certain { "" } else { "posible " };
            format!("{doubt}{}: {}", name.to_string_lossy(), l.text)
        };
        let mut found: Vec<String> = results.locations.iter().map(place).collect();
        found.extend(results.library.map(|l| format!("biblioteca {l}")));
        found
    }

    fn definition(&self, file: &str, around: &str, expected: &str) {
        let found = self.search(Search::Definitions, file, around);
        assert_eq!(found, [expected], "{around}");
    }

    fn implementations(&self, file: &str, around: &str, expected: &[&str]) {
        let found = self.search(Search::Implementations, file, around);
        assert_eq!(found, expected, "{around}");
    }

    fn references(&self, file: &str, around: &str, expected: &[&str]) {
        let found = self.search(Search::References, file, around);
        assert_eq!(found, expected, "{around}");
    }
}

#[test]
fn csharp_definitions_know_the_type() {
    let e = Example::new("csharp");
    let orders = "Servicios\\ServicioDePedidos.cs";
    let main = "Web\\Programa.cs";
    let cases = [
        // Interfaz inyectada, no sus implementaciones ni las clases parecidas.
        (
            orders,
            "await avisador.|EnviarAsync",
            "Avisos: Task EnviarAsync(Cliente cliente, string texto);",
        ),
        (
            orders,
            "=> pedidos.|Guardar",
            "Repositorios: void Guardar(T entidad);",
        ),
        (
            orders,
            "_clientes.|Guardar",
            "Repositorios: void Guardar(T entidad);",
        ),
        (
            orders,
            "pedido.|Estado = Estado.Pagado",
            "Modelos: public Estado Estado { get; set; }",
        ),
        (
            orders,
            "pedido.Estado = |Estado.Pagado",
            "Modelos: public enum Estado { Nuevo, Pagado }",
        ),
        // La sobrecarga según los argumentos.
        (
            orders,
            "_impresora.|Enviar(linea",
            "Avisos: public void Enviar(string texto) { }",
        ),
        (
            orders,
            "_impresora.|Enviar(pedido",
            "Avisos: public void Enviar(string texto, int copias) { }",
        ),
        // `Nombre` existe en siete tipos.
        (
            orders,
            "linea.Producto.|Nombre",
            "Modelos: public string Nombre { get; set; } = \"\";",
        ),
        (
            orders,
            "new() { |Nombre = \"taller\"",
            "Avisos: public string Nombre { get; set; } = \"\";",
        ),
        (
            orders,
            "Select(d => d.Ciudad.|Nombre)",
            "Modelos: public string Nombre { get; set; } = \"\";",
        ),
        (
            orders,
            "orderby c.|Gastado()",
            "ClienteExtra: public decimal Gastado()",
        ),
        (
            main,
            "ana.|Corto()",
            "Programa: public static string Corto(this IEntidad entidad) => entidad.Nombre[..1];",
        ),
        (
            main,
            "servicios.Obtener<|Avisos>",
            "Avisos: public interface IAvisador",
        ),
        (
            main,
            "with { |Cantidad",
            "Modelos: public record Linea(Producto Producto, int Cantidad);",
        ),
        (
            main,
            "error.|Message",
            "biblioteca InvalidOperationException",
        ),
        (
            "Datos\\Repositorios.cs",
            "base.|Guardar",
            "Repositorios: public virtual void Guardar(T entidad)",
        ),
    ];
    for (file, around, expected) in cases {
        e.definition(file, around, expected);
    }
}

#[test]
fn script_definitions_know_the_type() {
    let e = Example::new("typescript");
    let orders = "src\\servicios\\pedidos.ts";
    let main = "src\\web\\programa.ts";
    let cases = [
        (
            orders,
            "this.avisador.|enviar",
            "avisos: enviar(cliente: Cliente, texto: string): void;",
        ),
        (orders, "consola.|enviar", "avisos: enviar(texto: string) {"),
        (
            orders,
            "this.impresora.|enviar(linea",
            "avisos: enviar(texto: string, copias = 1): void {",
        ),
        (
            orders,
            "this.pedidos.|guardar",
            "repositorios: guardar(entidad: T): void;",
        ),
        (
            orders,
            "this.clientes.|guardar",
            "repositorios: override guardar(entidad: Cliente): void {",
        ),
        (orders, "linea.producto.|nombre", "modelos: nombre = \"\";"),
        (
            orders,
            "map((d) => d.ciudad.|nombre",
            "modelos: nombre: string;",
        ),
        (
            orders,
            "contacto?.|nombre",
            "modelos: contacto?: { correo: string; nombre: string };",
        ),
        (main, "pedido?.|cliente", "modelos: cliente: Cliente;"),
        (main, "pan.|describir", "modelos: describir(): string {"),
        (
            main,
            "new |Articulo",
            "modelos: export class Producto implements Entidad {",
        ),
        (main, "|activo: false", "modelos: activo: boolean;"),
        (
            main,
            "fecha.|dia",
            "programa: const crear = (nombre: string) => ({ nombre, fecha: { dia: 1 } });",
        ),
        (main, "console.|log(pan", "biblioteca console"),
    ];
    for (file, around, expected) in cases {
        e.definition(file, around, expected);
    }
}

#[test]
fn references_leave_out_other_types() {
    let e = Example::new("csharp");
    // Las implementaciones de la interfaz cuentan; `Impresora.Enviar`, no.
    e.references(
        "Servicios\\Avisos.cs",
        "void |Enviar(Cliente cliente, string texto);",
        &[
            "Avisos: void Enviar(Cliente cliente, string texto);",
            "Avisos: public void Enviar(Cliente cliente, string texto) =>",
            "Avisos: Enviar(cliente, texto);",
            "Avisos: public void Enviar(Cliente cliente, string texto) =>",
            "Avisos: Task.Run(() => Enviar(cliente, texto));",
            "ServicioDePedidos: _avisador.Enviar(cliente, \"Hola, \" + ciudad.Trim());",
            "Programa: avisador.Enviar(ana, ana.Corto());",
            "Programa: avisador.Enviar(texto: ana.Describir(), cliente: ana);",
        ],
    );
    e.references(
        "Servicios\\Avisos.cs",
        "|Enviar(string texto, int copias)",
        &[
            "Avisos: public void Enviar(string texto, int copias) { }",
            "ServicioDePedidos: _impresora.Enviar(pedido.Cliente.Direccion.Ciudad.Nombre, 2);",
        ],
    );
    let e = Example::new("typescript");
    e.references(
        "src\\servicios\\avisos.ts",
        "|enviar(texto: string, copias",
        &[
            "avisos: enviar(texto: string, copias = 1): void {",
            "pedidos: this.impresora.enviar(pedido.cliente.direccion.ciudad.nombre, 2);",
            "pedidos: this.impresora.enviar(linea.producto.nombre);",
        ],
    );
    // También con el nombre con que se importó.
    e.references(
        "src\\web\\programa.ts",
        "new |Articulo",
        &[
            "index: export { Producto as Articulo } from \"./modelos\";",
            "index: export { Producto as Articulo } from \"./modelos\";",
            "modelos: export class Producto implements Entidad {",
            "modelos: export type Linea = { producto: Producto; cantidad: number };",
            "programa: import { Articulo, type Cliente, type Pedido } from \"@/modelos\";",
            "programa: const pan = new Articulo(1, 2);",
        ],
    );
}

/// `NAV_DIR=carpeta cargo test --release --test navigation -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn measure_navigation() {
    let root = PathBuf::from(std::env::var("NAV_DIR").expect("NAV_DIR"));
    let never = AtomicBool::new(false);
    let (files, _) = walk(&root, &Preferences::default().ignored, &never);
    let files: Vec<PathBuf> = files.into_iter().map(|f| f.path).collect();
    let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
    let mut parsing = Duration::ZERO;
    let mut trees = Duration::ZERO;
    let began = Instant::now();
    let (mut count, mut units, mut slowest) = (0, 0, (Duration::ZERO, 0));
    let mut times = Vec::new();
    let mut references = Vec::new();
    let mut missing = Vec::new();
    let (mut none, mut one, mut many) = (0, 0, 0);
    for path in &files {
        let Some(language) = Language::of(&name(path)) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(decoded) = decode(&bytes) else {
            continue;
        };
        let start = Instant::now();
        let source = Source::parse(language, &decoded.text).unwrap();
        trees += start.elapsed();
        source.symbols();
        parsing += start.elapsed();
        if start.elapsed() > slowest.0 {
            slowest = (start.elapsed(), decoded.text.len());
        }
        count += 1;
        units += decoded.text.len();
        // Una muestra de nombres repartidos por el archivo.
        // Como mucho unos segundos por proyecto.
        if times.len() >= 300 || began.elapsed() > Duration::from_secs(10) {
            continue;
        }
        for position in (0..decoded.text.len()).step_by(decoded.text.len() / 4 + 1) {
            let Some(target) = source.target(position) else {
                continue;
            };
            let text = target.name.clone();
            let start = Instant::now();
            let mut found = 1;
            if source.local_definition(&target).is_none() && !source.is_definition(&target) {
                let request = Request {
                    search: Search::Definitions,
                    target,
                    source: Source::parse(language, &decoded.text).unwrap(),
                    path: Some(path.clone()),
                };
                found = navigate(request, &files, &HashMap::new(), &never)
                    .locations
                    .len();
                let took = start.elapsed();
                times.push((took, format!("{text} en {}", name(path))));
                // Las referencias cuestan más: una de cada diez.
                if times.len() % 10 == 0 {
                    let source = Source::parse(language, &decoded.text).unwrap();
                    let request = Request {
                        search: Search::References,
                        target: source.target(position).unwrap(),
                        source,
                        path: Some(path.clone()),
                    };
                    let start = Instant::now();
                    let results = navigate(request, &files, &HashMap::new(), &never);
                    let certain = results.locations.iter().filter(|l| l.certain).count();
                    references.push((
                        start.elapsed(),
                        certain,
                        results.locations.len(),
                        text.clone(),
                    ));
                }
            }
            match found {
                0 => {
                    none += 1;
                    let end = decoded.text.len().min(position + 25);
                    let around = &decoded.text[position.saturating_sub(25)..end];
                    let around = String::from_utf16_lossy(around).replace('\r', " ");
                    missing.push(format!("{text}  <<{around}>>"));
                }
                1 => one += 1,
                _ => many += 1,
            }
        }
    }
    times.sort();
    println!(
        "{count} archivos, {units} caracteres, árboles {trees:?}, con símbolos {parsing:?}, el más lento {slowest:?}"
    );
    if let (Some(middle), Some(last)) = (times.get(times.len() / 2), times.last()) {
        println!(
            "búsqueda en la carpeta: mediana {middle:?}, máxima {last:?}, {} casos",
            times.len()
        );
    }
    references.sort();
    if let (Some(middle), Some(last)) = (references.get(references.len() / 2), references.last()) {
        println!(
            "referencias: mediana {middle:?}, máxima {last:?}, {} casos",
            references.len()
        );
    }
    if std::env::var_os("NAV_MISSING").is_some() {
        println!("{}", missing.join("\n"));
    }
    println!("definición única {one}, varias {many}, ninguna {none}");
}

/// Compara cada nombre con lo que dice el compilador oficial. Cada línea de
/// `NAV_EXPECTED` tiene archivo, posición, nombre y definiciones.
/// `NAV_DIR=… NAV_EXPECTED=… cargo test --release --test navigation compare -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn compare_with_the_compiler() {
    let root = PathBuf::from(std::env::var("NAV_DIR").expect("NAV_DIR"));
    let expected = std::env::var("NAV_EXPECTED").expect("NAV_EXPECTED");
    let expected = std::fs::read_to_string(expected).unwrap();
    let never = AtomicBool::new(false);
    let (files, _) = walk(&root, &Preferences::default().ignored, &never);
    let files: Vec<PathBuf> = files.into_iter().map(|f| f.path).collect();
    let lines: Vec<&str> = expected.lines().collect();
    let limit = std::env::var("NAV_LIMIT").map_or(usize::MAX, |n| n.parse().unwrap());
    let step = lines.len().div_ceil(limit).max(1);
    let mut counts = std::collections::BTreeMap::new();
    let mut texts = HashMap::new();
    for line in lines.iter().step_by(step) {
        let fields: Vec<&str> = line.split('\t').collect();
        let path = root.join(fields[0]);
        let (raw, text) = texts.entry(path.clone()).or_insert_with(|| {
            let bytes = std::fs::read(&path).unwrap();
            let raw = String::from_utf8_lossy(&bytes).into_owned();
            let raw: Vec<u16> = raw.trim_start_matches('\u{feff}').encode_utf16().collect();
            (raw, decode(&bytes).unwrap().text)
        });
        let language = Language::of(fields[0]).unwrap();
        let source = Source::parse(language, text).unwrap();
        // El editor guarda un solo carácter por salto de línea.
        let written: usize = fields[1].parse().unwrap();
        let before = raw[..written].windows(2);
        let written = written - before.filter(|w| *w == [13, 10]).count();
        let Some(target) = source.target(written) else {
            *counts.entry("sin nombre").or_insert(0) += 1;
            println!("SIN NOMBRE\t{line}");
            continue;
        };
        let request = Request {
            search: Search::Definitions,
            target,
            source,
            path: Some(path.clone()),
        };
        let open = HashMap::from([(path, text.clone())]);
        let results = navigate(request, &files, &open, &never);
        let place = |l: &Location| {
            let path = l.path.as_ref().unwrap().strip_prefix(&root).unwrap();
            let line = l.line;
            format!("{}:{line}", path.display())
        };
        let found: Vec<String> = results.locations.iter().map(place).collect();
        let line_of = |place: &str| {
            let (path, at) = place.rsplit_once(':').unwrap();
            let bytes = std::fs::read(root.join(path)).unwrap();
            let bytes = String::from_utf8_lossy(&bytes);
            let units: Vec<u16> = bytes
                .trim_start_matches('\u{feff}')
                .encode_utf16()
                .collect();
            let at: usize = at.parse().unwrap();
            let count = units[..at].iter().filter(|&&u| u == 10).count();
            format!("{path}:{}", count + 1)
        };
        let certain = results.locations.iter().all(|l| l.certain);
        let kind = match fields[3] {
            "NONE" => "el compilador tampoco sabe",
            "EXT" if found.is_empty() => "biblioteca, bien",
            "EXT" if certain => "biblioteca, MAL",
            "EXT" => "biblioteca, dudoso",
            right => {
                let right: Vec<String> = right.split('|').map(line_of).collect();
                match (found.is_empty(), found.iter().all(|f| right.contains(f))) {
                    (true, _) => "propio, no encontrado",
                    (_, true) if certain => "propio, bien",
                    (_, true) => "propio, bien por nombre",
                    _ if !certain && found.iter().any(|f| right.contains(f)) => {
                        "propio, entre varios posibles"
                    }
                    _ if certain => "propio, MAL",
                    _ => "propio, posible equivocado",
                }
            }
        };
        *counts.entry(kind).or_insert(0) += 1;
        if !kind.ends_with("bien") && !kind.starts_with("el ") {
            println!(
                "{kind}\t{line}\t=> {} {:?}",
                found.join("|"),
                results.library
            );
        }
    }
    println!("{counts:#?}");
}

#[test]
fn implementations_skip_interfaces_and_other_types() {
    let e = Example::new("csharp");
    let orders = "Servicios\\ServicioDePedidos.cs";
    // Desde una llamada a la interfaz inyectada.
    e.implementations(
        orders,
        "await avisador.|EnviarAsync",
        &[
            "Avisos: public Task EnviarAsync(Cliente cliente, string texto)",
            "Avisos: public Task EnviarAsync(Cliente cliente, string texto) =>",
        ],
    );
    // Desde el nombre de la interfaz, sus clases.
    e.implementations(
        "Servicios\\Avisos.cs",
        "public interface |IAvisador",
        &[
            "Avisos: public class AvisadorPorCorreo : IAvisador",
            "Avisos: public class AvisadorPorMensaje : IAvisador",
        ],
    );
    // Genérica, y con una clase que hereda de otra que la implementa.
    e.implementations(
        "Datos\\Repositorios.cs",
        "    void |Guardar(T entidad);",
        &[
            "Repositorios: public virtual void Guardar(T entidad)",
            "Repositorios: public override void Guardar(Cliente entidad)",
        ],
    );
    e.implementations(
        "Datos\\Repositorios.cs",
        "T? |Buscar(int id);",
        &["Repositorios: public T? Buscar(int id) => _datos.TryGetValue(id, out var hallado) ? hallado : null;"],
    );
    // Desde la implementación no hay otra.
    e.implementations(
        "Datos\\Repositorios.cs",
        "public override void |Guardar",
        &[],
    );
    let e = Example::new("typescript");
    e.implementations(
        "src\\servicios\\avisos.ts",
        "  |enviar(cliente: Cliente, texto: string): void;",
        &[
            "avisos: enviar(cliente: Cliente, texto: string): void {",
            "avisos: enviar({ direccion: { ciudad } }: Cliente, texto: string): void {",
        ],
    );
    e.implementations(
        "src\\datos\\repositorios.ts",
        "export interface |Repositorio<",
        &[
            "repositorios: export class RepositorioEnMemoria<T extends Entidad> implements Repositorio<T> {",
            "repositorios: export default class RepositorioDeClientes extends RepositorioEnMemoria<Cliente> {",
        ],
    );
}
