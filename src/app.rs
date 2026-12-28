//! Ventana principal, comandos y ciclo de vida del documento.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColor, HBRUSH};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::RichEdit::EN_SELCHANGE;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, NMHDR, SB_SETTEXTW,
    SBARS_SIZEGRIP, STATUSCLASSNAMEW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::announce::Announcer;
use crate::dialogs::{self, CANCEL};
use crate::document::{self, DecodeError, Fingerprint, Format};
use crate::editor::{Editor, Selection, client_size};
use crate::highlight::{Ack, Batch, Job, Worker};
use crate::storage::{self, DiskState, Stamp};

pub const CLASS_NAME: PCWSTR = w!("AccessibleCodeEditorWindow");

pub mod command {
    pub const NEW: u16 = 101;
    pub const OPEN: u16 = 102;
    pub const SAVE: u16 = 103;
    pub const SAVE_AS: u16 = 104;
    pub const CLOSE: u16 = 105;
    pub const EXIT: u16 = 106;
    pub const UNDO: u16 = 201;
    pub const REDO: u16 = 202;
    pub const CUT: u16 = 203;
    pub const COPY: u16 = 204;
    pub const PASTE: u16 = 205;
    pub const SELECT_ALL: u16 = 206;
    pub const COLOR: u16 = 301;
    pub const GO_START: u16 = 401;
    pub const GO_END: u16 = 402;
    pub const REPORT: u16 = 403;
    pub const SHORTCUTS: u16 = 501;
    pub const ABOUT: u16 = 502;
}

const EDITOR_ID: u16 = 1;
const STATUS_ID: u16 = 2;
const WM_BATCHES: u32 = WM_APP + 1;
const TIMER_HIGHLIGHT: usize = 1;
const TIMER_PAINT: usize = 2;
const TIMER_STATUS: usize = 3;
const TIMER_ANNOUNCE: usize = 4;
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

const SHORTCUTS: &str = "Ctrl+N: nuevo\nCtrl+O: abrir\nCtrl+S: guardar\n\
Ctrl+Mayús+S: guardar como\nCtrl+W o Ctrl+F4: cerrar documento\nAlt+F4: salir\n\
Ctrl+Z y Ctrl+Y: deshacer y rehacer\nCtrl+X, Ctrl+C y Ctrl+V: cortar, copiar y pegar\n\
Ctrl+A: seleccionar todo\nCtrl+Inicio y Ctrl+Fin: principio y final\n\
F9: posición y estado del documento\nAlt o F10: menús";

/// Archivo asociado al documento.
struct FileInfo {
    path: PathBuf,
    stamp: Stamp,
    read_only: bool,
}

struct App {
    hwnd: HWND,
    status: HWND,
    menu: HMENU,
    editor: Editor,
    announcer: Announcer,
    /// La orden en curso se eligió en un menú, no con un atajo.
    from_menu: Cell<bool>,
    pending_announcement: RefCell<String>,
    file: RefCell<Option<FileInfo>>,
    format: Cell<Format>,
    saved: Cell<Fingerprint>,
    modified: Cell<bool>,
    language: RefCell<String>,
    worker: OnceCell<Worker>,
    color_enabled: Cell<bool>,
    /// Al entrar en alto contraste el color se apaga; se puede reactivar.
    high_contrast: Cell<bool>,
    revision: Cell<u64>,
    color_reset: Cell<bool>,
    ack: Cell<Ack>,
    /// Lotes por aplicar y cuántos rangos del primero ya se aplicaron.
    painting: RefCell<(Vec<Batch>, usize)>,
    /// Hay un diálogo de la aplicación abierto.
    busy: Cell<bool>,
}

pub fn run(path: Option<PathBuf>) -> Result<()> {
    // SAFETY: inicialización única en el hilo de interfaz.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        });
        let app = App::create()?;
        // La ventana solo recibe este puntero mientras `app` sigue vivo.
        SetWindowLongPtrW(app.hwnd, GWLP_USERDATA, &raw const *app as isize);
        if let Some(path) = path {
            let path = std::path::absolute(&path).unwrap_or(path);
            app.load(&path);
        }
        app.refresh_title();
        app.refresh_status();
        app.layout();
        let _ = ShowWindow(app.hwnd, SW_SHOWDEFAULT);
        let _ = SetFocus(Some(app.editor.hwnd()));

        let accelerators = CreateAcceleratorTableW(&accelerators())?;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if TranslateAcceleratorW(app.hwnd, accelerators, &message) == 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }
}

