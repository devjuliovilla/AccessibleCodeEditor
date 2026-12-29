//! Preferencias de la persona, guardadas en un JSON que también se puede editar.

use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::shortcuts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    /// Apagado en alto contraste y encendido en los demás casos.
    Automatic,
    Always,
    Never,
}

/// Valor en el archivo y texto en el diálogo.
pub const THEMES: &[(Theme, &str, &str)] = &[
    (Theme::System, "sistema", "El de Windows"),
    (Theme::Light, "claro", "Claro"),
    (Theme::Dark, "oscuro", "Oscuro"),
];
pub const COLORS: &[(Color, &str, &str)] = &[
    (
        Color::Automatic,
        "automatico",
        "Automático, sin color en alto contraste",
    ),
    (Color::Always, "siempre", "Siempre"),
    (Color::Never, "nunca", "Nunca"),
];
/// `true` si el árbol va a la derecha.
pub const TREE_SIDES: &[(bool, &str, &str)] = &[
    (true, "derecha", "Derecha"),
    (false, "izquierda", "Izquierda"),
];

pub const FONT_SIZES: std::ops::RangeInclusive<u32> = 6..=72;
pub const TAB_WIDTHS: std::ops::RangeInclusive<u32> = 1..=16;
pub const DEFAULT_FONT_SIZE: u32 = 11;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub font: String,
    pub font_size: u32,
    pub tab_width: u32,
    /// Solo para archivos que todavía no tienen sangría.
    pub spaces: bool,
    pub wrap: bool,
    pub theme: Theme,
    pub color: Color,
    pub tree_on_right: bool,
    /// Recupera los archivos abiertos de cada carpeta.
    pub remember: bool,
    /// Carpetas que no se recorren al abrir por nombre.
    pub ignored: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        let ignored = [".git", ".vs", "node_modules", "bin", "obj", "target"];
        Self {
            font: "Consolas".into(),
            font_size: DEFAULT_FONT_SIZE,
            tab_width: 4,
            spaces: false,
            wrap: false,
            theme: Theme::System,
            color: Color::Automatic,
            tree_on_right: true,
            remember: true,
            ignored: ignored.map(str::to_owned).to_vec(),
        }
    }
}

