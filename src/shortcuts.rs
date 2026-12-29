//! Atajos de teclado: valores por defecto y cambios de la persona en un JSON.

use std::path::PathBuf;

use serde_json::Value;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, ACCEL_VIRT_FLAGS, FALT, FCONTROL, FSHIFT, FVIRTKEY,
};

use crate::app::command;

/// Combinación de teclas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: u16,
}

/// Una combinación, o dos seguidas como Ctrl+K Ctrl+O.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    first: Chord,
    second: Option<Chord>,
}

const fn chord(ctrl: bool, alt: bool, shift: bool, key: VIRTUAL_KEY) -> Shortcut {
    Shortcut {
        first: Chord {
            ctrl,
            alt,
            shift,
            key: key.0,
        },
        second: None,
    }
}
const fn plain(key: VIRTUAL_KEY) -> Shortcut {
    chord(false, false, false, key)
}
const fn shift(key: VIRTUAL_KEY) -> Shortcut {
    chord(false, false, true, key)
}
const fn ctrl(key: VIRTUAL_KEY) -> Shortcut {
    chord(true, false, false, key)
}
const fn ctrl_shift(key: VIRTUAL_KEY) -> Shortcut {
    chord(true, false, true, key)
}
const fn alt(key: VIRTUAL_KEY) -> Shortcut {
    chord(false, true, false, key)
}
const fn then(first: Shortcut, second: Shortcut) -> Shortcut {
    Shortcut {
        first: first.first,
        second: Some(second.first),
    }
}

/// Orden que admite atajos.
pub struct Action {
    pub command: u16,
    /// Nombre en el archivo JSON.
    pub name: &'static str,
    /// Descripción para la ayuda.
    pub title: &'static str,
    defaults: &'static [Shortcut],
}

const fn action(
    command: u16,
    name: &'static str,
    title: &'static str,
    defaults: &'static [Shortcut],
) -> Action {
    Action {
        command,
        name,
        title,
        defaults,
    }
}

