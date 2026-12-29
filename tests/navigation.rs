//! Medición con código real. Solo lee.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use accessible_code_editor::document::decode;
use accessible_code_editor::files::walk;
use accessible_code_editor::preferences::Preferences;
use accessible_code_editor::symbols::{Language, Request, Search, Source, search};

/// `NAV_DIR=carpeta cargo test --release --test navigation -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn measure_navigation() {
    let root = PathBuf::from(std::env::var("NAV_DIR").expect("NAV_DIR"));
    let never = AtomicBool::new(false);
    let (files, _) = walk(&root, &Preferences::default().ignored, &never);
    let files: Vec<PathBuf> = files.into_iter().map(|f| f.path).collect();
    let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
    let mut parsing = Duration::ZERO;
    let mut trees = Duration::ZERO;
    let began = Instant::now();
    let (mut count, mut units, mut slowest) = (0, 0, (Duration::ZERO, 0));
    let mut times = Vec::new();
    let mut missing = Vec::new();
    let (mut none, mut one, mut many) = (0, 0, 0);
    for path in &files {
        let Some(language) = Language::of(&name(path)) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(decoded) = decode(&bytes) else {
            continue;
        };
        let start = Instant::now();
        let source = Source::parse(language, &decoded.text).unwrap();
        trees += start.elapsed();
        source.symbols();
        parsing += start.elapsed();
        if start.elapsed() > slowest.0 {
            slowest = (start.elapsed(), decoded.text.len());
        }
        count += 1;
        units += decoded.text.len();
        // Una muestra de nombres repartidos por el archivo.
        // Como mucho unos segundos por proyecto.
        if times.len() >= 300 || began.elapsed() > Duration::from_secs(10) {
            continue;
        }
        for position in (0..decoded.text.len()).step_by(decoded.text.len() / 4 + 1) {
            let Some(target) = source.target(position) else {
                continue;
            };
            let text = target.name.clone();
            let start = Instant::now();
            let mut found = source.local_definitions(&target).len();
            if found == 0 && !source.is_definition(&target) {
                let request = Request {
                    search: Search::Definitions,
                    language,
                    name: target.name.clone(),
                    target,
                };
                found = search(&request, &files, &HashMap::new(), &never)
                    .locations
                    .len();
                times.push(start.elapsed());
            } else {
                found = 1;
            }
            match found {
                0 => {
                    none += 1;
                    let end = decoded.text.len().min(position + 25);
                    let around = &decoded.text[position.saturating_sub(25)..end];
                    let around = String::from_utf16_lossy(around).replace('\r', " ");
                    missing.push(format!("{text}  <<{around}>>"));
                }
                1 => one += 1,
                _ => many += 1,
            }
        }
    }
    times.sort();
    println!(
        "{count} archivos, {units} caracteres, árboles {trees:?}, con símbolos {parsing:?}, el más lento {slowest:?}"
    );
    if let (Some(middle), Some(last)) = (times.get(times.len() / 2), times.last()) {
        println!(
            "búsqueda en la carpeta: mediana {middle:?}, máxima {last:?}, {} casos",
            times.len()
        );
    }
    if std::env::var_os("NAV_MISSING").is_some() {
        println!("{}", missing.join("\n"));
    }
    println!("definición única {one}, varias {many}, ninguna {none}");
}
