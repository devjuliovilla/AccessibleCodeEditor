//! Coloreado en segundo plano. Solo produce rangos de color; nunca toca la
//! ventana. El hilo de interfaz los aplica si siguen siendo vigentes.
//!
//! Se conserva el estado del analizador al inicio de cada línea. Tras una
//! edición se analiza desde la primera línea cambiada hasta que el estado
//! vuelve a coincidir con el anterior.

use std::cell::OnceCell;
use std::hash::Hasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use syntect::highlighting::{
    Color, HighlightState, Highlighter, RangedHighlightIterator, Theme, ThemeSet,
};
use syntect::parsing::{
    ParseState, ScopeStack, SyntaxDefinition, SyntaxReference, SyntaxSet, SyntaxSetBuilder,
};

use crate::document::CR;

const POWERSHELL: &str = include_str!("../syntaxes/PowerShell.sublime-syntax");
const HTTP: &str = include_str!("../syntaxes/Http.sublime-syntax");

/// Lenguajes que se pueden elegir a mano y extensión que los representa.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("Texto plano", "txt"),
    ("Archivo por lotes", "bat"),
    ("Bash", "sh"),
    ("C", "c"),
    ("C#", "cs"),
    ("C++", "cpp"),
    ("CSS", "css"),
    ("Dockerfile", "dockerfile"),
    ("Go", "go"),
    ("HTML", "html"),
    ("HTTP", "http"),
    ("INI", "ini"),
    ("Java", "java"),
    ("JavaScript", "js"),
    ("JSON", "json"),
    ("JSX", "jsx"),
    ("Markdown", "md"),
    ("PHP", "php"),
    ("PowerShell", "ps1"),
    ("Python", "py"),
    ("Ruby", "rb"),
    ("Rust", "rs"),
    ("SCSS", "scss"),
    ("SQL", "sql"),
    ("TOML", "toml"),
    ("TSX", "tsx"),
    ("TypeScript", "ts"),
    ("Vue", "vue"),
    ("XML", "xml"),
    ("YAML", "yml"),
];

/// Extensiones sin gramática propia y la más parecida que sí la tiene.
fn alias(extension: &str) -> &str {
    match extension {
        "jsx" => "tsx",
        // La de JavaScript gasta mucha menos memoria que la de TSX.
        "mjs" | "cjs" => "js",
        // Sin esto se toman por Objective-C.
        "h" => "cpp",
        "dockerignore" => "gitignore",
        "editorconfig" => "ini",
        "asax" => "html",
        "mts" | "cts" => "ts",
        "jsonc" => "json",
        "csproj" | "vbproj" | "fsproj" | "props" | "targets" | "config" | "slnx" | "resx"
        | "nuspec" | "manifest" => "xml",
        // El código C# incluido en la página queda como texto.
        "cshtml" | "razor" => "html",
        other => other,
    }
}

/// Nombre que se muestra y se anuncia.
fn language_name(syntax: &str, file_name: &str) -> String {
    let extension = extension_of(file_name);
    match (syntax, extension.as_str()) {
        ("Plain Text", _) => "Texto plano",
        (_, "jsx") => "JSX",
        (_, "mjs" | "cjs") => "JavaScript",
        (_, "cshtml" | "razor") => "Razor como HTML",
        ("TypeScriptReact", _) => "TSX",
        ("Bourne Again Shell (bash)", _) => "Bash",
        ("Batch File", _) => "Archivo por lotes",
        ("Vue Component", _) => "Vue",
        (name, _) => name,
    }
    .to_owned()
}

fn extension_of(file_name: &str) -> String {
    let extension = file_name.rsplit('.').next().unwrap_or(file_name);
    extension.to_lowercase()
}

