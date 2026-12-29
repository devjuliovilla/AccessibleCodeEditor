//! Buscar y reemplazar en el documento.

use super::*;

impl App {
    /// Texto que se propone al buscar: la selección, si cabe en una línea, o lo
    /// último que se buscó.
    fn suggested_search(&self) -> String {
        let Selection { start, end } = self.doc().editor.selection();
        let selected = if (1..=MAX_SUGGESTION).contains(&(end - start)) {
            self.doc().editor.text_range(start, end)
        } else {
            Vec::new()
        };
        if selected.is_empty() || selected.contains(&document::CR) {
            String::from_utf16_lossy(&self.query.borrow().text)
        } else {
            String::from_utf16_lossy(&selected)
        }
    }

    pub(super) fn show_search(&self, replacing: bool) {
        let suggestion = self.suggested_search();
        let replacement = String::from_utf16_lossy(&self.replacement.borrow());
        let (match_case, whole_word) = {
            let query = self.query.borrow();
            (query.match_case, query.whole_word)
        };
        let mut fields = vec![Field::Text("&Buscar:", field::FIND, &suggestion)];
        let mut buttons = vec![
            (field::NEXT, "Buscar &siguiente"),
            (field::PREVIOUS, "Buscar &anterior"),
        ];
        if replacing {
            fields.push(Field::Text(
                "Reemplazar p&or:",
                field::REPLACE,
                &replacement,
            ));
            buttons.push((field::REPLACE_ONE, "&Reemplazar"));
            buttons.push((field::REPLACE_ALL, "Reemplazar todo"));
        }
        fields.push(Field::Check(
            "Coincidir &mayúsculas",
            field::MATCH_CASE,
            match_case,
        ));
        fields.push(Field::Check(
            "Solo &palabras completas",
            field::WHOLE_WORD,
            whole_word,
        ));
        let title = if replacing { "Reemplazar" } else { "Buscar" };
        let on_button = |form: &Form, button| {
            let query = Query {
                text: form.text(field::FIND),
                match_case: form.is_checked(field::MATCH_CASE),
                whole_word: form.is_checked(field::WHOLE_WORD),
            };
            if query.text.is_empty() {
                form.say("Escribe el texto que quieres buscar.");
                return false;
            }
            *self.query.borrow_mut() = query;
            if replacing {
                *self.replacement.borrow_mut() = form.text(field::REPLACE);
            }
            match button {
                field::REPLACE_ONE => {
                    let text = self.replace_one();
                    form.say(&text);
                    false
                }
                field::REPLACE_ALL => self.replace_all(form),
                _ => match self.find(button == field::NEXT) {
                    // Al buscar se vuelve al texto; al reemplazar se sigue aquí.
                    Some(text) if !replacing => {
                        self.announce_later(&text);
                        true
                    }
                    Some(text) => {
                        form.say(&text);
                        false
                    }
                    None => {
                        form.say("Sin resultados.");
                        false
                    }
                },
            }
        };
        self.show_form(title, &fields, &buttons, &on_button);
    }

    pub(super) fn show_form(
        &self,
        title: &str,
        fields: &[Field],
        buttons: &[(u16, &str)],
        on_button: &dyn Fn(&Form, u16) -> bool,
    ) {
        let keys = if buttons.iter().any(|b| b.0 == field::REPLACE_ALL) {
            self.shortcuts
                .borrow()
                .accelerators_for(command::REPLACE_ALL, field::REPLACE_ALL)
        } else {
            Vec::new()
        };
        let shown = self.modal(|| form::show(self.hwnd, title, fields, buttons, &keys, on_button));
        if let Err(e) = shown {
            self.error("No se pudo mostrar el diálogo.", &e.message());
        }
    }

    /// Selecciona la aparición siguiente o anterior y la describe.
    pub(super) fn find(&self, forward: bool) -> Option<String> {
        let text = self.doc().editor.text();
        let all = search::find_all(&text, &self.query.borrow());
        let Selection { start, end } = self.doc().editor.selection();
        let Step {
            found,
            number,
            total,
            wrapped,
        } = search::step(&all, start, end, forward)?;
        self.doc().editor.show(Selection {
            start: found.start,
            end: found.end,
        });
        let turn = match (wrapped, forward) {
            (false, _) => "",
            (true, true) => "Desde el principio. ",
            (true, false) => "Desde el final. ",
        };
        Some(format!(
            "{turn}{number} de {total}, {}",
            self.describe_line(found.start)
        ))
    }

    pub(super) fn find_again(&self, forward: bool) {
        if self.query.borrow().text.is_empty() {
            self.show_search(false);
        } else {
            let text = self.find(forward);
            self.announce(text.as_deref().unwrap_or("Sin resultados"));
        }
    }

    /// Número y contenido de una línea, para anunciarla.
    pub(super) fn describe_line(&self, position: usize) -> String {
        let start = self.doc().editor.line_start(position);
        let end = (start + MAX_SPOKEN_LINE).min(self.doc().editor.len());
        let mut content = self.doc().editor.text_range(start, end);
        let stop = content.iter().position(|&u| u == document::CR);
        content.truncate(stop.unwrap_or(content.len()));
        let content = String::from_utf16_lossy(&content);
        let content = match content.trim() {
            "" => "en blanco",
            text => text,
        };
        format!(
            "línea {}: {content}",
            self.doc().editor.line_of(position) + 1
        )
    }

    /// Reemplaza la selección si es un resultado y pasa al siguiente.
    fn replace_one(&self) -> String {
        let Selection { start, end } = self.doc().editor.selection();
        let is_match = search::find_all(&self.doc().editor.text(), &self.query.borrow())
            .iter()
            .any(|m| (m.start, m.end) == (start, end));
        if !is_match {
            return self.find(true).unwrap_or_else(|| "Sin resultados.".into());
        }
        let text = self.replacement.borrow().clone();
        let caret = start + text.len();
        let edit = Edit {
            start,
            end,
            text,
            selection: Selection {
                start: caret,
                end: caret,
            },
        };
        if let Err(reason) = self.edit(&edit) {
            return reason;
        }
        match self.find(true) {
            Some(next) => format!("Reemplazado. {next}"),
            None => "Reemplazado. No quedan más.".into(),
        }
    }

    /// Devuelve si el diálogo debe cerrarse.
    fn replace_all(&self, form: &Form) -> bool {
        const REPLACE: i32 = 1001;
        let text = self.doc().editor.text();
        let all = search::find_all(&text, &self.query.borrow());
        let with = self.replacement.borrow().clone();
        let Some((span, replaced)) = search::replace_all(&text, &all, &with) else {
            form.say("Sin resultados.");
            return false;
        };
        let answer = dialogs::ask(
            Some(form.hwnd()),
            &format!("¿Reemplazar {}?", plural(all.len(), "resultado")),
            &format!(
                "Buscar: {}\nReemplazar por: {}\nDespués puedes deshacerlo con Ctrl+Z.",
                String::from_utf16_lossy(&self.query.borrow().text),
                match String::from_utf16_lossy(&with).as_str() {
                    "" => "nada, se borrará",
                    text => text,
                },
            ),
            &[(REPLACE, "&Reemplazar"), (CANCEL, "&Cancelar")],
        );
        if answer != REPLACE {
            return false;
        }
        let edit = Edit {
            start: span.start,
            end: span.end,
            text: replaced,
            selection: Selection {
                start: span.start,
                end: span.start,
            },
        };
        match self.edit(&edit) {
            Ok(()) => {
                self.announce_later(&plural(all.len(), "reemplazo"));
                true
            }
            Err(reason) => {
                form.say(&reason);
                false
            }
        }
    }
}
