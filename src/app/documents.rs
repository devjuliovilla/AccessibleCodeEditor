//! Documentos: pestañas, apertura, guardado y cierre.

use super::*;

impl App {
    /// Compara con lo guardado. Deshacer hasta ese punto limpia la marca.
    fn refresh_modified(&self) {
        let modified = self.doc().differs_from_saved();
        if self.doc().modified.replace(modified) != modified {
            self.refresh_title();
            self.refresh_status();
        }
    }

    pub(super) fn on_change(&self) {
        self.next_revision();
        self.doc().painted.set(false);
        self.painting.take();
        self.refresh_modified();
        self.set_timer(TIMER_HIGHLIGHT, HIGHLIGHT_DELAY_MS);
        self.set_timer(TIMER_STATUS, STATUS_DELAY_MS);
    }

    /// Documento activo.
    pub(super) fn doc(&self) -> Rc<Doc> {
        self.active.borrow().clone()
    }

    pub(super) fn index_of(&self, doc: &Rc<Doc>) -> usize {
        let docs = self.docs.borrow();
        docs.iter().position(|d| Rc::ptr_eq(d, doc)).unwrap_or(0)
    }

    pub(super) fn new_doc(
        &self,
        text: &[u16],
        format: Format,
        file: Option<FileInfo>,
    ) -> Option<Rc<Doc>> {
        match Doc::create(self.hwnd, text, format, file) {
            Ok(Some(doc)) => {
                apply_look(&doc.editor, &self.preferences.borrow(), None);
                Some(Rc::new(doc))
            }
            Ok(None) => {
                self.error(
                    "No se abrió el archivo para no dañarlo.",
                    "Contiene caracteres que el editor no puede conservar con exactitud.",
                );
                None
            }
            Err(e) => {
                self.error("No se pudo crear el editor.", &e.message());
                None
            }
        }
    }

    /// Añade una pestaña al final y pasa a ella.
    pub(super) fn add(&self, doc: Rc<Doc>) {
        let index = self.docs.borrow().len();
        self.tabs.insert(index, &doc.label());
        self.docs.borrow_mut().push(doc);
        self.activate(index);
    }

    /// Pone un documento en el lugar de otro, que se cierra.
    pub(super) fn replace(&self, old: &Rc<Doc>, new: Rc<Doc>) {
        // Al recargar se conserva lo que la persona eligió para el archivo.
        let same_file = match (&*old.file.borrow(), &*new.file.borrow()) {
            (Some(a), Some(b)) => a.path == b.path,
            _ => false,
        };
        if same_file {
            new.chosen_language
                .replace(old.chosen_language.borrow().clone());
            new.locked.set(old.locked.get());
            new.editor.set_read_only(new.is_read_only());
        }
        let index = self.index_of(old);
        self.docs.borrow_mut()[index] = new;
        self.activate(index);
        old.editor.destroy();
    }

    pub(super) fn activate(&self, index: usize) {
        let Some(new) = self.docs.borrow().get(index).cloned() else {
            return;
        };
        let old = self.active.replace(new.clone());
        self.tabs.select(index);
        if !Rc::ptr_eq(&old, &new) {
            // El motor de color solo recuerda un documento.
            let ack = self.ack.get();
            old.painted
                .set(old.painted.get() || (ack.done && ack.revision == self.revision.get()));
            old.color_reset.set(true);
            self.kill_timer(TIMER_HIGHLIGHT);
            self.kill_timer(TIMER_PAINT);
            self.painting.take();
            self.next_revision();
        }
        // El lector dice este nombre cuando el foco llega al texto.
        let _ = name_window(
            new.editor.hwnd(),
            &format!("{}, editor de código", new.label()),
        );
        self.layout();
        // SAFETY: ventanas propias. El foco pasa al nuevo editor antes de
        // ocultar el anterior, para que el lector no se quede sin foco.
        unsafe {
            let _ = ShowWindow(new.editor.hwnd(), SW_SHOW);
            if GetFocus() != self.tabs.hwnd() {
                let _ = SetFocus(Some(new.editor.hwnd()));
            }
            if !Rc::ptr_eq(&old, &new) {
                let _ = ShowWindow(old.editor.hwnd(), SW_HIDE);
            }
            if IsWindowVisible(self.hwnd).as_bool() && new.scroll_to_caret.take() {
                new.editor.show(new.editor.selection());
            }
        }
        self.refresh_title();
        self.refresh_status();
        if !new.painted.get() {
            if !self.color_enabled.get() {
                self.remove_colors();
                new.painted.set(true);
            }
            self.request_highlight();
        }
    }