/// Tiempo sin colorear nada tras el que se libera la memoria del analizador.
const IDLE: Duration = Duration::from_secs(30);
/// Lenguajes con expresiones compiladas a la vez. Las de varios se suman.
const MAX_COMPILED: usize = 2;
const LINES_PER_BATCH: usize = 200;
/// Una línea mayor se deja sin color para no bloquear el analizador.
const MAX_LINE_UNITS: usize = 20_000;
/// Estados recientes que se comparten para no guardar uno por línea.
const SHARED_STATES: usize = 32;
const LIGHT_THEME: &str = "InspiredGitHub";
const DARK_THEME: &str = "base16-ocean.dark";
/// Contraste mínimo WCAG AA entre el texto coloreado y el fondo.
const MIN_CONTRAST: f64 = 4.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    /// Color en el orden de Windows, 0x00BBGGRR.
    pub color: u32,
}

/// Hasta dónde aplicó el hilo de interfaz los colores de una revisión.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ack {
    pub revision: u64,
    pub next_line: usize,
    pub done: bool,
}

pub struct Job {
    pub revision: u64,
    pub text: Vec<u16>,
    /// Extensión o nombre completo del archivo, para elegir la sintaxis.
    pub file_name: String,
    /// El control no conserva colores previos: hay que empezar de cero.
    pub reset: bool,
    pub ack: Ack,
    /// Fondo del editor, 0x00BBGGRR. Decide el tema y el contraste.
    pub background: u32,
}

#[derive(Debug)]
pub struct Batch {
    pub revision: u64,
    pub next_line: usize,
    /// Rango completo que cubre el lote, incluido el texto sin color propio.
    pub start: usize,
    pub end: usize,
    pub spans: Vec<Span>,
    pub done: bool,
    pub language: String,
}

#[derive(Clone, PartialEq, Eq)]
struct State {
    parse: ParseState,
    highlight: HighlightState,
}

struct Cache {
    syntax: String,
    background: u32,
    revision: u64,
    first_line: usize,
    hashes: Vec<u64>,
    /// `states[i]` es el estado al empezar la línea `i`.
    states: Vec<Arc<State>>,
    complete: bool,
}

pub struct Engine {
    syntaxes: SyntaxSet,
    /// Gramáticas propias. Solo se cargan al abrir un archivo que las usa.
    own: OnceCell<SyntaxSet>,
    /// Lenguajes usados desde la última liberación.
    compiled: Vec<String>,
    light: Theme,
    dark: Theme,
    cache: Option<Cache>,
}

impl Default for Engine {
    fn default() -> Self {
        let mut themes = ThemeSet::load_defaults().themes;
        let mut theme = |name| themes.remove(name).unwrap_or_default();
        Self {
            syntaxes: two_face::syntax::extra_newlines(),
            own: OnceCell::new(),
            compiled: Vec::new(),
            light: theme(LIGHT_THEME),
            dark: theme(DARK_THEME),
            cache: None,
        }
    }
}

/// El paquete no trae PowerShell sin código en C, y su HTTP no admite los
/// archivos de peticiones.
fn load_own() -> SyntaxSet {
    let mut builder = SyntaxSetBuilder::new();
    for source in [POWERSHELL, HTTP] {
        if let Ok(syntax) = SyntaxDefinition::load_from_str(source, true, None) {
            builder.add(syntax);
        }
    }
    builder.build()
}

impl Engine {
    /// Suelta las expresiones regulares compiladas, que en TypeScript pasan de
    /// 100 MB. Se vuelven a compilar al usarlas. Lo ya analizado sigue valiendo:
    /// las gramáticas cargadas otra vez son idénticas.
    pub fn release(&mut self) {
        self.syntaxes = two_face::syntax::extra_newlines();
        self.own = OnceCell::new();
        self.compiled.clear();
    }

    /// Anota el lenguaje que se va a usar y suelta los anteriores si son muchos.
    fn make_room_for(&mut self, name: String) {
        if self.compiled.contains(&name) {
            return;
        }
        if self.compiled.len() == MAX_COMPILED {
            self.release();
        }
        self.compiled.push(name);
    }

