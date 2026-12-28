//! Barra de pestañas nativa. NVDA y Narrador la leen sin trabajo adicional.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{DEFAULT_GUI_FONT, GetStockObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    TCIF_TEXT, TCITEMW, TCM_DELETEITEM, TCM_GETCURSEL, TCM_GETITEMRECT, TCM_INSERTITEMW,
    TCM_SETCURSEL, TCM_SETITEMW, WC_TABCONTROLW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_TAB};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR, Result, w};

use crate::app::command;

pub struct Tabs(HWND);

impl Tabs {
    pub fn create(parent: HWND, id: u16) -> Result<Self> {
        // SAFETY: creación en el hilo de interfaz.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_TABCONTROLW,
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(id as usize as *mut _)),
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let font = GetStockObject(DEFAULT_GUI_FONT);
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
            let _ = SetWindowSubclass(hwnd, Some(keys), 1, 0);
            Ok(Self(hwnd))
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.0
    }

    fn send(&self, message: u32, index: usize, lparam: isize) -> isize {
        // SAFETY: cada llamada pasa punteros a datos vivos durante el envío.
        unsafe { SendMessageW(self.0, message, Some(WPARAM(index)), Some(LPARAM(lparam))) }.0
    }

    fn put(&self, message: u32, index: usize, text: &str) {
        // En las etiquetas de las pestañas, & marca una letra de acceso.
        let text = HSTRING::from(text.replace('&', "&&"));
        let item = TCITEMW {
            mask: TCIF_TEXT,
            pszText: PWSTR(text.as_ptr().cast_mut()),
            ..Default::default()
        };
        self.send(message, index, &raw const item as isize);
    }

    pub fn insert(&self, index: usize, text: &str) {
        self.put(TCM_INSERTITEMW, index, text);
    }

    pub fn rename(&self, index: usize, text: &str) {
        self.put(TCM_SETITEMW, index, text);
    }

    pub fn remove(&self, index: usize) {
        self.send(TCM_DELETEITEM, index, 0);
    }

    pub fn select(&self, index: usize) {
        self.send(TCM_SETCURSEL, index, 0);
    }

    pub fn selected(&self) -> Option<usize> {
        usize::try_from(self.send(TCM_GETCURSEL, 0, 0)).ok()
    }

    /// Alto de la fila de pestañas.
    pub fn height(&self) -> i32 {
        let mut rect = RECT::default();
        self.send(TCM_GETITEMRECT, 0, &raw mut rect as isize);
        rect.bottom + 2
    }
}

/// Intro, Escape y Tab llevan de la barra al texto.
unsafe extern "system" fn keys(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let leaves = [VK_RETURN, VK_ESCAPE, VK_TAB]
        .iter()
        .any(|key| wparam.0 == usize::from(key.0));
    // SAFETY: la ventana principal es de este mismo hilo.
    unsafe {
        if message == WM_KEYDOWN && leaves {
            if let Ok(parent) = GetParent(hwnd) {
                let id = WPARAM(usize::from(command::FOCUS_EDITOR) | 1 << 16);
                SendMessageW(parent, WM_COMMAND, Some(id), None);
            }
            return LRESULT(0);
        }
        // Sin esto, esas teclas harían sonar un aviso.
        if message == WM_CHAR && leaves {
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}
