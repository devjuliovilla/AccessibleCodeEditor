# Decisiones técnicas de la POC

Fecha: 28 de diciembre de 2026. La POC se aprobó ese mismo día, después de probarla con NVDA y Narrador.

---

## Control de texto: RichEdit 4.1

Se usa la clase RICHEDIT50W de Msftedit.dll sin renombrarla ni cambiar su proveedor accesible. El código fuente de NVDA 2026.3.3 reconoce esa clase y la lee con el Text Object Model (TOM). Una prueba automática lee el texto por esa misma vía desde otro proceso. Por UIA, el control expone tipo documento y patrón de texto.

EDIT clásico y Scintilla solo se evaluarán si la prueba manual encuentra un bloqueo.

## Problemas de RichEdit encontrados y su solución

Insertar con EM_REPLACESEL interpreta como RTF el texto que empieza así. Por eso se inserta con TOM.

Convierte los caracteres U+0007, U+2028 y U+2029. Tras cargar se compara el texto y, si cambió, no se abre.

Divide las líneas muy largas. Por eso las líneas se cuentan como párrafos.

Insert activa la sobrescritura, y es tecla de NVDA. Se bloquea.

Mayús+Intro inserta un tabulador vertical. Aquí inserta un salto normal.

Tiene atajos de formato propios con Ctrl. Se bloquean, y AltGr sigue funcionando.

## Posiciones

Todo se mide en unidades UTF-16 y cada salto de línea ocupa una, igual que en el control. Así no hay que convertir posiciones. La columna que se anuncia empieza en 1 y cuenta caracteres Unicode; un tabulador cuenta como uno.

## Marca de modificado

Se compara la longitud y una huella del texto con lo guardado. Deshacer hasta ese punto limpia la marca, y el color no la activa.

## Color

Syntect 5.3.0 con fancy-regex, para no depender de la biblioteca C Oniguruma. Analiza en otro hilo y tras editar solo repasa lo necesario. La ventana aplica los colores con rangos TOM, en tramos de unos 6 milisegundos, con el historial de deshacer en pausa. Las pruebas confirman que no cambia texto, selección, desplazamiento, deshacer ni rehacer.

El tema se elige según el fondo de Windows y cada color se ajusta a un contraste mínimo de 4,5 a 1.

## Guardado

Se escribe un temporal en la misma carpeta, se fuerza a disco y se sustituye con ReplaceFileW usando copia de respaldo. Antes se compara el contenido del disco con el que se abrió. Si algo falla, el original y los cambios sin guardar se conservan.

## Avisos

Se usa UiaRaiseNotificationEvent. Lanzarlo con el proveedor que Windows crea para la ventana no llegaba a ningún cliente, así que hay un proveedor mínimo propio, solo para avisos. No hay voz propia.

---

## Dependencias directas

windows y windows-core, versión 0.101.0, con licencia MIT o Apache-2.0.

syntect, versión 5.3.0, con licencia MIT.

Cargo.lock fija también las transitivas. No se ha hecho una auditoría de vulnerabilidades ni de las licencias de cada gramática incluida en syntect; queda pendiente antes de distribuir.

---

## Mediciones

Compilación release, AMD Ryzen 7 250, 32 GB de RAM, color activado, 60 pulsaciones por archivo. Son arranques en caliente; el arranque en frío no se ha medido. NVDA estaba abierto, pero las ventanas de prueba estaban en otro escritorio, así que falta medir con el lector activo sobre el editor.

Arranque: mediana de 63 ms en 10 aperturas y 132 ms la más lenta. El objetivo es menos de 1 segundo.

Memoria en reposo: 16,8 MiB de working set y 2,5 MiB privados. El objetivo es de 20 a 50 MiB de working set.

Tamaño del ejecutable: 2,5 MiB.

### Con archivos abiertos

