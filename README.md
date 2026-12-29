# AccessibleCodeEditor

Editor de código nativo para Windows 11, escrito en Rust. Es ligero, funciona sin conexión y sin cuenta, y está pensado para usarse con el lector de pantalla NVDA.

Estado: versión beta. Se prueba a mano con NVDA en cada paso. Falta revisarla con líneas braille y con la ampliación de pantalla, así que todavía no se declara accesibilidad completa.

Las decisiones técnicas y las mediciones están en docs/decisiones.md.

---

# Descargar

Las versiones publicadas están en:

https://github.com/devjuliovilla/AccessibleCodeEditor/releases

Es un archivo .zip para Windows 11 de 64 bits. No se instala: descomprímelo y abre accessible-code-editor.exe. No necesita ningún otro componente.

El programa no está firmado, así que Windows puede avisar la primera vez. Para abrirlo, elige Más información y después Ejecutar de todas formas. Junto al .zip hay un archivo .sha256 para comprobar la descarga.

---

# Uso

Después de compilar, el programa queda en target/release/accessible-code-editor.exe. Se puede abrir solo o con las rutas de uno o varios archivos, o de una carpeta, como argumentos.

## Atajos de archivo

Ctrl+N crea un documento nuevo en otra pestaña.

Ctrl+Mayús+N abre otra ventana del editor. Puedes tener varias a la vez; cada una es un programa independiente.

Ctrl+O abre un archivo en otra pestaña. Si ya estaba abierto, va a ella.

Ctrl+S guarda.

Ctrl+Mayús+S guarda todos los documentos con cambios. Si alguno necesita una respuesta, lo muestra y pregunta.

Alt+Mayús+S guarda con otro nombre.

Ctrl+W o Ctrl+F4 cierran el documento.

Ctrl+Mayús+T reabre el último documento cerrado.

Alt+F4 o Ctrl+Mayús+W salen del programa.

## Atajos de edición

Ctrl+Z deshace y Ctrl+Y rehace.

Ctrl+X corta, Ctrl+C copia y Ctrl+V pega.

Ctrl+A selecciona todo.

Alt+flecha arriba y Alt+flecha abajo mueven la línea.

Alt+Mayús+flecha abajo duplica la línea.

Ctrl+Mayús+K elimina la línea.

Con varias líneas seleccionadas, Tab aumenta la sangría y Mayús+Tab la reduce.

El menú Edición tiene Comentar o descomentar y muestra el atajo que corresponde a tu teclado.

## Atajos de búsqueda

Ctrl+F busca. F3 va al resultado siguiente y Mayús+F3 al anterior.

Ctrl+H reemplaza. Dentro de ese diálogo, Ctrl+Alt+Intro o Ctrl+Mayús+Intro reemplazan todo. Pide confirmación y se deshace con un solo Ctrl+Z.

Ctrl+G va a una línea. También acepta línea y columna, por ejemplo 12:5.

## Pestañas

Ctrl+Tab o Ctrl+Av Pág van al documento siguiente. Ctrl+Mayús+Tab o Ctrl+Re Pág van al anterior.

En la barra de pestañas, a la que se llega con F6, las flechas cambian de documento, e Intro o Escape vuelven al texto.

Cada pestaña conserva su cursor, su selección y su historial de deshacer. Al salir con varios documentos modificados, el editor pregunta por todos a la vez.

## Carpetas

Ctrl+K y después Ctrl+O abren una carpeta. También se puede pasar la carpeta como argumento al abrir el programa.

En el árbol, flecha derecha expande, flecha izquierda contrae e Intro abre el archivo. Escape vuelve al texto.

Ctrl+P abre un archivo por su nombre. Escribe parte del nombre o de la ruta, baja con la flecha a la lista y pulsa Intro. No busca dentro de .git, .vs, node_modules, bin, obj ni target.

Ctrl+Mayús+E va al árbol, Ctrl+B lo muestra o lo oculta y F5 lo actualiza.

F6 pasa por el texto, el árbol y las pestañas.

