//! Envoltorio de RichEdit 4.1 (`RICHEDIT50W`) como editor de texto plano.
//!
//! No se cambia la clase ni el proveedor accesible del control: NVDA reconoce
//! `RICHEDIT50W` y lo lee mediante su Text Object Model.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use windows::Win32::Foundation::{
    COLORREF, E_NOINTERFACE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DEFAULT_CHARSET, DeleteObject, EnumFontFamiliesExW, FIXED_PITCH, GetDC,
    GetTextExtentPoint32W, LOGFONTW, ReleaseDC, SelectObject, TEXTMETRICW,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_UNICODETEXT, RevokeDragDrop};
use windows::Win32::UI::Controls::RichEdit::*;
use windows::Win32::UI::Controls::{
    EM_CANUNDO, EM_EMPTYUNDOBUFFER, EM_GETFIRSTVISIBLELINE, EM_LINEINDEX, EM_LINESCROLL,
    EM_SCROLLCARET, EM_SETREADONLY, EM_UNDO,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_INSERT,
    VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, HSTRING, IUnknown, Interface, Result, w};

use crate::app::command;
use crate::document::{CR, normalize};
use crate::folds::{Folds, Move};
use crate::highlight::Span;
use crate::lines::Edit;

const EM_SETEDITSTYLEEX: u32 = WM_USER + 275;
const UTF16_CODEPAGE: u32 = 1200;
const UNDO_LIMIT: usize = 10_000;
pub(crate) const FONT_POINTS: i32 = 11;

pub struct Editor {
    hwnd: HWND,
    document: ITextDocument,
    /// Color del texto sin resaltar; `None` es el de Windows.
    foreground: Cell<Option<u32>>,
    folds: Rc<Folds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub start: usize,
    pub end: usize,
}

/// El control alteró el texto al cargarlo, así que guardarlo no sería fiel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextAltered;