pub const ACTIONS: &[Action] = &[
    action(command::NEW, "nuevo", "Documento nuevo", &[ctrl(VK_N)]),
    action(
        command::NEW_WINDOW,
        "nuevaVentana",
        "Nueva ventana",
        &[ctrl_shift(VK_N)],
    ),
    action(command::OPEN, "abrir", "Abrir", &[ctrl(VK_O)]),
    action(
        command::OPEN_FOLDER,
        "abrirCarpeta",
        "Abrir carpeta",
        &[then(ctrl(VK_K), ctrl(VK_O))],
    ),
    action(
        command::CLOSE_FOLDER,
        "cerrarCarpeta",
        "Cerrar carpeta",
        &[],
    ),
    action(
        command::REFRESH_FOLDER,
        "actualizarCarpeta",
        "Actualizar carpeta",
        &[plain(VK_F5)],
    ),
    action(
        command::QUICK_OPEN,
        "abrirPorNombre",
        "Abrir un archivo de la carpeta por su nombre",
        &[ctrl(VK_P)],
    ),
    action(command::SAVE, "guardar", "Guardar", &[ctrl(VK_S)]),
    action(
        command::SAVE_AS,
        "guardarComo",
        "Guardar como",
        &[chord(false, true, true, VK_S)],
    ),
    action(
        command::SAVE_ALL,
        "guardarTodo",
        "Guardar todos los documentos con cambios",
        &[ctrl_shift(VK_S)],
    ),
    action(
        command::CLOSE,
        "cerrarDocumento",
        "Cerrar documento",
        &[ctrl(VK_W), ctrl(VK_F4)],
    ),
    action(
        command::REOPEN,
        "reabrirDocumento",
        "Reabrir el último documento cerrado",
        &[ctrl_shift(VK_T)],
    ),
    action(command::EXIT, "salir", "Salir", &[ctrl_shift(VK_W)]),
    action(command::UNDO, "deshacer", "Deshacer", &[ctrl(VK_Z)]),
    action(command::REDO, "rehacer", "Rehacer", &[ctrl(VK_Y)]),
    action(command::CUT, "cortar", "Cortar", &[ctrl(VK_X)]),
    action(command::COPY, "copiar", "Copiar", &[ctrl(VK_C)]),
    action(command::PASTE, "pegar", "Pegar", &[ctrl(VK_V)]),
    action(
        command::SELECT_ALL,
        "seleccionarTodo",
        "Seleccionar todo",
        &[ctrl(VK_A)],
    ),
    action(command::FIND, "buscar", "Buscar", &[ctrl(VK_F)]),
    action(
        command::FIND_NEXT,
        "resultadoSiguiente",
        "Resultado siguiente",
        &[plain(VK_F3)],
    ),
    action(
        command::FIND_PREVIOUS,
        "resultadoAnterior",
        "Resultado anterior",
        &[shift(VK_F3)],
    ),
    action(command::REPLACE, "reemplazar", "Reemplazar", &[ctrl(VK_H)]),
    action(
        command::REPLACE_ALL,
        "reemplazarTodo",
        "Reemplazar todo, dentro del diálogo Reemplazar",
        &[chord(true, true, false, VK_RETURN), ctrl_shift(VK_RETURN)],
    ),
    action(
        command::MOVE_UP,
        "moverLineaArriba",
        "Mover línea arriba",
        &[alt(VK_UP)],
    ),
    action(
        command::MOVE_DOWN,
        "moverLineaAbajo",
        "Mover línea abajo",
        &[alt(VK_DOWN)],
    ),
    action(
        command::DUPLICATE,
        "duplicarLinea",
        "Duplicar línea",
        &[chord(false, true, true, VK_DOWN)],
    ),
    action(
        command::DELETE_LINE,
        "eliminarLinea",
        "Eliminar línea",
        &[ctrl_shift(VK_K)],
    ),
    // Comparte sitio con la barra del teclado de Estados Unidos, igual que en
    // VS Code. Su letra depende de la distribución.
    action(
        command::COMMENT,
        "comentar",
        "Comentar o descomentar",
        &[ctrl(VK_OEM_2)],
    ),
    action(
        command::PREFERENCES,
        "preferencias",
        "Preferencias",
        &[ctrl(VK_OEM_COMMA)],
    ),
    action(
        command::ZOOM_IN,
        "letraMasGrande",
        "Letra más grande",
        &[ctrl(VK_OEM_PLUS), ctrl(VK_ADD)],
    ),
    action(
        command::ZOOM_OUT,
        "letraMasPequena",
        "Letra más pequeña",
        &[ctrl(VK_OEM_MINUS), ctrl(VK_SUBTRACT)],
    ),
    action(
        command::ZOOM_RESET,
        "letraNormal",
        "Tamaño de letra original",
        &[ctrl(VK_0), ctrl(VK_NUMPAD0)],
    ),
    action(
        command::WRAP,
        "ajusteDeLinea",
        "Ajustar las líneas al ancho de la ventana",
        &[alt(VK_Z)],
    ),
    action(
        command::LANGUAGE,
        "elegirLenguaje",
        "Elegir el lenguaje del documento",
        &[then(ctrl(VK_K), ctrl(VK_M))],
    ),
    action(
        command::READ_ONLY,
        "soloLectura",
        "Activar o quitar solo lectura",
        &[],
    ),
    action(command::INDENT, "aumentarSangria", "Aumentar sangría", &[]),
    action(command::OUTDENT, "reducirSangria", "Reducir sangría", &[]),
    action(command::COLOR, "colorearSintaxis", "Colorear sintaxis", &[]),
    action(
        command::GO_TO_LINE,
        "irALinea",
        "Ir a la línea",
        &[ctrl(VK_G)],
    ),
    action(
        command::SCROLL_UP,
        "desplazarArriba",
        "Desplazar arriba sin mover el cursor",
        &[ctrl(VK_UP)],
    ),
    action(
        command::SCROLL_DOWN,
        "desplazarAbajo",
        "Desplazar abajo sin mover el cursor",
        &[ctrl(VK_DOWN)],
    ),
    action(
        command::NEXT_TAB,
        "documentoSiguiente",
        "Documento siguiente",
        &[ctrl(VK_TAB), ctrl(VK_NEXT)],
    ),
    action(
        command::PREVIOUS_TAB,
        "documentoAnterior",
        "Documento anterior",
        &[ctrl_shift(VK_TAB), ctrl(VK_PRIOR)],
    ),
    action(
        command::FOCUS_TREE,
        "irALaCarpeta",
        "Ir al árbol de la carpeta",
        &[ctrl_shift(VK_E)],
    ),
    action(
        command::TOGGLE_TREE,
        "mostrarCarpeta",
        "Mostrar u ocultar el árbol de la carpeta",
        &[ctrl(VK_B)],
    ),
    action(
        command::NEXT_REGION,
        "cambiarZona",
        "Cambiar entre el texto, la carpeta y las pestañas",
        &[plain(VK_F6)],
    ),
    action(
        command::PREVIOUS_REGION,
        "cambiarZonaAtras",
        "Cambiar de zona hacia atrás",
        &[shift(VK_F6)],
    ),
    action(
        command::DEFINITION,
        "irADefinicion",
        "Ir a la definición",
        &[plain(VK_F12)],
    ),
    action(
        command::REFERENCES,
        "buscarReferencias",
        "Buscar referencias",
        &[shift(VK_F12)],
    ),
    action(
        command::IMPLEMENTATION,
        "irAImplementacion",
        "Ir a la implementación",
        &[ctrl(VK_F12)],
    ),
    action(
        command::SYMBOLS,
        "irASimbolo",
        "Ir a un símbolo del archivo",
        &[ctrl_shift(VK_O)],
    ),
    action(
        command::NEXT_SYMBOL,
        "simboloSiguiente",
        "Clase, método o función siguiente",
        &[alt(VK_NEXT)],
    ),
    action(
        command::PREVIOUS_SYMBOL,
        "simboloAnterior",
        "Clase, método o función anterior",
        &[alt(VK_PRIOR)],
    ),
    action(
        command::CONTEXT,
        "dondeEstoy",
        "Decir en qué clase y método está el cursor",
        &[ctrl_shift(VK_OEM_PERIOD)],
    ),
    action(
        command::BLOCK,
        "irAlBloque",
        "Ir al final o al principio del bloque",
        &[ctrl_shift(VK_B)],
    ),
    action(
        command::FOLD,
        "contraerBloque",
        "Contraer o expandir el bloque",
        &[then(ctrl(VK_M), ctrl(VK_M))],
    ),
    action(
        command::BACK,
        "posicionAnterior",
        "Volver a la posición anterior",
        &[alt(VK_LEFT)],
    ),
    action(
        command::FORWARD,
        "posicionSiguiente",
        "Avanzar a la posición siguiente",
        &[alt(VK_RIGHT)],
    ),
    action(
        command::REPORT,
        "estado",
        "Posición y estado",
        &[plain(VK_F9)],
    ),
];

