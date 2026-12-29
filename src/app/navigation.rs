//! Navegación de código: definiciones, referencias, símbolos y vuelta atrás.

use super::*;
use crate::blocks::Blocks;

impl App {
    /// Analiza el documento actual. Si no se puede, explica por qué.
    fn source(&self) -> Option<Source> {
        let doc = self.doc();
        let name = doc.language_name().unwrap_or_default();
        let Some(language) = symbols::Language::of(&name) else {
            self.announce("La navegación de código funciona en C#, TypeScript y JavaScript");
            return None;
        };
        if doc.editor.len() > MAX_COLORED_UNITS {
            self.announce("El archivo es demasiado grande para la navegación de código");
            return None;
        }
        Source::parse(language, &doc.editor.text())
    }

    /// Bloques del documento, en cualquier lenguaje que los tenga.
    fn blocks(&self) -> Option<Blocks> {
        let doc = self.doc();
        if doc.editor.len() > MAX_COLORED_UNITS {
            self.announce("El archivo es demasiado grande para buscar sus bloques");
            return None;
        }
        let name = doc.language_name().unwrap_or_default();
        let blocks = Blocks::of(&name, &doc.editor.text());
        if blocks.is_none() {
            self.announce("No conozco los bloques de este tipo de archivo");
        }
        blocks
    }

    pub(super) fn caret(&self) -> usize {
        self.doc().editor.selection().end
    }

    fn move_caret(&self, position: usize) {
        let editor = &self.doc().editor;
        let position = position.min(editor.len());
        editor.show(Selection {
            start: position,
            end: position,
        });
    }

    pub(super) fn place(&self) -> Place {
        let doc = self.doc();
        Place {
            path: doc.file.borrow().as_ref().map(|f| f.path.clone()),
            position: self.caret(),
            doc: Rc::downgrade(&doc),
        }
    }

    /// Guarda la posición actual antes de un salto.
    fn remember_place(&self) {
        self.remember(self.place());
    }

    pub(super) fn remember(&self, place: Place) {
        self.forward.borrow_mut().clear();
        let mut back = self.back.borrow_mut();
        if back.len() == MAX_PLACES {
            back.remove(0);
        }
        back.push(place);
    }

    pub(super) fn travel(&self, back: bool) {
        let (from, to) = if back {
            (&self.back, &self.forward)
        } else {
            (&self.forward, &self.back)
        };
        let here = self.place();
        loop {
            let place = from.borrow_mut().pop();
            let Some(place) = place else {
                self.announce(if back {
                    "No hay una posición anterior"
                } else {
                    "No hay una posición siguiente"
                });
                return;
            };
            let open = place.doc.upgrade().and_then(|doc| {
                let docs = self.docs.borrow();
                docs.iter().position(|d| Rc::ptr_eq(d, &doc))
            });
            let same = Rc::as_ptr(&self.doc()) == place.doc.as_ptr();
            let shown = match (open, &place.path) {
                (Some(index), _) => {
                    if !same {
                        self.activate(index);
                    }
                    true
                }
                (None, Some(path)) if path.exists() => self.load(path),
                _ => false,
            };
            if shown {
                to.borrow_mut().push(here);
                self.move_caret(place.position);
                self.announce_arrival(same, "");
                return;
            }
        }
    }

    /// Dice dónde ha quedado el cursor. Al cambiar de documento el lector ya
    /// lee el nombre y la línea por el cambio de foco.
    fn announce_arrival(&self, same_document: bool, prefix: &str) {
        let line = self.describe_line(self.caret());
        if same_document {
            self.announce(&format!("{prefix}{line}"));
        } else {
            self.announce_later(&format!("{prefix}{}, {line}", self.display_name()));
        }
    }

    /// `search` falta si la persona eligió el resultado en una lista.
    fn jump(&self, location: &Location, search: Option<Search>) {
        let here = self.place();
        let before = self.doc();
        if let Some(path) = &location.path
            && !self.load(path)
        {
            return;
        }
        self.remember(here);
        self.move_caret(location.start);
        let same = Rc::ptr_eq(&before, &self.doc()) && search.is_some();
        let doubt = match search {
            Some(Search::Implementations) if !location.certain => "Posible implementación, ",
            Some(_) if !location.certain => "Posible definición, ",
            _ => "",
        };
        self.announce_arrival(same, doubt);
    }