Archivo de 10 KiB: abre en 78 ms. Cada tecla tarda 0,9 ms de mediana y 1,8 ms como máximo. Usa 29,7 MiB de working set y 14,0 privados.

Archivo de 100 KiB: abre en 83 ms. Cada tecla tarda 0,8 ms de mediana y 1,8 ms como máximo. Usa 30,5 MiB de working set y 14,7 privados.

Archivo de 1 MiB: abre en 193 ms. Cada tecla tarda 1,1 ms de mediana y 5,2 ms como máximo. Usa 34,7 MiB de working set y 19,4 privados, con un pico de 38,2.

Archivo de 5 MiB, sin color por su tamaño: abre en 745 ms. Cada tecla tarda 2,1 ms de mediana y 46,1 ms como máximo. Usa 32,5 MiB de working set y 16,5 privados, con un pico de 61,3.

Una sola línea de 1 MiB: abre en 281 ms. Cada tecla tarda 2,8 ms de mediana y 13,3 ms como máximo. Usa 21,8 MiB de working set y 5,7 privados, con un pico de 26,0.

---

## Correcciones tras la primera prueba con NVDA y Narrador

El propietario completó la prueba el 28 de diciembre de 2026, sin bloqueos de lectura, edición ni guardado.

La consulta de estado pasó de F8 a F9. Ctrl+F4 cierra el documento, igual que Ctrl+W. Intro repite la sangría de la línea. Inicio alterna entre la primera letra escrita y el principio de la línea.

El aviso de una orden elegida en un menú espera medio segundo, porque al cerrarse el menú el lector anuncia el editor y lo cortaba. Confirmado con NVDA.

Mayús+Fin ya no incluye el salto de línea. RichEdit lo añadía a la selección y llegaba a lo copiado.

## Memoria tras usar los diálogos de archivo

En la prueba automática, la ventana vacía ocupa 16,7 MiB de working set y 2,4 MiB privados. Tras abrir y cancelar una vez el diálogo Abrir sube a 64,9 y 17,7 MiB; tras tres veces, a 70,3 y 23,2 MiB. En la sesión real del propietario se vieron 111 y 49 MiB. Los diálogos cargan módulos del Explorador y OneDrive que no se descargan. Queda pendiente decidir si se acepta o se muestran en otro proceso.

## Cierres en pruebas simultáneas

Al crear controles RichEdit desde varios hilos a la vez, el proceso de pruebas falló con acceso inválido a memoria en 8 de 118 ejecuciones. De una en una, no falló en 84. No se identificó la causa exacta. El editor crea un solo control en un solo hilo y no se ha visto el fallo en él. Las pruebas ahora van por turnos. Hay que tenerlo en cuenta en el MVP: todos los controles deben crearse en el hilo de interfaz.

---

# Decisiones del MVP

## Búsqueda y diálogos

La búsqueda es literal, se hace sobre el texto UTF-16 del control y las posiciones coinciden sin conversiones. No distingue mayúsculas salvo que se pida.

Los diálogos usan plantillas nativas de Windows creadas en memoria. Así Tab, Intro, Escape, las letras de acceso y los nombres accesibles los resuelve el sistema.

Al encontrar un resultado con Ctrl+F, el diálogo se cierra y el foco vuelve al texto. El aviso incluye el número de resultado, la línea y su contenido. El diálogo de reemplazar permanece abierto.

## Órdenes de línea

Mover, duplicar, eliminar, comentar y cambiar la sangría se calculan aparte y se aplican como una sola sustitución. Un solo Ctrl+Z las deshace. La sangría imita la que ya usa el documento.

## Varias ventanas

Cada ventana es un proceso aparte. Si una falla, las demás conservan su trabajo. Si dos ventanas abren el mismo archivo, la segunda en guardar recibe el aviso de que otro programa lo cambió.

## Coste de la búsqueda y las órdenes de línea

