#![windows_subsystem = "windows"]

fn main() {
    let paths = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    if let Err(error) = accessible_code_editor::app::run(paths) {
        accessible_code_editor::dialogs::error(
            None,
            "No se pudo iniciar el editor.",
            &error.message(),
        );
        std::process::exit(1);
    }
}