    fn find_syntax(&self, file_name: &str, first_line: &str) -> (&SyntaxSet, &SyntaxReference) {
        let extension = extension_of(file_name);
        let own = match extension.as_str() {
            "ps1" | "psm1" | "psd1" => Some("ps1"),
            "http" | "rest" => Some("http"),
            _ => None,
        };
        if let Some(own) = own {
            let set = self.own.get_or_init(load_own);
            if let Some(syntax) = set.find_syntax_by_extension(own) {
                return (set, syntax);
            }
        }
        let find = |name: &str| self.syntaxes.find_syntax_by_extension(name);
        let syntax = find(file_name)
            .or_else(|| find(alias(&extension)))
            .or_else(|| self.syntaxes.find_syntax_by_first_line(first_line))
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());
        (&self.syntaxes, syntax)
    }

    /// Analiza lo necesario y entrega lotes en orden. El último lleva `done`.
    /// Devuelve `false` si se canceló.
    pub fn run(
        &mut self,
        job: &Job,
        cancelled: impl Fn() -> bool,
        mut emit: impl FnMut(Batch),
    ) -> bool {
        let cached = self.cache.take();
        let lines: Vec<&[u16]> = job.text.split_inclusive(|&u| u == CR).collect();
        let first_line = String::from_utf16_lossy(lines.first().copied().unwrap_or(&[]));
        let name = self.find_syntax(&job.file_name, &first_line).1.name.clone();
        self.make_room_for(name);
        let (syntaxes, syntax) = self.find_syntax(&job.file_name, &first_line);
        let language = language_name(&syntax.name, &job.file_name);
        let theme = if luminance(job.background) < 0.18 {
            &self.dark
        } else {
            &self.light
        };
        let highlighter = Highlighter::new(theme);
        let palette = Palette {
            default: theme.settings.foreground.map(colorref),
            background: job.background,
        };
        let hashes: Vec<u64> = lines.iter().map(|line| hash_line(line)).collect();

        let old = cached
            .filter(|c| !job.reset && c.syntax == syntax.name && c.background == job.background);
        let plan = Plan::new(old.as_ref(), &hashes, job.ack);
        let (old_hashes_len, mut states, old_tail) = match old {
            Some(mut c) => {
                let tail = c.states.split_off(plan.start + 1);
                (c.hashes.len(), c.states, tail)
            }
            None => {
                let initial = State {
                    parse: ParseState::new(syntax),
                    highlight: HighlightState::new(&highlighter, ScopeStack::new()),
                };
                (0, vec![Arc::new(initial)], Vec::new())
            }
        };
        let old_state = |line: usize| -> Option<&Arc<State>> {
            line.checked_sub(plan.start + 1)
                .and_then(|i| old_tail.get(i))
        };

        let mut offset: usize = lines[..plan.start].iter().map(|l| l.len()).sum();
        let mut batch_start = offset;
        let mut spans = Vec::new();
        let mut shared: Vec<Arc<State>> = vec![states[plan.start].clone()];
        let mut line = plan.start;
        let mut buffer = String::new();
        let mut finished = true;

        while line < lines.len() {
            if cancelled() {
                finished = false;
                break;
            }
            if plan.can_stop_at(line) {
                let old_line = line + old_hashes_len - lines.len();
                let stable = if old_line == plan.start {
                    true
                } else {
                    old_state(old_line).is_some_and(|s| *s == states[line])
                };
                if stable {
                    states.extend_from_slice(&old_tail[old_line - plan.start..]);
                    break;
                }
            }
            let units = lines[line];
            let mut state = State::clone(&states[line]);
            if units.len() <= MAX_LINE_UNITS {
                to_utf8_line(units, &mut buffer);
                highlight_line(
                    &mut state,
                    &buffer,
                    offset,
                    offset + units.len(),
                    syntaxes,
                    &highlighter,
                    palette,
                    &mut spans,
                );
            }
            states.push(share(&mut shared, state));
            offset += units.len();
            line += 1;
            if (line - plan.start).is_multiple_of(LINES_PER_BATCH) {
                emit(Batch {
                    revision: job.revision,
                    next_line: line,
                    start: batch_start,
                    end: offset,
                    spans: std::mem::take(&mut spans),
                    done: false,
                    language: language.clone(),
                });
                batch_start = offset;
            }
        }

        if finished {
            emit(Batch {
                revision: job.revision,
                next_line: line,
                start: batch_start,
                end: offset,
                spans,
                done: true,
                language,
            });
        }
        let syntax = syntax.name.clone();
        let known = if finished { hashes.len() } else { line };
        self.cache = Some(Cache {
            syntax,
            background: job.background,
            revision: job.revision,
            first_line: plan.start,
            hashes: hashes[..known].to_vec(),
            states,
            complete: finished,
        });
        finished
    }
}