impl Editor {
    pub fn create(parent: HWND, id: u16) -> Result<Self> {
        // SAFETY: llamadas del hilo de interfaz con punteros válidos durante
        // cada llamada. La biblioteca queda cargada hasta terminar el proceso.
        unsafe {
            LoadLibraryW(w!("Msftedit.dll"))?;
            let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WS_HSCROLL;
            let edit_style = ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL | ES_NOHIDESEL;
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                MSFTEDIT_CLASS,
                w!(""),
                style | WINDOW_STYLE(edit_style as u32),
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(id as usize as *mut _)),
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let document = text_document(hwnd)?;
            let editor = Self {
                hwnd,
                folds: Rc::new(Folds::new(hwnd, document.clone())),
                document,
                foreground: Cell::new(None),
            };
            editor.configure();
            Ok(editor)
        }
    }

    fn configure(&self) {
        self.send(EM_EXLIMITTEXT, 0, 0x7FFF_FFFE);
        self.send(EM_SETUNDOLIMIT, UNDO_LIMIT, 0);
        // Ancho de línea ilimitado: una línea en pantalla es una línea lógica.
        self.send(EM_SETTARGETDEVICE, 0, 1);
        // Sin corrección, predicción ni cambios automáticos de teclado.
        let options = self.send(EM_GETLANGOPTIONS, 0, 0) as u32
            & !(IMF_SPELLCHECKING | IMF_TKBPREDICTION | IMF_AUTOKEYBOARD | IMF_AUTOFONTSIZEADJUST);
        self.send(EM_SETLANGOPTIONS, 0, options as isize);
        let plain = (SES_EX_NOTABLE | SES_EX_NOMATH) as usize;
        self.send(EM_SETEDITSTYLEEX, plain, plain as isize);
        self.set_font();
        self.enable_events();
        // SAFETY: la ventana es de este hilo y la función vive todo el proceso.
        unsafe {
            // Arrastrar texto podría insertar formato u objetos.
            let _ = RevokeDragDrop(self.hwnd);
            let _ = SetWindowSubclass(
                self.hwnd,
                Some(plain_text_keys),
                1,
                // La ventana tiene su propia referencia hasta WM_NCDESTROY.
                Rc::into_raw(self.folds.clone()) as usize,
            );
        }
    }

    fn set_font(&self) {
        let mut format = CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_FACE | CFM_SIZE | CFM_CHARSET | CFM_COLOR,
            dwEffects: CFE_AUTOCOLOR,
            yHeight: FONT_POINTS * 20,
            crTextColor: COLORREF(0),
            bCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        for (slot, unit) in format.szFaceName.iter_mut().zip("Consolas".encode_utf16()) {
            *slot = unit;
        }
        self.send(
            EM_SETCHARFORMAT,
            SCF_DEFAULT as usize,
            &raw const format as isize,
        );
    }

    /// Cambia la letra sin tocar colores ni historial.
    pub fn set_font_name(&self, name: &str) {
        let mut format = CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_FACE | CFM_CHARSET,
            bCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        let room = format.szFaceName.len() - 1;
        for (slot, unit) in format.szFaceName[..room]
            .iter_mut()
            .zip(name.encode_utf16())
        {
            *slot = unit;
        }
        self.format_all(&format);
    }

    fn format_all(&self, format: &CHARFORMATW) {
        let format = &raw const *format as isize;
        // Sin la pausa, el formato por defecto añade un paso a Deshacer.
        if let Ok(_paused) = self.paint() {
            self.send(EM_SETCHARFORMAT, SCF_DEFAULT as usize, format);
            self.send(EM_SETCHARFORMAT, SCF_ALL as usize, format);
        }
    }

    /// Colores del texto sin resaltar y del fondo; `None` usa los de Windows.
    pub fn set_colors(&self, colors: Option<(u32, u32)>) {
        self.foreground.set(colors.map(|c| c.0));
        let (system, background) = colors.map_or((1, 0), |c| (0, c.1));
        self.send(EM_SETBKGNDCOLOR, system, background as isize);
        self.format_all(&CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_COLOR,
            dwEffects: if colors.is_none() {
                CFE_AUTOCOLOR
            } else {
                Default::default()
            },
            crTextColor: COLORREF(colors.map_or(0, |c| c.0)),
            ..Default::default()
        });
    }

    /// Tamaño de letra en puntos, como ampliación: no cambia el formato.
    pub fn set_font_size(&self, points: u32) {
        self.send(EM_SETZOOM, points as usize, FONT_POINTS as isize);
    }

    /// Ancho del tabulador en columnas de la letra indicada.
    pub fn set_tab_width(&self, columns: u32, font: &str) {
        let points = columns as f32 * FONT_POINTS as f32 * digit_ratio(font);
        if let Ok(_paused) = self.paint() {
            // SAFETY: objeto COM del hilo de interfaz.
            let _ = unsafe { self.document.SetDefaultTabStop(points) };
        }
    }

    /// Parte en varias filas las líneas que no caben en la ventana.
    pub fn set_wrap(&self, wrap: bool) {
        self.send(EM_SETTARGETDEVICE, 0, isize::from(!wrap));
    }

    fn enable_events(&self) {
        enable_events(self.hwnd);
    }

    fn send(&self, message: u32, wparam: usize, lparam: isize) -> isize {
        // SAFETY: cada llamada pasa punteros a datos vivos durante el envío.
        unsafe {
            SendMessageW(
                self.hwnd,
                message,
                Some(WPARAM(wparam)),
                Some(LPARAM(lparam)),
            )
        }
        .0
    }

    /// Destruye el control. Después solo queda soltar este valor.
    pub fn destroy(&self) {
        // SAFETY: ventana creada por este mismo hilo.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Sustituye todo el contenido y vacía el historial de deshacer.
    pub fn load(&self, text: &[u16]) -> std::result::Result<(), TextAltered> {
        let mut source = text;
        self.send(EM_SETEVENTMASK, 0, 0);
        let mut stream = EDITSTREAM {
            dwCookie: &raw mut source as usize,
            dwError: 0,
            pfnCallback: Some(feed),
        };
        self.send(
            EM_STREAMIN,
            (SF_TEXT | SF_UNICODE) as usize,
            &raw mut stream as isize,
        );
        self.send(EM_EMPTYUNDOBUFFER, 0, 0);
        self.select(Selection { start: 0, end: 0 });
        self.enable_events();
        if self.text() == text {
            Ok(())
        } else {
            Err(TextAltered)
        }
    }

    pub fn len(&self) -> usize {
        let query = GETTEXTLENGTHEX {
            flags: GTL_PRECISE | GTL_NUMCHARS,
            codepage: UTF16_CODEPAGE,
        };
        self.send(EM_GETTEXTLENGTHEX, &raw const query as usize, 0)
            .max(0) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Texto completo; cada salto de línea es un solo CR.
    pub fn text(&self) -> Vec<u16> {
        let mut buffer = vec![0u16; self.len() + 1];
        let query = GETTEXTEX {
            cb: (buffer.len() * 2) as u32,
            flags: GT_DEFAULT,
            codepage: UTF16_CODEPAGE,
            ..Default::default()
        };
        let copied = self.send(
            EM_GETTEXTEX,
            &raw const query as usize,
            buffer.as_mut_ptr() as isize,
        );
        buffer.truncate(copied.max(0) as usize);
        buffer
    }

    pub fn text_range(&self, start: usize, end: usize) -> Vec<u16> {
        // SAFETY: objeto COM del hilo de interfaz.
        unsafe { self.document.Range(start as i32, end as i32) }
            .and_then(|range| unsafe { range.GetText() })
            .map(|text| text.to_vec())
            .unwrap_or_default()
    }

    pub fn selection(&self) -> Selection {
        let mut range = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &raw mut range as isize);
        Selection {
            start: range.cpMin.max(0) as usize,
            end: range.cpMax.max(0) as usize,
        }
    }

    /// Si queda dentro de un bloque contraído, lo expande.
    pub fn select(&self, selection: Selection) {
        self.folds
            .reveal(selection.start as i32, selection.end as i32);
        let range = CHARRANGE {
            cpMin: selection.start as i32,
            cpMax: selection.end as i32,
        };
        self.send(EM_EXSETSEL, 0, &raw const range as isize);
    }

    /// Selecciona y desplaza la vista hasta el cursor.
    pub fn show(&self, selection: Selection) {
        self.select(selection);
        self.send(EM_SCROLLCARET, 0, 0);
    }

    /// Desplaza la vista sin mover el cursor.
    pub fn scroll_lines(&self, lines: isize) {
        self.send(EM_LINESCROLL, 0, lines);
        // Las líneas contraídas apenas ocupan: se pasan todas a la vez.
        while let Some(rest) = self.folded_rows(lines > 0) {
            let before = self.send(EM_GETFIRSTVISIBLELINE, 0, 0);
            self.send(EM_LINESCROLL, 0, rest);
            if self.send(EM_GETFIRSTVISIBLELINE, 0, 0) == before {
                break;
            }
        }
    }

    /// Filas que faltan para sacar de lo alto de la vista un bloque contraído.
    fn folded_rows(&self, down: bool) -> Option<isize> {
        if self.folds.is_empty() {
            return None;
        }
        let row = self.send(EM_GETFIRSTVISIBLELINE, 0, 0);
        let top = self.send(EM_LINEINDEX, row as usize, 0) as i32;
        let (start, end) = self.folds.around(top)?;
        let target = if down { end } else { start - 1 };
        Some(self.send(EM_EXLINEFROMCHAR, 0, target as isize) - row)
    }

    /// Contrae líneas enteras. La anterior queda como cabecera.
    pub fn fold(&self, lines: Range<usize>) -> Result<()> {
        self.folds.fold(lines.start as i32, lines.end as i32)?;
        self.send(EM_SCROLLCARET, 0, 0);
        Ok(())
    }

    /// Expande el bloque cuya cabecera es la línea de la posición.
    pub fn unfold(&self, position: usize) {
        if let Some(span) = self.folds.below(position as i32) {
            self.folds.unfold(|start, end| (start, end) == span);
            self.send(EM_SCROLLCARET, 0, 0);
        }
    }

    /// Líneas contraídas bajo la línea de la posición.
    pub fn folded_lines(&self, position: usize) -> Option<usize> {
        let (start, end) = self.folds.below(position as i32)?;
        let last = (end - 1).max(start) as usize;
        Some(self.line_of(last) - self.line_of(start as usize) + 1)
    }

    /// La posición está dentro de un bloque contraído.
    pub fn is_folded(&self, position: usize) -> bool {
        self.folds.contains(position as i32)
    }

    /// Aplica una sustitución como una sola acción de deshacer.
    pub fn apply(&self, edit: &Edit) -> Result<()> {
        self.folds.before_edit(edit.start as i32, edit.end as i32);
        // SAFETY: objetos COM del hilo de interfaz.
        unsafe {
            self.document
                .Range(edit.start as i32, edit.end as i32)?
                .SetText(&BSTR::from_wide(&edit.text))?;
        }
        self.folds.after_edit();
        self.show(edit.selection);
        Ok(())
    }

    // Las líneas se cuentan como párrafos: el control parte en varias filas las
    // líneas de muchos miles de caracteres, aunque el ajuste esté desactivado.

    pub fn line_count(&self) -> usize {
        self.line_of(self.len()) + 1
    }

    /// Línea lógica, desde 0, que contiene la posición.
    pub fn line_of(&self, position: usize) -> usize {
        // SAFETY: objeto COM del hilo de interfaz.
        unsafe {
            self.document
                .Range(position as i32, position as i32)
                .and_then(|range| range.GetIndex(tomParagraph.0))
        }
        .map_or(0, |index| (index - 1).max(0) as usize)
    }

    /// Principio de la línea lógica que contiene la posición.
    pub fn line_start(&self, position: usize) -> usize {
        // SAFETY: objeto COM del hilo de interfaz.
        unsafe {
            let range = self.document.Range(position as i32, position as i32);
            range.and_then(|range| {
                range.StartOf(tomParagraph.0, tomMove.0)?;
                range.GetStart()
            })
        }
        .map_or(position, |start| start.max(0) as usize)
    }

    pub fn first_visible_line(&self) -> usize {
        self.send(EM_GETFIRSTVISIBLELINE, 0, 0).max(0) as usize
    }

    pub fn scroll_position(&self) -> (i32, i32) {
        let mut point = POINT::default();
        self.send(EM_GETSCROLLPOS, 0, &raw mut point as isize);
        (point.x, point.y)
    }

    /// Inserta texto plano sobre la selección, como una sola acción de deshacer.
    pub fn insert(&self, text: &[u16]) {
        insert_plain(self.hwnd, &self.folds, text);
    }

    pub fn paste(&self) {
        paste_plain(self.hwnd, &self.folds);
    }

    pub fn copy(&self) {
        self.send(WM_COPY, 0, 0);
    }

    pub fn cut(&self) {
        self.send(WM_CUT, 0, 0);
    }

    pub fn undo(&self) -> bool {
        let done = self.send(EM_UNDO, 0, 0) != 0;
        self.after_history();
        done
    }

    pub fn redo(&self) -> bool {
        let done = self.send(EM_REDO, 0, 0) != 0;
        self.after_history();
        done
    }

    fn after_history(&self) {
        self.folds.after_edit();
        self.folds.leave(i32::MAX, Move::Other);
    }

    pub fn can_undo(&self) -> bool {
        self.send(EM_CANUNDO, 0, 0) != 0
    }

    pub fn can_redo(&self) -> bool {
        self.send(EM_CANREDO, 0, 0) != 0
    }

    pub fn set_read_only(&self, read_only: bool) {
        self.send(EM_SETREADONLY, usize::from(read_only), 0);
    }

    /// Cambia solo colores mediante rangos independientes: no mueve la
    /// selección ni el desplazamiento y no entra en el historial de deshacer.
    pub fn paint(&self) -> Result<Painter<'_>> {
        // SAFETY: objetos COM del hilo de interfaz.
        unsafe {
            Ok(Painter {
                editor: self,
                range: self.document.Range(0, 0)?,
                _pause: Pause::new(self.hwnd, &self.document)?,
            })
        }
    }
}