    pub(super) fn look_up(&self, search: Search) {
        if let Some(old) = self.lookup.take() {
            old.cancelled.store(true, Ordering::Relaxed);
        }
        let Some(source) = self.source() else {
            return;
        };
        let position = self.caret();
        let Some(target) = source.target(position) else {
            self.announce("No hay ningún nombre en el cursor");
            return;
        };
        // Lo local no necesita buscar en la carpeta.
        let local = match search {
            Search::Definitions if source.is_definition(&target) => {
                self.announce(&format!("Ya estás en la definición de {}", target.name));
                return;
            }
            Search::Implementations if source.is_definition(&target) => Vec::new(),
            Search::Definitions | Search::Implementations => {
                source.local_definition(&target).into_iter().collect()
            }
            Search::References => source.local_references(&target).unwrap_or_default(),
        };
        if !local.is_empty() {
            let results = Results {
                locations: local,
                ..Results::default()
            };
            self.show_locations(search, &target.name, &results);
            return;
        }
        let name = target.name.clone();
        let path = self.doc().file.borrow().as_ref().map(|f| f.path.clone());
        let request = symbols::Request {
            search,
            target,
            source,
            path,
        };
        // Los documentos abiertos valen aunque estén fuera de la carpeta, y de
        // los que tienen cambios se usa el texto sin guardar.
        let mut open_files = Vec::new();
        let mut texts = HashMap::new();
        for doc in self.docs.borrow().iter() {
            if let Some(file) = doc.file.borrow().as_ref() {
                open_files.push(file.path.clone());
                if doc.modified.get() {
                    texts.insert(file.path.clone(), doc.editor.text());
                }
            }
        }
        let root = self.tree.root();
        let ignored = self.preferences.borrow().ignored.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let window = self.hwnd.0 as usize;
        let notify = move || {
            let window = Some(HWND(window as *mut _));
            // SAFETY: si la ventana ya no existe, la llamada solo falla.
            let _ = unsafe { PostMessageW(window, WM_LOOKUP, WPARAM(0), LPARAM(0)) };
        };
        let stop = cancelled.clone();
        let started = background::spawn(notify, move || {
            let key = |path: &Path| path.to_string_lossy().to_lowercase();
            let mut files = open_files;
            let open: HashSet<String> = files.iter().map(|p| key(p)).collect();
            let mut partial = false;
            if let Some(root) = root {
                let (found, limited) = files::walk(&root, &ignored, &stop);
                partial = limited;
                let paths = found.into_iter().map(|f| f.path);
                files.extend(paths.filter(|p| !open.contains(&key(p))));
            }
            let mut results = symbols::search(request, &files, &texts, &stop);
            results.partial |= partial;
            results
        });
        let results = match started {
            Ok(results) => results,
            Err(e) => {
                self.error("No se pudo buscar en la carpeta.", &e.to_string());
                return;
            }
        };
        // Solo se oye si tarda: el resultado lo sustituye.
        self.announce_later(&format!("Buscando {name}"));
        *self.lookup.borrow_mut() = Some(Lookup {
            results,
            cancelled,
            search,
            name,
            doc: self.doc(),
            position,
        });
    }

    pub(super) fn receive_lookup(&self) {
        if self.busy.get() {
            // `modal` lo atiende al cerrarse el diálogo.
            return;
        }
        let lookup = self.lookup.take();
        let Some(lookup) = lookup else {
            return;
        };
        let results = match lookup.results.try_recv() {
            Err(TryRecvError::Empty) => {
                // El aviso era de una búsqueda anterior.
                *self.lookup.borrow_mut() = Some(lookup);
                return;
            }
            Ok(results) => Some(results),
            Err(TryRecvError::Disconnected) => None,
        };
        self.kill_timer(TIMER_ANNOUNCE);
        self.pending_announcement.take();
        let Some(results) = results else {
            self.announce(&format!("Falló la búsqueda de {}", lookup.name));
            return;
        };
        if !Rc::ptr_eq(&lookup.doc, &self.doc()) || lookup.position != self.caret() {
            self.announce("Búsqueda cancelada, el cursor se ha movido");
            return;
        }
        self.show_locations(lookup.search, &lookup.name, &results);
    }