Al volver a abrir una carpeta se recuperan sus archivos abiertos y la línea en la que estabas. Se puede desactivar en las preferencias. La ventana también se abre como la dejaste, maximizada o no.

## Preferencias

Ctrl+coma abre las preferencias: letra, tamaño, ancho del tabulador, tema, color, lado del árbol, carpetas ignoradas, ajuste de línea y sangría con espacios. También se pueden cambiar en el archivo preferencias.json, con el botón Editar el JSON.

Ctrl+más y Ctrl+menos cambian el tamaño de la letra, y Ctrl+0 vuelve al original. Alt+Z activa o quita el ajuste de línea.

Ctrl+K y después Ctrl+M eligen el lenguaje del documento. En el menú Editar está Solo lectura, para leer un archivo sin riesgo de cambiarlo.

## Navegación de código

Funciona en C#, TypeScript, JavaScript, TSX y JSX.

F12 va a la definición del nombre en el que está el cursor, aunque esté en otro archivo de la carpeta. Ctrl+F12 va a la implementación: desde una interfaz o uno de sus métodos, a las clases que la implementan. Mayús+F12 busca sus referencias. Alt+Flecha izquierda vuelve a donde estabas y Alt+Flecha derecha avanza.

Ctrl+Mayús+O muestra las clases, métodos y demás símbolos del archivo. Alt+Av Pág y Alt+Re Pág van al método o clase siguiente y anterior.

Ctrl+Mayús+punto dice en qué clase y método estás. Ctrl+Mayús+B salta al final o al principio del bloque.

Ctrl+M Ctrl+M contrae el bloque donde está el cursor, o lo expande si ya está contraído. La cabecera queda a la vista y las flechas saltan lo contraído. Al llegar a la cabecera se oye cuántas líneas hay contraídas. El texto no cambia: se guarda y se copia completo. Buscar o saltar a algo contraído lo expande, y también borrar algo que lo toque.

Contraer e ir al final o al principio del bloque funcionan también fuera de C# y TypeScript: entre llaves o corchetes (CSS, SCSS, JSON, Rust, Go, Java, PHP, PowerShell, Bicep y otros), entre etiquetas (HTML, XML, XAML, Razor, TSX y JSX), por sangría (Python y YAML), por BEGIN y END o paréntesis (SQL), por if, do y case (Bash) y por títulos o secciones (Markdown, INI, TOML y .http). También se contraen los comentarios largos y las regiones de C# y TypeScript.

El editor deduce el tipo de lo que hay antes del punto. Con una interfaz inyectada, F12 va a la interfaz. Las referencias incluyen sus implementaciones y dejan fuera los métodos de otras clases que se llaman igual.

No es un compilador. Si no puede deducir el tipo busca por nombre, y entonces dice Posible. Si el nombre es de una biblioteca, como .NET o un paquete de node_modules, dice de qué tipo es y que no está en la carpeta.

## Atajos de navegación

Inicio va a la primera letra escrita de la línea. Si ya estás ahí, va al principio de la línea.

Ctrl+Inicio va al principio del documento y Ctrl+Fin al final.

Ctrl+flecha arriba y Ctrl+flecha abajo desplazan el texto sin mover el cursor.

F9 dice la posición y el estado del documento.

Alt o F10 abren los menús.

## Cambiar los atajos

En el menú Archivo, Personalizar atajos abre el archivo atajos.json. La primera vez lo crea con todos los atajos actuales, agrupados por apartados: Archivo, Carpeta, Edición, Buscar, Líneas, Código, Moverse y Aspecto. Si el archivo es de una versión anterior, le añade las órdenes que falten, conserva tus cambios y deja una copia en atajos.anterior.json. Está en la carpeta AccessibleCodeEditor dentro de AppData, Roaming.

Cambia el texto de la derecha, por ejemplo "buscar": "Ctrl+D". Para poner varios atajos, escríbelos entre corchetes y separados por comas. Para quitar uno, deja las comillas vacías. Un atajo de dos pasos se escribe seguido, como "Ctrl+K Ctrl+O". Los cambios se aplican al guardar.

Si algo está mal escrito o repetido, el editor lo explica y usa el valor por defecto. Para recuperar todos los atajos originales, borra el archivo.