/// Mientras existe, la pantalla y el historial de deshacer están en pausa.
pub struct Painter<'a> {
    editor: &'a Editor,
    range: ITextRange,
    _pause: Pause,
}

/// Pausa de la pantalla, de los avisos y del historial de deshacer.
pub(crate) struct Pause {
    hwnd: HWND,
    document: ITextDocument,
}

impl Pause {
    pub fn new(hwnd: HWND, document: &ITextDocument) -> Result<Self> {
        // SAFETY: objetos COM y ventana del hilo de interfaz.
        unsafe {
            SendMessageW(hwnd, EM_SETEVENTMASK, None, None);
            let _ = document.Undo(tomSuspend.0);
            let _ = document.Freeze();
        }
        Ok(Self {
            hwnd,
            document: document.clone(),
        })
    }
}

impl Painter<'_> {
    pub fn reset(&self, start: usize, end: usize) -> Result<()> {
        let plain = self.editor.foreground.get();
        self.color(start, end, plain.map_or(tomAutoColor.0, |c| c as i32))
    }

    pub fn span(&self, span: &Span) -> Result<()> {
        self.color(span.start, span.end, span.color as i32)
    }

    fn color(&self, start: usize, end: usize, color: i32) -> Result<()> {
        if start == end {
            return Ok(());
        }
        // SAFETY: objetos COM del hilo de interfaz.
        unsafe {
            self.range.SetRange(start as i32, end as i32)?;
            self.range.GetFont()?.SetForeColor(color)
        }
    }
}