    /// Salta si hay un solo resultado. Si hay varios, deja elegir.
    fn show_locations(&self, search: Search, name: &str, results: &Results) {
        let found = results.locations.as_slice();
        let skipped = match results.skipped {
            0 => String::new(),
            count => format!("{} sin revisar", plural(count, "archivo")),
        };
        // Sin conocer el tipo solo se sabe que se llaman igual.
        let certain = found.iter().filter(|l| l.certain).count();
        let what = match search {
            Search::Definitions if certain == 0 && !found.is_empty() => "Definiciones posibles",
            Search::Definitions => "Definiciones",
            Search::References if certain == 0 && !found.is_empty() => "Referencias posibles",
            Search::References => "Referencias",
            Search::Implementations if certain == 0 && !found.is_empty() => {
                "Implementaciones posibles"
            }
            Search::Implementations => "Implementaciones",
        };
        let separator = if skipped.is_empty() { "" } else { ". " };
        if found.is_empty() {
            let has_folder = self.tree.root().is_some();
            let place = if has_folder {
                "en la carpeta"
            } else {
                "en los archivos abiertos. Abre una carpeta para buscar en ella"
            };
            let message = match &results.library {
                Some(owner) if owner == name => format!("{name} no está {place}"),
                Some(owner) => format!("{name} es de {owner}, que no está {place}"),
                None if search == Search::Implementations && results.at_target => {
                    format!("No hay otra implementación de {name}")
                }
                None if has_folder => {
                    format!("{what} de {name}: ninguna {place}. Puede ser de una biblioteca")
                }
                None => format!("{what} de {name}: ninguna {place}"),
            };
            self.announce(&format!("{message}{separator}{skipped}"));
            return;
        }
        if let [only] = found {
            if search != Search::References {
                self.jump(only, Some(search));
            } else {
                self.announce(&format!(
                    "No hay más referencias a {name}{separator}{skipped}"
                ));
            }
            return;
        }
        let root = self.tree.root();
        let labels: Vec<String> = found
            .iter()
            .map(|l| {
                let file = l.path.as_ref().map_or_else(String::new, |path| {
                    let short = root.as_ref().and_then(|r| path.strip_prefix(r).ok());
                    let folder = short.unwrap_or(path).parent();
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    match folder.filter(|f| !f.as_os_str().is_empty()) {
                        Some(folder) => format!("{name}, {}, ", folder.display()),
                        None => format!("{name}, "),
                    }
                });
                let doubt = if l.certain || certain == 0 {
                    ""
                } else {
                    "posible, "
                };
                format!("{doubt}{file}línea {}: {}", l.line, l.text)
            })
            .collect();
        let more = if results.partial {
            ", lista incompleta"
        } else {
            ""
        };
        let separator = if skipped.is_empty() { "" } else { ", " };
        let count = match found.len() - certain {
            doubtful if certain > 0 && doubtful > 0 => format!("{certain} y {doubtful} posibles"),
            _ => found.len().to_string(),
        };
        let title = format!("{what} de {name}: {count}{more}{separator}{skipped}");
        if let Some(index) = self.pick(&title, "&Resultados:", &labels) {
            self.jump(&found[index], None);
        }
    }