Medido el 28 de diciembre de 2026 con el mismo método que la POC. El ejecutable pasó de 2 611 712 a 2 727 424 bytes, unos 113 KiB más. La ventana vacía sigue en 16,8 MiB de working set y 2,4 MiB privados.

## Atajos configurables

Los valores por defecto están en el programa y atajos.json solo guarda lo que la persona cambia. Un atajo elegido en el archivo se retira de la acción que lo tenía por defecto. Desde el 29 de diciembre de 2026 las órdenes van en apartados con nombre, y Personalizar atajos completa los archivos anteriores. Los que no tienen apartados siguen valiendo.

El archivo se vuelve a leer al guardar en el editor y al regresar a cualquier ventana. Nunca se sobrescribe si ya existe.

Se añadió serde_json 1.0.157, con licencia MIT o Apache-2.0, para leer el JSON e indicar la línea de un error.

## Desplazar sin mover el cursor

Ctrl+flecha arriba y Ctrl+flecha abajo solo desplazan la vista. Con su configuración por defecto, NVDA deja pasar esas teclas y vuelve a leer la línea del cursor. Si en NVDA se elige otro estilo de párrafo, esas teclas las usa NVDA.

## Pestañas

Cada documento tiene su propio control RichEdit y solo se muestra el activo. Así conserva cursor, selección, vista e historial de deshacer sin copiar nada. Todos los controles se crean en el hilo de interfaz.

La barra es el control de pestañas de Windows. El nombre accesible de cada editor incluye el del archivo, para que el lector lo diga al cambiar de pestaña. Ese nombre solo se actualiza al activar el documento, no al escribir.

El motor de color recuerda un solo documento. Al volver a una pestaña ya coloreada no se analiza otra vez; la primera edición posterior la analiza completa.

Recargar un archivo crea un documento nuevo en la misma pestaña. Si la lectura falla, el anterior queda intacto.

### Mediciones con pestañas

Medido el 28 de diciembre de 2026, en caliente. La ventana vacía usa 17,4 MiB de working set y 2,5 privados.

Con archivos de 10 KiB coloreados, una pestaña usa 30,2 MiB de working set, cinco usan 30,8 y veinte usan 34,1.

El arranque pasó de 43 a unos 74 ms de mediana. Sigue muy por debajo del objetivo de 1 segundo.

## Carpetas

El árbol es el control TreeView de Windows. Cada carpeta se lee al expandirla y se muestran como máximo 10 000 elementos por carpeta. No hay vigilancia de cambios: el árbol se actualiza con F5 y al guardar un archivo nuevo dentro de la carpeta.

La búsqueda por nombre recorre la carpeta en otro hilo cada vez que se abre el diálogo, con un límite de 100 000 archivos. No sigue vínculos ni uniones, para evitar ciclos. En el árbol, un vínculo se puede expandir porque es una acción explícita.

## Atajos de dos pasos

El primer paso, como Ctrl+K, activa una segunda tabla de atajos para la tecla siguiente. Si esa tecla no completa ningún atajo, se avisa y no se escribe nada. Cambiar de ventana lo cancela.

## Textos largos

Los avisos de Windows leen su texto, pero no permiten recorrerlo. Por eso la lista de atajos y sus errores se muestran en una lista nativa que se recorre con las flechas.

## Mediciones con carpeta

Medido el 28 de diciembre de 2026 con la carpeta de este proyecto. Con el árbol abierto usa 17,6 MiB de working set y 2,5 privados. Después de abrir por nombre, 19,8 y 2,7. La lista de archivos apareció en 58 ms.

## Preferencias

Se guardan en preferencias.json, junto a atajos.json. Un valor incorrecto se explica y se usa el de por defecto. Al guardar se conservan las entradas desconocidas, y un archivo con errores de JSON no se sobrescribe.

El árbol va a la derecha por defecto, a petición del propietario.

En alto contraste siempre mandan los colores de Windows, aunque se elija otro tema. La sangría que ya usa un archivo tiene prioridad sobre la preferida.