fn accelerators() -> Vec<ACCEL> {
    let ctrl = FCONTROL | FVIRTKEY;
    let letter = |flags, key: char, cmd| ACCEL {
        fVirt: flags,
        key: key as u16,
        cmd,
    };
    vec![
        letter(ctrl, 'N', command::NEW),
        letter(ctrl, 'O', command::OPEN),
        letter(ctrl, 'S', command::SAVE),
        letter(ctrl | FSHIFT, 'S', command::SAVE_AS),
        letter(ctrl, 'W', command::CLOSE),
        ACCEL {
            fVirt: ctrl,
            key: windows::Win32::UI::Input::KeyboardAndMouse::VK_F4.0,
            cmd: command::CLOSE,
        },
        letter(ctrl, 'Z', command::UNDO),
        letter(ctrl, 'Y', command::REDO),
        letter(ctrl, 'X', command::CUT),
        letter(ctrl, 'C', command::COPY),
        letter(ctrl, 'V', command::PASTE),
        letter(ctrl, 'A', command::SELECT_ALL),
        ACCEL {
            fVirt: FVIRTKEY,
            key: windows::Win32::UI::Input::KeyboardAndMouse::VK_F9.0,
            cmd: command::REPORT,
        },
    ]
}

type MenuItem = Option<(u16, &'static str)>;

fn build_menu() -> Result<HMENU> {
    const FILE: &[MenuItem] = &[
        Some((command::NEW, "&Nuevo\tCtrl+N")),
        Some((command::OPEN, "&Abrir…\tCtrl+O")),
        Some((command::SAVE, "&Guardar\tCtrl+S")),
        Some((command::SAVE_AS, "Guardar &como…\tCtrl+Mayús+S")),
        None,
        Some((command::CLOSE, "Ce&rrar documento\tCtrl+W o Ctrl+F4")),
        Some((command::EXIT, "&Salir\tAlt+F4")),
    ];
    const EDIT: &[MenuItem] = &[
        Some((command::UNDO, "&Deshacer\tCtrl+Z")),
        Some((command::REDO, "&Rehacer\tCtrl+Y")),
        None,
        Some((command::CUT, "Cor&tar\tCtrl+X")),
        Some((command::COPY, "&Copiar\tCtrl+C")),
        Some((command::PASTE, "&Pegar\tCtrl+V")),
        None,
        Some((command::SELECT_ALL, "&Seleccionar todo\tCtrl+A")),
    ];
    const VIEW: &[MenuItem] = &[Some((command::COLOR, "&Colorear sintaxis"))];
    const NAVIGATE: &[MenuItem] = &[
        Some((command::GO_START, "Ir al &principio\tCtrl+Inicio")),
        Some((command::GO_END, "Ir al &final\tCtrl+Fin")),
        None,
        Some((command::REPORT, "Posición y &estado\tF9")),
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
                        AppendMenuW(popup, MF_STRING, usize::from(*id), &HSTRING::from(*text))?;
                    }
                    None => AppendMenuW(popup, MF_SEPARATOR, 0, None)?,
                }
            }
            AppendMenuW(bar, MF_POPUP, popup.0 as usize, &HSTRING::from(title))?;
        }
        Ok(bar)
    }
}

