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

mod coloring;
mod documents;
mod editing;
mod finding;
mod folder;
mod menu;
mod navigation;
mod rescue;
mod settings;

use menu::build_menu;
use rescue::{RUNNING, rescue_on_panic};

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
    pub const SAVE_ALL: u16 = 115;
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
    pub const FOLD: u16 = 308;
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
    pub const IMPLEMENTATION: u16 = 423;
    /// Se expandió un bloque al editar o saltar dentro de él.
    pub const BLOCK_OPENED: u16 = 424;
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
    /// Línea del cursor la última vez que se miró si tiene algo contraído.
    seen_line: Cell<Option<usize>>,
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
            seen_line: Cell::new(None),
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
            command::SAVE_ALL => self.save_all(),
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
            command::IMPLEMENTATION => self.look_up(Search::Implementations),
            command::FOLD => self.toggle_block(),
            command::BLOCK_OPENED => self.announcer.add("Bloque expandido"),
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
                "Editor de código local para Windows. Versión beta.\nSoftware libre con licencia GPL 3, sin ninguna garantía.",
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
                    self.say_folded();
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
