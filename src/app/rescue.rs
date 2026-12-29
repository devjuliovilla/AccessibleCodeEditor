//! Copias y aviso cuando el programa falla.

use super::*;

thread_local! {
    /// La aplicación, solo en el hilo de interfaz y mientras atiende mensajes.
    pub(super) static RUNNING: Cell<Option<*const App>> = const { Cell::new(None) };
}

/// Un fallo interno termina el programa. Antes se guardan copias de lo que
/// tenga cambios y se explica, para que la ventana no desaparezca en silencio.
/// Un fallo en otro hilo no llega aquí: el texto sigue disponible.
pub(super) fn rescue_on_panic(app: &App) {
    RUNNING.set(Some(app));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        if let Some(app) = RUNNING.take() {
            // SAFETY: `run` retira el puntero antes de soltar la aplicación, y
            // solo existe en su propio hilo.
            unsafe { &*app }.rescue();
            std::process::exit(101);
        }
    }));
}

impl App {
    pub(super) fn rescue(&self) {
        // SAFETY: ventana propia. Deja de atender mensajes: el estado puede
        // haber quedado a medias.
        unsafe { SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0) };
        let folder = recovery::new_folder();
        let (mut saved, mut lost) = (0, Vec::new());
        if let Ok(docs) = self.docs.try_borrow() {
            for (index, doc) in docs.iter().enumerate() {
                if !doc.differs_from_saved() {
                    continue;
                }
                let name = match doc.file.try_borrow() {
                    Ok(file) if file.is_some() => doc.name(),
                    _ => "sin título.txt".into(),
                };
                let copied = folder.as_ref().is_some_and(|folder| {
                    let text = doc.editor.text();
                    recovery::save(folder, index + 1, &name, &text, doc.format.get()).is_ok()
                });
                if copied {
                    saved += 1;
                } else {
                    lost.push(name);
                }
            }
        }
        let mut detail = match (&folder, saved) {
            (Some(folder), 1..) => format!(
                "Tus archivos no se tocaron. Hay una copia de los cambios sin guardar en:\n{}",
                folder.display()
            ),
            _ if lost.is_empty() => "No había cambios sin guardar.".into(),
            _ => String::new(),
        };
        if !lost.is_empty() {
            detail += &format!("\nNo se pudo copiar: {}", lost.join(", "));
        }
        dialogs::error(
            None,
            "El editor tuvo un error interno y se va a cerrar.",
            &detail,
        );
    }
}