Cambiar letra, tabulador o tema no entra en el historial de deshacer.

## Lenguajes

Las gramáticas vienen de two-face 0.5.3, con licencia MIT o Apache 2.0. La de PowerShell es propia y sencilla, porque ese paquete no la incluye en la variante sin código en C. JSX se colorea con la gramática de TSX. Razor se colorea como HTML: el código C# de la página queda sin color.

## Mediciones con más lenguajes

Medido el 28 de diciembre de 2026. El ejecutable ocupa 4,0 MB; antes, 3,0. El arranque en caliente sigue en 76 ms de mediana. Un archivo de 10 KiB con color usa 33,9 MiB de working set y 16,8 privados.

## Fallo intermitente de Deshacer en las pruebas

Dos pruebas fallaron a veces al deshacer. La causa estaba en las pruebas: tres de ellas creaban controles RichEdit a la vez que otras, y el control no lo admite. El editor crea todos los suyos en un solo hilo. Ahora la prueba falla siempre si no toma su turno.

## Archivos recordados

Al cerrar, cambiar o quitar una carpeta se guardan en sesiones.json las rutas abiertas, el archivo activo y la línea y columna de cada uno. Nunca se guarda texto. Está en el perfil de la persona y no en el proyecto. Se recuerdan 50 carpetas y 100 archivos por carpeta.

Solo se recupera al abrir una carpeta sin otros archivos abiertos. Los que faltan se omiten con un aviso hablado. Si el programa se cierra a la fuerza se conserva lo guardado la vez anterior.

## Arranque en frío

Medido el 28 de diciembre de 2026 tras reiniciar el equipo: 314 ms la primera vez y unos 100 ms las siguientes. Se midió 93 minutos después del encendido, sin poder confirmar que nada hubiera leído antes el programa.

La persona propietaria confirmó que no había abierto el programa desde el reinicio, así que los 314 ms valen como arranque en frío.

## Ventana

Al salir se guardan el tamaño, la posición y si estaba maximizada, en sesiones.json. Si se cierra minimizada, se recuerda cómo estaba antes de minimizar.

## Revisión con las reglas de Accessibility Insights

El 28 de diciembre de 2026 se revisaron con AxeWindowsCLI 2.4.2, que usa el mismo motor, la ventana principal con una carpeta abierta y los diálogos de preferencias, buscar, reemplazar, ir a línea, abrir por nombre, lenguaje y atajos. No hubo errores. Como control, en cada diálogo se quitó el nombre a un botón y el analizador lo detectó.

Las reglas automáticas no sustituyen la prueba con NVDA. No se revisaron los menús desplegados ni los diálogos de Windows para abrir y guardar. Tampoco se ha probado con ampliación de pantalla al 150 y 200 por ciento ni con línea braille.

La revisión se repite con la prueba check_accessibility_rules, que explica en su comentario cómo ejecutarse.

## Navegación de código

Usa tree-sitter, sin servidores de lenguaje, como pide la especificación. Dentro del archivo respeta el alcance de variables y parámetros. Para lo demás busca por nombre en la carpeta, en cuatro hilos, cada vez que se pide. No guarda un índice: así no gasta memoria ni queda anticuado. Solo analiza los archivos que contienen el nombre y omite los de más de 2 MiB.

Necesita compilar gramáticas en C. JavaScript y JSX usan la gramática de TSX, que los incluye. Para añadir un lenguaje hay que dar su gramática y una función que reconozca sus símbolos en src/symbols.rs.

Medido el 28 de diciembre de 2026 con tres proyectos reales de 456 a 737 archivos: la búsqueda tarda entre 13 y 40 ms de mediana y menos de medio segundo en el peor caso. Entre el 60 y el 70 por ciento de los nombres probados tenía una definición única. Casi todos los demás sin definición eran de bibliotecas.