No se admiten letras sin Ctrl o Alt, porque impedirían escribir. Tampoco Ctrl+Alt con letras o signos, porque equivale a AltGr, ni la tecla Insert, que usa NVDA.

## Color

El color se activa o desactiva en el menú Ver. Si Windows está en alto contraste, empieza desactivado.

Tienen color, entre otros, C#, TypeScript, TSX, JavaScript, JSX, HTML, CSS, SCSS, SQL, Python, JSON, XML, XAML, YAML, TOML, Markdown, PowerShell, Bash, Rust y los archivos de peticiones .http y .rest. En las páginas Razor se colorea el HTML, pero no el código C#. Un archivo de más de un millón de caracteres, o una línea de más de 20 000, se queda sin color y sigue siendo editable.

El color consume memoria, y cuánta depende del lenguaje. SQL, JSON o XML necesitan menos de 10 MB; C# o JavaScript, entre 30 y 40; TypeScript, TSX y JSX, alrededor de 100. Tras 30 segundos sin colorear nada, el editor libera casi toda. Desactivar el color evita ese gasto.

---

# Protección del trabajo

Si el programa sufre un error interno, explica lo ocurrido y guarda copias de los documentos con cambios en la carpeta recuperados, dentro de AppData, Roaming, AccessibleCodeEditor. Los archivos originales no se tocan. Las copias no se borran solas. No protege de un corte de luz ni de que Windows cierre el programa a la fuerza.

Antes de abrir un archivo de 20 MB o más, pregunta, porque puede tardar. No abre archivos de más de 512 MB.

---

# Archivos admitidos

Abre UTF-8 con y sin BOM, y UTF-16 LE y BE con BOM. Al guardar conserva la codificación y los saltos de línea CRLF, LF o CR.

Si un archivo mezcla saltos de línea, lo abre y pide una decisión antes de guardar.

Para no dañarlos, no abre archivos binarios, otras codificaciones como Windows-1252 ni archivos con los caracteres U+0007, U+2028 o U+2029.

---

# Compilar

Hace falta Windows 11 x64, Rust para MSVC y, en Visual Studio o en sus Build Tools, el compilador de C++ x64 y el SDK de Windows 11. El archivo rust-toolchain.toml fija la versión de Rust y rustup la descarga sola.

Instalar Rust:

winget install --id Rustlang.Rustup -e

Compilar:

cargo build --release

Ejecutar las pruebas:

cargo test

Revisar el formato:

cargo fmt --check

Revisar el código:

cargo clippy --all-targets -- -D warnings

Medir arranque, memoria y respuesta del teclado:

cargo test --release --test app -- --ignored --nocapture --test-threads=1

Preparar el .zip para publicar, en target/publicar:

powershell -ExecutionPolicy Bypass -File scripts/empaquetar.ps1

Las pruebas del programa completo usan un escritorio de Windows aparte. No muestran ventanas ni interrumpen al lector de pantalla, aunque algunos sonidos de Windows sí pueden oírse.

---

# Ramas

main contiene las versiones aprobadas.

develop reúne el trabajo de la siguiente versión.

Cada parte se desarrolla en su propia rama feature y pasa a develop después de probarla con NVDA.

---

# Licencia

AccessibleCodeEditor es software libre con licencia GPL 3. Puedes usarlo, estudiarlo, modificarlo y compartirlo. Si distribuyes una versión modificada, debes publicar su código con la misma licencia. Se ofrece sin ninguna garantía. El texto completo está en el archivo LICENSE.

Las bibliotecas que incluye tienen sus propias licencias, que acompañan a cada versión publicada.

---

# Límites conocidos

El control de texto divide en varias filas las líneas de más de unos 13 000 caracteres. F9 sigue diciendo la línea real.

Al final de una línea, NVDA en español dice retorno de carro. Es el nombre del salto de línea, no un carácter añadido al archivo.

Guardar un archivo que tiene varios enlaces duros separa el que se guarda de los demás.

En unidades de red no se garantiza que la sustitución del archivo sea atómica.
