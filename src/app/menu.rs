//! Barra de menús.

use super::*;

type MenuItem = Option<(u16, &'static str)>;

pub(super) fn build_menu(shortcuts: &Shortcuts) -> Result<HMENU> {
    const FILE: &[MenuItem] = &[
        Some((command::NEW, "&Nuevo")),
        Some((command::NEW_WINDOW, "Nueva &ventana")),
        Some((command::OPEN, "&Abrir…")),
        Some((command::OPEN_FOLDER, "Abrir carpe&ta…")),
        Some((command::QUICK_OPEN, "Abrir por n&ombre…")),
        None,
        Some((command::SAVE, "&Guardar")),
        Some((command::SAVE_AS, "Guardar &como…")),
        Some((command::SAVE_ALL, "Guardar to&do")),
        None,
        Some((command::CLOSE, "Ce&rrar documento")),
        Some((command::REOPEN, "Rea&brir el último cerrado")),
        Some((command::CLOSE_FOLDER, "C&errar carpeta")),
        None,
        Some((command::PREFERENCES, "Pre&ferencias…")),
        Some((command::EDIT_SHORTCUTS, "&Personalizar atajos")),
        None,
        Some((command::EXIT, "&Salir\tAlt+F4")),
    ];
    const EDIT: &[MenuItem] = &[
        Some((command::UNDO, "&Deshacer")),
        Some((command::REDO, "&Rehacer")),
        None,
        Some((command::CUT, "Cor&tar")),
        Some((command::COPY, "&Copiar")),
        Some((command::PASTE, "&Pegar")),
        None,
        Some((command::SELECT_ALL, "&Seleccionar todo")),
        None,
        Some((command::FIND, "&Buscar…")),
        Some((command::FIND_NEXT, "Resultado si&guiente")),
        Some((command::FIND_PREVIOUS, "Resultado a&nterior")),
        Some((command::REPLACE, "Reempla&zar…")),
        None,
        Some((command::MOVE_UP, "Mover línea &arriba")),
        Some((command::MOVE_DOWN, "Mover línea aba&jo")),
        Some((command::DUPLICATE, "Dup&licar línea")),
        Some((command::DELETE_LINE, "El&iminar línea")),
        Some((command::COMMENT, "C&omentar o descomentar")),
        Some((command::INDENT, "A&umentar sangría")),
        Some((command::OUTDENT, "R&educir sangría\tMayús+Tab")),
        None,
        Some((command::READ_ONLY, "Solo lect&ura")),
    ];
    const VIEW: &[MenuItem] = &[
        Some((command::COLOR, "&Colorear sintaxis")),
        Some((command::LANGUAGE, "Elegir &lenguaje…")),
        Some((command::WRAP, "Ajuste de lí&nea")),
        Some((command::FOLD, "Contraer o expandir &bloque")),
        None,
        Some((command::ZOOM_IN, "Letra más &grande")),
        Some((command::ZOOM_OUT, "Letra más pe&queña")),
        Some((command::ZOOM_RESET, "&Tamaño original")),
        None,
        Some((command::TOGGLE_TREE, "Mostrar car&peta")),
        Some((command::REFRESH_FOLDER, "&Actualizar carpeta")),
    ];
    const NAVIGATE: &[MenuItem] = &[
        Some((command::GO_TO_LINE, "Ir a la &línea…")),
        Some((command::SYMBOLS, "Ir a un sí&mbolo…")),
        Some((command::DEFINITION, "Ir a la &definición")),
        Some((command::REFERENCES, "B&uscar referencias")),
        Some((command::IMPLEMENTATION, "Ir a la &implementación")),
        Some((command::BACK, "&Volver")),
        Some((command::FORWARD, "Avan&zar")),
        None,
        Some((command::NEXT_SYMBOL, "Símbolo si&guiente")),
        Some((command::PREVIOUS_SYMBOL, "Símbolo an&terior")),
        Some((command::BLOCK, "Ir al final o principio del blo&que")),
        Some((command::CONTEXT, "¿Dónde est&oy?")),
        None,
        Some((command::GO_START, "Ir al &principio\tCtrl+Inicio")),
        Some((command::GO_END, "Ir al &final\tCtrl+Fin")),
        None,
        Some((command::SCROLL_UP, "Desplazar a&rriba")),
        Some((command::SCROLL_DOWN, "Desplazar a&bajo")),
        None,
        Some((command::NEXT_TAB, "Documento &siguiente")),
        Some((command::PREVIOUS_TAB, "Documento a&nterior")),
        Some((command::FOCUS_TREE, "Ir a la &carpeta")),
        Some((command::NEXT_REGION, "Cambiar de zon&a")),
        None,
        Some((command::REPORT, "Posición y &estado")),
    ];
    const HELP: &[MenuItem] = &[
        Some((command::SHORTCUTS, "&Atajos de teclado")),
        Some((command::ABOUT, "A&cerca de AccessibleCodeEditor")),
    ];
    // SAFETY: los menús pasan a ser propiedad de la ventana.
    unsafe {
        let bar = CreateMenu()?;
        for (title, items) in [
            ("&Archivo", FILE),
            ("&Edición", EDIT),
            ("&Ver", VIEW),
            ("&Navegación", NAVIGATE),
            ("A&yuda", HELP),
        ] {
            let popup = CreatePopupMenu()?;
            for item in items {
                match item {
                    Some((id, text)) => {
                        let mut text = (*text).to_owned();
                        let keys = shortcuts.label(*id);
                        if !keys.is_empty() {
                            text.push_str(if text.contains('\t') { " o " } else { "\t" });
                            text.push_str(&keys);
                        }
                        AppendMenuW(popup, MF_STRING, usize::from(*id), &HSTRING::from(text))?;
                    }
                    None => AppendMenuW(popup, MF_SEPARATOR, 0, None)?,
                }
            }
            AppendMenuW(bar, MF_POPUP, popup.0 as usize, &HSTRING::from(title))?;
        }
        Ok(bar)
    }
}