    pub(super) fn show_symbols(&self) {
        let Some(source) = self.source() else {
            return;
        };
        let symbols = source.symbols();
        let listed: Vec<usize> = (0..symbols.len())
            .filter(|&i| symbols[i].is_listed())
            .collect();
        if listed.is_empty() {
            self.announce("El archivo no tiene símbolos");
            return;
        }
        let label = |symbol: &Symbol| {
            let parent = symbol.parent.map(|p| &symbols[p]);
            let parent = parent.map_or(String::new(), |p| format!(" de {}", p.name));
            let line = source.line(symbol.start);
            format!("{}, {}{parent}, línea {line}", symbol.name, symbol.kind)
        };
        let labels: Vec<String> = listed.iter().map(|&i| label(&symbols[i])).collect();
        // Se empieza en el símbolo donde está el cursor.
        let current = symbols::context(&symbols, self.caret())
            .first()
            .and_then(|s| listed.iter().position(|&i| symbols[i].start == s.start));
        let results: RefCell<Vec<usize>> = RefCell::default();
        let filled = Cell::new(false);
        let speak_at: Cell<Option<Instant>> = Cell::default();
        let chosen = Cell::new(None);
        let refresh = |form: &Form| {
            let query = String::from_utf16_lossy(&form.text(field::FILTER)).to_lowercase();
            let terms: Vec<&str> = query.split_whitespace().collect();
            let mut found: Vec<usize> = (0..listed.len())
                .filter(|&i| {
                    let name = symbols[listed[i]].name.to_lowercase();
                    terms.iter().all(|t| name.contains(t))
                })
                .collect();
            if let Some(first) = terms.first() {
                // Primero los que empiezan igual, en el orden del archivo.
                found.sort_by_key(|&i| !symbols[listed[i]].name.to_lowercase().starts_with(first));
            }
            form.set_list(field::LIST, found.iter().map(|&i| labels[i].as_str()));
            *results.borrow_mut() = found;
        };
        let on_event = |form: &Form, event| match event {
            Event::Changed(_) => {
                refresh(form);
                speak_at.set(Some(Instant::now() + RESULTS_DELAY));
                false
            }
            Event::Tick => {
                if !filled.replace(true) {
                    refresh(form);
                    if let Some(index) = current {
                        form.choose(field::LIST, index);
                    }
                }
                if speak_at.get().is_some_and(|at| Instant::now() >= at) {
                    speak_at.set(None);
                    let results = results.borrow();
                    form.say(&match results.first() {
                        Some(&first) => {
                            let count = plural(results.len(), "símbolo");
                            format!("{count}. Primero: {}", labels[first])
                        }
                        None => "Sin resultados.".into(),
                    });
                }
                false
            }
            Event::Button(_) => {
                let results = results.borrow();
                let index = form.chosen(field::LIST).and_then(|n| results.get(n));
                let Some(&index) = index else {
                    form.say("Sin resultados.");
                    return false;
                };
                chosen.set(Some(symbols[listed[index]].start));
                true
            }
        };
        let shown = self.modal(|| {
            form::show_with(
                self.hwnd,
                "Ir a un símbolo",
                &[
                    Field::Text("&Nombre del símbolo:", field::FILTER, ""),
                    Field::List("&Símbolos:", field::LIST),
                ],
                &[(field::OPEN, "&Ir")],
                "Cancelar",
                &[],
                &on_event,
            )
        });
        if let Err(e) = shown {
            self.error("No se pudo mostrar el diálogo.", &e.message());
        }
        if let Some(position) = chosen.get() {
            self.remember_place();
            self.move_caret(position);
            let line = self.describe_line(position);
            self.announce_later(&line);
        }
    }

    pub(super) fn next_symbol(&self, forward: bool) {
        let Some(source) = self.source() else {
            return;
        };
        let symbols = source.symbols();
        let caret = self.caret();
        let doc = self.doc();
        // Lo contraído se salta entero.
        let major = symbols
            .iter()
            .filter(|s| s.is_major() && !doc.editor.is_folded(s.start));
        let next = if forward {
            major.filter(|s| s.start > caret).min_by_key(|s| s.start)
        } else {
            major.filter(|s| s.start < caret).max_by_key(|s| s.start)
        };
        let Some(symbol) = next else {
            self.announce(if forward {
                "No hay más símbolos"
            } else {
                "No hay símbolos anteriores"
            });
            return;
        };
        self.move_caret(symbol.start);
        let line = source.line(symbol.start);
        self.announce(&format!("{} {}, línea {line}", symbol.kind, symbol.name));
    }

