//! Órdenes que cambian líneas enteras y la sangría.

use super::*;

impl App {
    /// Aplica una edición calculada. El error es el texto para la persona.
    pub(super) fn edit(&self, edit: &Edit) -> std::result::Result<(), String> {
        if self.is_read_only() {
            return Err("El archivo es de solo lectura".into());
        }
        // El texto sustituido pierde sus colores aunque la línea no cambie.
        self.doc().color_reset.set(true);
        self.doc().block_edits.set(true);
        self.doc()
            .editor
            .apply(edit)
            .map_err(|e| format!("No se pudo cambiar el texto. {}", e.message()))
    }

    /// La sangría que ya usa el documento o, si no tiene, la preferida.
    fn indent_unit(&self, text: &[u16]) -> Vec<u16> {
        lines::indent_unit(text).unwrap_or_else(|| {
            let preferences = self.preferences.borrow();
            if preferences.spaces {
                vec![u16::from(b' '); preferences.tab_width as usize]
            } else {
                vec![u16::from(b'\t')]
            }
        })
    }

    /// Devuelve `false` si el control debe insertar su propio tabulador, que
    /// así se deshace junto con lo escrito alrededor.
    pub(super) fn insert_tab(&self) -> bool {
        if self.is_read_only() {
            return true;
        }
        let editor = &self.doc().editor;
        let start = editor.selection().start;
        let unit = self.indent_unit(&editor.text());
        if unit.first() == Some(&u16::from(b'\t')) {
            return false;
        }
        let column = start - editor.line_start(start).min(start);
        editor.insert(&lines::tab_text(&unit, column));
        true
    }

    pub(super) fn edit_lines(&self, id: u16) {
        let text = self.doc().editor.text();
        let selection = self.doc().editor.selection();
        let count = lines::count(&text, selection);
        let subject = if count == 1 {
            "Línea".to_owned()
        } else {
            format!("{count} líneas")
        };
        let ending = if count == 1 { "" } else { "s" };
        let mut commented = false;
        let (edit, impossible) = match id {
            command::MOVE_UP => (
                lines::move_up(&text, selection),
                "Ya está al principio del documento",
            ),
            command::MOVE_DOWN => (
                lines::move_down(&text, selection),
                "Ya está al final del documento",
            ),
            command::DUPLICATE => (Some(lines::duplicate(&text, selection)), ""),
            command::DELETE_LINE => (lines::delete(&text, selection), "No hay nada que eliminar"),
            command::INDENT => (
                lines::indent(&text, selection, &self.indent_unit(&text)),
                "No hay texto al que dar sangría",
            ),
            command::OUTDENT => (
                lines::outdent(&text, selection, &self.indent_unit(&text)),
                "No hay sangría que quitar",
            ),
            _ => {
                let Some(token) =
                    lines::comment_token(&self.doc().language_name().unwrap_or_default())
                else {
                    self.announce("Este tipo de archivo no tiene comentarios de línea");
                    return;
                };
                let result = lines::toggle_comment(&text, selection, token);
                commented = result.as_ref().is_some_and(|r| r.1);
                (result.map(|r| r.0), "No hay texto que comentar")
            }
        };
        let Some(edit) = edit else {
            self.announce(impossible);
            return;
        };
        if let Err(reason) = self.edit(&edit) {
            self.announce(&reason);
            return;
        }
        let place = self.doc().editor.line_of(edit.selection.start) + 1;
        let message = match id {
            command::MOVE_UP | command::MOVE_DOWN => {
                format!("{subject} movida{ending} a la línea {place}")
            }
            command::DUPLICATE => format!("{subject} duplicada{ending} en la línea {place}"),
            command::DELETE_LINE => format!(
                "{subject} eliminada{ending}. Ahora, {}",
                self.describe_line(edit.selection.start)
            ),
            command::INDENT => "Sangría aumentada".into(),
            command::OUTDENT => "Sangría reducida".into(),
            _ if commented => format!("{subject} comentada{ending}"),
            _ => format!("{subject} descomentada{ending}"),
        };
        self.announce(&message);
    }

    /// Cada ventana es un proceso aparte: si una falla, las demás siguen.
    pub(super) fn new_window(&self) {
        let started =
            std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn());
        if let Err(e) = started {
            self.error("No se pudo abrir otra ventana.", &e.to_string());
        }
    }
}