El ejecutable pasó de 4,1 a 12,7 MB por las gramáticas. El arranque y la memoria en vacío no cambiaron.

## Correcciones tras la revisión del código

El 28 de diciembre de 2026 se revisó todo el código con las guías de Beautiful Rust.

Un archivo de configuración que existe y no se puede leer ya no se trata como inexistente. Se conserva lo que está en uso, se avisa una vez, se reintenta cada segundo y no se escribe encima.

Las ventanas escriben sesiones.json por turnos, con el archivo sesiones.lock. Windows lo libera aunque una ventana se cierre de golpe.

Al guardar y al salir se compara el texto real con lo guardado, sin depender de los avisos del control.

Un error interno en el hilo de la ventana guarda copias de los cambios y lo explica antes de cerrar. Es el único caso en que se escribe texto en el perfil de la persona.

La búsqueda de código siempre termina con una respuesta. Si acaba con un diálogo abierto, espera a que se cierre. También dice cuántos archivos no se pudieron revisar.

Al recuperar una carpeta se omiten los archivos de 20 MB o más, con el mismo aviso que los que faltan.

La ventana principal se dividió en módulos dentro de src/app, sin cambiar el código que contienen.

bincode 1.3.3 y yaml-rust 0.4.5 ya no tienen mantenimiento. Llegan a través de syntect, no tienen vulnerabilidades conocidas y solo leen datos incluidos en el propio programa, así que se aceptan. GitHub revisa los avisos de seguridad cada semana.

## Navegación por tipos

El 29 de diciembre de 2026 la navegación dejó de buscar solo por nombre. En proyectos grandes, F12 y las referencias mostraban métodos de otras clases con el mismo nombre.

Se mantiene la decisión de no usar servidores de lenguaje. El módulo src/symbols/resolve.rs deduce el tipo de una expresión siguiendo declaraciones, herencia, genéricos, importaciones y funciones anónimas. Las reglas de cada lenguaje están en csharp.rs y script.rs. En library.rs están las pocas reglas de bibliotecas necesarias, como lo que devuelven First, Select o await.

Todo se calcula al pedirlo y se olvida al terminar. Los archivos se leen una vez por búsqueda, hasta 64 MiB en memoria, y solo se analizan los que hacen falta. Cada nombre tiene un segundo de límite y cada búsqueda, cinco. Lo que no dé tiempo a deducir se muestra como posible.

Cuando el tipo no se puede deducir, no se oculta: se busca por nombre y se dice Posible. Cuando el tipo es de una biblioteca, se dice cuál.

Los proyectos de tests/ejemplos tienen interfaces, inyección de dependencias y nombres repetidos a propósito. Cada nombre se comparó con el compilador oficial de C# y con el de TypeScript: coinciden los 547 propios. En ocho proyectos reales coinciden 2516 de 2519 nombres de una muestra. Quedan fuera los que el compilador tampoco pudo resolver, por faltar paquetes.

La prueba compare_with_the_compiler de tests/navigation.rs repite esa comparación a partir de una lista de respuestas.

Límites conocidos: objetos sin tipo en JavaScript, tipos calculados de TypeScript y sobrecargas que solo se distinguen por tipos de una biblioteca.

Ir a la implementación usa las mismas reglas. Busca los tipos que heredan, directa o indirectamente, y en cada uno el miembro que se usaría de verdad, aunque venga de una clase base. No muestra interfaces, métodos abstractos ni el lugar donde ya está el cursor. En TypeScript solo cuenta lo que declara implements o extends.

## Bloques contraídos

El texto contraído no se marca como oculto. Se probó: RichEdit lo quita al copiar, y se perdería código sin avisar. En su lugar, las líneas contraídas quedan con letra de 1 punto e interlineado mínimo, y el editor lleva el cursor al otro lado cuando una flecha entra en ellas.