impl Drop for Pause {
    fn drop(&mut self) {
        // SAFETY: deshace las dos pausas de `new`.
        unsafe {
            let _ = self.document.Unfreeze();
            let _ = self.document.Undo(tomResume.0);
        }
        enable_events(self.hwnd);
    }
}

fn enable_events(hwnd: HWND) {
    let events = LPARAM((ENM_CHANGE | ENM_SELCHANGE) as isize);
    // SAFETY: mensaje sin punteros a una ventana propia.
    unsafe { SendMessageW(hwnd, EM_SETEVENTMASK, None, Some(events)) };
}

/// Entrega el texto a EM_STREAMIN. `cookie` apunta al trozo pendiente.
unsafe extern "system" fn feed(cookie: usize, buffer: *mut u8, size: i32, done: *mut i32) -> u32 {
    // SAFETY: `load` mantiene vivo el trozo pendiente mientras dura el mensaje
    // y RichEdit ofrece `size` bytes en `buffer`.
    unsafe {
        let pending = &mut *(cookie as *mut &[u16]);
        let count = pending.len().min(size.max(0) as usize / 2);
        std::ptr::copy_nonoverlapping(pending.as_ptr().cast::<u8>(), buffer, count * 2);
        *pending = &pending[count..];
        *done = (count * 2) as i32;
    }
    0
}