/// Apartados de atajos.json y sus órdenes, como se escriben.
const GROUPS: &[(&str, &[u16])] = &[
    (
        "Archivo",
        &[
            command::NEW,
            command::NEW_WINDOW,
            command::OPEN,
            command::QUICK_OPEN,
            command::SAVE,
            command::SAVE_AS,
            command::SAVE_ALL,
            command::CLOSE,
            command::REOPEN,
            command::PREFERENCES,
            command::EXIT,
        ],
    ),
    (
        "Carpeta",
        &[
            command::OPEN_FOLDER,
            command::CLOSE_FOLDER,
            command::REFRESH_FOLDER,
            command::TOGGLE_TREE,
            command::FOCUS_TREE,
        ],
    ),
    (
        "Edición",
        &[
            command::UNDO,
            command::REDO,
            command::CUT,
            command::COPY,
            command::PASTE,
            command::SELECT_ALL,
            command::READ_ONLY,
        ],
    ),
    (
        "Buscar",
        &[
            command::FIND,
            command::FIND_NEXT,
            command::FIND_PREVIOUS,
            command::REPLACE,
            command::REPLACE_ALL,
        ],
    ),
    (
        "Líneas",
        &[
            command::MOVE_UP,
            command::MOVE_DOWN,
            command::DUPLICATE,
            command::DELETE_LINE,
            command::COMMENT,
            command::INDENT,
            command::OUTDENT,
        ],
    ),
    (
        "Código",
        &[
            command::DEFINITION,
            command::IMPLEMENTATION,
            command::REFERENCES,
            command::SYMBOLS,
            command::NEXT_SYMBOL,
            command::PREVIOUS_SYMBOL,
            command::CONTEXT,
            command::BLOCK,
            command::FOLD,
        ],
    ),
    (
        "Moverse",
        &[
            command::GO_TO_LINE,
            command::BACK,
            command::FORWARD,
            command::SCROLL_UP,
            command::SCROLL_DOWN,
            command::NEXT_TAB,
            command::PREVIOUS_TAB,
            command::NEXT_REGION,
            command::PREVIOUS_REGION,
            command::REPORT,
        ],
    ),
    (
        "Aspecto",
        &[
            command::COLOR,
            command::LANGUAGE,
            command::WRAP,
            command::ZOOM_IN,
            command::ZOOM_OUT,
            command::ZOOM_RESET,
        ],
    ),
];

