//! Atajos, preferencias y sus archivos de configuración.

use super::*;

impl App {
    /// Atiende la tecla que sigue al primer paso de un atajo de dos.
    pub(super) fn translate_second_step(&self, message: &MSG) -> bool {
        let Some(table) = self.second_step.get() else {
            return false;
        };
        let modifiers = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN];
        let is_key = matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN);
        if !is_key
            || modifiers
                .iter()
                .any(|m| message.wParam.0 == usize::from(m.0))
        {
            return false;
        }
        self.cancel_second_step(false);
        // SAFETY: la tabla se destruye después de usarla.
        let used = unsafe { TranslateAcceleratorW(self.hwnd, table, message) } != 0;
        // SAFETY: tabla creada en `start_second_step` y ya sin uso.
        let _ = unsafe { DestroyAcceleratorTable(table) };
        if !used {
            self.announcer
                .say("Esa combinación no tiene ninguna acción");
        }
        true
    }

    pub(super) fn cancel_second_step(&self, destroy: bool) {
        if let Some(table) = self.second_step.take()
            && destroy
        {
            // SAFETY: tabla creada en `start_second_step` y ya sin uso.
            let _ = unsafe { DestroyAcceleratorTable(table) };
        }
    }

    pub(super) fn start_second_step(&self, prefix: u16) {
        self.cancel_second_step(true);
        let keys = self.shortcuts.borrow().second_step(prefix);
        // SAFETY: la lista vive durante la llamada.
        if let Ok(table) = unsafe { CreateAcceleratorTableW(&keys) } {
            self.second_step.set(Some(table));
        }
    }

    /// Vuelve a leer los archivos de configuración que hayan cambiado.
    pub(super) fn check_config(&self) {
        if self.busy.get() {
            return;
        }
        self.kill_timer(TIMER_CONFIG);
        let read = self.check_preferences().and(self.check_shortcuts());
        let blocked = read.is_err();
        if blocked {
            self.set_timer(TIMER_CONFIG, CONFIG_RETRY_MS);
        }
        // Se avisa una vez, no en cada intento.
        if self.config_blocked.replace(blocked) != blocked && blocked {
            self.announce_later("No se pudo leer la configuración. Se volverá a intentar");
        }
    }

    /// Si el archivo existe pero no se puede leer, no cambia nada.
    fn check_preferences(&self) -> io::Result<()> {
        let content = read_config(preferences::path())?;
        if *self.preferences_file.borrow() == content {
            return Ok(());
        }
        let (preferences, problems) = match &content {
            None => (Preferences::default(), Vec::new()),
            Some(content) => Preferences::parse(&config_text(content)),
        };
        *self.preferences_file.borrow_mut() = content;
        self.use_preferences(preferences);
        if !problems.is_empty() {
            let label = "Se usan los valores por defecto. &Errores:";
            self.show_list("Errores en las preferencias", label, &problems, &[]);
        }
        Ok(())
    }

    fn use_preferences(&self, preferences: Preferences) {
        if *self.preferences.borrow() == preferences {
            return;
        }
        let before = self.preferences.replace(preferences.clone());
        for doc in self.docs.borrow().iter() {
            apply_look(&doc.editor, &preferences, Some(&before));
        }
        self.layout();
        // Cambiar la letra no debe volver a colorear todo.
        if (before.theme, before.color) != (preferences.theme, preferences.color) {
            self.color_enabled.set(wants_color(&preferences));
            self.recolor_all();
        }
    }

    /// Cambia las preferencias, las aplica y las guarda.
    pub(super) fn change_preferences(&self, change: impl FnOnce(&mut Preferences)) {
        // El cambio parte de lo que hay en el archivo. Si no se puede leer se
        // aplica igual, pero más abajo no se escribe.
        let read = self.check_preferences();
        let mut preferences = self.preferences.borrow().clone();
        change(&mut preferences);
        self.use_preferences(preferences.clone());
        let save = || -> std::result::Result<(), String> {
            let path = preferences::path().ok_or("No se encontró la carpeta de configuración.")?;
            read.map_err(|e| describe(&path, &e))?;
            let current = read_config(Some(path.clone())).map_err(|e| describe(&path, &e))?;
            let json = preferences.to_json(current.as_deref().map(config_text).as_deref())?;
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder).map_err(|e| describe(folder, &e))?;
            }
            storage::save(&path, json.as_bytes()).map_err(|e| describe(&path, &e))?;
            // Lo que se acaba de escribir ya está aplicado.
            *self.preferences_file.borrow_mut() = Some(json.into_bytes());
            Ok(())
        };
        if let Err(reason) = save() {
            self.error(
                "El cambio se aplicó, pero no se pudo guardar para la próxima vez.",
                &reason,
            );
        }
    }

    pub(super) fn show_preferences(&self) {
        if let Err(e) = self.check_preferences() {
            self.error("No se pudieron leer las preferencias.", &e.to_string());
            return;
        }
        let now = self.preferences.borrow().clone();
        let mut fonts = editor::fixed_fonts();
        if !fonts.contains(&now.font) {
            fonts.insert(0, now.font.clone());
        }
        let font = fonts.iter().position(|f| *f == now.font).unwrap_or(0);
        let (themes, theme) = choices(THEMES, &now.theme);
        let (colors, color) = choices(COLORS, &now.color);
        let (sides, side) = choices(TREE_SIDES, &now.tree_on_right);
        let edit_file = Cell::new(false);
        let chosen: RefCell<Option<Preferences>> = RefCell::default();
        let on_button = |form: &Form, button| {
            if button == field::EDIT_FILE {
                edit_file.set(true);
                return true;
            }
            let number = |id, range: std::ops::RangeInclusive<u32>| {
                let text = String::from_utf16_lossy(&form.text(id));
                let value = text.trim().parse::<u32>().ok();
                value.filter(|n| range.contains(n))
            };
            let Some(font_size) = number(field::FONT_SIZE, FONT_SIZES) else {
                form.reject(field::FONT_SIZE, "El tamaño debe ser un número de 6 a 72.");
                return false;
            };
            let Some(tab_width) = number(field::TAB_WIDTH, TAB_WIDTHS) else {
                let reason = "El ancho del tabulador debe ser un número de 1 a 16.";
                form.reject(field::TAB_WIDTH, reason);
                return false;
            };
            let ignored = String::from_utf16_lossy(&form.text(field::IGNORED));
            let names = ignored.split(',').map(str::trim).filter(|n| !n.is_empty());
            *chosen.borrow_mut() = Some(Preferences {
                font: fonts[form.choice(field::FONT)].clone(),
                font_size,
                tab_width,
                spaces: form.is_checked(field::SPACES),
                wrap: form.is_checked(field::WRAP),
                theme: THEMES[form.choice(field::THEME)].0,
                color: COLORS[form.choice(field::COLOR)].0,
                tree_on_right: TREE_SIDES[form.choice(field::TREE_SIDE)].0,
                remember: form.is_checked(field::REMEMBER),
                ignored: names.map(str::to_owned).collect(),
            });
            true
        };
        let (size, tab) = (now.font_size.to_string(), now.tab_width.to_string());
        let ignored = now.ignored.join(", ");
        self.show_form(
            "Preferencias",
            &[
                Field::Choice("&Letra:", field::FONT, &fonts, font),
                Field::Text("&Tamaño, de 6 a 72:", field::FONT_SIZE, &size),
                Field::Text("&Ancho del tabulador:", field::TAB_WIDTH, &tab),
                Field::Choice("T&ema:", field::THEME, &themes, theme),
                Field::Choice("Colo&r de sintaxis:", field::COLOR, &colors, color),
                Field::Choice("Árbol de la car&peta:", field::TREE_SIDE, &sides, side),
                Field::Text("Carpetas &ignoradas:", field::IGNORED, &ignored),
                Field::Check(
                    "Aj&ustar las líneas al ancho de la ventana",
                    field::WRAP,
                    now.wrap,
                ),
                Field::Check(
                    "Sangrar con espacios los archivos que aún no tienen &sangría",
                    field::SPACES,
                    now.spaces,
                ),
                Field::Check(
                    "Recordar los archi&vos abiertos de cada carpeta",
                    field::REMEMBER,
                    now.remember,
                ),
            ],
            &[
                (field::SAVE, "&Guardar"),
                (field::EDIT_FILE, "Editar el &JSON"),
            ],
            &on_button,
        );
        if edit_file.get() {
            // Garantiza que el archivo exista y esté completo.
            self.change_preferences(|_| {});
            if let Some(path) = preferences::path() {
                self.load(&path);
            }
        }
        let chosen = chosen.take();
        if let Some(preferences) = chosen {
            self.change_preferences(|p| *p = preferences);
            self.announce_later("Preferencias guardadas");
        }
    }

    pub(super) fn zoom(&self, id: u16) {
        // El tamaño nuevo parte del que hay en el archivo. Si no se puede leer,
        // `change_preferences` lo explica.
        let _ = self.check_preferences();
        let now = self.preferences.borrow().font_size;
        let size = match id {
            command::ZOOM_IN => now + 1,
            command::ZOOM_OUT => now - 1,
            _ => DEFAULT_FONT_SIZE,
        };
        if FONT_SIZES.contains(&size) {
            self.change_preferences(|p| p.font_size = size);
            self.announce(&format!("Letra de {size} puntos"));
        } else {
            self.announce("No se puede cambiar más el tamaño");
        }
    }

    pub(super) fn choose_language(&self) {
        let names: Vec<String> = LANGUAGES.iter().map(|l| l.0.to_owned()).collect();
        let Some(index) = self.pick("Elegir lenguaje", "&Lenguajes:", &names) else {
            return;
        };
        let (label, extension) = LANGUAGES[index];
        let doc = self.doc();
        *doc.chosen_language.borrow_mut() = Some(format!("x.{extension}"));
        doc.color_reset.set(true);
        doc.painted.set(false);
        self.next_revision();
        if self.color_enabled.get() {
            self.request_highlight();
        }
        self.announce_later(&format!("Lenguaje {label}"));
    }

    pub(super) fn toggle_read_only(&self) {
        let doc = self.doc();
        if doc.file.borrow().as_ref().is_some_and(|f| f.read_only) {
            self.announce("Windows no permite modificar este archivo");
            return;
        }
        doc.locked.set(!doc.locked.get());
        doc.editor.set_read_only(doc.locked.get());
        self.refresh_title();
        self.refresh_status();
        self.announce(if doc.locked.get() {
            "Solo lectura activado"
        } else {
            "Solo lectura desactivado"
        });
    }

    pub(super) fn request_config_check(&self) {
        // SAFETY: ventana propia.
        let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CHECK_CONFIG, WPARAM(0), LPARAM(0)) };
    }

    /// Vuelve a leer el archivo de atajos si su contenido cambió.
    fn check_shortcuts(&self) -> io::Result<()> {
        let content = read_config(shortcuts::path())?;
        if *self.shortcuts_file.borrow() == content {
            return Ok(());
        }
        let (shortcuts, problems) = match &content {
            None => (Shortcuts::default(), Vec::new()),
            Some(content) => Shortcuts::parse(&config_text(content)),
        };
        *self.shortcuts_file.borrow_mut() = content;
        if let Err(e) = self.use_shortcuts(shortcuts) {
            self.error("No se pudieron aplicar los atajos.", &e.message());
        } else if !problems.is_empty() {
            let label = "Se usan los valores por defecto que estén libres. &Errores:";
            self.show_list("Errores en los atajos", label, &problems, &[]);
        }
        Ok(())
    }

    fn use_shortcuts(&self, shortcuts: Shortcuts) -> Result<()> {
        // SAFETY: el menú y la tabla antiguos se destruyen cuando la ventana
        // ya usa los nuevos.
        unsafe {
            let menu = build_menu(&shortcuts)?;
            let accelerators = CreateAcceleratorTableW(&shortcuts.accelerators())?;
            SetMenu(self.hwnd, Some(menu))?;
            let _ = DestroyMenu(self.menu.replace(menu));
            let _ = DestroyAcceleratorTable(self.accelerators.replace(accelerators));
        }
        *self.shortcuts.borrow_mut() = shortcuts;
        Ok(())
    }

    pub(super) fn show_shortcuts(&self) {
        let list = {
            let shortcuts = self.shortcuts.borrow();
            ACTIONS
                .iter()
                .map(|a| (shortcuts.label(a.command), a.title))
                .filter(|(keys, _)| !keys.is_empty())
                .map(|(keys, title)| format!("{keys}: {title}"))
                .chain(FIXED_KEYS.lines().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let customize = [(field::CUSTOMIZE, "&Personalizar")];
        if self.show_list("Atajos de teclado", "&Atajos:", &list, &customize) {
            self.edit_shortcuts();
        }
    }

    /// Elige un elemento de una lista. Devuelve su posición.
    pub(super) fn pick(&self, title: &str, label: &str, items: &[String]) -> Option<usize> {
        let filled = Cell::new(false);
        let chosen = Cell::new(None);
        let on_event = |form: &Form, event| match event {
            Event::Tick if !filled.replace(true) => {
                form.set_list(field::LIST, items.iter().map(String::as_str));
                false
            }
            Event::Button(_) => {
                chosen.set(form.chosen(field::LIST));
                true
            }
            _ => false,
        };
        let shown = self.modal(|| {
            let fields = [Field::List(label, field::LIST)];
            let buttons = [(field::OPEN, "&Elegir")];
            form::show_with(
                self.hwnd,
                title,
                &fields,
                &buttons,
                "Cancelar",
                &[],
                &on_event,
            )
        });
        if let Err(e) = shown {
            self.error("No se pudo mostrar la lista.", &e.message());
        }
        chosen.get()
    }

    /// Muestra textos en una lista que se recorre con las flechas, porque un
    /// aviso largo no se puede leer por partes. Devuelve si se pulsó un botón
    /// distinto de Cerrar.
    fn show_list(
        &self,
        title: &str,
        label: &str,
        items: &[String],
        buttons: &[(u16, &str)],
    ) -> bool {
        let filled = Cell::new(false);
        let pressed = Cell::new(false);
        let on_event = |form: &Form, event| match event {
            Event::Tick if !filled.replace(true) => {
                form.set_list(field::LIST, items.iter().map(String::as_str));
                false
            }
            Event::Button(_) => {
                pressed.set(true);
                true
            }
            _ => false,
        };
        let shown = self.modal(|| {
            let fields = [Field::List(label, field::LIST)];
            form::show_with(self.hwnd, title, &fields, buttons, "Cerrar", &[], &on_event)
        });
        if let Err(e) = shown {
            self.error("No se pudo mostrar la lista.", &e.message());
        }
        pressed.get()
    }

    /// Abre el archivo de atajos; si no existe, lo crea con los
    /// atajos en uso.
    pub(super) fn edit_shortcuts(&self) {
        let prepare = || -> std::io::Result<PathBuf> {
            let path = shortcuts::path().ok_or(std::io::ErrorKind::NotFound)?;
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            match std::fs::File::create_new(&path) {
                Ok(mut file) => {
                    let json = self.shortcuts.borrow().to_json();
                    std::io::Write::write_all(&mut file, json.as_bytes())?;
                }
                // Nunca se sobrescribe lo que la persona ya tenga.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            Ok(path)
        };
        match prepare() {
            Ok(path) => {
                if !self.load(&path) {
                    return;
                }
                match self.complete_shortcuts(&path) {
                    Ok(0) => {}
                    Ok(added) => self.announce_later(&format!(
                        "{} al archivo, agrupadas. {}",
                        if added == 1 {
                            "Se añadió 1 orden que faltaba".into()
                        } else {
                            format!("Se añadieron {added} órdenes que faltaban")
                        },
                        self.display_name()
                    )),
                    Err(e) => self.error(
                        "No se pudieron añadir los atajos que faltan.",
                        &e.to_string(),
                    ),
                }
            }
            Err(e) => self.error("No se pudo abrir el archivo de atajos.", &e.to_string()),
        }
    }

    /// Añade al archivo, ya abierto, las órdenes más nuevas que él. Antes guarda
    /// una copia. Con cambios sin guardar no hace nada.
    fn complete_shortcuts(&self, path: &Path) -> io::Result<usize> {
        let doc = self.doc();
        if doc.differs_from_saved() || self.is_read_only() {
            return Ok(0);
        }
        let content = std::fs::read(path)?;
        let Some((json, added)) = Shortcuts::complete(&config_text(&content)) else {
            return Ok(0);
        };
        std::fs::write(path.with_file_name("atajos.anterior.json"), &content)?;
        storage::save(path, json.as_bytes())?;
        if let Some(fresh) = self.read(path) {
            self.replace(&doc, fresh);
        }
        self.request_config_check();
        Ok(added)
    }
}
