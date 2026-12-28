//! Diálogos nativos con campos. La plantilla se construye en memoria y Windows
//! se encarga de Tab, Intro, Escape y las letras de acceso.

use std::cell::Cell;
use std::ptr::null_mut;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{BST_CHECKED, CheckDlgButton, IsDlgButtonChecked};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result};

use crate::announce::Announcer;

const BUTTON: u16 = 0x80;
const EDIT: u16 = 0x81;
const STATIC: u16 = 0x82;
/// SS_NOPREFIX: el signo & del texto buscado se muestra tal cual.
const NO_PREFIX: u32 = 0x80;
/// Identificador que Windows usa para Escape.
pub const CANCEL: u16 = 2;
/// Texto donde aparecen los mensajes del diálogo.
const MESSAGE: u16 = 90;

const WIDTH: i16 = 260;
const MARGIN: i16 = 7;
const LABEL_WIDTH: i16 = 90;

pub enum Field<'a> {
    /// Etiqueta, identificador y contenido inicial.
    Text(&'a str, u16, &'a str),
    /// Etiqueta, identificador y estado inicial.
    Check(&'a str, u16, bool),
}

struct Template(Vec<u16>);

impl Template {
    fn long(&mut self, value: u32) {
        self.0.extend([value as u16, (value >> 16) as u16]);
    }

    fn text(&mut self, text: &str) {
        self.0.extend(text.encode_utf16());
        self.0.push(0);
    }

    fn item(&mut self, class: u16, style: u32, id: u16, text: &str, place: [i16; 4]) {
        // Cada control empieza en un múltiplo de cuatro bytes.
        if self.0.len() % 2 == 1 {
            self.0.push(0);
        }
        self.long(style | WS_CHILD.0 | WS_VISIBLE.0);
        self.long(0);
        self.0.extend(place.map(|n| n as u16));
        self.0.extend([id, 0xFFFF, class]);
        self.text(text);
        self.0.push(0);
    }
}

/// El primer botón es el predeterminado. Se añade Cancelar al final.
fn template(title: &str, fields: &[Field], buttons: &[(u16, &str)]) -> Vec<u32> {
    let mut controls = Template(Vec::new());
    let mut count = 0u16;
    let mut y = MARGIN;
    for field in fields {
        match field {
            Field::Text(label, id, _) => {
                let place = [MARGIN, y + 2, LABEL_WIDTH, 9];
                controls.item(STATIC, 0, 0xFFFF, label, place);
                let style = WS_TABSTOP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32;
                let x = MARGIN + LABEL_WIDTH;
                controls.item(EDIT, style, *id, "", [x, y, WIDTH - x - MARGIN, 13]);
                count += 2;
                y += 18;
            }
            Field::Check(label, id, _) => {
                let style = WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32;
                let place = [MARGIN, y, WIDTH - 2 * MARGIN, 11];
                controls.item(BUTTON, style, *id, label, place);
                count += 1;
                y += 14;
            }
        }
    }
    let place = [MARGIN, y, WIDTH - 2 * MARGIN, 18];
    controls.item(STATIC, NO_PREFIX, MESSAGE, "", place);
    y += 22;
    let all: Vec<_> = buttons
        .iter()
        .copied()
        .chain([(CANCEL, "Cancelar")])
        .collect();
    // Tres botones por fila.
    for (i, (id, label)) in all.iter().enumerate() {
        let (column, row) = ((i % 3) as i16, (i / 3) as i16);
        let kind = if i == 0 {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        };
        let place = [MARGIN + column * 83, y + row * 18, 80, 14];
        controls.item(BUTTON, WS_TABSTOP.0 | kind as u32, *id, label, place);
    }
    count += 1 + all.len() as u16;
    y += all.len().div_ceil(3) as i16 * 18 + MARGIN - 4;

    let mut whole = Template(Vec::new());
    let style = WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0;
    whole.long(style | (DS_MODALFRAME | DS_SETFONT | DS_FIXEDSYS | DS_CENTER) as u32);
    whole.long(0);
    whole.0.extend([count, 0, 0, WIDTH as u16, y as u16, 0, 0]);
    whole.text(title);
    whole.0.push(9);
    whole.text("Segoe UI");
    if whole.0.len() % 2 == 1 {
        whole.0.push(0);
    }
    whole.0.extend(controls.0);
    whole.0.push(0);
    // En u32 para garantizar la alineación que exige Windows.
    let (pairs, _) = whole.0.as_chunks::<2>();
    pairs
        .iter()
        .map(|&[low, high]| u32::from(low) | u32::from(high) << 16)
        .collect()
}

/// Diálogo abierto, para leer sus campos y dar mensajes.
pub struct Form(HWND);

impl Form {
    pub fn hwnd(&self) -> HWND {
        self.0
    }

    pub fn text(&self, id: u16) -> Vec<u16> {
        // SAFETY: el búfer tiene sitio para el texto y el cero final.
        unsafe {
            let Ok(field) = GetDlgItem(Some(self.0), id.into()) else {
                return Vec::new();
            };
            let mut buffer = vec![0; GetWindowTextLengthW(field) as usize + 1];
            let length = GetWindowTextW(field, &mut buffer);
            buffer.truncate(length as usize);
            buffer
        }
    }