/// Desde qué línea analizar y a partir de cuál se puede parar.
struct Plan {
    start: usize,
    stop_from: Option<usize>,
}

impl Plan {
    fn new(old: Option<&Cache>, hashes: &[u64], ack: Ack) -> Self {
        let Some(old) = old else {
            return Self {
                start: 0,
                stop_from: None,
            };
        };
        let prefix = old
            .hashes
            .iter()
            .zip(hashes)
            .take_while(|(a, b)| a == b)
            .count();
        // Colores calculados que la interfaz nunca llegó a aplicar.
        let unapplied = match ack.revision == old.revision {
            true if ack.done => None,
            true => Some(ack.next_line.max(old.first_line)),
            false => Some(old.first_line),
        };
        let start = prefix
            .min(unapplied.unwrap_or(usize::MAX))
            .min(old.states.len() - 1);
        let stop_from = (old.complete && unapplied.is_none()).then(|| {
            let limit = old.hashes.len().min(hashes.len()) - prefix;
            let suffix = old
                .hashes
                .iter()
                .rev()
                .zip(hashes.iter().rev())
                .take(limit)
                .take_while(|(a, b)| a == b)
                .count();
            hashes.len() - suffix
        });
        Self { start, stop_from }
    }

    fn can_stop_at(&self, line: usize) -> bool {
        self.stop_from.is_some_and(|from| line >= from)
    }
}

fn hash_line(line: &[u16]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    line.iter().for_each(|&u| hasher.write_u16(u));
    hasher.finish()
}

fn share(shared: &mut Vec<Arc<State>>, state: State) -> Arc<State> {
    if let Some(i) = shared.iter().position(|s| **s == state) {
        // Los más usados quedan al final y se encuentran antes de expulsarse.
        let found = shared.remove(i);
        shared.push(found.clone());
        return found;
    }
    if shared.len() == SHARED_STATES {
        shared.remove(0);
    }
    let state = Arc::new(state);
    shared.push(state.clone());
    state
}

/// Copia la línea con LF final, que es lo que esperan las gramáticas. Una mitad
/// de par sustituto se vuelve U+FFFD, que también mide una unidad UTF-16.
fn to_utf8_line(units: &[u16], buffer: &mut String) {
    buffer.clear();
    let body = units.strip_suffix(&[CR]).unwrap_or(units);
    buffer.extend(char::decode_utf16(body.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')));
    buffer.push('\n');
}

#[expect(
    clippy::too_many_arguments,
    reason = "evita copiar el estado en cada línea"
)]
fn highlight_line(
    state: &mut State,
    line: &str,
    offset: usize,
    line_end: usize,
    syntaxes: &SyntaxSet,
    highlighter: &Highlighter,
    palette: Palette,
    spans: &mut Vec<Span>,
) {
    let Ok(ops) = state.parse.parse_line(line, syntaxes) else {
        return;
    };
    let mut start = offset;
    for (style, piece, _) in
        RangedHighlightIterator::new(&mut state.highlight, &ops, line, highlighter)
    {
        let end = (start + piece.chars().map(char::len_utf16).sum::<usize>()).min(line_end);
        let color = colorref(style.foreground);
        if Some(color) != palette.default && !piece.trim().is_empty() {
            let color = readable(color, palette.background);
            match spans.last_mut() {
                Some(last) if last.end == start && last.color == color => last.end = end,
                _ => spans.push(Span { start, end, color }),
            }
        }
        start = end;
    }
}

#[derive(Clone, Copy)]
struct Palette {
    /// Color normal del tema; ese texto usa el color del sistema.
    default: Option<u32>,
    background: u32,
}

