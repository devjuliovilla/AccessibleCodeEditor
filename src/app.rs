//! Ventana principal, comandos y ciclo de vida del documento.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColor, HBRUSH};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::RichEdit::EN_SELCHANGE;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_TAB_CLASSES, ICC_TREEVIEW_CLASSES, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, NM_DBLCLK, NMHDR, NMTREEVIEWW, SB_SETTEXTW, SBARS_SIZEGRIP,
    STATUSCLASSNAMEW, TCN_SELCHANGE, TVN_ITEMEXPANDINGW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::announce::Announcer;
use crate::background;
use crate::dialogs::{self, CANCEL};
use crate::document::{self, DecodeError, Decoded, Fingerprint, Format};
use crate::editor::{self, Editor, Selection, client_size};
use crate::files::{self, Found};
use crate::form::{self, Event, Field, Form};
use crate::highlight::{Ack, Batch, Job, LANGUAGES, Worker};
use crate::lines::{self, Edit};
use crate::preferences::{
    self, COLORS, Color, DEFAULT_FONT_SIZE, FONT_SIZES, Preferences, TAB_WIDTHS, THEMES,
    TREE_SIDES, Theme,
};
use crate::recovery;
use crate::search::{self, GoToError, Query, Step};
use crate::session::{self, OpenFile, Session};
use crate::shortcuts::{self, ACTIONS, Shortcuts};
use crate::storage::{self, DiskState, Stamp};
use crate::symbols::{self, Location, Results, Search, Source, Symbol};
use crate::tabs::Tabs;
use crate::tree::{self, Tree};

pub const CLASS_NAME: PCWSTR = w!("AccessibleCodeEditorWindow");

pub mod command {
    pub const NEW: u16 = 101;
    pub const OPEN: u16 = 102;
    pub const SAVE: u16 = 103;
    pub const SAVE_AS: u16 = 104;
    pub const CLOSE: u16 = 105;
    pub const EXIT: u16 = 106;
    pub const NEW_WINDOW: u16 = 107;
    pub const EDIT_SHORTCUTS: u16 = 108;
    pub const REOPEN: u16 = 109;
    pub const OPEN_FOLDER: u16 = 110;
    pub const CLOSE_FOLDER: u16 = 111;
    pub const REFRESH_FOLDER: u16 = 112;
    pub const QUICK_OPEN: u16 = 113;
    pub const PREFERENCES: u16 = 114;
    pub const UNDO: u16 = 201;
    pub const REDO: u16 = 202;
    pub const CUT: u16 = 203;
    pub const COPY: u16 = 204;
    pub const PASTE: u16 = 205;
    pub const SELECT_ALL: u16 = 206;
    pub const FIND: u16 = 207;
    pub const FIND_NEXT: u16 = 208;
    pub const FIND_PREVIOUS: u16 = 209;
    pub const REPLACE: u16 = 210;
    pub const MOVE_UP: u16 = 211;
    pub const MOVE_DOWN: u16 = 212;
    pub const DUPLICATE: u16 = 213;
    pub const DELETE_LINE: u16 = 214;
    pub const COMMENT: u16 = 215;
    pub const INDENT: u16 = 216;
    pub const OUTDENT: u16 = 217;
    /// Solo tiene efecto dentro del diálogo Reemplazar.
    pub const REPLACE_ALL: u16 = 218;
    /// Tab sin varias líneas seleccionadas.
    pub const INSERT_TAB: u16 = 219;
    pub const READ_ONLY: u16 = 220;
    pub const COLOR: u16 = 301;
    pub const TOGGLE_TREE: u16 = 302;
    pub const WRAP: u16 = 303;
    pub const ZOOM_IN: u16 = 304;
    pub const ZOOM_OUT: u16 = 305;
    pub const ZOOM_RESET: u16 = 306;
    pub const LANGUAGE: u16 = 307;
    pub const GO_START: u16 = 401;
    pub const GO_END: u16 = 402;
    pub const REPORT: u16 = 403;
    pub const GO_TO_LINE: u16 = 404;
    pub const SCROLL_UP: u16 = 405;
    pub const SCROLL_DOWN: u16 = 406;
    pub const NEXT_TAB: u16 = 407;
    pub const PREVIOUS_TAB: u16 = 408;
    pub const NEXT_REGION: u16 = 409;
    pub const PREVIOUS_REGION: u16 = 410;
    pub const FOCUS_EDITOR: u16 = 411;
    pub const FOCUS_TREE: u16 = 412;
    /// Abre lo elegido en el árbol.
    pub const TREE_OPEN: u16 = 413;
    pub const SYMBOLS: u16 = 414;
    pub const DEFINITION: u16 = 415;
    pub const REFERENCES: u16 = 416;
    pub const BACK: u16 = 417;
    pub const FORWARD: u16 = 418;
    pub const NEXT_SYMBOL: u16 = 419;
    pub const PREVIOUS_SYMBOL: u16 = 420;
    pub const CONTEXT: u16 = 421;
    pub const BLOCK: u16 = 422;
    /// Primeros pasos de los atajos de dos.
    pub const PREFIX: u16 = 600;
    pub const PREFIX_LAST: u16 = 699;
    pub const SHORTCUTS: u16 = 501;
    pub const ABOUT: u16 = 502;
}

/// Controles de los diálogos de búsqueda y de ir a la línea.
pub mod field {
    pub const FIND: u16 = 101;
    pub const REPLACE: u16 = 102;
    pub const MATCH_CASE: u16 = 103;
    pub const WHOLE_WORD: u16 = 104;
    pub const LINE: u16 = 105;
    pub const NEXT: u16 = 111;
    pub const PREVIOUS: u16 = 112;
    pub const REPLACE_ONE: u16 = 113;
    pub const REPLACE_ALL: u16 = 114;
    pub const GO: u16 = 115;
    pub const FILTER: u16 = 106;
    pub const LIST: u16 = 107;
    pub const OPEN: u16 = 116;
    pub const CUSTOMIZE: u16 = 117;
    pub const FONT: u16 = 120;
    pub const FONT_SIZE: u16 = 121;
    pub const TAB_WIDTH: u16 = 122;
    pub const THEME: u16 = 123;
    pub const COLOR: u16 = 124;
    pub const TREE_SIDE: u16 = 125;
    pub const WRAP: u16 = 126;
    pub const SPACES: u16 = 127;
    pub const IGNORED: u16 = 128;
    pub const SAVE: u16 = 129;
    pub const EDIT_FILE: u16 = 130;
    pub const REMEMBER: u16 = 131;
}

const EDITOR_ID: u16 = 1;
const STATUS_ID: u16 = 2;
const TABS_ID: u16 = 3;
const TREE_ID: u16 = 4;
/// Ancho del árbol, en porcentaje de la ventana.
const TREE_PERCENT: i32 = 25;
/// Resultados que se muestran al abrir por nombre.
const MAX_RESULTS: usize = 200;
/// Posiciones que se recuerdan para volver.
const MAX_PLACES: usize = 100;
/// Una ventana guardada más pequeña se ignora.
const MIN_WINDOW: i32 = 100;
/// Texto y fondo de los temas propios, 0x00BBGGRR.
const LIGHT_COLORS: (u32, u32) = (0x0000_0000, 0x00FF_FFFF);
const DARK_COLORS: (u32, u32) = (0x00E6_E6E6, 0x001E_1E1E);
/// Espera tras escribir antes de anunciar los resultados.
const RESULTS_DELAY: Duration = Duration::from_millis(500);
const WM_BATCHES: u32 = WM_APP + 1;
const WM_CHECK_CONFIG: u32 = WM_APP + 2;
const WM_LOOKUP: u32 = WM_APP + 3;
const TIMER_HIGHLIGHT: usize = 1;
const TIMER_PAINT: usize = 2;
const TIMER_STATUS: usize = 3;
const TIMER_ANNOUNCE: usize = 4;
const TIMER_LOOKUP: usize = 5;
const TIMER_CONFIG: usize = 6;
/// Espera antes de volver a leer una configuración que otro programa bloquea.
const CONFIG_RETRY_MS: u32 = 1000;
/// Espera máxima para escribir sesiones.json si otra ventana lo está usando.
const STATE_WAIT: Duration = Duration::from_secs(2);
/// Desde este tamaño abrir un archivo tarda segundos y se pregunta antes.
const LARGE_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Un archivo mayor no se abre: el control no podría con él.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Falla a propósito, para probar la recuperación. No existe en la versión final.
#[cfg(debug_assertions)]
const WM_TEST_FAILURE: u32 = WM_APP + 99;
/// Al cerrarse un menú, NVDA lee el editor y cortaría un aviso inmediato.
const AFTER_MENU_MS: u32 = 500;
/// Espera tras la última pulsación antes de volver a analizar.
const HIGHLIGHT_DELAY_MS: u32 = 200;
const STATUS_DELAY_MS: u32 = 100;
/// Tiempo máximo seguido aplicando color en el hilo de interfaz.
const PAINT_SLICE: Duration = Duration::from_millis(6);
/// A partir de este tamaño se edita como texto plano, sin color.
pub const MAX_COLORED_UNITS: usize = 1024 * 1024;
/// Hasta esta longitud la columna se calcula contando caracteres.
const MAX_COLUMN_UNITS: usize = 20_000;
/// Máximo de una línea que se lee en un aviso.
const MAX_SPOKEN_LINE: usize = 200;
/// Selección más larga que se propone como texto de búsqueda.
const MAX_SUGGESTION: usize = 200;

/// Teclas que atiende el propio control o Windows y no se pueden cambiar.
const FIXED_KEYS: &str = "Alt+F4: salir\n\
Ctrl+Inicio y Ctrl+Fin: principio y final\n\
Tab y Mayús+Tab con varias líneas: cambiar la sangría\n\
Alt o F10: menús";

/// Archivo asociado al documento.
struct FileInfo {
    path: PathBuf,
    stamp: Stamp,
    read_only: bool,
}

/// Un documento abierto, con su propio control de texto. Así cada uno conserva
/// el cursor, la vista y el historial de deshacer.
struct Doc {
    editor: Editor,
    file: RefCell<Option<FileInfo>>,
    format: Cell<Format>,
    saved: Cell<Fingerprint>,
    modified: Cell<bool>,
    language: RefCell<String>,
    /// Hubo ediciones de varias líneas: al deshacerlas hay que repintar todo.
    block_edits: Cell<bool>,
    color_reset: Cell<bool>,
    /// Los colores están al día y no hace falta analizarlo al volver a él.
    painted: Cell<bool>,
    /// Nombre que decide el lenguaje si la persona lo eligió a mano.
    chosen_language: RefCell<Option<String>>,
    /// La persona pidió no poder modificarlo.
    locked: Cell<bool>,
    /// Falta llevar la vista al cursor recuperado: oculto no se desplaza.
    scroll_to_caret: Cell<bool>,
}

impl Doc {
    /// `None` si el control no puede conservar el texto con exactitud.
    fn create(
        parent: HWND,
        text: &[u16],
        format: Format,
        file: Option<FileInfo>,
    ) -> Result<Option<Self>> {
        let editor = Editor::create(parent, EDITOR_ID)?;
        // SAFETY: ventana propia. Se muestra al activar el documento.
        let _ = unsafe { ShowWindow(editor.hwnd(), SW_HIDE) };
        if !text.is_empty() && editor.load(text).is_err() {
            editor.destroy();
            return Ok(None);
        }
        editor.set_read_only(file.as_ref().is_some_and(|f| f.read_only));
        let language = if file.is_some() {
            "lenguaje en análisis"
        } else {
            "Texto plano"
        };
        Ok(Some(Self {
            editor,
            file: RefCell::new(file),
            format: Cell::new(format),
            saved: Cell::new(Fingerprint::of(text)),
            modified: Cell::new(false),
            language: RefCell::new(language.into()),
            block_edits: Cell::new(false),
            color_reset: Cell::new(true),
            painted: Cell::new(false),
            chosen_language: RefCell::default(),
            locked: Cell::new(false),
            scroll_to_caret: Cell::new(false),
        }))
    }

    /// Compara el texto real con lo guardado.
    fn differs_from_saved(&self) -> bool {
        let saved = self.saved.get();
        self.editor.len() != saved.len || Fingerprint::of(&self.editor.text()) != saved
    }