/// Nombre que se escribe, otros que se aceptan y tecla.
const KEYS: &[(&str, &[&str], VIRTUAL_KEY)] = &[
    ("Flecha arriba", &["arriba", "up"], VK_UP),
    ("Flecha abajo", &["abajo", "down"], VK_DOWN),
    ("Flecha izquierda", &["izquierda", "left"], VK_LEFT),
    ("Flecha derecha", &["derecha", "right"], VK_RIGHT),
    ("Inicio", &["home"], VK_HOME),
    ("Fin", &["end"], VK_END),
    ("Re Pág", &["repág", "repag", "pageup"], VK_PRIOR),
    ("Av Pág", &["avpág", "avpag", "pagedown"], VK_NEXT),
    ("Intro", &["enter"], VK_RETURN),
    ("Tab", &["tabulador"], VK_TAB),
    ("Espacio", &["space"], VK_SPACE),
    ("Supr", &["suprimir", "delete"], VK_DELETE),
    ("Retroceso", &["backspace"], VK_BACK),
    ("Más numérico", &["mas numerico"], VK_ADD),
    ("Menos numérico", &["menos numerico"], VK_SUBTRACT),
    ("0 numérico", &["0 numerico"], VK_NUMPAD0),
];

fn is_function(key: u16) -> bool {
    (VK_F1.0..=VK_F24.0).contains(&key)
}

/// Tecla de un carácter en la distribución actual.
fn key_of(character: char) -> Option<u16> {
    let mut units = [0; 2];
    let [unit] = *character.encode_utf16(&mut units) else {
        return None;
    };
    // SAFETY: consulta sin efectos. El byte alto son las teclas modificadoras.
    let code = unsafe { VkKeyScanW(unit) };
    (code != -1).then_some(code as u16 & 0xFF)
}

fn parse_key(name: &str) -> Option<u16> {
    let lower = name.to_lowercase();
    for (label, others, key) in KEYS {
        if label.to_lowercase() == lower || others.contains(&lower.as_str()) {
            return Some(key.0);
        }
    }
    let number = |prefix| lower.strip_prefix(prefix)?.parse::<u16>().ok();
    if let Some(n @ 1..=24) = number("f") {
        return Some(VK_F1.0 + n - 1);
    }
    if let Some(n @ 1..=254) = number("tecla ") {
        return Some(n);
    }
    let mut characters = name.chars();
    match (characters.next(), characters.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase() as u16),
        (Some(c), None) => key_of(c),
        _ => None,
    }
}

fn key_name(key: u16) -> String {
    if let Some((label, ..)) = KEYS.iter().find(|(.., k)| k.0 == key) {
        return (*label).into();
    }
    if is_function(key) {
        return format!("F{}", key - VK_F1.0 + 1);
    }
    // SAFETY: consulta sin efectos. El bit alto marca las teclas muertas.
    let code = unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
    match char::from_u32(code) {
        // Solo sirve si al leerlo se obtiene la misma tecla.
        Some(c) if !c.is_control() && parse_key(&c.to_string()) == Some(key) => c.to_string(),
        _ => format!("Tecla {key}"),
    }
}

impl Chord {
    /// El error es una explicación para la persona.
    fn parse(text: &str) -> Result<Self, String> {
        let mut result = plain(VIRTUAL_KEY(0)).first;
        let mut rest = text.trim();
        // El signo + separa, pero también puede ser la última tecla.
        while let Some((head, tail)) = rest.split_once('+') {
            match head.trim().to_lowercase().as_str() {
                "ctrl" | "control" => result.ctrl = true,
                "alt" => result.alt = true,
                "mayús" | "mayus" | "shift" => result.shift = true,
                _ => break,
            }
            rest = tail.trim();
        }
        result.key = parse_key(rest).ok_or_else(|| format!("no reconozco la tecla de «{text}»"))?;
        let named = is_function(result.key) || KEYS.iter().any(|(.., k)| k.0 == result.key);
        if result.key == VK_INSERT.0 || result.key == VK_CAPITAL.0 || result.key == VK_ESCAPE.0 {
            return Err(format!("«{text}» usa una tecla reservada"));
        }
        if !result.ctrl && !result.alt && !is_function(result.key) {
            return Err(format!(
                "«{text}» necesita Ctrl o Alt para no estorbar al escribir"
            ));
        }
        if result.ctrl && result.alt && !named {
            return Err(format!(
                "«{text}» equivale a AltGr, que sirve para escribir signos"
            ));
        }
        if result.alt && !result.ctrl && result.key == VK_F4.0 {
            return Err(format!("«{text}» pertenece a Windows"));
        }
        Ok(result)
    }

    fn label(self) -> String {
        let mut text = String::new();
        for (used, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Mayús+"),
        ] {
            if used {
                text.push_str(name);
            }
        }
        text + &key_name(self.key)
    }

