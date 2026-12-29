//! Carpeta abierta: árbol, sesión recordada y apertura por nombre.

use super::*;

impl App {
    pub(super) fn has_tree(&self) -> bool {
        self.tree_visible.get() && self.tree.root().is_some()
    }

    /// Muestra u oculta el árbol según haya carpeta y preferencia.
    fn refresh_tree_window(&self) {
        let show = self.has_tree();
        // SAFETY: ventanas propias. El foco no se queda en un árbol oculto.
        unsafe {
            if !show && GetFocus() == self.tree.hwnd() {
                let _ = SetFocus(Some(self.doc().editor.hwnd()));
            }
            let _ = ShowWindow(self.tree.hwnd(), if show { SW_SHOW } else { SW_HIDE });
        }
        self.layout();
        self.refresh_title();
    }

    pub(super) fn show_folder(&self, folder: &Path) -> bool {
        // Antes de que el árbol cambie de carpeta.
        self.save_session();
        if let Err(e) = self.tree.open(folder) {
            self.error("No se pudo abrir la carpeta.", &describe(folder, &e));
            return false;
        }
        self.tree_visible.set(true);
        self.refresh_tree_window();
        self.restore_session(folder);
        true
    }

    /// Coloca la ventana, aún oculta, donde estaba y devuelve cómo mostrarla.
    pub(super) fn restore_window(&self) -> SHOW_WINDOW_CMD {
        let saved = read_config(session::path()).ok().flatten();
        let saved = saved.and_then(|c| session::window(&config_text(&c)));
        let Some(window) = saved else {
            return SW_SHOWDEFAULT;
        };
        let [left, top, right, bottom] = window.place;
        let placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            showCmd: SW_HIDE.0 as u32,
            rcNormalPosition: RECT {
                left,
                top,
                right,
                bottom,
            },
            ..Default::default()
        };
        if right - left >= MIN_WINDOW && bottom - top >= MIN_WINDOW {
            // SAFETY: ventana propia. Windows la corrige si ese monitor ya no está.
            let _ = unsafe { SetWindowPlacement(self.hwnd, &placement) };
        }
        if window.maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWDEFAULT
        }
    }

    /// Al salir: ventana y archivos abiertos.
    pub(super) fn save_state(&self) {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: ventana propia y estructura con su tamaño.
        if unsafe { GetWindowPlacement(self.hwnd, &mut placement) }.is_ok() {
            let show = placement.showCmd;
            let minimized = show == SW_SHOWMINIMIZED.0 as u32;
            let place = placement.rcNormalPosition;
            let window = session::Window {
                maximized: show == SW_SHOWMAXIMIZED.0 as u32
                    || minimized && placement.flags.contains(WPF_RESTORETOMAXIMIZED),
                place: [place.left, place.top, place.right, place.bottom],
            };
            update_state(|json| session::set_window(json, window));
        }
        self.save_session();
    }

    /// Recuerda los archivos abiertos de la carpeta actual.
    fn save_session(&self) {
        let Some(folder) = self.tree.root() else {
            return;
        };
        if !self.preferences.borrow().remember {
            return;
        }
        let mut session = Session::default();
        for doc in self.docs.borrow().iter() {
            let Some(path) = doc.file.borrow().as_ref().map(|f| f.path.clone()) else {
                continue;
            };
            if Rc::ptr_eq(doc, &self.doc()) {
                session.active = session.files.len();
            }
            let caret = doc.editor.selection().start;
            session.files.push(OpenFile {
                path,
                line: doc.editor.line_of(caret),
                column: caret - doc.editor.line_start(caret).min(caret),
            });
        }
        update_state(|json| session::update(json, &folder, &session));
    }

    /// Recupera los archivos que la carpeta tenía abiertos, si aún no hay
    /// ninguno. Los que faltan se omiten y se avisa sin interrumpir.
    fn restore_session(&self, folder: &Path) {
        let blank = self.doc();
        let empty = self.docs.borrow().len() == 1
            && blank.file.borrow().is_none()
            && !blank.modified.get()
            && blank.editor.is_empty();
        if !empty || !self.preferences.borrow().remember {
            return;
        }
        let Ok(Some(content)) = read_config(session::path()) else {
            return;
        };
        let session = session::find(&config_text(&content), folder);
        let mut active = None;
        let mut missing = Vec::new();
        for (index, file) in session.files.iter().enumerate() {
            // Uno enorme bloquearía el arranque sin poder preguntar.
            let doc = (file_size(&file.path) < LARGE_FILE_BYTES)
                .then(|| read_file(&file.path).ok())
                .flatten()
                .and_then(|(d, info)| self.new_doc(&d.text, d.format, Some(info)));
            let Some(doc) = doc else {
                let name = file.path.file_name().unwrap_or(file.path.as_os_str());
                missing.push(name.to_string_lossy().into_owned());
                continue;
            };
            let caret = position_of(&doc.editor.text(), file.line, file.column);
            doc.editor.select(Selection {
                start: caret,
                end: caret,
            });
            doc.scroll_to_caret.set(true);
            if active.is_none() || index <= session.active {
                active = Some(doc.clone());
            }
            if Rc::ptr_eq(&self.doc(), &blank) {
                self.replace(&blank, doc);
            } else {
                self.add(doc);
            }
        }
        if let Some(doc) = active {
            self.activate(self.index_of(&doc));
        }
        if !missing.is_empty() {
            self.announce_later(&format!("No se pudo recuperar {}", missing.join(", ")));
        }
    }

    pub(super) fn open_folder(&self) {
        match self.modal(|| dialogs::open_folder(self.hwnd)) {
            Ok(Some(folder)) => {
                if self.show_folder(&folder) {
                    // SAFETY: ventana propia.
                    let _ = unsafe { SetFocus(Some(self.tree.hwnd())) };
                    self.announce_later(&format!("Carpeta {} abierta", tree::folder_name(&folder)));
                }
            }
            Ok(None) => {}
            Err(e) => self.error("No se pudo mostrar el diálogo de carpetas.", &e.message()),
        }
    }

    fn no_folder(&self) {
        let keys = self.shortcuts.borrow().label(command::OPEN_FOLDER);
        let hint = if keys.is_empty() {
            String::new()
        } else {
            format!(". Abre una con {keys}")
        };
        self.announce(&format!("No hay ninguna carpeta abierta{hint}"));
    }

    /// Órdenes que necesitan una carpeta abierta.
    pub(super) fn folder_command(&self, id: u16) {
        if self.tree.root().is_none() {
            self.no_folder();
            return;
        }
        match id {
            command::CLOSE_FOLDER => {
                self.save_session();
                self.tree.clear();
                self.refresh_tree_window();
                self.announce("Carpeta cerrada");
            }
            command::REFRESH_FOLDER => {
                self.tree.refresh();
                self.announce("Carpeta actualizada");
            }
            command::TOGGLE_TREE => {
                self.tree_visible.set(!self.tree_visible.get());
                self.refresh_tree_window();
                self.announce(if self.tree_visible.get() {
                    "Carpeta visible"
                } else {
                    "Carpeta oculta"
                });
            }
            command::FOCUS_TREE => {
                self.tree_visible.set(true);
                self.refresh_tree_window();
                // SAFETY: ventana propia.
                let _ = unsafe { SetFocus(Some(self.tree.hwnd())) };
            }
            _ => self.quick_open(),
        }
    }

    pub(super) fn open_from_tree(&self) {
        match self.tree.activate() {
            Ok(Some(path)) => {
                if self.load(&path) {
                    self.focus_editor();
                }
            }
            Ok(None) => {}
            Err(notice) => self.announce(&notice),
        }
    }

    pub(super) fn focus_editor(&self) {
        // SAFETY: ventana propia.
        let _ = unsafe { SetFocus(Some(self.doc().editor.hwnd())) };
    }

    /// Pasa por el texto, el árbol si está visible y las pestañas.
    pub(super) fn cycle_region(&self, forward: bool) {
        let mut regions = vec![self.doc().editor.hwnd()];
        if self.has_tree() {
            regions.push(self.tree.hwnd());
        }
        regions.push(self.tabs.hwnd());
        // SAFETY: ventanas propias.
        unsafe {
            let focus = GetFocus();
            let current = regions.iter().position(|&h| h == focus).unwrap_or(0);
            let step = if forward { 1 } else { regions.len() - 1 };
            let _ = SetFocus(Some(regions[(current + step) % regions.len()]));
        }
    }

    /// Diálogo para abrir un archivo de la carpeta por su nombre. La carpeta se
    /// recorre en otro hilo para no detener el teclado.
    fn quick_open(&self) {
        let Some(root) = self.tree.root() else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let ignored = self.preferences.borrow().ignored.clone();
        // El diálogo pregunta por el resultado varias veces por segundo.
        let walker = background::spawn(|| (), move || files::walk(&root, &ignored, &stop));
        let receiver = match walker {
            Ok(receiver) => receiver,
            Err(e) => {
                self.error("No se pudo recorrer la carpeta.", &e.to_string());
                return;
            }
        };
        let failed = Cell::new(false);
        let index: RefCell<Option<(Vec<Found>, bool)>> = RefCell::default();
        let results: RefCell<Vec<usize>> = RefCell::default();
        let speak_at: Cell<Option<Instant>> = Cell::default();
        let chosen: RefCell<Option<PathBuf>> = RefCell::default();
        let refresh = |form: &Form| {
            let index = index.borrow();
            let Some((files, _)) = index.as_ref() else {
                return;
            };
            let query = String::from_utf16_lossy(&form.text(field::FILTER));
            let found = files::search(files, &query);
            let labels = found.iter().take(MAX_RESULTS);
            form.set_list(field::LIST, labels.map(|&i| files[i].label.as_str()));
            *results.borrow_mut() = found;
            speak_at.set(Some(Instant::now() + RESULTS_DELAY));
        };
        let summary = || {
            let (index, results) = (index.borrow(), results.borrow());
            let Some((files, partial)) = index.as_ref() else {
                return String::new();
            };
            let Some(&first) = results.first() else {
                return "Sin resultados.".into();
            };
            let limit = if *partial {
                " La carpeta es muy grande y faltan archivos."
            } else {
                ""
            };
            format!(
                "{}. Primero: {}.{limit}",
                plural(results.len(), "archivo"),
                files[first].label
            )
        };
        let on_event = |form: &Form, event| match event {
            Event::Changed(_) => {
                refresh(form);
                false
            }
            Event::Tick => {
                if index.borrow().is_none() && !failed.get() {
                    match receiver.try_recv() {
                        Ok(walked) => {
                            *index.borrow_mut() = Some(walked);
                            refresh(form);
                        }
                        Err(TryRecvError::Empty) => {}
                        Err(TryRecvError::Disconnected) => {
                            failed.set(true);
                            form.say("No se pudo recorrer la carpeta.");
                        }
                    }
                }
                if speak_at.get().is_some_and(|at| Instant::now() >= at) {
                    speak_at.set(None);
                    form.say(&summary());
                }
                false
            }
            Event::Button(_) => {
                let (index, results) = (index.borrow(), results.borrow());
                let Some((files, _)) = index.as_ref() else {
                    form.say(if failed.get() {
                        "No se pudo recorrer la carpeta."
                    } else {
                        "Todavía se está recorriendo la carpeta."
                    });
                    return false;
                };
                let Some(&i) = form.chosen(field::LIST).and_then(|n| results.get(n)) else {
                    form.say("Sin resultados.");
                    return false;
                };
                *chosen.borrow_mut() = Some(files[i].path.clone());
                true
            }
        };
        let shown = self.modal(|| {
            form::show_with(
                self.hwnd,
                "Abrir por nombre",
                &[
                    Field::Text("&Nombre del archivo:", field::FILTER, ""),
                    Field::List("Arc&hivos:", field::LIST),
                ],
                &[(field::OPEN, "&Abrir")],
                "Cancelar",
                &[],
                &on_event,
            )
        });
        cancelled.store(true, Ordering::Relaxed);
        if let Err(e) = shown {
            self.error("No se pudo mostrar el diálogo.", &e.message());
        }
        let path = chosen.take();
        if let Some(path) = path
            && self.load(&path)
        {
            self.announce_later(&format!("Abierto {}", self.display_name()));
        }
    }
}
