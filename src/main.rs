#![windows_subsystem = "windows"]

fn main() {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    if let Err(error) = accessible_code_editor::app::run(path) {
        accessible_code_editor::dialogs::error(
            None,
            "No se pudo iniciar el editor.",
            &error.message(),
        );
        std::process::exit(1);
    }
}