/// Luminancia relativa según WCAG.
fn luminance(color: u32) -> f64 {
    let [r, g, b, _] = color.to_le_bytes().map(|c| {
        let c = f64::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Aclara u oscurece el color hasta que se distinga bien del fondo.
fn readable(color: u32, background: u32) -> u32 {
    let target = if luminance(background) < 0.18 {
        255.0
    } else {
        0.0
    };
    (0..=10)
        .map(|step| {
            let [r, g, b, _] = color.to_le_bytes().map(|c| {
                let c = f64::from(c);
                (c + (target - c) * f64::from(step) / 10.0) as u8
            });
            u32::from_le_bytes([r, g, b, 0])
        })
        .find(|&c| contrast(c, background) >= MIN_CONTRAST)
        .unwrap_or(color)
}

fn colorref(color: Color) -> u32 {
    u32::from_le_bytes([color.r, color.g, color.b, 0])
}

/// Hilo de coloreado. Se crea con el primer documento que lo necesita.
pub struct Worker {
    jobs: Sender<Job>,
    latest: Arc<AtomicU64>,
    batches: Arc<Mutex<Vec<Batch>>>,
}

impl Worker {
    /// `notify` se llama desde el hilo de coloreado al haber lotes nuevos.
    pub fn spawn(notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (jobs, receiver) = channel();
        let worker = Self {
            jobs,
            latest: Arc::default(),
            batches: Arc::default(),
        };
        let (latest, batches) = (worker.latest.clone(), worker.batches.clone());
        std::thread::Builder::new()
            .name("coloreado".into())
            .spawn(move || work(&receiver, &latest, &batches, &notify))?;
        Ok(worker)
    }

    pub fn submit(&self, job: Job) {
        self.cancel_before(job.revision);
        // Si el hilo terminó, el documento sigue editable sin color.
        let _ = self.jobs.send(job);
    }

    /// Descarta el trabajo de revisiones anteriores.
    pub fn cancel_before(&self, revision: u64) {
        self.latest.store(revision, Ordering::Release);
    }

    pub fn take_batches(&self) -> Vec<Batch> {
        std::mem::take(&mut *self.batches.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn work(jobs: &Receiver<Job>, latest: &AtomicU64, batches: &Mutex<Vec<Batch>>, notify: &dyn Fn()) {
    let mut engine = Engine::default();
    let mut released = true;
    loop {
        // Sin nada que liberar, el hilo no se despierta.
        let next = if released {
            jobs.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            jobs.recv_timeout(IDLE)
        };
        let mut job = match next {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                engine.release();
                released = true;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        released = false;
        while let Ok(newer) = jobs.try_recv() {
            let reset = job.reset || newer.reset;
            job = newer;
            job.reset = reset;
        }
        engine.run(
            &job,
            || latest.load(Ordering::Acquire) != job.revision,
            |batch| {
                batches
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(batch);
                notify();
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn units(text: &str) -> Vec<u16> {
        text.replace('\n', "\r").encode_utf16().collect()
    }

    fn job(revision: u64, text: &str, name: &str, ack: Ack) -> Job {
        Job {
            revision,
            text: units(text),
            file_name: name.into(),
            reset: false,
            ack,
            background: 0x00FF_FFFF,
        }
    }

    fn run(engine: &mut Engine, job: &Job) -> Vec<Batch> {
        let mut out = Vec::new();
        assert!(engine.run(job, || false, |b| out.push(b)));
        out
    }

    fn done(revision: u64) -> Ack {
        Ack {
            revision,
            next_line: 0,
            done: true,
        }
    }

    /// Reproduce lo que hace la interfaz y compara con un coloreado completo.
    fn paint(colors: &mut [u32], batches: &[Batch]) {
        for batch in batches {
            colors[batch.start..batch.end].fill(0);
            for span in &batch.spans {
                colors[span.start..span.end].fill(span.color);
            }
        }
    }

    fn full(text: &str, name: &str) -> Vec<u32> {
        let mut colors = vec![0; units(text).len()];
        paint(
            &mut colors,
            &run(&mut Engine::default(), &job(1, text, name, Ack::default())),
        );
        colors
    }

    #[test]
    fn target_languages_are_colored() {
        let page = "<p class=\"a\">x</p>";
        let xml = "<a b=\"c\">d</a>";
        for (name, source, language) in [
            ("a.sql", "SELECT a FROM b WHERE c = 'x' -- d", "SQL"),
            ("a.js", "const x = 'a'; // b", "JavaScript"),
            ("a.jsx", "const x = <div a=\"b\">c</div>;", "JSX"),
            (
                "a.ts",
                "interface A { x: number } const y: string = 'a';",
                "TypeScript",
            ),
            (
                "a.TSX",
                "const x: string = 'a'; const d = <p a=\"b\">c</p>;",
                "TSX",
            ),
            ("a.html", page, "HTML"),
            ("a.cshtml", page, "Razor como HTML"),
            ("a.css", ".a { color: #fff; /* c */ }", "CSS"),
            ("a.xml", xml, "XML"),
            ("a.csproj", xml, "XML"),
            ("a.yml", "a: \"x\" # c", "YAML"),
            ("a.md", "# T\r**b** `c`", "Markdown"),
            ("a.py", "def f(x): return 'a'  # c", "Python"),
            ("a.toml", "[a]\rb = \"c\" # d", "TOML"),
            ("Dockerfile", "FROM a", "Dockerfile"),
            (".gitignore", "# c\r*.x", "Git Ignore"),
            ("a.jsonc", "{ \"a\": 1 } // c", "JSON"),
        ] {
            let batches = run(
                &mut Engine::default(),
                &job(1, source, name, Ack::default()),
            );
            assert_eq!(batches.last().unwrap().language, language, "{name}");
            assert!(batches.iter().any(|b| !b.spans.is_empty()), "{name}");
        }
    }

    #[test]
    fn every_language_in_the_list_exists() {
        let engine = Engine::default();
        for (label, extension) in LANGUAGES {
            let name = format!("x.{extension}");
            let found = language_name(&engine.find_syntax(&name, "").1.name, &name);
            assert_eq!(found, *label);
        }
    }

    #[test]
    fn requests_are_colored() {
        let text = "@url = https://a.b\n### Lista\nPOST {{url}}/x\nAccept: text/html\n\n{ \"id\": 7, \"n\": \"{{url}}\" }\n";
        for name in ["a.http", "a.rest"] {
            let batches = run(&mut Engine::default(), &job(1, text, name, Ack::default()));
            assert_eq!(batches.last().unwrap().language, "HTTP");
            let mut colors = vec![0; units(text).len()];
            paint(&mut colors, &batches);
            for part in [
                "@url",
                "### Lista",
                "POST",
                "{{url}}/",
                "Accept",
                "\"id\"",
                "7",
            ] {
                assert_ne!(colors[text.find(part).unwrap()], 0, "{part}");
            }
            assert_ne!(
                colors[text.find("POST").unwrap()],
                colors[text.find("###").unwrap()]
            );
        }
    }

    #[test]
    fn releasing_memory_keeps_what_was_analyzed() {
        for (name, comment) in [("a.ts", "/* "), ("a.cs", "/* "), ("a.ps1", "<# ")] {
            let base = "function f() { return \"uno\"; }\n".repeat(50);
            let mut engine = Engine::default();
            let mut colors = vec![0; units(&base).len()];
            paint(
                &mut colors,
                &run(&mut engine, &job(1, &base, name, Ack::default())),
            );
            engine.release();
            // Una edición pequeña solo analiza lo suyo, y una grande, el resto.
            let small = base.replacen("uno", "dos", 1);
            let batches = run(&mut engine, &job(2, &small, name, done(1)));
            assert!(batches.last().unwrap().end < 200, "{name}");
            paint(&mut colors, &batches);
            assert_eq!(colors, full(&small, name), "{name}");
            engine.release();
            let large = format!("{comment}{small}");
            let mut colors = vec![0; units(&large).len()];
            paint(
                &mut colors,
                &run(&mut engine, &job(3, &large, name, done(2))),
            );
            assert_eq!(colors, full(&large, name), "{name}");
        }
    }

    #[test]
    fn powershell_grammar() {
        let source = "<# a\rb #>\rfunction Get-Uno($x) { if ($x -eq 1) { \"v $x `\" \" } }\r\
                      $y = @\"\rtexto # no\r\"@\rGet-Item 'a' # fin";
        let batches = run(
            &mut Engine::default(),
            &job(1, source, "a.ps1", Ack::default()),
        );
        assert_eq!(batches.last().unwrap().language, "PowerShell");
        let units: Vec<u16> = source.encode_utf16().collect();
        let color = |text: &str| {
            let at = String::from_utf16(&units).unwrap().find(text).unwrap();
            let mut spans = batches.iter().flat_map(|b| &b.spans);
            spans
                .find(|s| (s.start..s.end).contains(&at))
                .map(|s| s.color)
        };
        // El comentario de bloque sigue en la segunda línea.
        assert_eq!(color("b #>"), color("# fin"));
        assert!(color("# fin").is_some());
        // Una almohadilla dentro de un texto no es un comentario.
        assert_eq!(color("texto"), color("# no"));
        assert_ne!(color("# no"), color("# fin"));
        // La cadena termina y lo que sigue recupera su color.
        assert_eq!(color("Get-Uno"), color("Get-Item"));
        assert_ne!(color("function"), color("Get-Uno"));
    }

    #[test]
    fn initial_languages_are_recognized() {
        let mut engine = Engine::default();
        for (name, language) in [
            ("a.cs", "C#"),
            ("a.js", "JavaScript"),
            ("a.json", "JSON"),
            ("a.rs", "Rust"),
            ("a.mjs", "JavaScript"),
            ("a.h", "C++"),
            ("a.xaml", "XML"),
            (".editorconfig", "INI"),
            (".dockerignore", "Git Ignore"),
            ("global.asax", "HTML"),
            ("a.sql", "SQL"),
            ("a.py", "Python"),
            ("a.scss", "SCSS"),
            ("a.tsx", "TSX"),
            ("a.jsx", "JSX"),
            ("a.cshtml", "Razor como HTML"),
            ("A.RS", "Rust"),
            ("a.desconocida", "Texto plano"),
            ("LICENSE", "Texto plano"),
        ] {
            let batches = run(&mut engine, &job(1, "x\n", name, Ack::default()));
            assert_eq!(batches.last().unwrap().language, language, "{name}");
        }
    }

    #[test]
    fn spans_use_utf16_positions() {
        let text = "/* 😀é漢 */ let x = \"s\";\n";
        let source = units(text);
        let batches = run(
            &mut Engine::default(),
            &job(1, text, "a.rs", Ack::default()),
        );
        let spans = &batches[0].spans;
        let slice = |s: &Span| String::from_utf16(&source[s.start..s.end]).unwrap();
        assert_eq!(slice(&spans[0]).trim_end(), "/* 😀é漢 */");
        assert!(spans.iter().any(|s| slice(s) == "\"s\""));
        assert!(spans.iter().all(|s| s.end <= source.len()));
    }

    #[test]
    fn small_edit_only_recolors_its_line() {
        let text: String = (0..1000).map(|i| format!("let a{i} = {i};\n")).collect();
        let edited = text.replace("let a500 = 500;", "let b = \"x\";");
        let mut engine = Engine::default();
        run(&mut engine, &job(1, &text, "a.rs", Ack::default()));
        let batches = run(&mut engine, &job(2, &edited, "a.rs", done(1)));
        assert_eq!(batches.len(), 1);
        let source = units(&edited);
        let range = &source[batches[0].start..batches[0].end];
        assert_eq!(String::from_utf16_lossy(range), "let b = \"x\";\r");
    }

    #[test]
    fn incremental_result_equals_full_coloring() {
        let base: String = (0..450)
            .map(|i| format!("fn f{i}() {{ \"t{i}\"; }}\n"))
            .collect();
        let edits = [
            base.replacen("fn f3()", "/* fn f3()", 1),
            base.replacen("fn f3()", "/* fn f3()", 1)
                .replacen("fn f300()", "*/ fn f300()", 1),
            base.replacen("fn f3()", "\n\nfn f3()", 1),
            base.lines().skip(20).collect::<Vec<_>>().join("\n"),
            format!("{base}// fin"),
            String::new(),
            base.clone(),
        ];
        let mut engine = Engine::default();
        run(&mut engine, &job(1, &base, "a.rs", Ack::default()));
        let mut old_text = units(&base);
        let mut old_colors = full(&base, "a.rs");
        for (i, edit) in edits.iter().enumerate() {
            let revision = i as u64 + 2;
            let new_text = units(edit);
            // El control conserva el color del texto que no cambió.
            let prefix = old_text
                .iter()
                .zip(&new_text)
                .take_while(|(a, b)| a == b)
                .count();
            let room = old_text.len().min(new_text.len()) - prefix;
            let suffix = old_text
                .iter()
                .rev()
                .zip(new_text.iter().rev())
                .take(room)
                .take_while(|(a, b)| a == b)
                .count();
            let mut colors = vec![0; new_text.len()];
            colors[..prefix].copy_from_slice(&old_colors[..prefix]);
            let (n, o) = (new_text.len() - suffix, old_text.len() - suffix);
            colors[n..].copy_from_slice(&old_colors[o..]);
            paint(
                &mut colors,
                &run(
                    &mut engine,
                    &job(revision, edit, "a.rs", done(revision - 1)),
                ),
            );
            assert_eq!(colors, full(edit, "a.rs"), "edición {i}");
            old_text = new_text;
            old_colors = colors;
        }
    }

    #[test]
    fn cancelled_or_discarded_work_is_sent_again() {
        let text: String = (0..1000).map(|i| format!("let a{i} = {i};\n")).collect();
        let mut engine = Engine::default();
        let checks = Cell::new(0);
        let mut first = Vec::new();
        let finished = engine.run(
            &job(1, &text, "a.rs", Ack::default()),
            || {
                checks.set(checks.get() + 1);
                checks.get() > 700
            },
            |b| first.push(b),
        );
        assert!(!finished);
        // La interfaz solo aplicó el primer lote antes de la edición.
        let ack = Ack {
            revision: 1,
            next_line: first[0].next_line,
            done: false,
        };
        let edited = text.replace("let a900 = 900;", "let z = 1;");
        let batches = run(&mut engine, &job(2, &edited, "a.rs", ack));
        let mut colors = vec![0; units(&edited).len()];
        paint(&mut colors, &first[..1]);
        paint(&mut colors, &batches);
        assert_eq!(colors, full(&edited, "a.rs"));
        assert_eq!(batches[0].start, first[0].end);
        // Si no se aplicó nada de la revisión 2, se repite entera.
        let again = run(&mut engine, &job(3, &edited, "a.rs", ack));
        assert_eq!(again[0].start, batches[0].start);
    }

    #[test]
    fn colors_stay_readable_on_any_background() {
        let text = "// nota\nlet a: u32 = 1; let s = \"x\"; fn f() {}\n";
        for background in [0x00FF_FFFF, 0, 0x0020_2020, 0x0080_8080, 0x00F0_FFFF] {
            let mut job = job(1, text, "a.rs", Ack::default());
            job.background = background;
            let batches = run(&mut Engine::default(), &job);
            assert!(batches[0].spans.len() > 5);
            for span in &batches[0].spans {
                assert!(contrast(span.color, background) >= MIN_CONTRAST);
            }
        }
    }

    #[test]
    fn extreme_line_stays_plain() {
        let text = format!("{}\nlet a = 1;\n", "let x = 1;".repeat(5000));
        let batches = run(
            &mut Engine::default(),
            &job(1, &text, "a.rs", Ack::default()),
        );
        assert!(!batches[0].spans.is_empty());
        assert!(batches[0].spans.iter().all(|s| s.start > 50_000));
    }
}