    fn name(&self) -> String {
        self.file.borrow().as_ref().map_or_else(
            || "Sin título".into(),
            |f| {
                f.path.file_name().map_or_else(
                    || f.path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            },
        )
    }

    fn is_read_only(&self) -> bool {
        self.locked.get() || self.file.borrow().as_ref().is_some_and(|f| f.read_only)
    }

    /// Nombre que decide el lenguaje y los comentarios.
    fn language_name(&self) -> Option<String> {
        let chosen = self.chosen_language.borrow().clone();
        chosen.or_else(|| self.file.borrow().is_some().then(|| self.name()))
    }

    /// Nombre y estado, para la pestaña y el lector de pantalla.
    fn label(&self) -> String {
        let modified = if self.modified.get() {
            ", modificado"
        } else {
            ""
        };
        let read_only = if self.is_read_only() {
            ", solo lectura"
        } else {
            ""
        };
        format!("{}{modified}{read_only}", self.name())
    }
}

struct App {
    hwnd: HWND,
    status: HWND,
    menu: Cell<HMENU>,
    shortcuts: RefCell<Shortcuts>,
    accelerators: Cell<HACCEL>,
    /// Contenido del archivo de atajos en uso; vacío si no existe.
    shortcuts_file: RefCell<Option<Vec<u8>>>,
    preferences: RefCell<Preferences>,
    preferences_file: RefCell<Option<Vec<u8>>>,
    /// Existe un archivo de configuración que no se pudo leer.
    config_blocked: Cell<bool>,
    tabs: Tabs,
    tree: Tree,
    tree_visible: Cell<bool>,
    /// Dónde estaba el foco al salir de la ventana.
    last_focus: Cell<HWND>,
    /// Atajos que completan el primer paso ya pulsado.
    second_step: Cell<Option<HACCEL>>,
    /// Siempre hay al menos un documento, en el orden de las pestañas.
    docs: RefCell<Vec<Rc<Doc>>>,
    active: RefCell<Rc<Doc>>,
    /// Archivos cerrados, para reabrir el último.
    closed: RefCell<Vec<PathBuf>>,
    /// Posiciones a las que volver y avanzar tras un salto.
    back: RefCell<Vec<Place>>,
    forward: RefCell<Vec<Place>>,
    lookup: RefCell<Option<Lookup>>,
    announcer: Announcer,
    /// La orden en curso se eligió en un menú, no con un atajo.
    from_menu: Cell<bool>,
    pending_announcement: RefCell<String>,
    query: RefCell<Query>,
    replacement: RefCell<Vec<u16>>,
    worker: OnceCell<Worker>,
    color_enabled: Cell<bool>,
    /// Al entrar en alto contraste el color se apaga; se puede reactivar.
    high_contrast: Cell<bool>,
    revision: Cell<u64>,
    ack: Cell<Ack>,
    /// Lotes por aplicar y cuántos rangos del primero ya se aplicaron.
    painting: RefCell<(Vec<Batch>, usize)>,
    /// Hay un diálogo de la aplicación abierto.
    busy: Cell<bool>,
}

pub fn run(paths: Vec<PathBuf>) -> Result<()> {
    // SAFETY: inicialización única en el hilo de interfaz.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_TAB_CLASSES | ICC_TREEVIEW_CLASSES,
        });
        let app = App::create()?;
        // La ventana solo recibe este puntero mientras `app` sigue vivo.
        SetWindowLongPtrW(app.hwnd, GWLP_USERDATA, &raw const *app as isize);
        rescue_on_panic(&app);
        for path in paths {
            let path = std::path::absolute(&path).unwrap_or(path);
            if path.is_dir() {
                app.show_folder(&path);
            } else {
                app.load(&path);
            }
        }
        app.activate(app.index_of(&app.doc()));
        let _ = ShowWindow(app.hwnd, app.restore_window());
        let _ = SetFocus(Some(app.doc().editor.hwnd()));
        // Con el tamaño definitivo ya se puede mostrar el cursor recuperado.
        if app.doc().scroll_to_caret.take() {
            app.doc().editor.show(app.doc().editor.selection());
        }

        // Con la ventana ya visible: si el archivo tiene errores, se avisa.
        let _ = PostMessageW(Some(app.hwnd), WM_CHECK_CONFIG, WPARAM(0), LPARAM(0));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if !app.translate_second_step(&message)
                && TranslateAcceleratorW(app.hwnd, app.accelerators.get(), &message) == 0
            {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        RUNNING.take();
        Ok(())
    }
}

/// Un punto del recorrido. Si el documento se cerró, se abre de nuevo.
struct Place {
    doc: Weak<Doc>,
    path: Option<PathBuf>,
    position: usize,
}

/// Búsqueda en marcha en los archivos de la carpeta.
struct Lookup {
    results: Receiver<Results>,
    cancelled: Arc<AtomicBool>,
    search: Search,
    name: String,
    /// Si el cursor se mueve, el resultado ya no interesa.
    doc: Rc<Doc>,
    position: usize,
}