/// Modelo de texto del control, el mismo que consulta NVDA.
fn text_document(hwnd: HWND) -> Result<ITextDocument> {
    let mut ole: Option<IUnknown> = None;
    // SAFETY: el control escribe una interfaz con su referencia ya contada.
    unsafe {
        SendMessageW(
            hwnd,
            EM_GETOLEINTERFACE,
            None,
            Some(LPARAM(&raw mut ole as isize)),
        );
    }
    ole.ok_or_else(|| E_NOINTERFACE.into())
        .and_then(|ole| ole.cast())
}

/// Sustituye la selección. No se usa EM_REPLACESEL porque interpreta como
/// formato el texto que empieza por `{\\rtf`.
fn insert_plain(hwnd: HWND, folds: &Folds, text: &[u16]) {
    folds.before_replacing_selection();
    let mut text = normalize(text);
    // RichEdit no puede conservar estos separadores; se vuelven saltos normales.
    for unit in &mut text {
        if matches!(*unit, 0x2028 | 0x2029) {
            *unit = CR;
        }
    }
    let Ok(document) = text_document(hwnd) else {
        return;
    };
    // SAFETY: objetos COM del hilo de interfaz.
    unsafe {
        if let Ok(selection) = document.GetSelection()
            && selection.SetText(&BSTR::from_wide(&text)).is_ok()
        {
            let _ = selection.Collapse(tomEnd.0);
            let _ = selection.ScrollIntoView(tomEnd.0);
        }
    }
    folds.after_edit();
}