Contraer no entra en Deshacer ni marca el archivo como modificado. Nada contraído se cambia sin verse: antes de una edición que lo toque, se expande. Supr al final de la cabecera y Retroceso justo debajo solo expanden, sin borrar.

Después de deshacer, rehacer o pegar se repasa la altura de todas las líneas, porque RichEdit puede devolver texto con la altura que tenía o copiar la de la línea vecina.

Contraer un bloque tarda unos milisegundos, además del análisis del archivo: unos 20 ms por cada 10 000 letras en la versión de pruebas.

Límites conocidos: la lectura continua y el cursor de revisión de NVDA sí pasan por las líneas contraídas, porque el control las sigue teniendo. Los bloques contraídos no se recuerdan al cerrar el archivo. 

C# y TypeScript toman los bloques de su árbol sintáctico. Los demás lenguajes se recorren sin gramática, en src/blocks: basta con saltar cadenas y comentarios, y no pesa ni consume memoria. Ante código a medio escribir, lo que queda sin cerrar se descarta. Límites: las expresiones regulares de PHP y las cadenas interpoladas con llaves sueltas pueden confundirlo.

## Guardar todo

Desde el 29 de diciembre de 2026, Ctrl+Mayús+S guarda todo y Guardar como pasa a Alt+Mayús+S. Los archivos de atajos anteriores traían escrito el valor antiguo, así que si no tienen guardarTodo se toma como valor por defecto y no como una elección.

## Memoria con proyectos grandes

Medido el 29 de diciembre de 2026, con color y diez archivos abiertos de proyectos reales, después de recorrerlos y hacer nueve búsquedas de código. La prueba es measure_heavy_use.

Con C#, 2960 archivos en la carpeta: 62 MiB de working set y 44 privados, con un pico de 98.

Con TypeScript, 877 archivos: 135 MiB de working set y 119 privados, con un pico de 145. Con otro de 65 archivos: 166 MiB y 151 privados, con un pico de 223.

Al repetir el uso tres veces, los dos de TypeScript se mantienen estables. La ventana vacía sigue en 2,6 MiB privados.

La mayor parte era del coloreado, que se corrigió después.

## Memoria del color

Medido el 29 de diciembre de 2026, un lenguaje por proceso y con hasta 200 000 letras de código real. El motor sin usar ocupa 1,4 MB. XML, XAML, JSON, YAML, TOML, SQL, PowerShell y HTTP suman 8 o menos. CSS, 16; Python, 23; HTML, 31; SCSS, 32; C#, 32; JavaScript, 39; Razor, 41; Markdown, 49. JSX suma 98; TSX, 114; TypeScript, 128.

La causa está en la biblioteca: syntect compila cada expresión regular al usarla y la conserva con su caché. Las gramáticas de TypeScript y TSX tienen muchas más. No ofrece un ajuste para limitarlo.

El editor las suelta de dos formas. Tras 30 segundos sin colorear nada, vuelve a cargar las gramáticas sin compilar: TypeScript baja de 128 a 14 MB. Y conserva como máximo dos lenguajes compilados: antes, once seguidos llegaban a 362 MB. El análisis ya hecho sigue valiendo, así que la edición siguiente solo recompila lo que necesita. Ocurre en el hilo de coloreado y no retrasa la escritura.

Los archivos mjs y cjs usan ahora la gramática de JavaScript, que gasta menos de la mitad que la de TSX. Los archivos http y rest usan una gramática propia: rest se tomaba por reStructuredText y http se quedaba sin color. Los .h dejan de tomarse por Objective-C. Quedan como texto plano sln y bicep.

## Versión pública

El programa incluye las bibliotecas de Visual C++, para que funcione en un equipo sin ellas. Aumenta unos 170 KB.

El guion scripts/empaquetar.ps1 quita del ejecutable las rutas del equipo donde se compila, que incluyen el nombre de usuario, y se detiene si queda alguna. También reúne las licencias de todo lo que va dentro.