type MenuItem = Option<(u16, &'static str)>;

fn build_menu(shortcuts: &Shortcuts) -> Result<HMENU> {
    const FILE: &[MenuItem] = &[
        Some((command::NEW, "&Nuevo")),
        Some((command::NEW_WINDOW, "Nueva &ventana")),
        Some((command::OPEN, "&Abrir…")),
        Some((command::OPEN_FOLDER, "Abrir carpe&ta…")),
        Some((command::QUICK_OPEN, "Abrir por n&ombre…")),
        None,
        Some((command::SAVE, "&Guardar")),
        Some((command::SAVE_AS, "Guardar &como…")),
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
        Some((command::REFERENCES, "Buscar referenc&ias")),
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

/// Nombre accesible de un control, sin sustituir su proveedor nativo.
fn name_window(hwnd: HWND, name: &str) -> Result<()> {
    // SAFETY: COM está inicializado y la cadena vive durante la llamada.
    unsafe {
        let services: IAccPropServices =
            CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER)?;
        services.SetHwndPropStr(
            hwnd,
            OBJID_CLIENT.0 as u32,
            CHILDID_SELF,
            Name_Property_GUID,
            &HSTRING::from(name),
        )
    }
}

fn is_high_contrast() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` tiene el tamaño declarado.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && info.dwFlags.contains(HCF_HIGHCONTRASTON)
}

impl App {
    fn create() -> Result<Box<Self>> {
        // SAFETY: creación de ventanas en el hilo de interfaz.
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: LoadIconW(None, IDI_APPLICATION)?,
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as *mut _),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            });
            // Si no se puede leer, se avisa y se reintenta con la ventana visible.
            let preferences = match read_config(preferences::path()).ok().flatten() {
                Some(content) => Preferences::parse(&config_text(&content)).0,
                None => Preferences::default(),
            };
            let color_enabled = wants_color(&preferences);
            let shortcuts = Shortcuts::default();
            let menu = build_menu(&shortcuts)?;
            let accelerators = CreateAcceleratorTableW(&shortcuts.accelerators())?;
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS_NAME,
                dialogs::APP_NAME,
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                None,
                Some(menu),
                Some(instance),
                None,
            )?;
            let tabs = Tabs::create(hwnd, TABS_ID)?;
            let _ = name_window(tabs.hwnd(), "Documentos abiertos");
            let tree = Tree::create(hwnd, TREE_ID)?;
            let _ = name_window(tree.hwnd(), "Carpeta");
            let blank = Doc::create(hwnd, &[], Format::default(), None)?;
            let blank = Rc::new(blank.ok_or_else(windows::core::Error::empty)?);
            apply_look(&blank.editor, &preferences, None);
            tabs.insert(0, &blank.label());
            let status = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                STATUSCLASSNAMEW,
                w!(""),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SBARS_SIZEGRIP),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(STATUS_ID as usize as *mut _)),
                Some(instance),
                None,
            )?;
            Ok(Box::new(Self {
                hwnd,
                status,
                menu: Cell::new(menu),
                shortcuts: RefCell::new(shortcuts),
                accelerators: Cell::new(accelerators),
                shortcuts_file: RefCell::new(None),
                preferences: RefCell::new(preferences),
                // Se vuelve a leer con la ventana visible para avisar de errores.
                preferences_file: RefCell::new(None),
                config_blocked: Cell::new(false),
                tabs,
                tree,
                tree_visible: Cell::new(true),
                last_focus: Cell::default(),
                second_step: Cell::new(None),
                docs: RefCell::new(vec![blank.clone()]),
                active: RefCell::new(blank),
                closed: RefCell::default(),
                back: RefCell::default(),
                forward: RefCell::default(),
                lookup: RefCell::default(),
                announcer: Announcer::new(hwnd),
                from_menu: Cell::new(false),
                pending_announcement: RefCell::default(),
                query: RefCell::default(),
                replacement: RefCell::default(),
                worker: OnceCell::new(),
                color_enabled: Cell::new(color_enabled),
                high_contrast: Cell::new(is_high_contrast()),
                revision: Cell::new(1),
                ack: Cell::default(),
                painting: RefCell::default(),
                busy: Cell::new(false),
            }))
        }
    }

    fn set_timer(&self, id: usize, delay: u32) {
        // SAFETY: ventana propia; el aviso llega como WM_TIMER.
        unsafe { SetTimer(Some(self.hwnd), id, delay, None) };
    }

    fn kill_timer(&self, id: usize) {
        // SAFETY: ventana propia.
        let _ = unsafe { KillTimer(Some(self.hwnd), id) };
    }

    // ----- Diálogos y avisos -----

    fn modal<T>(&self, show: impl FnOnce() -> T) -> T {
        let previous = self.busy.replace(true);
        let result = show();
        self.busy.set(previous);
        if !previous && self.lookup.borrow().is_some() {
            // Un resultado que llegó con el diálogo abierto. Se espera a que el
            // lector termine con el cambio de foco.
            self.set_timer(TIMER_LOOKUP, AFTER_MENU_MS);
        }
        // SAFETY: ventana propia.
        let _ = unsafe { SetFocus(Some(self.doc().editor.hwnd())) };
        result
    }

    fn ask(&self, question: &str, detail: &str, buttons: &[(i32, &str)]) -> i32 {
        self.modal(|| dialogs::ask(Some(self.hwnd), question, detail, buttons))
    }

    fn error(&self, message: &str, detail: &str) {
        self.modal(|| dialogs::error(Some(self.hwnd), message, detail));
    }

    fn announce(&self, text: &str) {
        if self.from_menu.get() {
            self.announce_later(text);
        } else {
            self.announcer.say(text);
        }
    }

    /// Para cuando el foco acaba de volver al editor y el lector va a leerlo.
    fn announce_later(&self, text: &str) {
        *self.pending_announcement.borrow_mut() = text.into();
        self.set_timer(TIMER_ANNOUNCE, AFTER_MENU_MS);
    }

    // ----- Estado visible -----

    fn display_name(&self) -> String {
        self.doc().name()
    }

    fn is_read_only(&self) -> bool {
        self.doc().is_read_only()
    }

    fn refresh_title(&self) {
        let doc = self.doc();
        let mark = if doc.modified.get() { "*" } else { "" };
        let folder = self.tree.root().map_or(String::new(), |root| {
            format!(" - {}", tree::folder_name(&root))
        });
        let title = format!("{mark}{}{folder} - AccessibleCodeEditor", doc.label());
        // SAFETY: la cadena vive durante la llamada.
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(title)) };
        self.tabs.rename(self.index_of(&doc), &doc.label());
    }

    fn refresh_status(&self) {
        let format = self.doc().format.get();
        let caret = self.doc().editor.selection().end;
        let line = self.doc().editor.line_of(caret);
        let start = self.doc().editor.line_start(caret).min(caret);
        let column = if caret - start <= MAX_COLUMN_UNITS {
            document::column(&self.doc().editor.text_range(start, caret))
        } else {
            caret - start + 1
        };
        let eol = if format.mixed_eol {
            "saltos de línea mixtos"
        } else {
            format.eol.label()
        };
        let state = match (self.is_read_only(), self.doc().modified.get()) {
            (true, _) => "Solo lectura",
            (false, true) => "Modificado",
            (false, false) => "Sin cambios",
        };
        let text = HSTRING::from(format!(
            "{state}, línea {}, columna {column}, {}, {}, {eol}",
            line + 1,
            self.doc().language.borrow(),
            format.encoding.label(),
        ));
        // SAFETY: la cadena vive durante la llamada.
        unsafe {
            SendMessageW(
                self.status,
                SB_SETTEXTW,
                Some(WPARAM(0)),
                Some(LPARAM(text.as_ptr() as isize)),
            );
        }
    }

    fn report(&self) {
        self.refresh_status();
        let caret = self.doc().editor.selection().end;
        let start = self.doc().editor.line_start(caret);
        // Basta el principio de la línea para medir la sangría.
        let head = self
            .doc()
            .editor
            .text_range(start, (start + 1000).min(self.doc().editor.len()));
        let (spaces, tabs) = document::indentation(&head);
        let mut buffer = [0u16; 512];
        // SAFETY: se escribe como máximo el tamaño del búfer.
        let length = unsafe { GetWindowTextW(self.status, &mut buffer) } as usize;
        let status = String::from_utf16_lossy(&buffer[..length]);
        let place = match self.docs.borrow().len() {
            1 => String::new(),
            count => format!(", pestaña {} de {count}", self.index_of(&self.doc()) + 1),
        };
        self.announce(&format!(
            "{}{place}. {status}, sangría de {spaces} espacios y {tabs} tabuladores, {} líneas",
            self.display_name(),
            self.doc().editor.line_count(),
        ));
    }

    fn layout(&self) {
        let top = self.tabs.height();
        // SAFETY: ventanas propias.
        unsafe {
            SendMessageW(self.status, WM_SIZE, None, None);
            let mut rect = Default::default();
            let _ = GetWindowRect(self.status, &mut rect);
            let (width, height) = client_size(self.hwnd);
            let height = (height - (rect.bottom - rect.top)).max(0);
            let tree = if self.has_tree() {
                width * TREE_PERCENT / 100
            } else {
                0
            };
            let (left, tree_left) = if self.preferences.borrow().tree_on_right {
                (0, width - tree)
            } else {
                (tree, 0)
            };
            let _ = MoveWindow(self.tree.hwnd(), tree_left, 0, tree, height, true);
            let _ = MoveWindow(self.tabs.hwnd(), left, 0, width - tree, top, true);
            let _ = MoveWindow(
                self.doc().editor.hwnd(),
                left,
                top,
                width - tree,
                (height - top).max(0),
                true,
            );
        }
    }

    // ----- Documento -----

    /// Compara con lo guardado. Deshacer hasta ese punto limpia la marca.
    fn refresh_modified(&self) {
        let modified = self.doc().differs_from_saved();
        if self.doc().modified.replace(modified) != modified {
            self.refresh_title();
            self.refresh_status();
        }
    }

    fn on_change(&self) {
        self.next_revision();
        self.doc().painted.set(false);
        self.painting.take();
        self.refresh_modified();
        self.set_timer(TIMER_HIGHLIGHT, HIGHLIGHT_DELAY_MS);
        self.set_timer(TIMER_STATUS, STATUS_DELAY_MS);
    }

    /// Documento activo.
    fn doc(&self) -> Rc<Doc> {
        self.active.borrow().clone()
    }

    fn index_of(&self, doc: &Rc<Doc>) -> usize {
        let docs = self.docs.borrow();
        docs.iter().position(|d| Rc::ptr_eq(d, doc)).unwrap_or(0)
    }

    fn new_doc(&self, text: &[u16], format: Format, file: Option<FileInfo>) -> Option<Rc<Doc>> {
        match Doc::create(self.hwnd, text, format, file) {
            Ok(Some(doc)) => {
                apply_look(&doc.editor, &self.preferences.borrow(), None);
                Some(Rc::new(doc))
            }
            Ok(None) => {
                self.error(
                    "No se abrió el archivo para no dañarlo.",
                    "Contiene caracteres que el editor no puede conservar con exactitud.",
                );
                None
            }
            Err(e) => {
                self.error("No se pudo crear el editor.", &e.message());
                None
            }
        }
    }

    /// Añade una pestaña al final y pasa a ella.
    fn add(&self, doc: Rc<Doc>) {
        let index = self.docs.borrow().len();
        self.tabs.insert(index, &doc.label());
        self.docs.borrow_mut().push(doc);
        self.activate(index);
    }

    /// Pone un documento en el lugar de otro, que se cierra.
    fn replace(&self, old: &Rc<Doc>, new: Rc<Doc>) {
        // Al recargar se conserva lo que la persona eligió para el archivo.
        let same_file = match (&*old.file.borrow(), &*new.file.borrow()) {
            (Some(a), Some(b)) => a.path == b.path,
            _ => false,
        };
        if same_file {
            new.chosen_language
                .replace(old.chosen_language.borrow().clone());
            new.locked.set(old.locked.get());
            new.editor.set_read_only(new.is_read_only());
        }
        let index = self.index_of(old);
        self.docs.borrow_mut()[index] = new;
        self.activate(index);
        old.editor.destroy();
    }

    fn activate(&self, index: usize) {
        let Some(new) = self.docs.borrow().get(index).cloned() else {
            return;
        };
        let old = self.active.replace(new.clone());
        self.tabs.select(index);
        if !Rc::ptr_eq(&old, &new) {
            // El motor de color solo recuerda un documento.
            let ack = self.ack.get();
            old.painted
                .set(old.painted.get() || (ack.done && ack.revision == self.revision.get()));
            old.color_reset.set(true);
            self.kill_timer(TIMER_HIGHLIGHT);
            self.kill_timer(TIMER_PAINT);
            self.painting.take();
            self.next_revision();
        }
        // El lector dice este nombre cuando el foco llega al texto.
        let _ = name_window(
            new.editor.hwnd(),
            &format!("{}, editor de código", new.label()),
        );
        self.layout();
        // SAFETY: ventanas propias. El foco pasa al nuevo editor antes de
        // ocultar el anterior, para que el lector no se quede sin foco.
        unsafe {
            let _ = ShowWindow(new.editor.hwnd(), SW_SHOW);
            if GetFocus() != self.tabs.hwnd() {
                let _ = SetFocus(Some(new.editor.hwnd()));
            }
            if !Rc::ptr_eq(&old, &new) {
                let _ = ShowWindow(old.editor.hwnd(), SW_HIDE);
            }
            if IsWindowVisible(self.hwnd).as_bool() && new.scroll_to_caret.take() {
                new.editor.show(new.editor.selection());
            }
        }
        self.refresh_title();
        self.refresh_status();
        if !new.painted.get() {
            if !self.color_enabled.get() {
                self.remove_colors();
                new.painted.set(true);
            }
            self.request_highlight();
        }
    }

    /// Invalida lo que el hilo de coloreado tenga en curso.
    fn next_revision(&self) {
        self.revision.set(self.revision.get() + 1);
        if let Some(worker) = self.worker.get() {
            worker.cancel_before(self.revision.get());
        }
    }

    /// Pasa a la pestaña siguiente o anterior, dando la vuelta.
    fn cycle(&self, forward: bool) {
        let count = self.docs.borrow().len();
        if count == 1 {
            self.announce("Solo hay un documento abierto");
            return;
        }
        let step = if forward { 1 } else { count - 1 };
        self.activate((self.index_of(&self.doc()) + step) % count);
    }

    fn close_document(&self) {
        let doc = self.doc();
        if !self.resolve_changes() {
            return;
        }
        if let Some(file) = doc.file.borrow().as_ref() {
            self.closed.borrow_mut().push(file.path.clone());
        }
        let name = doc.name();
        if self.docs.borrow().len() == 1 {
            if let Some(blank) = self.new_doc(&[], Format::default(), None) {
                self.replace(&doc, blank);
                self.announce("Documento cerrado");
            }
            return;
        }
        let index = self.index_of(&doc);
        self.docs.borrow_mut().remove(index);
        self.tabs.remove(index);
        self.activate(index.min(self.docs.borrow().len() - 1));
        doc.editor.destroy();
        self.announce(&format!("Cerrado {name}. Activo, {}", self.doc().label()));
    }

    fn reopen(&self) {
        let path = self.closed.borrow_mut().pop();
        match path {
            Some(path) => {
                if self.load(&path) {
                    self.announce(&format!("Abierto {}", self.display_name()));
                }
            }
            None => self.announce("No hay documentos cerrados que reabrir"),
        }
    }

    /// Pestaña que ya tiene abierto un archivo.
    fn find_open(&self, path: &Path) -> Option<usize> {
        let docs = self.docs.borrow();
        docs.iter().position(|doc| {
            let file = doc.file.borrow();
            file.as_ref().is_some_and(|f| same_file(&f.path, path))
        })
    }

    /// Lee un archivo en un documento nuevo, sin tocar los que hay abiertos.
    fn read(&self, path: &Path) -> Option<Rc<Doc>> {
        const OPEN: i32 = 1001;
        let size = file_size(path);
        if (LARGE_FILE_BYTES..=MAX_FILE_BYTES).contains(&size) {
            let answer = self.ask(
                "El archivo es muy grande.",
                &format!(
                    "{}\nOcupa {} MB. El editor puede tardar en responder mientras lo abre.",
                    path.display(),
                    size / (1024 * 1024)
                ),
                &[(OPEN, "&Abrir"), (CANCEL, "&Cancelar")],
            );
            if answer != OPEN {
                return None;
            }
        }
        match read_file(path) {
            Ok((decoded, info)) => self.new_doc(&decoded.text, decoded.format, Some(info)),
            Err((message, detail)) => {
                self.error(message, &detail);
                None
            }
        }
    }

    /// Abre un archivo en su pestaña, o pasa a ella si ya estaba abierto.
    fn load(&self, path: &Path) -> bool {
        if let Some(index) = self.find_open(path) {
            self.activate(index);
            return true;
        }
        let Some(doc) = self.read(path) else {
            return false;
        };
        let current = self.doc();
        let blank =
            current.file.borrow().is_none() && !current.modified.get() && current.editor.is_empty();
        if blank {
            self.replace(&current, doc);
        } else {
            self.add(doc);
        }
        if self.is_read_only() {
            self.error(
                "El archivo es de solo lectura.",
                "Puedes leerlo y usar Guardar como para crear una copia editable.",
            );
        }
        true
    }

    /// Resuelve los cambios de todos los documentos antes de salir.
    fn resolve_all(&self) -> bool {
        const SAVE: i32 = 1001;
        const DISCARD: i32 = 1002;
        let changed: Vec<Rc<Doc>> = {
            let docs = self.docs.borrow();
            for doc in docs.iter() {
                doc.modified.set(doc.differs_from_saved());
            }
            docs.iter().filter(|d| d.modified.get()).cloned().collect()
        };
        if let [only] = changed.as_slice() {
            self.activate(self.index_of(only));
            return self.resolve_changes();
        }
        if changed.is_empty() {
            return true;
        }
        let names: Vec<String> = changed.iter().map(|d| d.name()).collect();
        let answer = self.ask(
            &format!("Hay {} documentos con cambios. ¿Guardarlos?", changed.len()),
            &format!(
                "{}\nSi los descartas, no se podrán recuperar.",
                names.join("\n")
            ),
            &[
                (SAVE, "&Guardar todos"),
                (DISCARD, "&Descartar todos"),
                (CANCEL, "&Cancelar"),
            ],
        );
        match answer {
            SAVE => changed.iter().all(|doc| {
                self.activate(self.index_of(doc));
                self.save()
            }),
            DISCARD => true,
            _ => false,
        }
    }

    /// `true` si se puede sustituir o cerrar el documento actual.
    fn resolve_changes(&self) -> bool {
        const SAVE: i32 = 1001;
        const DISCARD: i32 = 1002;
        self.refresh_modified();
        if !self.doc().modified.get() {
            return true;
        }
        let answer = self.ask(
            &format!("¿Guardar los cambios de {}?", self.display_name()),
            "Si los descartas, no se podrán recuperar.",
            &[
                (SAVE, "&Guardar"),
                (DISCARD, "&Descartar"),
                (CANCEL, "&Cancelar"),
            ],
        );
        match answer {
            SAVE => self.save(),
            DISCARD => true,
            _ => false,
        }
    }

    fn open(&self) {
        match self.modal(|| dialogs::open_file(self.hwnd)) {
            Ok(Some(path)) => {
                if self.load(&path) {
                    self.announce(&format!("Abierto {}", self.display_name()));
                }
            }
            Ok(None) => {}
            Err(e) => self.error("No se pudo mostrar el diálogo de abrir.", &e.message()),
        }
    }

    fn save(&self) -> bool {
        const RELOAD: i32 = 1001;
        const SAVE_AS: i32 = 1002;
        const OVERWRITE: i32 = 1003;
        self.refresh_modified();
        let current = self
            .doc()
            .file
            .borrow()
            .as_ref()
            .map(|f| (f.path.clone(), f.stamp, f.read_only));
        let Some((path, stamp, read_only)) = current else {
            return self.save_as();
        };
        if read_only {
            let answer = self.ask(
                "El archivo es de solo lectura.",
                "Puedes guardar una copia con otro nombre.",
                &[(SAVE_AS, "&Guardar como"), (CANCEL, "&Cancelar")],
            );
            return answer == SAVE_AS && self.save_as();
        }
        let state = match storage::disk_state(&path, stamp) {
            Ok(state) => state,
            Err(e) => {
                self.save_failed(&path, &e);
                return false;
            }
        };
        if state == DiskState::Same && !self.doc().modified.get() {
            self.announce("No hay cambios que guardar");
            return true;
        }
        if state != DiskState::Same {
            let (question, buttons): (_, &[(i32, &str)]) = if state == DiskState::Missing {
                (
                    "El archivo ya no existe en el disco.",
                    &[
                        (SAVE_AS, "&Guardar como"),
                        (OVERWRITE, "&Crear de nuevo"),
                        (CANCEL, "&Cancelar"),
                    ],
                )
            } else {
                (
                    "Otro programa cambió el archivo.",
                    &[
                        (SAVE_AS, "&Guardar como"),
                        (RELOAD, "&Recargar y perder mis cambios"),
                        (OVERWRITE, "&Sobrescribir"),
                        (CANCEL, "&Cancelar"),
                    ],
                )
            };
            match self.ask(question, &path.display().to_string(), buttons) {
                SAVE_AS => return self.save_as(),
                RELOAD => {
                    let old = self.doc();
                    if let Some(new) = self.read(&path) {
                        self.replace(&old, new);
                        self.announce("Archivo recargado");
                    }
                    return false;
                }
                OVERWRITE => {}
                _ => return false,
            }
        }
        self.write(&path)
    }

    fn save_as(&self) -> bool {
        let current = self.doc().file.borrow().as_ref().map(|f| f.path.clone());
        match self.modal(|| dialogs::save_file(self.hwnd, current.as_deref())) {
            Ok(Some(path)) => {
                let open = self.find_open(&path);
                if open.is_some_and(|i| i != self.index_of(&self.doc())) {
                    self.error(
                        "Ese archivo está abierto en otra pestaña.",
                        "Elige otro nombre o cierra antes esa pestaña. No se guardó nada.",
                    );
                    return false;
                }
                self.write(&path)
            }
            Ok(None) => false,
            Err(e) => {
                self.error("No se pudo mostrar el diálogo de guardar.", &e.message());
                false
            }
        }
    }

    fn save_failed(&self, path: &Path, error: &std::io::Error) {
        self.error(
            "No se pudo guardar.",
            &format!(
                "{}\nEl documento sigue abierto con tus cambios.",
                describe(path, error)
            ),
        );
    }

    fn write(&self, path: &Path) -> bool {
        const NORMALIZE: i32 = 1001;
        let mut format = self.doc().format.get();
        if format.mixed_eol {
            let label = format.eol.label();
            let answer = self.ask(
                "El archivo mezcla distintos saltos de línea.",
                &format!("Para guardarlo, todos pasarán a ser {label}."),
                &[
                    (NORMALIZE, &format!("&Guardar con {label}")),
                    (CANCEL, "&Cancelar"),
                ],
            );
            if answer != NORMALIZE {
                return false;
            }
            format.mixed_eol = false;
        }
        let text = self.doc().editor.text();
        let Ok(bytes) = document::encode(&text, format) else {
            self.error(
                "No se pudo guardar.",
                "El texto contiene un carácter Unicode incompleto. El documento sigue abierto con tus cambios.",
            );
            return false;
        };
        let is_new = !path.exists();
        if let Err(e) = storage::save(path, &bytes) {
            self.save_failed(path, &e);
            return false;
        }
        let renamed = self
            .doc()
            .file
            .borrow()
            .as_ref()
            .is_none_or(|f| f.path.extension() != path.extension());
        *self.doc().file.borrow_mut() = Some(FileInfo {
            path: path.to_path_buf(),
            stamp: Stamp::of(&bytes),
            read_only: false,
        });
        self.doc().editor.set_read_only(false);
        self.doc().format.set(format);
        self.doc().saved.set(Fingerprint::of(&text));
        self.refresh_modified();
        self.refresh_title();
        self.refresh_status();
        if renamed {
            self.doc().color_reset.set(true);
            self.request_highlight();
        }
        if is_new && self.tree.root().is_some_and(|root| path.starts_with(root)) {
            self.tree.refresh();
        }
        self.announce(&format!("Guardado {}", self.display_name()));
        self.request_config_check();
        true
    }

    // ----- Buscar y reemplazar -----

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

    fn show_search(&self, replacing: bool) {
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

    fn show_form(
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
    fn find(&self, forward: bool) -> Option<String> {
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

    fn find_again(&self, forward: bool) {
        if self.query.borrow().text.is_empty() {
            self.show_search(false);
        } else {
            let text = self.find(forward);
            self.announce(text.as_deref().unwrap_or("Sin resultados"));
        }
    }

    /// Número y contenido de una línea, para anunciarla.
    fn describe_line(&self, position: usize) -> String {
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

    // ----- Navegación de código -----

    /// Analiza el documento actual. Si no se puede, explica por qué.
    fn source(&self) -> Option<Source> {
        let doc = self.doc();
        let name = doc.language_name().unwrap_or_default();
        let Some(language) = symbols::Language::of(&name) else {
            self.announce("La navegación de código funciona en C#, TypeScript y JavaScript");
            return None;
        };
        if doc.editor.len() > MAX_COLORED_UNITS {
            self.announce("El archivo es demasiado grande para la navegación de código");
            return None;
        }
        Source::parse(language, &doc.editor.text())
    }

    fn caret(&self) -> usize {
        self.doc().editor.selection().end
    }

    fn move_caret(&self, position: usize) {
        let editor = &self.doc().editor;
        let position = position.min(editor.len());
        editor.show(Selection {
            start: position,
            end: position,
        });
    }

    fn place(&self) -> Place {
        let doc = self.doc();
        Place {
            path: doc.file.borrow().as_ref().map(|f| f.path.clone()),
            position: self.caret(),
            doc: Rc::downgrade(&doc),
        }
    }

    /// Guarda la posición actual antes de un salto.
    fn remember_place(&self) {
        self.remember(self.place());
    }

    fn remember(&self, place: Place) {
        self.forward.borrow_mut().clear();
        let mut back = self.back.borrow_mut();
        if back.len() == MAX_PLACES {
            back.remove(0);
        }
        back.push(place);
    }

    fn travel(&self, back: bool) {
        let (from, to) = if back {
            (&self.back, &self.forward)
        } else {
            (&self.forward, &self.back)
        };
        let here = self.place();
        loop {
            let place = from.borrow_mut().pop();
            let Some(place) = place else {
                self.announce(if back {
                    "No hay una posición anterior"
                } else {
                    "No hay una posición siguiente"
                });
                return;
            };
            let open = place.doc.upgrade().and_then(|doc| {
                let docs = self.docs.borrow();
                docs.iter().position(|d| Rc::ptr_eq(d, &doc))
            });
            let same = Rc::as_ptr(&self.doc()) == place.doc.as_ptr();
            let shown = match (open, &place.path) {
                (Some(index), _) => {
                    if !same {
                        self.activate(index);
                    }
                    true
                }
                (None, Some(path)) if path.exists() => self.load(path),
                _ => false,
            };
            if shown {
                to.borrow_mut().push(here);
                self.move_caret(place.position);
                self.announce_arrival(same, "");
                return;
            }
        }
    }

    /// Dice dónde ha quedado el cursor. Al cambiar de documento el lector ya
    /// lee el nombre y la línea por el cambio de foco.
    fn announce_arrival(&self, same_document: bool, prefix: &str) {
        let line = self.describe_line(self.caret());
        if same_document {
            self.announce(&format!("{prefix}{line}"));
        } else {
            self.announce_later(&format!("{prefix}{}, {line}", self.display_name()));
        }
    }

    fn jump(&self, location: &Location, from_dialog: bool) {
        let here = self.place();
        let before = self.doc();
        if let Some(path) = &location.path
            && !self.load(path)
        {
            return;
        }
        self.remember(here);
        self.move_caret(location.start);
        let same = Rc::ptr_eq(&before, &self.doc()) && !from_dialog;
        self.announce_arrival(same, "");
    }

    fn look_up(&self, search: Search) {
        if let Some(old) = self.lookup.take() {
            old.cancelled.store(true, Ordering::Relaxed);
        }
        let Some(source) = self.source() else {
            return;
        };
        let position = self.caret();
        let Some(target) = source.target(position) else {
            self.announce("No hay ningún nombre en el cursor");
            return;
        };
        let local = match search {
            Search::Definitions if source.is_definition(&target) => {
                self.announce(&format!("Ya estás en la definición de {}", target.name));
                return;
            }
            Search::Definitions => source.local_definitions(&target),
            Search::References => source.local_references(&target).unwrap_or_default(),
        };
        if !local.is_empty() {
            let results = Results {
                locations: local,
                ..Results::default()
            };
            self.show_locations(search, &target.name, &results);
            return;
        }
        let name = source
            .imported_name(&target.name)
            .unwrap_or_else(|| target.name.clone());
        let request = symbols::Request {
            search,
            language: source.language(),
            target,
            name: name.clone(),
        };
        // Los documentos abiertos valen aunque estén fuera de la carpeta, y de
        // los que tienen cambios se usa el texto sin guardar.
        let mut open_files = Vec::new();
        let mut texts = HashMap::new();
        for doc in self.docs.borrow().iter() {
            if let Some(file) = doc.file.borrow().as_ref() {
                open_files.push(file.path.clone());
                if doc.modified.get() {
                    texts.insert(file.path.clone(), doc.editor.text());
                }
            }
        }
        let root = self.tree.root();
        let ignored = self.preferences.borrow().ignored.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let window = self.hwnd.0 as usize;
        let notify = move || {
            let window = Some(HWND(window as *mut _));
            // SAFETY: si la ventana ya no existe, la llamada solo falla.
            let _ = unsafe { PostMessageW(window, WM_LOOKUP, WPARAM(0), LPARAM(0)) };
        };
        let stop = cancelled.clone();
        let started = background::spawn(notify, move || {
            let key = |path: &Path| path.to_string_lossy().to_lowercase();
            let mut files = open_files;
            let open: HashSet<String> = files.iter().map(|p| key(p)).collect();
            let mut partial = false;
            if let Some(root) = root {
                let (found, limited) = files::walk(&root, &ignored, &stop);
                partial = limited;
                let paths = found.into_iter().map(|f| f.path);
                files.extend(paths.filter(|p| !open.contains(&key(p))));
            }
            let mut results = symbols::search(&request, &files, &texts, &stop);
            results.partial |= partial;
            results
        });
        let results = match started {
            Ok(results) => results,
            Err(e) => {
                self.error("No se pudo buscar en la carpeta.", &e.to_string());
                return;
            }
        };
        // Solo se oye si tarda: el resultado lo sustituye.
        self.announce_later(&format!("Buscando {name}"));
        *self.lookup.borrow_mut() = Some(Lookup {
            results,
            cancelled,
            search,
            name,
            doc: self.doc(),
            position,
        });
    }

    fn receive_lookup(&self) {
        if self.busy.get() {
            // `modal` lo atiende al cerrarse el diálogo.
            return;
        }
        let lookup = self.lookup.take();
        let Some(lookup) = lookup else {
            return;
        };
        let results = match lookup.results.try_recv() {
            Err(TryRecvError::Empty) => {
                // El aviso era de una búsqueda anterior.
                *self.lookup.borrow_mut() = Some(lookup);
                return;
            }
            Ok(results) => Some(results),
            Err(TryRecvError::Disconnected) => None,
        };
        self.kill_timer(TIMER_ANNOUNCE);
        self.pending_announcement.take();
        let Some(results) = results else {
            self.announce(&format!("Falló la búsqueda de {}", lookup.name));
            return;
        };
        if !Rc::ptr_eq(&lookup.doc, &self.doc()) || lookup.position != self.caret() {
            self.announce("Búsqueda cancelada, el cursor se ha movido");
            return;
        }
        self.show_locations(lookup.search, &lookup.name, &results);
    }

    /// Salta si hay un solo resultado. Si hay varios, deja elegir.
    fn show_locations(&self, search: Search, name: &str, results: &Results) {
        let found = results.locations.as_slice();
        let skipped = match results.skipped {
            0 => String::new(),
            count => format!("{} sin revisar", plural(count, "archivo")),
        };
        let what = match search {
            Search::Definitions => "Definiciones",
            Search::References => "Referencias",
        };
        if found.is_empty() {
            let place = if self.tree.root().is_some() {
                "en la carpeta. Puede ser de una biblioteca"
            } else {
                "en los archivos abiertos. Abre una carpeta para buscar en ella"
            };
            let separator = if skipped.is_empty() { "" } else { ". " };
            self.announce(&format!(
                "{what} de {name}: ninguna {place}{separator}{skipped}"
            ));
            return;
        }
        if let [only] = found {
            if search == Search::Definitions {
                self.jump(only, false);
            } else {
                let separator = if skipped.is_empty() { "" } else { ". " };
                self.announce(&format!(
                    "No hay más referencias a {name}{separator}{skipped}"
                ));
            }
            return;
        }
        let root = self.tree.root();
        let labels: Vec<String> = found
            .iter()
            .map(|l| {
                let file = l.path.as_ref().map_or_else(String::new, |path| {
                    let short = root.as_ref().and_then(|r| path.strip_prefix(r).ok());
                    let folder = short.unwrap_or(path).parent();
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    match folder.filter(|f| !f.as_os_str().is_empty()) {
                        Some(folder) => format!("{name}, {}, ", folder.display()),
                        None => format!("{name}, "),
                    }
                });
                format!("{file}línea {}: {}", l.line, l.text)
            })
            .collect();
        let more = if results.partial {
            ", lista incompleta"
        } else {
            ""
        };
        let separator = if skipped.is_empty() { "" } else { ", " };
        let title = format!(
            "{what} de {name}: {}{more}{separator}{skipped}",
            found.len()
        );
        if let Some(index) = self.pick(&title, "&Resultados:", &labels) {
            self.jump(&found[index], true);
        }
    }

    fn show_symbols(&self) {
        let Some(source) = self.source() else {
            return;
        };
        let symbols = source.symbols();
        let listed: Vec<usize> = (0..symbols.len())
            .filter(|&i| symbols[i].is_listed())
            .collect();
        if listed.is_empty() {
            self.announce("El archivo no tiene símbolos");
            return;
        }
        let label = |symbol: &Symbol| {
            let parent = symbol.parent.map(|p| &symbols[p]);
            let parent = parent.map_or(String::new(), |p| format!(" de {}", p.name));
            let line = source.line(symbol.start);
            format!("{}, {}{parent}, línea {line}", symbol.name, symbol.kind)
        };
        let labels: Vec<String> = listed.iter().map(|&i| label(&symbols[i])).collect();
        // Se empieza en el símbolo donde está el cursor.
        let current = symbols::context(&symbols, self.caret())
            .first()
            .and_then(|s| listed.iter().position(|&i| symbols[i].start == s.start));
        let results: RefCell<Vec<usize>> = RefCell::default();
        let filled = Cell::new(false);
        let speak_at: Cell<Option<Instant>> = Cell::default();
        let chosen = Cell::new(None);
        let refresh = |form: &Form| {
            let query = String::from_utf16_lossy(&form.text(field::FILTER)).to_lowercase();
            let terms: Vec<&str> = query.split_whitespace().collect();
            let mut found: Vec<usize> = (0..listed.len())
                .filter(|&i| {
                    let name = symbols[listed[i]].name.to_lowercase();
                    terms.iter().all(|t| name.contains(t))
                })
                .collect();
            if let Some(first) = terms.first() {
                // Primero los que empiezan igual, en el orden del archivo.
                found.sort_by_key(|&i| !symbols[listed[i]].name.to_lowercase().starts_with(first));
            }
            form.set_list(field::LIST, found.iter().map(|&i| labels[i].as_str()));
            *results.borrow_mut() = found;
        };
        let on_event = |form: &Form, event| match event {
            Event::Changed(_) => {
                refresh(form);
                speak_at.set(Some(Instant::now() + RESULTS_DELAY));
                false
            }
            Event::Tick => {
                if !filled.replace(true) {
                    refresh(form);
                    if let Some(index) = current {
                        form.choose(field::LIST, index);
                    }
                }
                if speak_at.get().is_some_and(|at| Instant::now() >= at) {
                    speak_at.set(None);
                    let results = results.borrow();
                    form.say(&match results.first() {
                        Some(&first) => {
                            let count = plural(results.len(), "símbolo");
                            format!("{count}. Primero: {}", labels[first])
                        }
                        None => "Sin resultados.".into(),
                    });
                }
                false
            }
            Event::Button(_) => {
                let results = results.borrow();
                let index = form.chosen(field::LIST).and_then(|n| results.get(n));
                let Some(&index) = index else {
                    form.say("Sin resultados.");
                    return false;
                };
                chosen.set(Some(symbols[listed[index]].start));
                true
            }
        };
        let shown = self.modal(|| {
            form::show_with(
                self.hwnd,
                "Ir a un símbolo",
                &[
                    Field::Text("&Nombre del símbolo:", field::FILTER, ""),
                    Field::List("&Símbolos:", field::LIST),
                ],
                &[(field::OPEN, "&Ir")],
                "Cancelar",
                &[],
                &on_event,
            )
        });
        if let Err(e) = shown {
            self.error("No se pudo mostrar el diálogo.", &e.message());
        }
        if let Some(position) = chosen.get() {
            self.remember_place();
            self.move_caret(position);
            let line = self.describe_line(position);
            self.announce_later(&line);
        }
    }

    fn next_symbol(&self, forward: bool) {
        let Some(source) = self.source() else {
            return;
        };
        let symbols = source.symbols();
        let caret = self.caret();
        let major = symbols.iter().filter(|s| s.is_major());
        let next = if forward {
            major.filter(|s| s.start > caret).min_by_key(|s| s.start)
        } else {
            major.filter(|s| s.start < caret).max_by_key(|s| s.start)
        };
        let Some(symbol) = next else {
            self.announce(if forward {
                "No hay más símbolos"
            } else {
                "No hay símbolos anteriores"
            });
            return;
        };
        self.move_caret(symbol.start);
        let line = source.line(symbol.start);
        self.announce(&format!("{} {}, línea {line}", symbol.kind, symbol.name));
    }

    fn say_context(&self) {
        let Some(source) = self.source() else {
            return;
        };
        let symbols = source.symbols();
        let names: Vec<String> = symbols::context(&symbols, self.caret())
            .iter()
            .map(|s| format!("{} {}", s.kind, s.name))
            .collect();
        if names.is_empty() {
            self.announce("Fuera de cualquier clase o función");
        } else {
            self.announce(&names.join(", "));
        }
    }

    fn go_to_block_edge(&self) {
        let Some(source) = self.source() else {
            return;
        };
        let Some((position, is_start)) = source.block_edge(self.caret()) else {
            self.announce("El cursor no está en un bloque");
            return;
        };
        self.move_caret(position);
        let edge = if is_start { "Principio" } else { "Final" };
        self.announce_arrival(true, &format!("{edge}, "));
    }

    fn show_go_to_line(&self) {
        let count = self.doc().editor.line_count();
        let current = self.doc().editor.line_of(self.doc().editor.selection().end) + 1;
        let on_button = |form: &Form, _| {
            let input = String::from_utf16_lossy(&form.text(field::LINE));
            match search::go_to(&self.doc().editor.text(), &input) {
                Ok(position) => {
                    self.remember_place();
                    self.doc().editor.show(Selection {
                        start: position,
                        end: position,
                    });
                    let line = self.describe_line(position);
                    self.announce_later(&line);
                    true
                }
                Err(GoToError::NotANumber) => {
                    form.say("Escribe un número de línea, o línea y columna como 12:5.");
                    false
                }
                Err(GoToError::OutOfRange) => {
                    form.say(&format!("La línea debe estar entre 1 y {count}."));
                    false
                }
            }
        };
        self.show_form(
            "Ir a la línea",
            &[Field::Text(
                &format!("&Línea, de 1 a {count}:"),
                field::LINE,
                &current.to_string(),
            )],
            &[(field::GO, "&Ir")],
            &on_button,
        );
    }

    // ----- Líneas -----

    /// Aplica una edición calculada. El error es el texto para la persona.
    fn edit(&self, edit: &Edit) -> std::result::Result<(), String> {
        if self.is_read_only() {
            return Err("El archivo es de solo lectura".into());
        }
        // El texto sustituido pierde sus colores aunque la línea no cambie.
        self.doc().color_reset.set(true);
        self.doc().block_edits.set(true);
        self.doc()
            .editor
            .apply(edit)
            .map_err(|e| format!("No se pudo cambiar el texto. {}", e.message()))
    }

    /// La sangría que ya usa el documento o, si no tiene, la preferida.
    fn indent_unit(&self, text: &[u16]) -> Vec<u16> {
        lines::indent_unit(text).unwrap_or_else(|| {
            let preferences = self.preferences.borrow();
            if preferences.spaces {
                vec![u16::from(b' '); preferences.tab_width as usize]
            } else {
                vec![u16::from(b'\t')]
            }
        })
    }

    /// Devuelve `false` si el control debe insertar su propio tabulador, que
    /// así se deshace junto con lo escrito alrededor.
    fn insert_tab(&self) -> bool {
        if self.is_read_only() {
            return true;
        }
        let editor = &self.doc().editor;
        let start = editor.selection().start;
        let unit = self.indent_unit(&editor.text());
        if unit.first() == Some(&u16::from(b'\t')) {
            return false;
        }
        let column = start - editor.line_start(start).min(start);
        editor.insert(&lines::tab_text(&unit, column));
        true
    }

    fn edit_lines(&self, id: u16) {
        let text = self.doc().editor.text();
        let selection = self.doc().editor.selection();
        let count = lines::count(&text, selection);
        let subject = if count == 1 {
            "Línea".to_owned()
        } else {
            format!("{count} líneas")
        };
        let ending = if count == 1 { "" } else { "s" };
        let mut commented = false;
        let (edit, impossible) = match id {
            command::MOVE_UP => (
                lines::move_up(&text, selection),
                "Ya está al principio del documento",
            ),
            command::MOVE_DOWN => (
                lines::move_down(&text, selection),
                "Ya está al final del documento",
            ),
            command::DUPLICATE => (Some(lines::duplicate(&text, selection)), ""),
            command::DELETE_LINE => (lines::delete(&text, selection), "No hay nada que eliminar"),
            command::INDENT => (
                lines::indent(&text, selection, &self.indent_unit(&text)),
                "No hay texto al que dar sangría",
            ),
            command::OUTDENT => (
                lines::outdent(&text, selection, &self.indent_unit(&text)),
                "No hay sangría que quitar",
            ),
            _ => {
                let Some(token) =
                    lines::comment_token(&self.doc().language_name().unwrap_or_default())
                else {
                    self.announce("Este tipo de archivo no tiene comentarios de línea");
                    return;
                };
                let result = lines::toggle_comment(&text, selection, token);
                commented = result.as_ref().is_some_and(|r| r.1);
                (result.map(|r| r.0), "No hay texto que comentar")
            }
        };
        let Some(edit) = edit else {
            self.announce(impossible);
            return;
        };
        if let Err(reason) = self.edit(&edit) {
            self.announce(&reason);
            return;
        }
        let place = self.doc().editor.line_of(edit.selection.start) + 1;
        let message = match id {
            command::MOVE_UP | command::MOVE_DOWN => {
                format!("{subject} movida{ending} a la línea {place}")
            }
            command::DUPLICATE => format!("{subject} duplicada{ending} en la línea {place}"),
            command::DELETE_LINE => format!(
                "{subject} eliminada{ending}. Ahora, {}",
                self.describe_line(edit.selection.start)
            ),
            command::INDENT => "Sangría aumentada".into(),
            command::OUTDENT => "Sangría reducida".into(),
            _ if commented => format!("{subject} comentada{ending}"),
            _ => format!("{subject} descomentada{ending}"),
        };
        self.announce(&message);
    }

    /// Cada ventana es un proceso aparte: si una falla, las demás siguen.
    fn new_window(&self) {
        let started =
            std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn());
        if let Err(e) = started {
            self.error("No se pudo abrir otra ventana.", &e.to_string());
        }
    }

    // ----- Carpeta -----

    fn has_tree(&self) -> bool {
        self.tree_visible.get() && self.tree.root().is_some()
    }

    /// Muestra u oculta el árbol según haya carpeta y preferencia.
    fn refresh_tree_window(&self) {
        let show = self.has_tree();
        // SAFETY: ventanas propias. El foco no se queda en un árbol oculto.
        unsafe {
            if !show && GetFocus() == self.tree.hwnd() {
                let _ = SetFocus(Some(self.doc().editor.hwnd()));
            }
            let _ = ShowWindow(self.tree.hwnd(), if show { SW_SHOW } else { SW_HIDE });
        }
        self.layout();
        self.refresh_title();
    }

    fn show_folder(&self, folder: &Path) -> bool {
        // Antes de que el árbol cambie de carpeta.
        self.save_session();
        if let Err(e) = self.tree.open(folder) {
            self.error("No se pudo abrir la carpeta.", &describe(folder, &e));
            return false;
        }
        self.tree_visible.set(true);
        self.refresh_tree_window();
        self.restore_session(folder);
        true
    }

    /// Coloca la ventana, aún oculta, donde estaba y devuelve cómo mostrarla.
    fn restore_window(&self) -> SHOW_WINDOW_CMD {
        let saved = read_config(session::path()).ok().flatten();
        let saved = saved.and_then(|c| session::window(&config_text(&c)));
        let Some(window) = saved else {
            return SW_SHOWDEFAULT;
        };
        let [left, top, right, bottom] = window.place;
        let placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            showCmd: SW_HIDE.0 as u32,
            rcNormalPosition: RECT {
                left,
                top,
                right,
                bottom,
            },
            ..Default::default()
        };
        if right - left >= MIN_WINDOW && bottom - top >= MIN_WINDOW {
            // SAFETY: ventana propia. Windows la corrige si ese monitor ya no está.
            let _ = unsafe { SetWindowPlacement(self.hwnd, &placement) };
        }
        if window.maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWDEFAULT
        }
    }

    /// Al salir: ventana y archivos abiertos.
    fn save_state(&self) {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: ventana propia y estructura con su tamaño.
        if unsafe { GetWindowPlacement(self.hwnd, &mut placement) }.is_ok() {
            let show = placement.showCmd;
            let minimized = show == SW_SHOWMINIMIZED.0 as u32;
            let place = placement.rcNormalPosition;
            let window = session::Window {
                maximized: show == SW_SHOWMAXIMIZED.0 as u32
                    || minimized && placement.flags.contains(WPF_RESTORETOMAXIMIZED),
                place: [place.left, place.top, place.right, place.bottom],
            };
            update_state(|json| session::set_window(json, window));
        }
        self.save_session();
    }

    /// Recuerda los archivos abiertos de la carpeta actual.
    fn save_session(&self) {
        let Some(folder) = self.tree.root() else {
            return;
        };
        if !self.preferences.borrow().remember {
            return;
        }
        let mut session = Session::default();
        for doc in self.docs.borrow().iter() {
            let Some(path) = doc.file.borrow().as_ref().map(|f| f.path.clone()) else {
                continue;
            };
            if Rc::ptr_eq(doc, &self.doc()) {
                session.active = session.files.len();
            }
            let caret = doc.editor.selection().start;
            session.files.push(OpenFile {
                path,
                line: doc.editor.line_of(caret),
                column: caret - doc.editor.line_start(caret).min(caret),
            });
        }
        update_state(|json| session::update(json, &folder, &session));
    }

    /// Recupera los archivos que la carpeta tenía abiertos, si aún no hay
    /// ninguno. Los que faltan se omiten y se avisa sin interrumpir.
    fn restore_session(&self, folder: &Path) {
        let blank = self.doc();
        let empty = self.docs.borrow().len() == 1
            && blank.file.borrow().is_none()
            && !blank.modified.get()
            && blank.editor.is_empty();
        if !empty || !self.preferences.borrow().remember {
            return;
        }
        let Ok(Some(content)) = read_config(session::path()) else {
            return;
        };
        let session = session::find(&config_text(&content), folder);
        let mut active = None;
        let mut missing = Vec::new();
        for (index, file) in session.files.iter().enumerate() {
            // Uno enorme bloquearía el arranque sin poder preguntar.
            let doc = (file_size(&file.path) < LARGE_FILE_BYTES)
                .then(|| read_file(&file.path).ok())
                .flatten()
                .and_then(|(d, info)| self.new_doc(&d.text, d.format, Some(info)));
            let Some(doc) = doc else {
                let name = file.path.file_name().unwrap_or(file.path.as_os_str());
                missing.push(name.to_string_lossy().into_owned());
                continue;
            };
            let caret = position_of(&doc.editor.text(), file.line, file.column);
            doc.editor.select(Selection {
                start: caret,
                end: caret,
            });
            doc.scroll_to_caret.set(true);
            if active.is_none() || index <= session.active {
                active = Some(doc.clone());
            }
            if Rc::ptr_eq(&self.doc(), &blank) {
                self.replace(&blank, doc);
            } else {
                self.add(doc);
            }
        }
        if let Some(doc) = active {
            self.activate(self.index_of(&doc));
        }
        if !missing.is_empty() {
            self.announce_later(&format!("No se pudo recuperar {}", missing.join(", ")));
        }
    }

    fn open_folder(&self) {
        match self.modal(|| dialogs::open_folder(self.hwnd)) {
            Ok(Some(folder)) => {
                if self.show_folder(&folder) {
                    // SAFETY: ventana propia.
                    let _ = unsafe { SetFocus(Some(self.tree.hwnd())) };
                    self.announce_later(&format!("Carpeta {} abierta", tree::folder_name(&folder)));
                }
            }
            Ok(None) => {}
            Err(e) => self.error("No se pudo mostrar el diálogo de carpetas.", &e.message()),
        }
    }

    fn no_folder(&self) {
        let keys = self.shortcuts.borrow().label(command::OPEN_FOLDER);
        let hint = if keys.is_empty() {
            String::new()
        } else {
            format!(". Abre una con {keys}")
        };
        self.announce(&format!("No hay ninguna carpeta abierta{hint}"));
    }

    /// Órdenes que necesitan una carpeta abierta.
    fn folder_command(&self, id: u16) {
        if self.tree.root().is_none() {
            self.no_folder();
            return;
        }
        match id {
            command::CLOSE_FOLDER => {
                self.save_session();
                self.tree.clear();
                self.refresh_tree_window();
                self.announce("Carpeta cerrada");
            }
            command::REFRESH_FOLDER => {
                self.tree.refresh();
                self.announce("Carpeta actualizada");
            }
            command::TOGGLE_TREE => {
                self.tree_visible.set(!self.tree_visible.get());
                self.refresh_tree_window();
                self.announce(if self.tree_visible.get() {
                    "Carpeta visible"
                } else {
                    "Carpeta oculta"
                });
            }
            command::FOCUS_TREE => {
                self.tree_visible.set(true);
                self.refresh_tree_window();
                // SAFETY: ventana propia.
                let _ = unsafe { SetFocus(Some(self.tree.hwnd())) };
            }
            _ => self.quick_open(),
        }
    }

    fn open_from_tree(&self) {
        match self.tree.activate() {
            Ok(Some(path)) => {
                if self.load(&path) {
                    self.focus_editor();
                }
            }
            Ok(None) => {}
            Err(notice) => self.announce(&notice),
        }
    }

    fn focus_editor(&self) {
        // SAFETY: ventana propia.
        let _ = unsafe { SetFocus(Some(self.doc().editor.hwnd())) };
    }

    /// Pasa por el texto, el árbol si está visible y las pestañas.
    fn cycle_region(&self, forward: bool) {
        let mut regions = vec![self.doc().editor.hwnd()];
        if self.has_tree() {
            regions.push(self.tree.hwnd());
        }
        regions.push(self.tabs.hwnd());
        // SAFETY: ventanas propias.
        unsafe {
            let focus = GetFocus();
            let current = regions.iter().position(|&h| h == focus).unwrap_or(0);
            let step = if forward { 1 } else { regions.len() - 1 };
            let _ = SetFocus(Some(regions[(current + step) % regions.len()]));
        }
    }

    /// Diálogo para abrir un archivo de la carpeta por su nombre. La carpeta se
    /// recorre en otro hilo para no detener el teclado.
    fn quick_open(&self) {
        let Some(root) = self.tree.root() else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let ignored = self.preferences.borrow().ignored.clone();
        // El diálogo pregunta por el resultado varias veces por segundo.
        let walker = background::spawn(|| (), move || files::walk(&root, &ignored, &stop));
        let receiver = match walker {
            Ok(receiver) => receiver,
            Err(e) => {
                self.error("No se pudo recorrer la carpeta.", &e.to_string());
                return;
            }
        };
        let failed = Cell::new(false);
        let index: RefCell<Option<(Vec<Found>, bool)>> = RefCell::default();
        let results: RefCell<Vec<usize>> = RefCell::default();
        let speak_at: Cell<Option<Instant>> = Cell::default();
        let chosen: RefCell<Option<PathBuf>> = RefCell::default();
        let refresh = |form: &Form| {
            let index = index.borrow();
            let Some((files, _)) = index.as_ref() else {
                return;
            };
            let query = String::from_utf16_lossy(&form.text(field::FILTER));
            let found = files::search(files, &query);
            let labels = found.iter().take(MAX_RESULTS);
            form.set_list(field::LIST, labels.map(|&i| files[i].label.as_str()));
            *results.borrow_mut() = found;
            speak_at.set(Some(Instant::now() + RESULTS_DELAY));
        };
        let summary = || {
            let (index, results) = (index.borrow(), results.borrow());
            let Some((files, partial)) = index.as_ref() else {
                return String::new();
            };
            let Some(&first) = results.first() else {
                return "Sin resultados.".into();
            };
            let limit = if *partial {
                " La carpeta es muy grande y faltan archivos."
            } else {
                ""
            };
            format!(
                "{}. Primero: {}.{limit}",
                plural(results.len(), "archivo"),
                files[first].label
            )
        };
        let on_event = |form: &Form, event| match event {
            Event::Changed(_) => {
                refresh(form);
                false
            }
            Event::Tick => {
                if index.borrow().is_none() && !failed.get() {
                    match receiver.try_recv() {
                        Ok(walked) => {
                            *index.borrow_mut() = Some(walked);
                            refresh(form);
                        }
                        Err(TryRecvError::Empty) => {}
                        Err(TryRecvError::Disconnected) => {
                            failed.set(true);
                            form.say("No se pudo recorrer la carpeta.");
                        }
                    }
                }
                if speak_at.get().is_some_and(|at| Instant::now() >= at) {
                    speak_at.set(None);
                    form.say(&summary());
                }
                false
            }
            Event::Button(_) => {
                let (index, results) = (index.borrow(), results.borrow());
                let Some((files, _)) = index.as_ref() else {
                    form.say(if failed.get() {
                        "No se pudo recorrer la carpeta."
                    } else {
                        "Todavía se está recorriendo la carpeta."
                    });
                    return false;
                };
                let Some(&i) = form.chosen(field::LIST).and_then(|n| results.get(n)) else {
                    form.say("Sin resultados.");
                    return false;
                };
                *chosen.borrow_mut() = Some(files[i].path.clone());
                true
            }
        };
        let shown = self.modal(|| {
            form::show_with(
                self.hwnd,
                "Abrir por nombre",
                &[
                    Field::Text("&Nombre del archivo:", field::FILTER, ""),
                    Field::List("Arc&hivos:", field::LIST),
                ],
                &[(field::OPEN, "&Abrir")],
                "Cancelar",
                &[],
                &on_event,
            )
        });
        cancelled.store(true, Ordering::Relaxed);
        if let Err(e) = shown {
            self.error("No se pudo mostrar el diálogo.", &e.message());
        }
        let path = chosen.take();
        if let Some(path) = path
            && self.load(&path)
        {
            self.announce_later(&format!("Abierto {}", self.display_name()));
        }
    }

    // ----- Atajos -----

    /// Atiende la tecla que sigue al primer paso de un atajo de dos.
    fn translate_second_step(&self, message: &MSG) -> bool {
        let Some(table) = self.second_step.get() else {
            return false;
        };
        let modifiers = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN];
        let is_key = matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN);
        if !is_key
            || modifiers
                .iter()
                .any(|m| message.wParam.0 == usize::from(m.0))
        {
            return false;
        }
        self.cancel_second_step(false);
        // SAFETY: la tabla se destruye después de usarla.
        let used = unsafe { TranslateAcceleratorW(self.hwnd, table, message) } != 0;
        // SAFETY: tabla creada en `start_second_step` y ya sin uso.
        let _ = unsafe { DestroyAcceleratorTable(table) };
        if !used {
            self.announcer
                .say("Esa combinación no tiene ninguna acción");
        }
        true
    }

    fn cancel_second_step(&self, destroy: bool) {
        if let Some(table) = self.second_step.take()
            && destroy
        {
            // SAFETY: tabla creada en `start_second_step` y ya sin uso.
            let _ = unsafe { DestroyAcceleratorTable(table) };
        }
    }

    fn start_second_step(&self, prefix: u16) {
        self.cancel_second_step(true);
        let keys = self.shortcuts.borrow().second_step(prefix);
        // SAFETY: la lista vive durante la llamada.
        if let Ok(table) = unsafe { CreateAcceleratorTableW(&keys) } {
            self.second_step.set(Some(table));
        }
    }

    /// Vuelve a leer los archivos de configuración que hayan cambiado.
    fn check_config(&self) {
        if self.busy.get() {
            return;
        }
        self.kill_timer(TIMER_CONFIG);
        let read = self.check_preferences().and(self.check_shortcuts());
        let blocked = read.is_err();
        if blocked {
            self.set_timer(TIMER_CONFIG, CONFIG_RETRY_MS);
        }
        // Se avisa una vez, no en cada intento.
        if self.config_blocked.replace(blocked) != blocked && blocked {
            self.announce_later("No se pudo leer la configuración. Se volverá a intentar");
        }
    }

    /// Si el archivo existe pero no se puede leer, no cambia nada.
    fn check_preferences(&self) -> io::Result<()> {
        let content = read_config(preferences::path())?;
        if *self.preferences_file.borrow() == content {
            return Ok(());
        }
        let (preferences, problems) = match &content {
            None => (Preferences::default(), Vec::new()),
            Some(content) => Preferences::parse(&config_text(content)),
        };
        *self.preferences_file.borrow_mut() = content;
        self.use_preferences(preferences);
        if !problems.is_empty() {
            let label = "Se usan los valores por defecto. &Errores:";
            self.show_list("Errores en las preferencias", label, &problems, &[]);
        }
        Ok(())
    }

    fn use_preferences(&self, preferences: Preferences) {
        if *self.preferences.borrow() == preferences {
            return;
        }
        let before = self.preferences.replace(preferences.clone());
        for doc in self.docs.borrow().iter() {
            apply_look(&doc.editor, &preferences, Some(&before));
        }
        self.layout();
        // Cambiar la letra no debe volver a colorear todo.
        if (before.theme, before.color) != (preferences.theme, preferences.color) {
            self.color_enabled.set(wants_color(&preferences));
            self.recolor_all();
        }
    }

    /// Cambia las preferencias, las aplica y las guarda.
    fn change_preferences(&self, change: impl FnOnce(&mut Preferences)) {
        // El cambio parte de lo que hay en el archivo. Si no se puede leer se
        // aplica igual, pero más abajo no se escribe.
        let read = self.check_preferences();
        let mut preferences = self.preferences.borrow().clone();
        change(&mut preferences);
        self.use_preferences(preferences.clone());
        let save = || -> std::result::Result<(), String> {
            let path = preferences::path().ok_or("No se encontró la carpeta de configuración.")?;
            read.map_err(|e| describe(&path, &e))?;
            let current = read_config(Some(path.clone())).map_err(|e| describe(&path, &e))?;
            let json = preferences.to_json(current.as_deref().map(config_text).as_deref())?;
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder).map_err(|e| describe(folder, &e))?;
            }
            storage::save(&path, json.as_bytes()).map_err(|e| describe(&path, &e))?;
            // Lo que se acaba de escribir ya está aplicado.
            *self.preferences_file.borrow_mut() = Some(json.into_bytes());
            Ok(())
        };
        if let Err(reason) = save() {
            self.error(
                "El cambio se aplicó, pero no se pudo guardar para la próxima vez.",
                &reason,
            );
        }
    }

    fn show_preferences(&self) {
        if let Err(e) = self.check_preferences() {
            self.error("No se pudieron leer las preferencias.", &e.to_string());
            return;
        }
        let now = self.preferences.borrow().clone();
        let mut fonts = editor::fixed_fonts();
        if !fonts.contains(&now.font) {
            fonts.insert(0, now.font.clone());
        }
        let font = fonts.iter().position(|f| *f == now.font).unwrap_or(0);
        let (themes, theme) = choices(THEMES, &now.theme);
        let (colors, color) = choices(COLORS, &now.color);
        let (sides, side) = choices(TREE_SIDES, &now.tree_on_right);
        let edit_file = Cell::new(false);
        let chosen: RefCell<Option<Preferences>> = RefCell::default();
        let on_button = |form: &Form, button| {
            if button == field::EDIT_FILE {
                edit_file.set(true);
                return true;
            }
            let number = |id, range: std::ops::RangeInclusive<u32>| {
                let text = String::from_utf16_lossy(&form.text(id));
                let value = text.trim().parse::<u32>().ok();
                value.filter(|n| range.contains(n))
            };
            let Some(font_size) = number(field::FONT_SIZE, FONT_SIZES) else {
                form.reject(field::FONT_SIZE, "El tamaño debe ser un número de 6 a 72.");
                return false;
            };
            let Some(tab_width) = number(field::TAB_WIDTH, TAB_WIDTHS) else {
                let reason = "El ancho del tabulador debe ser un número de 1 a 16.";
                form.reject(field::TAB_WIDTH, reason);
                return false;
            };
            let ignored = String::from_utf16_lossy(&form.text(field::IGNORED));
            let names = ignored.split(',').map(str::trim).filter(|n| !n.is_empty());
            *chosen.borrow_mut() = Some(Preferences {
                font: fonts[form.choice(field::FONT)].clone(),
                font_size,
                tab_width,
                spaces: form.is_checked(field::SPACES),
                wrap: form.is_checked(field::WRAP),
                theme: THEMES[form.choice(field::THEME)].0,
                color: COLORS[form.choice(field::COLOR)].0,
                tree_on_right: TREE_SIDES[form.choice(field::TREE_SIDE)].0,
                remember: form.is_checked(field::REMEMBER),
                ignored: names.map(str::to_owned).collect(),
            });
            true
        };
        let (size, tab) = (now.font_size.to_string(), now.tab_width.to_string());
        let ignored = now.ignored.join(", ");
        self.show_form(
            "Preferencias",
            &[
                Field::Choice("&Letra:", field::FONT, &fonts, font),
                Field::Text("&Tamaño, de 6 a 72:", field::FONT_SIZE, &size),
                Field::Text("&Ancho del tabulador:", field::TAB_WIDTH, &tab),
                Field::Choice("T&ema:", field::THEME, &themes, theme),
                Field::Choice("Colo&r de sintaxis:", field::COLOR, &colors, color),
                Field::Choice("Árbol de la car&peta:", field::TREE_SIDE, &sides, side),
                Field::Text("Carpetas &ignoradas:", field::IGNORED, &ignored),
                Field::Check(
                    "Aj&ustar las líneas al ancho de la ventana",
                    field::WRAP,
                    now.wrap,
                ),
                Field::Check(
                    "Sangrar con espacios los archivos que aún no tienen &sangría",
                    field::SPACES,
                    now.spaces,
                ),
                Field::Check(
                    "Recordar los archi&vos abiertos de cada carpeta",
                    field::REMEMBER,
                    now.remember,
                ),
            ],
            &[
                (field::SAVE, "&Guardar"),
                (field::EDIT_FILE, "Editar el &JSON"),
            ],
            &on_button,
        );
        if edit_file.get() {
            // Garantiza que el archivo exista y esté completo.
            self.change_preferences(|_| {});
            if let Some(path) = preferences::path() {
                self.load(&path);
            }
        }
        let chosen = chosen.take();
        if let Some(preferences) = chosen {
            self.change_preferences(|p| *p = preferences);
            self.announce_later("Preferencias guardadas");
        }
    }

    fn zoom(&self, id: u16) {
        // El tamaño nuevo parte del que hay en el archivo. Si no se puede leer,
        // `change_preferences` lo explica.
        let _ = self.check_preferences();
        let now = self.preferences.borrow().font_size;
        let size = match id {
            command::ZOOM_IN => now + 1,
            command::ZOOM_OUT => now - 1,
            _ => DEFAULT_FONT_SIZE,
        };
        if FONT_SIZES.contains(&size) {
            self.change_preferences(|p| p.font_size = size);
            self.announce(&format!("Letra de {size} puntos"));
        } else {
            self.announce("No se puede cambiar más el tamaño");
        }
    }

    fn choose_language(&self) {
        let names: Vec<String> = LANGUAGES.iter().map(|l| l.0.to_owned()).collect();
        let Some(index) = self.pick("Elegir lenguaje", "&Lenguajes:", &names) else {
            return;
        };
        let (label, extension) = LANGUAGES[index];
        let doc = self.doc();
        *doc.chosen_language.borrow_mut() = Some(format!("x.{extension}"));
        doc.color_reset.set(true);
        doc.painted.set(false);
        self.next_revision();
        if self.color_enabled.get() {
            self.request_highlight();
        }
        self.announce_later(&format!("Lenguaje {label}"));
    }

    fn toggle_read_only(&self) {
        let doc = self.doc();
        if doc.file.borrow().as_ref().is_some_and(|f| f.read_only) {
            self.announce("Windows no permite modificar este archivo");
            return;
        }
        doc.locked.set(!doc.locked.get());
        doc.editor.set_read_only(doc.locked.get());
        self.refresh_title();
        self.refresh_status();
        self.announce(if doc.locked.get() {
            "Solo lectura activado"
        } else {
            "Solo lectura desactivado"
        });
    }

    fn request_config_check(&self) {
        // SAFETY: ventana propia.
        let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CHECK_CONFIG, WPARAM(0), LPARAM(0)) };
    }

    /// Vuelve a leer el archivo de atajos si su contenido cambió.
    fn check_shortcuts(&self) -> io::Result<()> {
        let content = read_config(shortcuts::path())?;
        if *self.shortcuts_file.borrow() == content {
            return Ok(());
        }
        let (shortcuts, problems) = match &content {
            None => (Shortcuts::default(), Vec::new()),
            Some(content) => Shortcuts::parse(&config_text(content)),
        };
        *self.shortcuts_file.borrow_mut() = content;
        if let Err(e) = self.use_shortcuts(shortcuts) {
            self.error("No se pudieron aplicar los atajos.", &e.message());
        } else if !problems.is_empty() {
            let label = "Se usan los valores por defecto que estén libres. &Errores:";
            self.show_list("Errores en los atajos", label, &problems, &[]);
        }
        Ok(())
    }

    fn use_shortcuts(&self, shortcuts: Shortcuts) -> Result<()> {
        // SAFETY: el menú y la tabla antiguos se destruyen cuando la ventana
        // ya usa los nuevos.
        unsafe {
            let menu = build_menu(&shortcuts)?;
            let accelerators = CreateAcceleratorTableW(&shortcuts.accelerators())?;
            SetMenu(self.hwnd, Some(menu))?;
            let _ = DestroyMenu(self.menu.replace(menu));
            let _ = DestroyAcceleratorTable(self.accelerators.replace(accelerators));
        }
        *self.shortcuts.borrow_mut() = shortcuts;
        Ok(())
    }

    fn show_shortcuts(&self) {
        let list = {
            let shortcuts = self.shortcuts.borrow();
            ACTIONS
                .iter()
                .map(|a| (shortcuts.label(a.command), a.title))
                .filter(|(keys, _)| !keys.is_empty())
                .map(|(keys, title)| format!("{keys}: {title}"))
                .chain(FIXED_KEYS.lines().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let customize = [(field::CUSTOMIZE, "&Personalizar")];
        if self.show_list("Atajos de teclado", "&Atajos:", &list, &customize) {
            self.edit_shortcuts();
        }
    }

    /// Elige un elemento de una lista. Devuelve su posición.
    fn pick(&self, title: &str, label: &str, items: &[String]) -> Option<usize> {
        let filled = Cell::new(false);
        let chosen = Cell::new(None);
        let on_event = |form: &Form, event| match event {
            Event::Tick if !filled.replace(true) => {
                form.set_list(field::LIST, items.iter().map(String::as_str));
                false
            }
            Event::Button(_) => {
                chosen.set(form.chosen(field::LIST));
                true
            }
            _ => false,
        };
        let shown = self.modal(|| {
            let fields = [Field::List(label, field::LIST)];
            let buttons = [(field::OPEN, "&Elegir")];
            form::show_with(
                self.hwnd,
                title,
                &fields,
                &buttons,
                "Cancelar",
                &[],
                &on_event,
            )
        });
        if let Err(e) = shown {
            self.error("No se pudo mostrar la lista.", &e.message());
        }
        chosen.get()
    }

    /// Muestra textos en una lista que se recorre con las flechas, porque un
    /// aviso largo no se puede leer por partes. Devuelve si se pulsó un botón
    /// distinto de Cerrar.
    fn show_list(
        &self,
        title: &str,
        label: &str,
        items: &[String],
        buttons: &[(u16, &str)],
    ) -> bool {
        let filled = Cell::new(false);
        let pressed = Cell::new(false);
        let on_event = |form: &Form, event| match event {
            Event::Tick if !filled.replace(true) => {
                form.set_list(field::LIST, items.iter().map(String::as_str));
                false
            }
            Event::Button(_) => {
                pressed.set(true);
                true
            }
            _ => false,
        };
        let shown = self.modal(|| {
            let fields = [Field::List(label, field::LIST)];
            form::show_with(self.hwnd, title, &fields, buttons, "Cerrar", &[], &on_event)
        });
        if let Err(e) = shown {
            self.error("No se pudo mostrar la lista.", &e.message());
        }
        pressed.get()
    }

    /// Abre el archivo de atajos; si no existe, lo crea con los
    /// atajos en uso.
    fn edit_shortcuts(&self) {
        let prepare = || -> std::io::Result<PathBuf> {
            let path = shortcuts::path().ok_or(std::io::ErrorKind::NotFound)?;
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            match std::fs::File::create_new(&path) {
                Ok(mut file) => {
                    let json = self.shortcuts.borrow().to_json();
                    std::io::Write::write_all(&mut file, json.as_bytes())?;
                }
                // Nunca se sobrescribe lo que la persona ya tenga.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            Ok(path)
        };
        match prepare() {
            Ok(path) => {
                self.load(&path);
            }
            Err(e) => self.error("No se pudo abrir el archivo de atajos.", &e.to_string()),
        }
    }

    // ----- Coloreado -----

    fn request_highlight(&self) {
        self.kill_timer(TIMER_HIGHLIGHT);
        let Some(file_name) = self.doc().language_name() else {
            return;
        };
        if !self.color_enabled.get() || self.doc().editor.len() > MAX_COLORED_UNITS {
            // El control conserva colores que el motor ya no conoce.
            self.doc().color_reset.set(true);
            *self.doc().language.borrow_mut() = "sin resaltado".into();
            self.set_timer(TIMER_STATUS, STATUS_DELAY_MS);
            return;
        }
        if self.worker.get().is_none() {
            let target = self.hwnd.0 as usize;
            let notify = move || {
                // SAFETY: si la ventana ya no existe, la llamada solo falla.
                let _ = unsafe {
                    PostMessageW(
                        Some(HWND(target as *mut _)),
                        WM_BATCHES,
                        WPARAM(0),
                        LPARAM(0),
                    )
                };
            };
            if let Ok(worker) = Worker::spawn(notify) {
                let _ = self.worker.set(worker);
            }
        }
        if let Some(worker) = self.worker.get() {
            worker.submit(Job {
                revision: self.revision.get(),
                text: self.doc().editor.text(),
                file_name,
                reset: self.doc().color_reset.replace(false),
                ack: self.ack.get(),
                // SAFETY: consulta sin efectos.
                background: colors_of(&self.preferences.borrow())
                    .map_or_else(|| unsafe { GetSysColor(COLOR_WINDOW) }, |c| c.1),
            });
        }
    }

    fn receive_batches(&self) {
        let Some(worker) = self.worker.get() else {
            return;
        };
        let revision = self.revision.get();
        let fresh = worker
            .take_batches()
            .into_iter()
            .filter(|b| b.revision == revision);
        self.painting.borrow_mut().0.extend(fresh);
        self.set_timer(TIMER_PAINT, USER_TIMER_MINIMUM);
    }

    /// Aplica color durante un instante y cede el turno al teclado. WM_TIMER
    /// tiene menos prioridad que las pulsaciones pendientes.
    fn paint_slice(&self) {
        let mut painting = self.painting.borrow_mut();
        let (batches, applied) = &mut *painting;
        if batches.is_empty() || !self.color_enabled.get() {
            batches.clear();
            *applied = 0;
            self.kill_timer(TIMER_PAINT);
            return;
        }
        let doc = self.doc();
        let Ok(painter) = doc.editor.paint() else {
            return;
        };
        let deadline = Instant::now() + PAINT_SLICE;
        let mut finished = 0;
        let mut language = None;
        'batches: for batch in batches.iter() {
            if *applied == 0 {
                let _ = painter.reset(batch.start, batch.end);
            }
            for (i, span) in batch.spans.iter().enumerate().skip(*applied) {
                let _ = painter.span(span);
                *applied = i + 1;
                if Instant::now() >= deadline {
                    break;
                }
            }
            if *applied < batch.spans.len() {
                break 'batches;
            }
            *applied = 0;
            finished += 1;
            self.ack.set(Ack {
                revision: batch.revision,
                next_line: batch.next_line,
                done: batch.done,
            });
            language = Some(batch.language.clone());
            if Instant::now() >= deadline {
                break;
            }
        }
        drop(painter);
        batches.drain(..finished);
        drop(painting);
        if let Some(language) = language
            && *self.doc().language.borrow() != language
        {
            *self.doc().language.borrow_mut() = language;
            self.set_timer(TIMER_STATUS, STATUS_DELAY_MS);
        }
    }

    fn remove_colors(&self) {
        self.painting.take();
        self.doc().color_reset.set(true);
        let doc = self.doc();
        if let Ok(painter) = doc.editor.paint() {
            let _ = painter.reset(0, self.doc().editor.len());
        }
    }

    /// Vuelve a colorear cuando los controles han perdido sus colores.
    fn recolor_all(&self) {
        self.painting.take();
        for doc in self.docs.borrow().iter() {
            doc.color_reset.set(true);
        }
        self.refresh_colors();
    }

    fn refresh_colors(&self) {
        self.next_revision();
        self.docs.borrow().iter().for_each(|d| d.painted.set(false));
        if self.color_enabled.get() {
            self.request_highlight();
        } else {
            self.remove_colors();
            self.request_highlight();
        }
    }

    // ----- Mensajes -----

    fn command(&self, id: u16) {
        if self.busy.get() {
            return;
        }
        match id {
            command::NEW => {
                if let Some(doc) = self.new_doc(&[], Format::default(), None) {
                    self.add(doc);
                    self.announce("Documento nuevo");
                }
            }
            command::CLOSE => self.close_document(),
            command::REOPEN => self.reopen(),
            command::NEXT_TAB => self.cycle(true),
            command::PREVIOUS_TAB => self.cycle(false),
            command::NEXT_REGION | command::PREVIOUS_REGION => {
                self.cycle_region(id == command::NEXT_REGION);
            }
            command::FOCUS_EDITOR => self.focus_editor(),
            command::OPEN_FOLDER => self.open_folder(),
            command::PREFERENCES => self.show_preferences(),
            command::ZOOM_IN | command::ZOOM_OUT | command::ZOOM_RESET => self.zoom(id),
            command::LANGUAGE => self.choose_language(),
            command::READ_ONLY => self.toggle_read_only(),
            command::WRAP => {
                self.change_preferences(|p| p.wrap = !p.wrap);
                self.announce(if self.preferences.borrow().wrap {
                    "Ajuste de línea activado"
                } else {
                    "Ajuste de línea desactivado"
                });
            }
            command::CLOSE_FOLDER
            | command::REFRESH_FOLDER
            | command::QUICK_OPEN
            | command::TOGGLE_TREE
            | command::FOCUS_TREE => self.folder_command(id),
            command::TREE_OPEN => self.open_from_tree(),
            command::PREFIX..=command::PREFIX_LAST => self.start_second_step(id),
            command::OPEN => self.open(),
            command::SAVE => {
                self.save();
            }
            command::SAVE_AS => {
                self.save_as();
            }
            command::EXIT => {
                // SAFETY: ventana propia.
                let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            command::UNDO | command::REDO => {
                if self.doc().block_edits.get() {
                    self.doc().color_reset.set(true);
                }
                if id == command::UNDO {
                    self.doc().editor.undo();
                } else {
                    self.doc().editor.redo();
                }
            }
            command::NEW_WINDOW => self.new_window(),
            command::FIND => self.show_search(false),
            command::REPLACE => self.show_search(true),
            command::FIND_NEXT => self.find_again(true),
            command::FIND_PREVIOUS => self.find_again(false),
            command::SCROLL_UP => self.doc().editor.scroll_lines(-1),
            command::SCROLL_DOWN => self.doc().editor.scroll_lines(1),
            command::GO_TO_LINE => self.show_go_to_line(),
            command::SYMBOLS => self.show_symbols(),
            command::DEFINITION => self.look_up(Search::Definitions),
            command::REFERENCES => self.look_up(Search::References),
            command::BACK | command::FORWARD => self.travel(id == command::BACK),
            command::NEXT_SYMBOL | command::PREVIOUS_SYMBOL => {
                self.next_symbol(id == command::NEXT_SYMBOL);
            }
            command::CONTEXT => self.say_context(),
            command::BLOCK => self.go_to_block_edge(),
            command::MOVE_UP..=command::OUTDENT => self.edit_lines(id),
            command::CUT => self.doc().editor.cut(),
            command::COPY => self.doc().editor.copy(),
            command::PASTE => self.doc().editor.paste(),
            command::SELECT_ALL => self.doc().editor.select(Selection {
                start: 0,
                end: self.doc().editor.len(),
            }),
            command::COLOR => {
                let color = if self.color_enabled.get() {
                    Color::Never
                } else {
                    Color::Always
                };
                self.change_preferences(|p| p.color = color);
                self.announce(if self.color_enabled.get() {
                    "Color activado"
                } else {
                    "Color desactivado"
                });
            }
            command::GO_START => self.doc().editor.select(Selection { start: 0, end: 0 }),
            command::GO_END => {
                let end = self.doc().editor.len();
                self.doc().editor.select(Selection { start: end, end });
            }
            command::REPORT => self.report(),
            command::SHORTCUTS => self.show_shortcuts(),
            command::EDIT_SHORTCUTS => self.edit_shortcuts(),
            command::ABOUT => self.error(
                concat!("AccessibleCodeEditor ", env!("CARGO_PKG_VERSION")),
                "Editor de código local para Windows. En desarrollo.",
            ),
            _ => {}
        }
    }

    fn update_menu(&self) {
        let enable = |id: u16, enabled: bool| {
            let state = if enabled { MF_ENABLED } else { MF_GRAYED };
            // SAFETY: menú de la ventana propia.
            let _ = unsafe { EnableMenuItem(self.menu.get(), u32::from(id), state) };
        };
        let selection = self.doc().editor.selection();
        let has_selection = selection.start != selection.end;
        let writable = !self.is_read_only();
        enable(command::UNDO, writable && self.doc().editor.can_undo());
        enable(command::REDO, writable && self.doc().editor.can_redo());
        enable(command::CUT, writable && has_selection);
        enable(command::COPY, has_selection);
        enable(command::PASTE, writable);
        enable(command::REPLACE, writable);
        for id in command::MOVE_UP..=command::OUTDENT {
            enable(id, writable);
        }
        let check = if self.color_enabled.get() {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        // SAFETY: menú de la ventana propia.
        unsafe { CheckMenuItem(self.menu.get(), u32::from(command::COLOR), check.0) };
        for (id, on) in [
            (command::WRAP, self.preferences.borrow().wrap),
            (command::READ_ONLY, self.is_read_only()),
        ] {
            let check = if on { MF_CHECKED } else { MF_UNCHECKED };
            // SAFETY: menú de la ventana propia.
            unsafe { CheckMenuItem(self.menu.get(), u32::from(id), check.0) };
        }
        let has_folder = self.tree.root().is_some();
        for id in [
            command::CLOSE_FOLDER,
            command::REFRESH_FOLDER,
            command::QUICK_OPEN,
            command::TOGGLE_TREE,
            command::FOCUS_TREE,
        ] {
            enable(id, has_folder);
        }
        let check = if self.has_tree() {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        // SAFETY: menú de la ventana propia.
        unsafe { CheckMenuItem(self.menu.get(), u32::from(command::TOGGLE_TREE), check.0) };
    }

    fn message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match message {
            WM_COMMAND => {
                let (id, code) = (wparam.0 as u16, (wparam.0 >> 16) as u32);
                if id == EDITOR_ID {
                    if code == EN_CHANGE {
                        self.on_change();
                    }
                } else {
                    self.from_menu.set(code == 0);
                    if id == command::INSERT_TAB {
                        return Some(LRESULT(isize::from(self.insert_tab())));
                    }
                    self.command(id);
                    self.from_menu.set(false);
                }
            }
            WM_NOTIFY => {
                // SAFETY: WM_NOTIFY siempre apunta a un NMHDR válido.
                let header = unsafe { &*(lparam.0 as *const NMHDR) };
                if header.hwndFrom == self.tree.hwnd() {
                    if header.code == TVN_ITEMEXPANDINGW {
                        // SAFETY: este aviso siempre llega con esta estructura.
                        let info = unsafe { &*(lparam.0 as *const NMTREEVIEWW) };
                        let item = info.itemNew.hItem;
                        if let Err(notice) = self.tree.load(item) {
                            self.announce(&notice);
                        }
                        // Con 1 no se expande.
                        return Some(LRESULT(isize::from(!self.tree.has_children(item))));
                    }
                    if header.code == NM_DBLCLK && !self.tree.selected_is_folder() {
                        self.open_from_tree();
                        return Some(LRESULT(1));
                    }
                    return None;
                }
                if header.hwndFrom == self.tabs.hwnd() && header.code == TCN_SELCHANGE {
                    if let Some(index) = self.tabs.selected() {
                        self.activate(index);
                    }
                    return Some(LRESULT(0));
                }
                if header.hwndFrom == self.doc().editor.hwnd() && header.code == EN_SELCHANGE {
                    self.set_timer(TIMER_STATUS, STATUS_DELAY_MS);
                }
                return None;
            }
            WM_TIMER => match wparam.0 {
                TIMER_HIGHLIGHT => self.request_highlight(),
                TIMER_PAINT => self.paint_slice(),
                TIMER_ANNOUNCE => {
                    self.kill_timer(TIMER_ANNOUNCE);
                    self.announcer.say(&self.pending_announcement.take());
                }
                TIMER_LOOKUP => {
                    self.kill_timer(TIMER_LOOKUP);
                    self.receive_lookup();
                }
                TIMER_CONFIG => self.check_config(),
                TIMER_STATUS => {
                    self.kill_timer(TIMER_STATUS);
                    self.refresh_status();
                }
                _ => return None,
            },
            WM_BATCHES => self.receive_batches(),
            WM_LOOKUP => self.receive_lookup(),
            WM_CHECK_CONFIG => self.check_config(),
            #[cfg(debug_assertions)]
            WM_TEST_FAILURE => panic!("fallo provocado por una prueba"),
            WM_ACTIVATE => {
                // Al volver a la ventana, por si se cambiaron los atajos fuera.
                if wparam.0 as u32 & 0xFFFF != WA_INACTIVE {
                    self.request_config_check();
                } else {
                    self.cancel_second_step(true);
                    // SAFETY: consulta sin efectos.
                    self.last_focus.set(unsafe { GetFocus() });
                }
                return None;
            }
            WM_INITMENUPOPUP => self.update_menu(),
            WM_SETFOCUS => {
                // Al volver a la ventana se sigue donde se estaba.
                let last = self.last_focus.take();
                let in_tree = last == self.tree.hwnd() && self.has_tree();
                if in_tree || last == self.tabs.hwnd() {
                    // SAFETY: ventana propia.
                    let _ = unsafe { SetFocus(Some(last)) };
                } else {
                    self.focus_editor();
                }
            }
            WM_SIZE => self.layout(),
            WM_DPICHANGED => {
                // SAFETY: lParam apunta al rectángulo que sugiere Windows.
                unsafe {
                    let rect = &*(lparam.0 as *const windows::Win32::Foundation::RECT);
                    let _ = MoveWindow(
                        self.hwnd,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        true,
                    );
                }
            }
            WM_SETTINGCHANGE => {
                let high_contrast = is_high_contrast();
                if self.high_contrast.replace(high_contrast) != high_contrast {
                    let preferences = self.preferences.borrow().clone();
                    self.color_enabled.set(wants_color(&preferences));
                    for doc in self.docs.borrow().iter() {
                        apply_look(&doc.editor, &preferences, None);
                    }
                    self.recolor_all();
                }
                return None;
            }
            WM_CLOSE => {
                if !self.busy.get() && self.resolve_all() {
                    self.save_state();
                    // SAFETY: ventana propia.
                    let _ = unsafe { DestroyWindow(self.hwnd) };
                }
            }
            // Al apagar el equipo no se pierden cambios sin preguntar.
            WM_QUERYENDSESSION => {
                return Some(LRESULT(isize::from(
                    !self.docs.borrow().iter().any(|d| d.differs_from_saved()),
                )));
            }
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    self.save_state();
                }
            }
            WM_DESTROY => {
                // SAFETY: termina el bucle de mensajes de este hilo.
                unsafe { PostQuitMessage(0) };
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

thread_local! {
    /// La aplicación, solo en el hilo de interfaz y mientras atiende mensajes.
    static RUNNING: Cell<Option<*const App>> = const { Cell::new(None) };
}

/// Un fallo interno termina el programa. Antes se guardan copias de lo que
/// tenga cambios y se explica, para que la ventana no desaparezca en silencio.
/// Un fallo en otro hilo no llega aquí: el texto sigue disponible.
fn rescue_on_panic(app: &App) {
    RUNNING.set(Some(app));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        if let Some(app) = RUNNING.take() {
            // SAFETY: `run` retira el puntero antes de soltar la aplicación, y
            // solo existe en su propio hilo.
            unsafe { &*app }.rescue();
            std::process::exit(101);
        }
    }));
}

impl App {
    fn rescue(&self) {
        // SAFETY: ventana propia. Deja de atender mensajes: el estado puede
        // haber quedado a medias.
        unsafe { SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0) };
        let folder = recovery::new_folder();
        let (mut saved, mut lost) = (0, Vec::new());
        if let Ok(docs) = self.docs.try_borrow() {
            for (index, doc) in docs.iter().enumerate() {
                if !doc.differs_from_saved() {
                    continue;
                }
                let name = match doc.file.try_borrow() {
                    Ok(file) if file.is_some() => doc.name(),
                    _ => "sin título.txt".into(),
                };
                let copied = folder.as_ref().is_some_and(|folder| {
                    let text = doc.editor.text();
                    recovery::save(folder, index + 1, &name, &text, doc.format.get()).is_ok()
                });
                if copied {
                    saved += 1;
                } else {
                    lost.push(name);
                }
            }
        }
        let mut detail = match (&folder, saved) {
            (Some(folder), 1..) => format!(
                "Tus archivos no se tocaron. Hay una copia de los cambios sin guardar en:\n{}",
                folder.display()
            ),
            _ if lost.is_empty() => "No había cambios sin guardar.".into(),
            _ => String::new(),
        };
        if !lost.is_empty() {
            detail += &format!("\nNo se pudo copiar: {}", lost.join(", "));
        }
        dialogs::error(
            None,
            "El editor tuvo un error interno y se va a cerrar.",
            &detail,
        );
    }
}

/// Tamaño en bytes, o cero si no se puede saber: ya fallará al abrirlo.
fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// Texto e identidad de un archivo, o qué decir si no se puede abrir.
fn read_file(path: &Path) -> std::result::Result<(Decoded, FileInfo), (&'static str, String)> {
    if file_size(path) > MAX_FILE_BYTES {
        let limit = MAX_FILE_BYTES / (1024 * 1024);
        return Err((
            "El archivo es demasiado grande.",
            format!("{}\nEl máximo es {limit} MB.", path.display()),
        ));
    }
    let bytes =
        std::fs::read(path).map_err(|e| ("No se pudo abrir el archivo.", describe(path, &e)))?;
    let decoded = document::decode(&bytes).map_err(|reason| {
        let detail = match reason {
            DecodeError::Binary => "Parece un archivo binario.",
            DecodeError::UnknownEncoding => {
                "No es UTF-8 ni UTF-16 con BOM válido. Por ahora no se admiten otras codificaciones."
            }
        };
        (
            "No se abrió el archivo para no dañarlo.",
            format!("{}\n{detail}", path.display()),
        )
    })?;
    let info = FileInfo {
        path: path.to_path_buf(),
        stamp: Stamp::of(&bytes),
        read_only: storage::is_read_only(path),
    };
    Ok((decoded, info))
}

/// Posición de una línea y columna, o la más cercana si el texto ha cambiado.
fn position_of(text: &[u16], line: usize, column: usize) -> usize {
    let mut start = 0;
    for (index, content) in text.split(|&u| u == document::CR).enumerate() {
        if index == line {
            let position = start + column.min(content.len());
            // Nunca dentro de un par sustituto.
            let inside = text
                .get(position)
                .is_some_and(|u| (0xDC00..=0xDFFF).contains(u));
            return position - usize::from(inside);
        }
        start += content.len() + 1;
    }
    text.len()
}

/// Cambia sesiones.json, sin mezclarse con otra ventana. Si no se puede leer
/// ni escribir se deja como está y no se avisa: no se pierde trabajo.
fn update_state(change: impl FnOnce(&str) -> String) {
    let Some(path) = session::path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = storage::with_lock(&path.with_extension("lock"), STATE_WAIT, || {
        let old = read_config(Some(path.clone()))?;
        let old = old.map_or(String::new(), |c| config_text(&c));
        let json = change(&old);
        if json == old {
            return Ok(());
        }
        storage::save(&path, json.as_bytes())
    });
}

/// `None` si el archivo no existe. Un error significa que existe y no se pudo
/// leer: no se debe sustituir ni tratar como vacío.
fn read_config(path: Option<PathBuf>) -> io::Result<Option<Vec<u8>>> {
    let Some(path) = path else {
        return Ok(None);
    };
    match std::fs::read(path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn config_text(content: &[u8]) -> String {
    let content = content.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(content);
    String::from_utf8_lossy(content).into_owned()
}

fn wants_color(preferences: &Preferences) -> bool {
    match preferences.color {
        Color::Automatic => !is_high_contrast(),
        Color::Always => true,
        Color::Never => false,
    }
}

/// Texto y fondo del tema elegido. En alto contraste siempre manda Windows.
fn colors_of(preferences: &Preferences) -> Option<(u32, u32)> {
    match preferences.theme {
        _ if is_high_contrast() => None,
        Theme::System => None,
        Theme::Light => Some(LIGHT_COLORS),
        Theme::Dark => Some(DARK_COLORS),
    }
}

/// Aplica al control lo que haya cambiado desde `before`.
fn apply_look(editor: &Editor, now: &Preferences, before: Option<&Preferences>) {
    if before.is_none_or(|b| b.font != now.font) {
        editor.set_font_name(&now.font);
    }
    if before.is_none_or(|b| b.font_size != now.font_size) {
        editor.set_font_size(now.font_size);
    }
    if before.is_none_or(|b| (b.tab_width, &b.font) != (now.tab_width, &now.font)) {
        editor.set_tab_width(now.tab_width, &now.font);
    }
    if before.is_none_or(|b| b.wrap != now.wrap) {
        editor.set_wrap(now.wrap);
    }
    if before.is_none_or(|b| b.theme != now.theme) {
        editor.set_colors(colors_of(now));
    }
}

/// Textos de unas opciones y posición de la actual.
fn choices<T: PartialEq>(options: &[(T, &str, &str)], now: &T) -> (Vec<String>, usize) {
    let labels = options.iter().map(|o| o.2.to_owned()).collect();
    let current = options.iter().position(|o| o.0 == *now);
    (labels, current.unwrap_or(0))
}

/// Compara la identidad real, sin importar mayúsculas ni rutas relativas.
fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let key = |p: &Path| real(p).to_string_lossy().to_lowercase();
    key(a) == key(b)
}

fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn describe(path: &Path, error: &std::io::Error) -> String {
    let reason = match error.kind() {
        std::io::ErrorKind::NotFound => "No se encontró el archivo o la carpeta.".to_owned(),
        std::io::ErrorKind::PermissionDenied => "Windows negó el acceso.".to_owned(),
        _ => error.to_string(),
    };
    format!("{}\n{reason}", path.display())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: el puntero es nulo o apunta al `App` que `run` mantiene vivo
    // mientras procesa mensajes. Solo se usa como referencia compartida.
    unsafe {
        let app = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App;
        if let Some(app) = app.as_ref()
            && let Some(result) = app.message(message, wparam, lparam)
        {
            return result;
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}