    fn accelerator(self, command: u16) -> ACCEL {
        let mut flags = FVIRTKEY;
        for (used, flag) in [
            (self.ctrl, FCONTROL),
            (self.alt, FALT),
            (self.shift, FSHIFT),
        ] {
            if used {
                flags = ACCEL_VIRT_FLAGS(flags.0 | flag.0);
            }
        }
        ACCEL {
            fVirt: flags,
            key: self.key,
            cmd: command,
        }
    }
}

impl Shortcut {
    fn parse(text: &str) -> Result<Self, String> {
        let error = match Chord::parse(text) {
            Ok(first) => {
                return Ok(Self {
                    first,
                    second: None,
                });
            }
            Err(e) => e,
        };
        // Los nombres de algunas teclas llevan espacios, así que se prueba a
        // separar por cada uno.
        for (at, _) in text.char_indices().filter(|(_, c)| c.is_whitespace()) {
            if let (Ok(first), Ok(second)) = (Chord::parse(&text[..at]), Chord::parse(&text[at..]))
            {
                return Ok(Self {
                    first,
                    second: Some(second),
                });
            }
        }
        Err(error)
    }

    fn label(self) -> String {
        match self.second {
            None => self.first.label(),
            Some(second) => format!("{} {}", self.first.label(), second.label()),
        }
    }

    /// No pueden convivir: son iguales o uno es el principio del otro.
    fn clashes(self, other: Self) -> bool {
        self.first == other.first
            && (self.second == other.second || self.second.is_none() || other.second.is_none())
    }
}

/// Atajos en uso, en el orden de `ACTIONS`.
pub struct Shortcuts(Vec<Vec<Shortcut>>);

impl Default for Shortcuts {
    fn default() -> Self {
        Self(ACTIONS.iter().map(|a| a.defaults.to_vec()).collect())
    }
}

impl Shortcuts {
    /// Aplica los cambios del JSON sobre los valores por defecto. Una entrada
    /// con errores conserva su valor por defecto y se explica en la lista.
    pub fn parse(json: &str) -> (Self, Vec<String>) {
        let mut result = Self::default();
        let mut problems = Vec::new();
        let entries = match parse_object(json) {
            Ok(entries) => entries,
            Err(problem) => return (result, vec![problem]),
        };
        let mut entries = flatten(entries, &mut problems);
        // Los archivos anteriores a Guardar todo traen escrito el valor que tenía
        // Guardar como. No es una elección: ahora ese atajo es del otro.
        let old = entries.get("guardarComo").and_then(Value::as_str) == Some("Ctrl+Mayús+S");
        if old && !entries.contains_key("guardarTodo") {
            entries.remove("guardarComo");
        }
        for name in entries.keys() {
            if !ACTIONS.iter().any(|a| a.name == name) {
                problems.push(format!("No existe la acción «{name}»."));
            }
        }
        // Lo que la persona escribió gana a los valores por defecto.
        let mut chosen: Vec<Option<Vec<Shortcut>>> = Vec::new();
        for action in ACTIONS {
            chosen.push(entries.get(action.name).and_then(|value| {
                parse_value(value)
                    .map_err(|e| problems.push(format!("{}: {e}.", action.name)))
                    .ok()
            }));
        }
        let mut used: Vec<(Shortcut, &str)> = Vec::new();
        for (action, chords) in ACTIONS.iter().zip(&mut chosen) {
            let Some(chords) = chords else { continue };
            chords.retain(|&c| match used.iter().find(|(u, _)| u.clashes(c)) {
                Some((_, owner)) => {
                    let label = c.label();
                    problems.push(format!(
                        "{}: {label} ya está en uso para {owner}.",
                        action.name
                    ));
                    false
                }
                None => {
                    used.push((c, action.name));
                    true
                }
            });
        }
        for (current, chosen) in result.0.iter_mut().zip(chosen) {
            match chosen {
                Some(chords) => *current = chords,
                None => current.retain(|c| !used.iter().any(|(u, _)| u.clashes(*c))),
            }
        }
        (result, problems)
    }