    /// Invalida lo que el hilo de coloreado tenga en curso.
    pub(super) fn next_revision(&self) {
        self.revision.set(self.revision.get() + 1);
        if let Some(worker) = self.worker.get() {
            worker.cancel_before(self.revision.get());
        }
    }

    /// Pasa a la pestaña siguiente o anterior, dando la vuelta.
    pub(super) fn cycle(&self, forward: bool) {
        let count = self.docs.borrow().len();
        if count == 1 {
            self.announce("Solo hay un documento abierto");
            return;
        }
        let step = if forward { 1 } else { count - 1 };
        self.activate((self.index_of(&self.doc()) + step) % count);
    }

    pub(super) fn close_document(&self) {
        let doc = self.doc();
        if !self.resolve_changes() {
            return;
        }
        if let Some(file) = doc.file.borrow().as_ref() {
            self.closed.borrow_mut().push(file.path.clone());
        }
        let name = doc.name();
        if self.docs.borrow().len() == 1 {
            if let Some(blank) = self.new_doc(&[], Format::default(), None) {
                self.replace(&doc, blank);
                self.announce("Documento cerrado");
            }
            return;
        }
        let index = self.index_of(&doc);
        self.docs.borrow_mut().remove(index);
        self.tabs.remove(index);
        self.activate(index.min(self.docs.borrow().len() - 1));
        doc.editor.destroy();
        self.announce(&format!("Cerrado {name}. Activo, {}", self.doc().label()));
    }

    pub(super) fn reopen(&self) {
        let path = self.closed.borrow_mut().pop();
        match path {
            Some(path) => {
                if self.load(&path) {
                    self.announce(&format!("Abierto {}", self.display_name()));
                }
            }
            None => self.announce("No hay documentos cerrados que reabrir"),
        }
    }

    /// Pestaña que ya tiene abierto un archivo.
    fn find_open(&self, path: &Path) -> Option<usize> {
        let docs = self.docs.borrow();
        docs.iter().position(|doc| {
            let file = doc.file.borrow();
            file.as_ref().is_some_and(|f| same_file(&f.path, path))
        })
    }

    /// Lee un archivo en un documento nuevo, sin tocar los que hay abiertos.
    pub(super) fn read(&self, path: &Path) -> Option<Rc<Doc>> {
        const OPEN: i32 = 1001;
        let size = file_size(path);
        if (LARGE_FILE_BYTES..=MAX_FILE_BYTES).contains(&size) {
            let answer = self.ask(
                "El archivo es muy grande.",
                &format!(
                    "{}\nOcupa {} MB. El editor puede tardar en responder mientras lo abre.",
                    path.display(),
                    size / (1024 * 1024)
                ),
                &[(OPEN, "&Abrir"), (CANCEL, "&Cancelar")],
            );
            if answer != OPEN {
                return None;
            }
        }
        match read_file(path) {
            Ok((decoded, info)) => self.new_doc(&decoded.text, decoded.format, Some(info)),
            Err((message, detail)) => {
                self.error(message, &detail);
                None
            }
        }
    }

    /// Abre un archivo en su pestaña, o pasa a ella si ya estaba abierto.
    pub(super) fn load(&self, path: &Path) -> bool {
        if let Some(index) = self.find_open(path) {
            self.activate(index);
            return true;
        }
        let Some(doc) = self.read(path) else {
            return false;
        };
        let current = self.doc();
        let blank =
            current.file.borrow().is_none() && !current.modified.get() && current.editor.is_empty();
        if blank {
            self.replace(&current, doc);
        } else {
            self.add(doc);
        }
        if self.is_read_only() {
            self.error(
                "El archivo es de solo lectura.",
                "Puedes leerlo y usar Guardar como para crear una copia editable.",
            );
        }
        true
    }