fn paste_plain(hwnd: HWND, folds: &Folds) {
    // SAFETY: el portapapeles se cierra siempre y el bloque se lee dentro de su
    // tamaño real mientras está bloqueado.
    let text = unsafe {
        if IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT.0)).is_err()
            || OpenClipboard(Some(hwnd)).is_err()
        {
            return;
        }
        let text = GetClipboardData(u32::from(CF_UNICODETEXT.0))
            .ok()
            .and_then(|handle| {
                let memory = HGLOBAL(handle.0);
                let data = GlobalLock(memory).cast::<u16>();
                if data.is_null() {
                    return None;
                }
                let units = std::slice::from_raw_parts(data, GlobalSize(memory) / 2);
                let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
                let copy = units[..end].to_vec();
                let _ = GlobalUnlock(memory);
                Some(copy)
            });
        let _ = CloseClipboard();
        text
    };
    if let Some(text) = text {
        // SAFETY: consulta sin efectos sobre una ventana propia.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
        if style & ES_READONLY == 0 {
            insert_plain(hwnd, folds, &text);
        }
    }
}

/// Principio de la línea lógica y espacios o tabuladores con los que empieza
/// la línea de `position`, sin pasar de `limit`.
fn leading_whitespace(
    document: &ITextDocument,
    position: i32,
    limit: i32,
) -> Result<(i32, Vec<u16>)> {
    // SAFETY: objetos COM del hilo de interfaz.
    unsafe {
        let range = document.Range(position, position)?;
        range.StartOf(tomParagraph.0, tomMove.0)?;
        let start = range.GetStart()?;
        range.SetRange(start, limit)?;
        let mut lead = range.GetText()?.to_vec();
        let end = lead.iter().position(|u| !is_blank(*u));
        lead.truncate(end.unwrap_or(lead.len()));
        Ok((start, lead))
    }
}

fn is_blank(unit: u16) -> bool {
    unit == u16::from(b' ') || unit == u16::from(b'\t')
}

/// Salto de línea que repite la sangría de la línea actual.
fn new_line(hwnd: HWND, folds: &Folds) {
    // SAFETY: consulta sin efectos sobre una ventana propia.
    if unsafe { GetWindowLongW(hwnd, GWL_STYLE) } & ES_READONLY != 0 {
        return;
    }
    let lead = text_document(hwnd)
        // SAFETY: objetos COM del hilo de interfaz.
        .and_then(|document| unsafe {
            let caret = document.GetSelection()?.GetStart()?;
            leading_whitespace(&document, caret, caret)
        })
        .map_or_else(|_| Vec::new(), |(_, lead)| lead);
    insert_plain(hwnd, folds, &[&[CR], lead.as_slice()].concat());
}

/// Extremo fijo y extremo que se mueve de la selección.
pub(crate) fn selection_ends(selection: &ITextSelection) -> Result<(i32, i32)> {
    // SAFETY: objeto COM del hilo de interfaz.
    unsafe {
        let (low, high) = (selection.GetStart()?, selection.GetEnd()?);
        let start_active = selection.GetFlags()? & tomSelStartActive.0 != 0;
        Ok(if start_active {
            (high, low)
        } else {
            (low, high)
        })
    }
}

/// Mayús+Fin sin el salto de línea, que RichEdit sí incluiría y acabaría en
/// lo copiado. Devuelve `false` si algo falla y debe actuar el control.
fn select_to_line_end(hwnd: HWND) -> bool {
    let select = || -> Result<()> {
        let document = text_document(hwnd)?;
        // SAFETY: objetos COM del hilo de interfaz.
        unsafe {
            let selection = document.GetSelection()?;
            let (anchor, caret) = selection_ends(&selection)?;
            let line = document.Range(caret, caret)?;
            line.Expand(tomParagraph.0)?;
            let ends_in_break = line.GetText()?.last() == Some(&CR);
            let end = line.GetEnd()? - i32::from(ends_in_break);
            selection.SetRange(anchor, end)?;
            selection.ScrollIntoView(tomEnd.0)
        }
    };
    select().is_ok()
}