    /// Archivo con todas las acciones, para que se puedan editar.
    pub fn to_json(&self) -> String {
        let line = |command: &u16| {
            let found = ACTIONS.iter().zip(&self.0);
            let mut found = found.filter(|(a, _)| a.command == *command);
            found.next().map(|(action, chords)| {
                let labels: Vec<Value> = chords.iter().map(|c| c.label().into()).collect();
                let value = match <[Value; 1]>::try_from(labels) {
                    Ok([single]) => single,
                    Err(several) => Value::Array(several),
                };
                format!("    \"{}\": {value}", action.name)
            })
        };
        let groups: Vec<String> = GROUPS
            .iter()
            .map(|(name, commands)| {
                let lines: Vec<String> = commands.iter().filter_map(line).collect();
                format!("  \"{name}\": {{\n{}\n  }}", lines.join(",\n"))
            })
            .collect();
        format!("{{\n{}\n}}\n", groups.join(",\n\n"))
    }

    /// Archivo por apartados con las órdenes que faltaban, y cuántas eran. Nada
    /// si está completo o tiene errores: entonces no se cambia.
    pub fn complete(json: &str) -> Option<(String, usize)> {
        let (shortcuts, problems) = Self::parse(json);
        if !problems.is_empty() {
            return None;
        }
        let entries = flatten(parse_object(json).ok()?, &mut Vec::new());
        let missing = ACTIONS.iter().filter(|a| !entries.contains_key(a.name));
        let missing = missing.count();
        (missing > 0).then(|| (shortcuts.to_json(), missing))
    }

    /// Atajos de una orden, por ejemplo «Ctrl+W o Ctrl+F4».
    pub fn label(&self, command: u16) -> String {
        ACTIONS
            .iter()
            .position(|a| a.command == command)
            .map(|i| self.0[i].iter().map(|c| c.label()).collect::<Vec<_>>())
            .unwrap_or_default()
            .join(" o ")
    }

    fn all(&self) -> impl Iterator<Item = (u16, Shortcut)> {
        let pairs = ACTIONS.iter().zip(&self.0);
        pairs.flat_map(|(a, list)| list.iter().map(|s| (a.command, *s)))
    }

    /// Primeros pasos de los atajos de dos, sin repetir.
    fn prefixes(&self) -> Vec<Chord> {
        let mut prefixes = Vec::new();
        for (_, shortcut) in self.all() {
            if shortcut.second.is_some() && !prefixes.contains(&shortcut.first) {
                prefixes.push(shortcut.first);
            }
        }
        prefixes
    }

    /// Atajos de la ventana principal. Los primeros pasos usan órdenes a partir
    /// de `command::PREFIX`.
    pub fn accelerators(&self) -> Vec<ACCEL> {
        let single = self
            .all()
            .filter(|(id, s)| *id != command::REPLACE_ALL && s.second.is_none())
            .map(|(id, s)| s.first.accelerator(id));
        let prefixes = self.prefixes();
        let first = (command::PREFIX..=command::PREFIX_LAST)
            .zip(&prefixes)
            .map(|(id, chord)| chord.accelerator(id));
        single.chain(first).collect()
    }

    /// Atajos que completan un primer paso.
    pub fn second_step(&self, prefix: u16) -> Vec<ACCEL> {
        let index = usize::from(prefix.saturating_sub(command::PREFIX));
        let Some(&first) = self.prefixes().get(index) else {
            return Vec::new();
        };
        self.all()
            .filter(|(_, s)| s.first == first)
            .filter_map(|(id, s)| Some(s.second?.accelerator(id)))
            .collect()
    }

    /// Atajos de una sola orden, con el identificador que pide un diálogo.
    pub fn accelerators_for(&self, command: u16, id: u16) -> Vec<ACCEL> {
        self.all()
            .filter(|(c, s)| *c == command && s.second.is_none())
            .map(|(_, s)| s.first.accelerator(id))
            .collect()
    }
}

/// Un atajo, una lista de atajos o una lista vacía para quitarlos.
fn parse_value(value: &Value) -> Result<Vec<Shortcut>, String> {
    let one = |value: &Value| match value {
        Value::String(text) => Shortcut::parse(text),
        _ => Err("escribe el atajo entre comillas".into()),
    };
    match value {
        Value::Array(list) => list.iter().map(one).collect(),
        Value::String(text) if text.trim().is_empty() => Ok(Vec::new()),
        _ => one(value).map(|c| vec![c]),
    }
}

/// Junta las órdenes de todos los apartados. También admite las que no están en
/// ninguno, como en los archivos anteriores.
fn flatten(
    entries: serde_json::Map<String, Value>,
    problems: &mut Vec<String>,
) -> serde_json::Map<String, Value> {
    let mut all = serde_json::Map::new();
    for (name, value) in entries {
        let group = match value {
            Value::Object(group) => group,
            value => std::iter::once((name, value)).collect(),
        };
        for (name, value) in group {
            if all.contains_key(&name) {
                problems.push(format!("{name} aparece en dos apartados."));
            } else {
                all.insert(name, value);
            }
        }
    }
    all
}