    pub(super) fn say_context(&self) {
        let Some(source) = self.source() else {
            return;
        };
        let symbols = source.symbols();
        let names: Vec<String> = symbols::context(&symbols, self.caret())
            .iter()
            .map(|s| format!("{} {}", s.kind, s.name))
            .collect();
        if names.is_empty() {
            self.announce("Fuera de cualquier clase o función");
        } else {
            self.announce(&names.join(", "));
        }
    }

    pub(super) fn go_to_block_edge(&self) {
        let Some(blocks) = self.blocks() else {
            return;
        };
        let caret = self.caret();
        let name = self.doc().language_name().unwrap_or_default();
        // El árbol de C# y TypeScript distingue mejor las cabeceras.
        let edge = if symbols::Language::of(&name).is_some() && !blocks.is_in_tag(caret) {
            self.source().and_then(|s| s.block_edge(caret))
        } else {
            blocks.edge(caret)
        };
        let Some((position, is_start)) = edge else {
            self.announce("El cursor no está en un bloque");
            return;
        };
        self.move_caret(position);
        let edge = if is_start { "Principio" } else { "Final" };
        self.announce_arrival(true, &format!("{edge}, "));
    }

    pub(super) fn toggle_block(&self) {
        let doc = self.doc();
        let editor = &doc.editor;
        let caret = self.caret();
        let message = if let Some(lines) = editor.folded_lines(caret) {
            editor.unfold(caret);
            format!("Bloque expandido, {}", plural(lines, "línea"))
        } else {
            let Some(blocks) = self.blocks() else {
                return;
            };
            let Some(block) = blocks.lines(caret) else {
                self.announce("El cursor no está en un bloque de varias líneas");
                return;
            };
            if let Err(e) = editor.fold(block) {
                self.error("No se pudo contraer el bloque.", &e.message());
                return;
            }
            let lines = editor.folded_lines(self.caret()).unwrap_or_default();
            let message = format!("Bloque contraído, {}", plural(lines, "línea"));
            if self.caret() == caret {
                message
            } else {
                format!("{message}. Ahora, {}", self.describe_line(self.caret()))
            }
        };
        // El aviso ya lo dice: que no se repita al mirar la línea.
        doc.seen_line.set(Some(editor.line_of(self.caret())));
        self.announce(&message);
    }

    /// Al llegar a la cabecera de un bloque contraído, lo dice tras la línea.
    pub(super) fn say_folded(&self) {
        let doc = self.doc();
        let caret = self.caret();
        let line = Some(doc.editor.line_of(caret));
        if doc.seen_line.replace(line) != line
            && let Some(lines) = doc.editor.folded_lines(caret)
        {
            self.announcer
                .add(&format!("Contraído, {}", plural(lines, "línea")));
        }
    }

    pub(super) fn show_go_to_line(&self) {
        let count = self.doc().editor.line_count();
        let current = self.doc().editor.line_of(self.doc().editor.selection().end) + 1;
        let on_button = |form: &Form, _| {
            let input = String::from_utf16_lossy(&form.text(field::LINE));
            match search::go_to(&self.doc().editor.text(), &input) {
                Ok(position) => {
                    self.remember_place();
                    self.doc().editor.show(Selection {
                        start: position,
                        end: position,
                    });
                    let line = self.describe_line(position);
                    self.announce_later(&line);
                    true
                }
                Err(GoToError::NotANumber) => {
                    form.say("Escribe un número de línea, o línea y columna como 12:5.");
                    false
                }
                Err(GoToError::OutOfRange) => {
                    form.say(&format!("La línea debe estar entre 1 y {count}."));
                    false
                }
            }
        };
        self.show_form(
            "Ir a la línea",
            &[Field::Text(
                &format!("&Línea, de 1 a {count}:"),
                field::LINE,
                &current.to_string(),
            )],
            &[(field::GO, "&Ir")],
            &on_button,
        );
    }
}