fn name_of<T: PartialEq>(options: &[(T, &'static str, &str)], value: &T) -> &'static str {
    let found = options.iter().find(|(v, ..)| v == value);
    found.map_or("", |(_, name, _)| name)
}

impl Preferences {
    /// Un valor incorrecto conserva el de por defecto y se explica en la lista.
    pub fn parse(json: &str) -> (Self, Vec<String>) {
        let mut result = Self::default();
        let mut problems = Vec::new();
        let entries = match shortcuts::parse_object(json) {
            Ok(entries) => entries,
            Err(problem) => return (result, vec![problem]),
        };
        for (name, value) in &entries {
            if let Err(problem) = result.set(name, value) {
                problems.push(format!("{name}: {problem}."));
            }
        }
        (result, problems)
    }

    fn set(&mut self, name: &str, value: &Value) -> Result<(), String> {
        match name {
            "letra" => {
                let font = value.as_str().map(str::trim).filter(|f| !f.is_empty());
                // Es el límite de Windows para el nombre de una letra.
                let valid = font.filter(|f| f.encode_utf16().count() < 32);
                self.font = valid.ok_or("escribe el nombre de una letra")?.into();
            }
            "puntos" => self.font_size = number(value, &FONT_SIZES)?,
            "anchoTabulador" => self.tab_width = number(value, &TAB_WIDTHS)?,
            "espacios" => self.spaces = boolean(value)?,
            "ajusteDeLinea" => self.wrap = boolean(value)?,
            "tema" => self.theme = option(THEMES, value)?,
            "color" => self.color = option(COLORS, value)?,
            "arbol" => self.tree_on_right = option(TREE_SIDES, value)?,
            "recordarArchivos" => self.remember = boolean(value)?,
            "carpetasIgnoradas" => {
                let list = value.as_array().and_then(|list| {
                    let names = list.iter().map(|v| v.as_str().map(str::to_owned));
                    names.collect::<Option<Vec<_>>>()
                });
                self.ignored = list.ok_or("escribe una lista de nombres entre corchetes")?;
            }
            _ => return Err("no existe esa preferencia".into()),
        }
        Ok(())
    }

    /// Conserva lo que hubiera en el archivo y no sea una preferencia conocida.
    /// Falla si el archivo actual no se puede leer, para no borrar su contenido.
    pub fn to_json(&self, current: Option<&str>) -> Result<String, String> {
        let mut entries = match current {
            Some(json) => shortcuts::parse_object(json)?,
            None => Map::new(),
        };
        for (name, value) in [
            ("letra", json!(self.font)),
            ("puntos", json!(self.font_size)),
            ("anchoTabulador", json!(self.tab_width)),
            ("espacios", json!(self.spaces)),
            ("ajusteDeLinea", json!(self.wrap)),
            ("tema", json!(name_of(THEMES, &self.theme))),
            ("color", json!(name_of(COLORS, &self.color))),
            ("arbol", json!(name_of(TREE_SIDES, &self.tree_on_right))),
            ("recordarArchivos", json!(self.remember)),
            ("carpetasIgnoradas", json!(self.ignored)),
        ] {
            entries.insert(name.into(), value);
        }
        let text = serde_json::to_string_pretty(&Value::Object(entries));
        text.map(|t| t + "\n").map_err(|e| e.to_string())
    }
}

fn number(value: &Value, range: &std::ops::RangeInclusive<u32>) -> Result<u32, String> {
    let number = value.as_u64().and_then(|n| u32::try_from(n).ok());
    number.filter(|n| range.contains(n)).ok_or_else(|| {
        format!(
            "escribe un número entero de {} a {}",
            range.start(),
            range.end()
        )
    })
}

fn boolean(value: &Value) -> Result<bool, String> {
    value.as_bool().ok_or("escribe true o false".into())
}

fn option<T: Copy>(options: &[(T, &str, &str)], value: &Value) -> Result<T, String> {
    let found = options.iter().find(|(_, name, _)| value == *name);
    found.map(|(v, ..)| *v).ok_or_else(|| {
        let names: Vec<&str> = options.iter().map(|(_, name, _)| *name).collect();
        format!("escribe uno de estos valores: {}", names.join(", "))
    })
}

pub fn path() -> Option<PathBuf> {
    shortcuts::folder().map(|f| f.join("preferencias.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_preferences_read_back_the_same() {
        let changed = Preferences {
            font: "Cascadia Mono".into(),
            font_size: 20,
            tab_width: 2,
            spaces: true,
            wrap: true,
            theme: Theme::Dark,
            color: Color::Always,
            tree_on_right: false,
            remember: false,
            ignored: vec!["ñ".into()],
        };
        for original in [Preferences::default(), changed] {
            let json = original.to_json(None).unwrap();
            assert_eq!(Preferences::parse(&json), (original, Vec::new()));
        }
    }

    #[test]
    fn unknown_entries_are_kept_and_broken_files_are_not_replaced() {
        let json = Preferences::default()
            .to_json(Some(r#"{ "mio": 1, "puntos": 30 }"#))
            .unwrap();
        assert!(json.contains("\"mio\": 1"));
        assert_eq!(Preferences::parse(&json).0.font_size, 11);
        assert!(Preferences::default().to_json(Some("{ roto")).is_err());
    }

    #[test]
    fn mistakes_are_explained_and_keep_defaults() {
        for (json, expected) in [
            (r#"{ "puntos": 500 }"#, "de 6 a 72"),
            (r#"{ "puntos": "11" }"#, "número"),
            (r#"{ "tema": "azul" }"#, "sistema, claro, oscuro"),
            (r#"{ "arbol": 1 }"#, "derecha"),
            (r#"{ "espacios": "si" }"#, "true o false"),
            (r#"{ "carpetasIgnoradas": "bin" }"#, "corchetes"),
            (r#"{ "letra": "" }"#, "letra"),
            (r#"{ "nada": 1 }"#, "no existe"),
            ("{\n roto", "línea 2"),
        ] {
            let (read, problems) = Preferences::parse(json);
            assert_eq!(read, Preferences::default(), "{json}");
            assert!(problems[0].contains(expected), "{problems:?}");
        }
    }
}