/// Entradas de un archivo de configuración, o la explicación de su error.
pub(crate) fn parse_object(json: &str) -> Result<serde_json::Map<String, Value>, String> {
    match serde_json::from_str(json) {
        Ok(Value::Object(entries)) => Ok(entries),
        Ok(_) => Err("El archivo debe empezar con una llave y terminar con otra.".into()),
        Err(e) => Err(format!(
            "El JSON tiene un error en la línea {}, columna {}.",
            e.line(),
            e.column()
        )),
    }
}

/// Carpeta de configuración de la persona.
pub(crate) fn folder() -> Option<PathBuf> {
    // Permite que las pruebas no lean la configuración real.
    if let Some(folder) = std::env::var_os("ACCESSIBLE_CODE_EDITOR_CONFIG") {
        return Some(folder.into());
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("AccessibleCodeEditor"))
}

pub fn path() -> Option<PathBuf> {
    folder().map(|f| f.join("atajos.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_written_file_reads_back_the_same() {
        let defaults = Shortcuts::default();
        let (read, problems) = Shortcuts::parse(&defaults.to_json());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(read.0, defaults.0);
        // Ningún atajo por defecto se repite ni es inválido.
        let all: Vec<Shortcut> = defaults.0.concat();
        for (i, c) in all.iter().enumerate() {
            assert!(!all[..i].iter().any(|o| o.clashes(*c)), "{}", c.label());
        }
    }

    #[test]
    fn every_action_is_in_one_group() {
        let mut grouped = GROUPS.iter().flat_map(|g| g.1).collect::<Vec<_>>();
        let mut commands: Vec<&u16> = ACTIONS.iter().map(|a| &a.command).collect();
        grouped.sort();
        commands.sort();
        assert_eq!(grouped, commands);
    }

    #[test]
    fn an_older_file_is_completed_and_grouped() {
        let old = r#"{ "buscarReferencias": "Alt+F12", "estado": "Ctrl+M Ctrl+M", "abrir": [] }"#;
        let (json, missing) = Shortcuts::complete(old).unwrap();
        assert_eq!(missing, ACTIONS.len() - 3);
        let (before, _) = Shortcuts::parse(old);
        let (after, problems) = Shortcuts::parse(&json);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(before.0, after.0);
        assert!(json.contains("  \"Código\": {\n    \"irADefinicion\": \"F12\","));
        assert!(json.contains("\"contraerBloque\": []"));
        // Completo o con errores, no se toca.
        assert!(Shortcuts::complete(&json).is_none());
        assert!(Shortcuts::complete("{ mal").is_none());
        assert!(Shortcuts::complete(r#"{ "volar": "F5" }"#).is_none());
        let twice = r#"{ "Uno": { "buscar": "F7" }, "Dos": { "buscar": "F8" } }"#;
        let (s, problems) = Shortcuts::parse(twice);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(["F7", "F8"].contains(&s.label(command::FIND).as_str()));
    }

    #[test]
    fn save_as_gives_its_old_shortcut_to_save_all() {
        let labels = |json: &str| {
            let (s, problems) = Shortcuts::parse(json);
            assert!(problems.is_empty(), "{problems:?}");
            (s.label(command::SAVE_AS), s.label(command::SAVE_ALL))
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let new = pair("Alt+Mayús+S", "Ctrl+Mayús+S");
        assert_eq!(labels("{}"), new);
        let old = r#"{ "Archivo": { "guardarComo": "Ctrl+Mayús+S" } }"#;
        assert_eq!(labels(old), new);
        assert_eq!(labels(&Shortcuts::complete(old).unwrap().0), new);
        // Otro valor sí es una elección.
        let own = r#"{ "guardarComo": "F7" }"#;
        assert_eq!(labels(own), pair("F7", "Ctrl+Mayús+S"));
        let both = r#"{ "guardarComo": "Ctrl+Mayús+S", "guardarTodo": [] }"#;
        assert_eq!(labels(both), pair("Ctrl+Mayús+S", ""));
    }

    #[test]
    fn labels_are_readable() {
        let s = Shortcuts::default();
        assert_eq!(s.label(command::CLOSE), "Ctrl+W o Ctrl+F4");
        assert_eq!(s.label(command::EXIT), "Ctrl+Mayús+W");
        assert_eq!(s.label(command::DUPLICATE), "Alt+Mayús+Flecha abajo");
        assert_eq!(s.label(command::COLOR), "");
        assert_eq!(s.label(command::OPEN_FOLDER), "Ctrl+K Ctrl+O");
        assert!(s.label(command::ZOOM_IN).ends_with(" o Ctrl+Más numérico"));
    }

    #[test]
    fn changes_override_and_free_defaults() {
        let json =
            r#"{ "buscar": "ctrl + d", "nuevo": ["Ctrl+F", "F5"], "abrir": [], "salir": "" }"#;
        let (s, problems) = Shortcuts::parse(json);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(s.label(command::FIND), "Ctrl+D");
        assert_eq!(s.label(command::NEW), "Ctrl+F o F5");
        assert_eq!(s.label(command::OPEN), "");
        assert_eq!(s.label(command::EXIT), "");
        assert_eq!(s.label(command::SAVE), "Ctrl+S");
        // Un atajo elegido se retira de la acción que lo tenía por defecto.
        let (s, _) = Shortcuts::parse(r#"{ "estado": "Ctrl+S" }"#);
        assert_eq!(s.label(command::SAVE), "");
        assert_eq!(s.label(command::REPORT), "Ctrl+S");
    }

    #[test]
    fn two_step_shortcuts() {
        let json = r#"{ "buscar": "Ctrl+Flecha arriba  Ctrl+B", "nuevo": "Ctrl+K F5" }"#;
        let (s, problems) = Shortcuts::parse(json);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(s.label(command::FIND), "Ctrl+Flecha arriba Ctrl+B");
        // El primer paso deja de servir por sí solo.
        assert_eq!(s.label(command::SCROLL_UP), "");
        let main = s.accelerators();
        let up = main
            .iter()
            .find(|a| a.key == VK_UP.0 && a.fVirt.0 & FCONTROL.0 != 0);
        let second = s.second_step(up.unwrap().cmd);
        assert_eq!((second[0].key, second[0].cmd), (VK_B.0, command::FIND));
        // Ctrl+K inicia dos órdenes distintas.
        let k: Vec<_> = main
            .iter()
            .filter(|a| a.key == VK_K.0 && a.fVirt.0 & FSHIFT.0 == 0)
            .collect();
        assert_eq!(k.len(), 1);
        let second: Vec<_> = s.second_step(k[0].cmd).iter().map(|a| a.cmd).collect();
        assert_eq!(
            second,
            [command::NEW, command::OPEN_FOLDER, command::LANGUAGE]
        );
        // Un atajo de un paso y otro que empieza igual no pueden convivir.
        let (_, problems) = Shortcuts::parse(r#"{ "buscar": "Ctrl+K", "nuevo": "Ctrl+K F5" }"#);
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn mistakes_are_explained_and_keep_defaults() {
        let check = |json: &str, expected: &str| {
            let (s, problems) = Shortcuts::parse(json);
            assert_eq!(problems.len(), 1, "{json}: {problems:?}");
            assert!(problems[0].contains(expected), "{problems:?}");
            assert_eq!(s.label(command::FIND), "Ctrl+F", "{json}");
        };
        check(
            "{\n \"buscar\": \"Ctrl+D\"\n \"nuevo\": \"F5\" }",
            "línea 3",
        );
        check("[]", "llave");
        check(r#"{ "volar": "Ctrl+D" }"#, "volar");
        check(r#"{ "buscar": "Ctrl+Pepe" }"#, "no reconozco");
        check(r#"{ "buscar": "B" }"#, "necesita Ctrl o Alt");
        check(r#"{ "buscar": "Mayús+B" }"#, "necesita Ctrl o Alt");
        check(r#"{ "buscar": "Ctrl+Alt+Q" }"#, "AltGr");
        check(r#"{ "buscar": "Alt+F4" }"#, "Windows");
        check(r#"{ "buscar": 5 }"#, "comillas");
        let (s, problems) = Shortcuts::parse(r#"{ "buscar": "Ctrl+D", "estado": "Ctrl+D" }"#);
        assert!(
            problems[0].contains("ya está en uso para buscar"),
            "{problems:?}"
        );
        assert_eq!(s.label(command::FIND), "Ctrl+D");
    }

    #[test]
    fn close_and_exit_have_their_keys() {
        let all = Shortcuts::default().accelerators();
        let find = |shift| {
            all.iter()
                .find(|a| a.key == VK_W.0 && (a.fVirt.0 & FSHIFT.0 != 0) == shift)
                .map(|a| a.cmd)
        };
        assert_eq!(find(false), Some(command::CLOSE));
        assert_eq!(find(true), Some(command::EXIT));
        assert!(all.iter().all(|a| a.cmd != command::REPLACE_ALL));
    }
}