/// Inicio va al primer carácter escrito y, si ya está ahí, al principio de la
/// línea. Devuelve `false` si no hay sangría y basta el comportamiento nativo.
fn smart_home(hwnd: HWND, extend: bool) -> bool {
    let jump = || -> Result<bool> {
        let document = text_document(hwnd)?;
        // SAFETY: objetos COM del hilo de interfaz.
        unsafe {
            let selection = document.GetSelection()?;
            let (anchor, caret) = selection_ends(&selection)?;
            let line = document.Range(caret, caret)?;
            line.Expand(tomParagraph.0)?;
            let (start, lead) = leading_whitespace(&document, caret, line.GetEnd()?)?;
            let text = start + lead.len() as i32;
            line.SetRange(text, text + 1)?;
            let next = line.GetText()?.to_vec();
            // Una línea con solo espacios no tiene primer carácter escrito.
            if lead.is_empty() || next.first().is_none_or(|&u| u == CR) {
                return Ok(false);
            }
            let target = if caret == text { start } else { text };
            selection.SetRange(if extend { anchor } else { target }, target)?;
            selection.ScrollIntoView(tomStart.0)?;
        }
        Ok(true)
    };
    jump().unwrap_or(false)
}

/// Letras de ancho fijo instaladas, en orden alfabético.
pub fn fixed_fonts() -> Vec<String> {
    unsafe extern "system" fn collect(
        font: *const LOGFONTW,
        _metrics: *const TEXTMETRICW,
        _kind: u32,
        list: LPARAM,
    ) -> i32 {
        // SAFETY: Windows entrega una letra válida y `list` es la lista de abajo.
        unsafe {
            let font = &*font;
            let end = font.lfFaceName.iter().position(|&u| u == 0);
            let name = String::from_utf16_lossy(&font.lfFaceName[..end.unwrap_or(32)]);
            // Las que empiezan por arroba son para escritura vertical.
            if font.lfPitchAndFamily & 3 == FIXED_PITCH.0 && !name.starts_with('@') {
                (*(list.0 as *mut Vec<String>)).push(name);
            }
        }
        1
    }
    let mut fonts: Vec<String> = Vec::new();
    let every = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    // SAFETY: la lista vive durante la llamada.
    unsafe {
        let screen = GetDC(None);
        let list = LPARAM(&raw mut fonts as isize);
        EnumFontFamiliesExW(screen, &every, Some(collect), list, 0);
        ReleaseDC(None, screen);
    }
    fonts.sort_by_key(|f| f.to_lowercase());
    fonts.dedup();
    fonts
}

/// Ancho de un dígito respecto al tamaño de la letra.
fn digit_ratio(font: &str) -> f32 {
    const EM: i32 = 1000;
    let mut size = SIZE::default();
    // SAFETY: se restaura el objeto anterior antes de borrar la letra.
    unsafe {
        let screen = GetDC(None);
        let font = CreateFontW(
            -EM,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            Default::default(),
            Default::default(),
            Default::default(),
            0,
            &HSTRING::from(font),
        );
        let previous = SelectObject(screen, font.into());
        let _ = GetTextExtentPoint32W(screen, &[u16::from(b'0')], &mut size);
        SelectObject(screen, previous);
        let _ = DeleteObject(font.into());
        ReleaseDC(None, screen);
    }
    if size.cx > 0 {
        size.cx as f32 / EM as f32
    } else {
        0.55
    }
}

/// Mayús+Tab reduce la sangría y Tab la aumenta si hay varias líneas
/// seleccionadas. En otro caso la ventana principal decide entre tabulador y
/// espacios; si no responde, el control inserta un tabulador.
fn tab(hwnd: HWND) -> bool {
    let id = if is_down(VK_SHIFT) {
        command::OUTDENT
    } else if selects_a_break(hwnd) {
        command::INDENT
    } else {
        command::INSERT_TAB
    };
    // La parte alta en 1 indica que la orden viene del teclado, no de un menú.
    let wparam = WPARAM(usize::from(id) | 1 << 16);
    // SAFETY: la ventana principal atiende la orden en este mismo hilo.
    unsafe {
        let answer = GetParent(hwnd).map_or(LRESULT(0), |p| {
            SendMessageW(p, WM_COMMAND, Some(wparam), None)
        });
        id != command::INSERT_TAB || answer.0 == 1
    }
}

