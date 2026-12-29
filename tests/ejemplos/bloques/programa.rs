/// Un saludo.
fn saludar(nombre: &str) -> String { // Contrae aquí: 6 líneas
    let llave = '}';
    match nombre { // Contrae aquí: 3 líneas
        "" => format!("Hola {llave}"),
        otro => format!("Hola, {otro}"),
    }
}