    /// Resuelve los cambios de todos los documentos antes de salir.
    pub(super) fn resolve_all(&self) -> bool {
        const SAVE: i32 = 1001;
        const DISCARD: i32 = 1002;
        let changed = self.changed_docs();
        if let [only] = changed.as_slice() {
            self.activate(self.index_of(only));
            return self.resolve_changes();
        }
        if changed.is_empty() {
            return true;
        }
        let names: Vec<String> = changed.iter().map(|d| d.name()).collect();
        let answer = self.ask(
            &format!("Hay {} documentos con cambios. ¿Guardarlos?", changed.len()),
            &format!(
                "{}\nSi los descartas, no se podrán recuperar.",
                names.join("\n")
            ),
            &[
                (SAVE, "&Guardar todos"),
                (DISCARD, "&Descartar todos"),
                (CANCEL, "&Cancelar"),
            ],
        );
        match answer {
            SAVE => changed.iter().all(|doc| {
                self.activate(self.index_of(doc));
                self.save()
            }),
            DISCARD => true,
            _ => false,
        }
    }

    /// `true` si se puede sustituir o cerrar el documento actual.
    fn resolve_changes(&self) -> bool {
        const SAVE: i32 = 1001;
        const DISCARD: i32 = 1002;
        self.refresh_modified();
        if !self.doc().modified.get() {
            return true;
        }
        let answer = self.ask(
            &format!("¿Guardar los cambios de {}?", self.display_name()),
            "Si los descartas, no se podrán recuperar.",
            &[
                (SAVE, "&Guardar"),
                (DISCARD, "&Descartar"),
                (CANCEL, "&Cancelar"),
            ],
        );
        match answer {
            SAVE => self.save(),
            DISCARD => true,
            _ => false,
        }
    }

    pub(super) fn open(&self) {
        match self.modal(|| dialogs::open_file(self.hwnd)) {
            Ok(Some(path)) => {
                if self.load(&path) {
                    self.announce(&format!("Abierto {}", self.display_name()));
                }
            }
            Ok(None) => {}
            Err(e) => self.error("No se pudo mostrar el diálogo de abrir.", &e.message()),
        }
    }

    pub(super) fn save(&self) -> bool {
        const RELOAD: i32 = 1001;
        const SAVE_AS: i32 = 1002;
        const OVERWRITE: i32 = 1003;
        self.refresh_modified();
        let current = self
            .doc()
            .file
            .borrow()
            .as_ref()
            .map(|f| (f.path.clone(), f.stamp, f.read_only));
        let Some((path, stamp, read_only)) = current else {
            return self.save_as();
        };
        if read_only {
            let answer = self.ask(
                "El archivo es de solo lectura.",
                "Puedes guardar una copia con otro nombre.",
                &[(SAVE_AS, "&Guardar como"), (CANCEL, "&Cancelar")],
            );
            return answer == SAVE_AS && self.save_as();
        }
        let state = match storage::disk_state(&path, stamp) {
            Ok(state) => state,
            Err(e) => {
                self.save_failed(&path, &e);
                return false;
            }
        };
        if state == DiskState::Same && !self.doc().modified.get() {
            self.announce("No hay cambios que guardar");
            return true;
        }
        if state != DiskState::Same {
            let (question, buttons): (_, &[(i32, &str)]) = if state == DiskState::Missing {
                (
                    "El archivo ya no existe en el disco.",
                    &[
                        (SAVE_AS, "&Guardar como"),
                        (OVERWRITE, "&Crear de nuevo"),
                        (CANCEL, "&Cancelar"),
                    ],
                )
            } else {
                (
                    "Otro programa cambió el archivo.",
                    &[
                        (SAVE_AS, "&Guardar como"),
                        (RELOAD, "&Recargar y perder mis cambios"),
                        (OVERWRITE, "&Sobrescribir"),
                        (CANCEL, "&Cancelar"),
                    ],
                )
            };
            match self.ask(question, &path.display().to_string(), buttons) {
                SAVE_AS => return self.save_as(),
                RELOAD => {
                    let old = self.doc();
                    if let Some(new) = self.read(&path) {
                        self.replace(&old, new);
                        self.announce("Archivo recargado");
                    }
                    return false;
                }
                OVERWRITE => {}
                _ => return false,
            }
        }
        self.write_active(&path)
    }

    pub(super) fn save_as(&self) -> bool {
        let current = self.doc().file.borrow().as_ref().map(|f| f.path.clone());
        match self.modal(|| dialogs::save_file(self.hwnd, current.as_deref())) {
            Ok(Some(path)) => {
                let open = self.find_open(&path);
                if open.is_some_and(|i| i != self.index_of(&self.doc())) {
                    self.error(
                        "Ese archivo está abierto en otra pestaña.",
                        "Elige otro nombre o cierra antes esa pestaña. No se guardó nada.",
                    );
                    return false;
                }
                self.write_active(&path)
            }
            Ok(None) => false,
            Err(e) => {
                self.error("No se pudo mostrar el diálogo de guardar.", &e.message());
                false
            }
        }
    }