fn selects_a_break(hwnd: HWND) -> bool {
    text_document(hwnd)
        // SAFETY: objetos COM del hilo de interfaz.
        .and_then(|document| unsafe { document.GetSelection()?.GetText() })
        .is_ok_and(|text| text.contains(&CR))
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: consulta sin efectos.
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

/// Impide que los atajos propios de RichEdit alteren un archivo de código:
/// formato, sobrescritura, saltos de línea blandos y pegado con formato.
unsafe extern "system" fn plain_text_keys(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        // SAFETY: es la referencia que se entregó al instalar esta función y ya
        // no llegan más mensajes.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(plain_text_keys), id);
            drop(Rc::from_raw(data as *const Folds));
            return DefSubclassProc(hwnd, message, wparam, lparam);
        }
    }
    // SAFETY: la referencia vive hasta WM_NCDESTROY.
    let folds = unsafe { &*(data as *const Folds) };
    let handled = match message {
        WM_PASTE => {
            paste_plain(hwnd, folds);
            true
        }
        WM_CUT => {
            folds.before_replacing_selection();
            false
        }
        WM_KEYDOWN => {
            let key = VIRTUAL_KEY(wparam.0 as u16);
            let (ctrl, shift, alt) = (is_down(VK_CONTROL), is_down(VK_SHIFT), is_down(VK_MENU));
            // AltGr llega como Ctrl+Alt y escribe signos como { } [ ] \ @.
            if ctrl && !alt && matches!(key, VK_DELETE | VK_BACK) {
                folds.before_deleting(key == VK_DELETE, true)
            } else if ctrl && !alt {
                !matches!(
                    key,
                    VK_LEFT
                        | VK_RIGHT
                        | VK_UP
                        | VK_DOWN
                        | VK_HOME
                        | VK_END
                        | VK_PRIOR
                        | VK_NEXT
                        | VK_INSERT
                        | VK_CONTROL
                        | VK_SHIFT
                )
            } else if key == VK_INSERT {
                // Insert es tecla de NVDA; no debe activar la sobrescritura.
                if shift {
                    paste_plain(hwnd, folds);
                }
                true
            } else if key == VK_RETURN && !alt {
                // Con o sin Mayús: RichEdit pondría un tabulador vertical.
                new_line(hwnd, folds);
                true
            } else if !alt && matches!(key, VK_DELETE | VK_BACK) {
                folds.before_deleting(key == VK_DELETE, false)
            } else {
                !alt && ((key == VK_HOME && smart_home(hwnd, shift))
                    || (key == VK_END && shift && select_to_line_end(hwnd)))
            }
        }
        WM_CHAR => match wparam.0 as u32 {
            // Intro ya se atendió en WM_KEYDOWN.
            0x08 => false,
            0x09 => tab(hwnd),
            code if code < 0x20 || code == 0x7F => true,
            _ => {
                folds.before_replacing_selection();
                false
            }
        },
        // Alt+X convertiría un código hexadecimal en carácter.
        WM_SYSKEYDOWN => wparam.0 == usize::from(b'X'),
        _ => false,
    };
    if handled {
        return LRESULT(0);
    }
    let moves = match (message, VIRTUAL_KEY(wparam.0 as u16)) {
        (WM_KEYDOWN, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) => Some(Move::Lines),
        (WM_KEYDOWN, VK_LEFT | VK_RIGHT | VK_HOME | VK_END) | (WM_LBUTTONUP, _) => {
            Some(Move::Other)
        }
        _ => None,
    };
    let moves = moves.filter(|_| !folds.is_empty());
    let before = moves.and_then(|_| folds.selection());
    // SAFETY: se reenvía el mensaje sin modificar.
    let answer = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if let (Some(how), Some((_, caret))) = (moves, before) {
        folds.leave(caret, how);
    } else if matches!(message, WM_CHAR | WM_KEYDOWN) {
        folds.after_typing();
    }
    answer
}

/// Rectángulo cliente de una ventana.
pub fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rect = RECT::default();
    // SAFETY: `rect` vive durante la llamada.
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    (rect.right, rect.bottom)
}