    pub fn is_checked(&self, id: u16) -> bool {
        // SAFETY: consulta sin efectos.
        unsafe { IsDlgButtonChecked(self.0, id.into()) == BST_CHECKED.0 }
    }

    /// Muestra el mensaje en el diálogo y lo anuncia sin mover el foco.
    pub fn say(&self, text: &str) {
        self.set_text(MESSAGE, text);
        Announcer::new(self.0).say(text);
    }

    fn set_text(&self, id: u16, text: &str) {
        // SAFETY: la cadena vive durante la llamada.
        let _ = unsafe { SetDlgItemTextW(self.0, id.into(), &HSTRING::from(text)) };
    }
}

struct Session<'a> {
    fields: &'a [Field<'a>],
    /// Recibe el botón pulsado y devuelve si el diálogo debe cerrarse.
    on_button: &'a dyn Fn(&Form, u16) -> bool,
}

thread_local! {
    /// Diálogo abierto y sus atajos, para `translate_keys`.
    static KEYS: Cell<(HWND, HACCEL)> = const { Cell::new((HWND(null_mut()), HACCEL(null_mut()))) };
}

/// Atajos propios de un diálogo mientras está abierto.
struct Keys(Option<(HHOOK, HACCEL)>);

impl Keys {
    fn install(keys: &[ACCEL]) -> Result<Self> {
        if keys.is_empty() {
            return Ok(Self(None));
        }
        // SAFETY: el filtro solo afecta a este hilo y se retira en `drop`.
        unsafe {
            let table = CreateAcceleratorTableW(keys)?;
            KEYS.set((HWND::default(), table));
            let thread = GetCurrentThreadId();
            let hook = SetWindowsHookExW(WH_MSGFILTER, Some(translate_keys), None, thread)?;
            Ok(Self(Some((hook, table))))
        }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        if let Some((hook, table)) = self.0.take() {
            KEYS.take();
            // SAFETY: creados en `install`.
            unsafe {
                let _ = UnhookWindowsHookEx(hook);
                let _ = DestroyAcceleratorTable(table);
            }
        }
    }
}

/// Windows lo llama con cada mensaje de un diálogo antes de que este lo use.
unsafe extern "system" fn translate_keys(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let (dialog, table) = KEYS.get();
    // SAFETY: con este código, lParam apunta a un mensaje válido.
    unsafe {
        if code == MSGF_DIALOGBOX as i32 && !dialog.is_invalid() {
            let message = &*(lparam.0 as *const MSG);
            // Una pregunta abierta encima no recibe estos atajos.
            if IsChild(dialog, message.hwnd).as_bool()
                && TranslateAcceleratorW(dialog, table, message) != 0
            {
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// Muestra el diálogo hasta que `on_button` lo cierra o la persona cancela.
pub fn show(
    owner: HWND,
    title: &str,
    fields: &[Field],
    buttons: &[(u16, &str)],
    keys: &[ACCEL],
    on_button: &dyn Fn(&Form, u16) -> bool,
) -> Result<()> {
    let template = template(title, fields, buttons);
    let session = Session { fields, on_button };
    let _keys = Keys::install(keys)?;
    // SAFETY: la plantilla y la sesión viven hasta que se cierra el diálogo.
    let result = unsafe {
        DialogBoxIndirectParamW(
            Some(GetModuleHandleW(None)?.into()),
            template.as_ptr().cast(),
            Some(owner),
            Some(procedure),
            LPARAM(&raw const session as isize),
        )
    };
    if result == -1 {
        return Err(windows::core::Error::from_thread());
    }
    Ok(())
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    // SAFETY: el puntero es nulo o apunta a la sesión que `show` mantiene viva.
    unsafe {
        if message == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam.0);
        }
        let session = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Session;
        let Some(session) = session.as_ref() else {
            return 0;
        };
        let form = Form(hwnd);
        match message {
            WM_INITDIALOG => {
                KEYS.set((hwnd, KEYS.get().1));
                for field in session.fields {
                    match field {
                        Field::Text(_, id, value) => form.set_text(*id, value),
                        Field::Check(_, id, value) => {
                            let state = if *value {
                                BST_CHECKED
                            } else {
                                Default::default()
                            };
                            let _ = CheckDlgButton(hwnd, (*id).into(), state);
                        }
                    }
                }
                // Windows enfoca el primer campo y selecciona su contenido.
                1
            }
            // Un atajo: se pulsa su botón cuando termine de tratarse la tecla.
            WM_COMMAND if wparam.0 >> 16 == 1 && lparam.0 == 0 => {
                let button = WPARAM(wparam.0 & 0xFFFF);
                let _ = PostMessageW(Some(hwnd), WM_COMMAND, button, LPARAM(0));
                1
            }
            WM_COMMAND if (wparam.0 >> 16) as u32 == BN_CLICKED => {
                let id = wparam.0 as u16;
                let is_field = session
                    .fields
                    .iter()
                    .any(|f| matches!(f, Field::Check(_, check, _) if *check == id));
                if !is_field && (id == CANCEL || (session.on_button)(&form, id)) {
                    let _ = EndDialog(hwnd, 0);
                }
                1
            }
            _ => 0,
        }
    }
}