    fn save_failed(&self, path: &Path, error: &std::io::Error) {
        self.error(
            "No se pudo guardar.",
            &format!(
                "{}\nEl documento sigue abierto con tus cambios.",
                describe(path, error)
            ),
        );
    }

    /// Guarda todos los documentos con cambios. Solo muestra los que necesitan
    /// una respuesta, y al terminar vuelve al que estaba activo.
    pub(super) fn save_all(&self) {
        let active = self.index_of(&self.doc());
        let changed = self.changed_docs();
        if changed.is_empty() {
            self.announce("No hay cambios que guardar");
            return;
        }
        for doc in &changed {
            let ready = doc.file.borrow().as_ref().and_then(|f| {
                let is_same = storage::disk_state(&f.path, f.stamp)
                    .is_ok_and(|state| state == DiskState::Same);
                (is_same && !f.read_only && !doc.format.get().mixed_eol).then(|| f.path.clone())
            });
            if let Some(path) = ready {
                self.write(doc, &path);
            } else {
                self.activate(self.index_of(doc));
                self.save();
            }
        }
        if self.index_of(&self.doc()) != active {
            self.activate(active);
        }
        let pending: Vec<String> = self.changed_docs().iter().map(|d| d.name()).collect();
        let saved = changed.len().saturating_sub(pending.len());
        let message = match (saved, pending.is_empty()) {
            (1, true) => format!("Guardado {}", changed[0].name()),
            (_, true) => format!("Guardados {saved} documentos"),
            (0, false) => format!("Sin guardar: {}", pending.join(", ")),
            (_, false) => format!(
                "Guardados {saved} de {}. Sin guardar: {}",
                changed.len(),
                pending.join(", ")
            ),
        };
        self.announce_later(&message);
    }

    fn changed_docs(&self) -> Vec<Rc<Doc>> {
        let docs = self.docs.borrow();
        for doc in docs.iter() {
            doc.modified.set(doc.differs_from_saved());
        }
        docs.iter().filter(|d| d.modified.get()).cloned().collect()
    }

    fn write_active(&self, path: &Path) -> bool {
        let saved = self.write(&self.doc(), path);
        if saved {
            self.announce(&format!("Guardado {}", self.display_name()));
        }
        saved
    }

    fn write(&self, doc: &Rc<Doc>, path: &Path) -> bool {
        const NORMALIZE: i32 = 1001;
        let mut format = doc.format.get();
        if format.mixed_eol {
            let label = format.eol.label();
            let answer = self.ask(
                "El archivo mezcla distintos saltos de línea.",
                &format!("Para guardarlo, todos pasarán a ser {label}."),
                &[
                    (NORMALIZE, &format!("&Guardar con {label}")),
                    (CANCEL, "&Cancelar"),
                ],
            );
            if answer != NORMALIZE {
                return false;
            }
            format.mixed_eol = false;
        }
        let text = doc.editor.text();
        let Ok(bytes) = document::encode(&text, format) else {
            self.error(
                "No se pudo guardar.",
                &format!(
                    "{} contiene un carácter Unicode incompleto. Sigue abierto con tus cambios.",
                    doc.name()
                ),
            );
            return false;
        };
        let is_new = !path.exists();
        if let Err(e) = storage::save(path, &bytes) {
            self.save_failed(path, &e);
            return false;
        }
        let renamed = doc
            .file
            .borrow()
            .as_ref()
            .is_none_or(|f| f.path.extension() != path.extension());
        *doc.file.borrow_mut() = Some(FileInfo {
            path: path.to_path_buf(),
            stamp: Stamp::of(&bytes),
            read_only: false,
        });
        doc.editor.set_read_only(false);
        doc.format.set(format);
        doc.saved.set(Fingerprint::of(&text));
        doc.modified.set(doc.differs_from_saved());
        self.tabs.rename(self.index_of(doc), &doc.label());
        self.refresh_title();
        self.refresh_status();
        if renamed {
            doc.color_reset.set(true);
            self.request_highlight();
        }
        if is_new && self.tree.root().is_some_and(|root| path.starts_with(root)) {
            self.tree.refresh();
        }
        self.request_config_check();
        true
    }
}