/// Nombre accesible del editor, sin sustituir el proveedor nativo del control.
fn name_editor(hwnd: HWND) -> Result<()> {
    // SAFETY: COM está inicializado y la cadena vive durante la llamada.
    unsafe {
        let services: IAccPropServices =
            CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER)?;
        services.SetHwndPropStr(
            hwnd,
            OBJID_CLIENT.0 as u32,
            CHILDID_SELF,
            Name_Property_GUID,
            w!("Editor de código"),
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
            let menu = build_menu()?;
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
            let editor = Editor::create(hwnd, EDITOR_ID)?;
            let _ = name_editor(editor.hwnd());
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
                menu,
                editor,
                announcer: Announcer::new(hwnd),
                from_menu: Cell::new(false),
                pending_announcement: RefCell::default(),
                file: RefCell::new(None),
                format: Cell::default(),
                saved: Cell::new(Fingerprint::of(&[])),
                modified: Cell::new(false),
                language: RefCell::new("Texto plano".into()),
                worker: OnceCell::new(),
                color_enabled: Cell::new(!is_high_contrast()),
                high_contrast: Cell::new(is_high_contrast()),
                revision: Cell::new(1),
                color_reset: Cell::new(true),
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
        // SAFETY: ventana propia.
        let _ = unsafe { SetFocus(Some(self.editor.hwnd())) };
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
            *self.pending_announcement.borrow_mut() = text.into();
            self.set_timer(TIMER_ANNOUNCE, AFTER_MENU_MS);
        } else {
            self.announcer.say(text);
        }
    }

    // ----- Estado visible -----

    fn display_name(&self) -> String {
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
        self.file.borrow().as_ref().is_some_and(|f| f.read_only)
    }

    fn refresh_title(&self) {
        let name = self.display_name();
        let (mark, state) = if self.modified.get() {
            ("*", ", modificado")
        } else {
            ("", "")
        };
        let read_only = if self.is_read_only() {
            ", solo lectura"
        } else {
            ""
        };
        let title = format!("{mark}{name}{state}{read_only} - AccessibleCodeEditor");
        // SAFETY: la cadena vive durante la llamada.
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(title)) };
    }

    fn refresh_status(&self) {
        let format = self.format.get();
        let caret = self.editor.selection().end;
        let line = self.editor.line_of(caret);
        let start = self.editor.line_start(caret).min(caret);
        let column = if caret - start <= MAX_COLUMN_UNITS {
            document::column(&self.editor.text_range(start, caret))
        } else {
            caret - start + 1
        };
        let eol = if format.mixed_eol {
            "saltos de línea mixtos"
        } else {
            format.eol.label()
        };
        let state = match (self.is_read_only(), self.modified.get()) {
            (true, _) => "Solo lectura",
            (false, true) => "Modificado",
            (false, false) => "Sin cambios",
        };
        let text = HSTRING::from(format!(
            "{state}, línea {}, columna {column}, {}, {}, {eol}",
            line + 1,
            self.language.borrow(),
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
        let caret = self.editor.selection().end;
        let start = self.editor.line_start(caret);
        // Basta el principio de la línea para medir la sangría.
        let head = self
            .editor
            .text_range(start, (start + 1000).min(self.editor.len()));
        let (spaces, tabs) = document::indentation(&head);
        let mut buffer = [0u16; 512];
        // SAFETY: se escribe como máximo el tamaño del búfer.
        let length = unsafe { GetWindowTextW(self.status, &mut buffer) } as usize;
        let status = String::from_utf16_lossy(&buffer[..length]);
        self.announce(&format!(
            "{}. {status}, sangría de {spaces} espacios y {tabs} tabuladores, {} líneas",
            self.display_name(),
            self.editor.line_count(),
        ));
    }

    fn layout(&self) {
        // SAFETY: ventanas propias.
        unsafe {
            SendMessageW(self.status, WM_SIZE, None, None);
            let mut rect = Default::default();
            let _ = GetWindowRect(self.status, &mut rect);
            let (width, height) = client_size(self.hwnd);
            let _ = MoveWindow(
                self.editor.hwnd(),
                0,
                0,
                width,
                (height - (rect.bottom - rect.top)).max(0),
                true,
            );
        }
    }

    // ----- Documento -----

    /// Compara con lo guardado. Deshacer hasta ese punto limpia la marca.
    fn refresh_modified(&self) {
        let saved = self.saved.get();
        let modified =
            self.editor.len() != saved.len || Fingerprint::of(&self.editor.text()) != saved;
        if self.modified.replace(modified) != modified {
            self.refresh_title();
            self.refresh_status();
        }
    }

    fn on_change(&self) {
        self.revision.set(self.revision.get() + 1);
        if let Some(worker) = self.worker.get() {
            worker.cancel_before(self.revision.get());
        }
        self.painting.take();
        self.refresh_modified();
        self.set_timer(TIMER_HIGHLIGHT, HIGHLIGHT_DELAY_MS);
        self.set_timer(TIMER_STATUS, STATUS_DELAY_MS);
    }

    fn set_document(&self, text: &[u16], format: Format, file: Option<FileInfo>) -> bool {
        self.kill_timer(TIMER_HIGHLIGHT);
        self.kill_timer(TIMER_PAINT);
        self.painting.take();
        self.revision.set(self.revision.get() + 1);
        self.editor.set_read_only(false);
        let loaded = self.editor.load(text).is_ok();
        self.color_reset.set(true);
        self.editor
            .set_read_only(file.as_ref().is_some_and(|f| f.read_only));
        self.format.set(format);
        self.saved.set(Fingerprint::of(text));
        self.modified.set(false);
        *self.language.borrow_mut() = if file.is_some() {
            "lenguaje en análisis".into()
        } else {
            "Texto plano".into()
        };
        *self.file.borrow_mut() = file;
        self.refresh_title();
        self.refresh_status();
        self.request_highlight();
        loaded
    }

    fn clear_document(&self) {
        self.set_document(&[], Format::default(), None);
    }

    fn load(&self, path: &Path) -> bool {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.error("No se pudo abrir el archivo.", &describe(path, &e));
                return false;
            }
        };
        let decoded = match document::decode(&bytes) {
            Ok(decoded) => decoded,
            Err(reason) => {
                let detail = match reason {
                    DecodeError::Binary => "Parece un archivo binario.",
                    DecodeError::UnknownEncoding => {
                        "No es UTF-8 ni UTF-16 con BOM válido. Por ahora no se admiten otras codificaciones."
                    }
                };
                self.error(
                    "No se abrió el archivo para no dañarlo.",
                    &format!("{}\n{detail}", path.display()),
                );
                return false;
            }
        };
        let info = FileInfo {
            path: path.to_path_buf(),
            stamp: Stamp::of(&bytes),
            read_only: storage::is_read_only(path),
        };
        let read_only = info.read_only;
        if !self.set_document(&decoded.text, decoded.format, Some(info)) {
            self.clear_document();
            self.error(
                "No se abrió el archivo para no dañarlo.",
                "Contiene caracteres que el editor no puede conservar con exactitud.",
            );
            return false;
        }
        if read_only {
            self.error(
                "El archivo es de solo lectura.",
                "Puedes leerlo y usar Guardar como para crear una copia editable.",
            );
        }
        true
    }

    /// `true` si se puede sustituir o cerrar el documento actual.
    fn resolve_changes(&self) -> bool {
        const SAVE: i32 = 1001;
        const DISCARD: i32 = 1002;
        if !self.modified.get() {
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
        if !self.resolve_changes() {
            return;
        }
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
        let current = self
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
        if state == DiskState::Same && !self.modified.get() {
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
                    if self.load(&path) {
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
        let current = self.file.borrow().as_ref().map(|f| f.path.clone());
        match self.modal(|| dialogs::save_file(self.hwnd, current.as_deref())) {
            Ok(Some(path)) => self.write(&path),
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
        let mut format = self.format.get();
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
        let text = self.editor.text();
        let Ok(bytes) = document::encode(&text, format) else {
            self.error(
                "No se pudo guardar.",
                "El texto contiene un carácter Unicode incompleto. El documento sigue abierto con tus cambios.",
            );
            return false;
        };
        if let Err(e) = storage::save(path, &bytes) {
            self.save_failed(path, &e);
            return false;
        }
        let renamed = self
            .file
            .borrow()
            .as_ref()
            .is_none_or(|f| f.path.extension() != path.extension());
        *self.file.borrow_mut() = Some(FileInfo {
            path: path.to_path_buf(),
            stamp: Stamp::of(&bytes),
            read_only: false,
        });
        self.editor.set_read_only(false);
        self.format.set(format);
        self.saved.set(Fingerprint::of(&text));
        self.refresh_modified();
        self.refresh_title();
        self.refresh_status();
        if renamed {
            self.color_reset.set(true);
            self.request_highlight();
        }
        self.announce(&format!("Guardado {}", self.display_name()));
        true
    }

    // ----- Coloreado -----

    fn request_highlight(&self) {
        self.kill_timer(TIMER_HIGHLIGHT);
        let Some(file_name) = self
            .file
            .borrow()
            .as_ref()
            .and_then(|f| f.path.file_name())
            .map(|n| n.to_string_lossy().into_owned())
        else {
            return;
        };
        if !self.color_enabled.get() || self.editor.len() > MAX_COLORED_UNITS {
            // El control conserva colores que el motor ya no conoce.
            self.color_reset.set(true);
            *self.language.borrow_mut() = "sin resaltado".into();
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
                text: self.editor.text(),
                file_name,
                reset: self.color_reset.replace(false),
                ack: self.ack.get(),
                // SAFETY: consulta sin efectos.
                background: unsafe { GetSysColor(COLOR_WINDOW) },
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
        let Ok(painter) = self.editor.paint() else {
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
            && *self.language.borrow() != language
        {
            *self.language.borrow_mut() = language;
            self.set_timer(TIMER_STATUS, STATUS_DELAY_MS);
        }
    }

    fn remove_colors(&self) {
        self.painting.take();
        self.color_reset.set(true);
        if let Ok(painter) = self.editor.paint() {
            let _ = painter.reset(0, self.editor.len());
        }
    }

    fn refresh_colors(&self) {
        // Invalida lo que el hilo de coloreado tenga en curso.
        self.revision.set(self.revision.get() + 1);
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
            command::NEW | command::CLOSE => {
                if self.resolve_changes() {
                    self.clear_document();
                    self.announce(if id == command::NEW {
                        "Documento nuevo"
                    } else {
                        "Documento cerrado"
                    });
                }
            }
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
            command::UNDO => {
                self.editor.undo();
            }
            command::REDO => {
                self.editor.redo();
            }
            command::CUT => self.editor.cut(),
            command::COPY => self.editor.copy(),
            command::PASTE => self.editor.paste(),
            command::SELECT_ALL => self.editor.select(Selection {
                start: 0,
                end: self.editor.len(),
            }),
            command::COLOR => {
                self.color_enabled.set(!self.color_enabled.get());
                self.refresh_colors();
                self.announce(if self.color_enabled.get() {
                    "Color activado"
                } else {
                    "Color desactivado"
                });
            }
            command::GO_START => self.editor.select(Selection { start: 0, end: 0 }),
            command::GO_END => {
                let end = self.editor.len();
                self.editor.select(Selection { start: end, end });
            }
            command::REPORT => self.report(),
            command::SHORTCUTS => self.error("Atajos de teclado", SHORTCUTS),
            command::ABOUT => self.error(
                concat!("AccessibleCodeEditor ", env!("CARGO_PKG_VERSION")),
                "Prueba de concepto. Editor de código local para Windows.",
            ),
            _ => {}
        }
    }

    fn update_menu(&self) {
        let enable = |id: u16, enabled: bool| {
            let state = if enabled { MF_ENABLED } else { MF_GRAYED };
            // SAFETY: menú de la ventana propia.
            let _ = unsafe { EnableMenuItem(self.menu, u32::from(id), state) };
        };
        let selection = self.editor.selection();
        let has_selection = selection.start != selection.end;
        let writable = !self.is_read_only();
        enable(command::UNDO, writable && self.editor.can_undo());
        enable(command::REDO, writable && self.editor.can_redo());
        enable(command::CUT, writable && has_selection);
        enable(command::COPY, has_selection);
        enable(command::PASTE, writable);
        let check = if self.color_enabled.get() {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        // SAFETY: menú de la ventana propia.
        unsafe { CheckMenuItem(self.menu, u32::from(command::COLOR), check.0) };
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
                    self.command(id);
                    self.from_menu.set(false);
                }
            }
            WM_NOTIFY => {
                // SAFETY: WM_NOTIFY siempre apunta a un NMHDR válido.
                let header = unsafe { &*(lparam.0 as *const NMHDR) };
                if header.hwndFrom == self.editor.hwnd() && header.code == EN_SELCHANGE {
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
                TIMER_STATUS => {
                    self.kill_timer(TIMER_STATUS);
                    self.refresh_status();
                }
                _ => return None,
            },
            WM_BATCHES => self.receive_batches(),
            WM_INITMENUPOPUP => self.update_menu(),
            WM_SETFOCUS => {
                // SAFETY: ventana propia.
                let _ = unsafe { SetFocus(Some(self.editor.hwnd())) };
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
                    self.color_enabled.set(!high_contrast);
                    self.refresh_colors();
                }
                return None;
            }
            WM_CLOSE => {
                if !self.busy.get() && self.resolve_changes() {
                    // SAFETY: ventana propia.
                    let _ = unsafe { DestroyWindow(self.hwnd) };
                }
            }
            // Al apagar el equipo no se pierden cambios sin preguntar.
            WM_QUERYENDSESSION => return Some(LRESULT(isize::from(!self.modified.get()))),
            WM_DESTROY => {
                // SAFETY: termina el bucle de mensajes de este hilo.
                unsafe { PostQuitMessage(0) };
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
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
