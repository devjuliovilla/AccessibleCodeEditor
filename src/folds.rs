//! Bloques contraídos.
//!
//! El texto no se oculta: RichEdit lo quitaría al copiar. Sus líneas quedan casi
//! sin altura y el cursor pasa por encima de ellas. Antes de cambiar algo que
//! toque un bloque contraído, se expande: así no se modifica nada que no se ve.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::RichEdit::{
    ITextDocument, ITextRange, tomEnd, tomParagraph, tomStart, tomWord,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ES_READONLY, GWL_STYLE, GetParent, GetWindowLongW, PostMessageW, WM_COMMAND,
};
use windows::core::Result;

use crate::app::command;
use crate::document::CR;
use crate::editor::{FONT_POINTS, Pause, selection_ends};

const FOLDED_POINTS: f32 = 1.0;
/// Interlineado múltiple, en líneas: el menor que da una altura mínima.
const FOLDED_SPACING: (i32, f32) = (4, 0.05);
const NORMAL_SPACING: (i32, f32) = (0, 0.0);

struct Fold {
    /// Líneas enteras, sin la cabecera. El control la mueve con el texto.
    range: ITextRange,
    /// Longitud al contraer: si cambia, algo se modificó dentro.
    units: i32,
}

pub(crate) struct Folds {
    hwnd: HWND,
    document: ITextDocument,
    list: RefCell<Vec<Fold>>,
    /// Hubo alguno, y deshacer podría traer texto con otro formato.
    used: Cell<bool>,
}

/// Cómo se movió el cursor.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Move {
    /// Con flechas arriba y abajo o por páginas: conserva la columna.
    Lines,
    Other,
}

impl Folds {
    pub fn new(hwnd: HWND, document: ITextDocument) -> Self {
        Self {
            hwnd,
            document,
            list: RefCell::default(),
            used: Cell::new(false),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.list.borrow().is_empty()
    }

    /// Principio y final de cada bloque, el más exterior primero.
    fn spans(&self) -> Vec<(i32, i32)> {
        let list = self.list.borrow();
        // SAFETY: objetos COM del hilo de interfaz.
        let span = |f: &Fold| unsafe { Some((f.range.GetStart().ok()?, f.range.GetEnd().ok()?)) };
        let mut spans: Vec<(i32, i32)> = list.iter().filter_map(span).collect();
        spans.sort_by_key(|&(start, end)| (start, -end));
        spans
    }

    fn unit(&self, position: i32) -> Option<u16> {
        // SAFETY: objeto COM del hilo de interfaz.
        let text = unsafe { self.document.Range(position, position + 1).ok()?.GetText() };
        text.ok()?.first().copied()
    }

    /// La última línea del documento no tiene salto y su final también es suyo.
    fn owns_its_end(&self, end: i32) -> bool {
        self.unit(end - 1) != Some(CR)
    }

    pub fn around(&self, position: i32) -> Option<(i32, i32)> {
        self.spans().into_iter().find(|&(start, end)| {
            start <= position && (position < end || position == end && self.owns_its_end(end))
        })
    }

    pub fn contains(&self, position: i32) -> bool {
        self.around(position).is_some()
    }

    /// Principio y final de la línea lógica, con su salto.
    fn line(&self, position: i32) -> Result<(i32, i32)> {
        // SAFETY: objetos COM del hilo de interfaz.
        unsafe {
            let range = self.document.Range(position, position)?;
            range.Expand(tomParagraph.0)?;
            Ok((range.GetStart()?, range.GetEnd()?))
        }
    }

    /// Bloque contraído cuya cabecera es la línea de la posición.
    pub fn below(&self, position: i32) -> Option<(i32, i32)> {
        if self.is_empty() {
            return None;
        }
        let (_, next) = self.line(position).ok()?;
        self.spans().into_iter().find(|s| s.0 == next)
    }

    fn format(&self, start: i32, end: i32, points: f32, spacing: (i32, f32)) -> Result<()> {
        // SAFETY: objetos COM del hilo de interfaz.
        unsafe {
            let range = self.document.Range(start, end)?;
            range.GetFont()?.SetSize(points)?;
            range.GetPara()?.SetLineSpacing(spacing.0, spacing.1)
        }
    }

    /// Da a todo el documento la altura que le corresponde.
    fn format_all(&self) {
        let Ok(_pause) = Pause::new(self.hwnd, &self.document) else {
            return;
        };
        // El control recorta el final a la longitud real.
        let _ = self.format(0, i32::MAX, FONT_POINTS as f32, NORMAL_SPACING);
        for (start, end) in self.spans() {
            let _ = self.format(start, end, FOLDED_POINTS, FOLDED_SPACING);
        }
    }

    pub fn fold(&self, start: i32, end: i32) -> Result<()> {
        // SAFETY: objeto COM del hilo de interfaz.
        let range = unsafe { self.document.Range(start, end)? };
        self.used.set(true);
        self.list.borrow_mut().push(Fold {
            range,
            units: end - start,
        });
        {
            let _pause = Pause::new(self.hwnd, &self.document)?;
            self.format(start, end, FOLDED_POINTS, FOLDED_SPACING)?;
        }
        // Si el cursor estaba dentro, vuelve a la cabecera.
        self.leave(i32::MAX, Move::Other);
        Ok(())
    }

    /// Expande los bloques que cumplen la condición y dice si había alguno.
    pub fn unfold(&self, matches: impl Fn(i32, i32) -> bool) -> bool {
        let before = self.list.borrow().len();
        self.list.borrow_mut().retain(|f| {
            // SAFETY: objetos COM del hilo de interfaz.
            let span = unsafe { f.range.GetStart().and_then(|s| Ok((s, f.range.GetEnd()?))) };
            span.is_ok_and(|(start, end)| !matches(start, end))
        });
        let opened = self.list.borrow().len() < before;
        if opened {
            self.format_all();
        }
        opened
    }

    /// Avisa de que un bloque se expandió sin que la persona lo pidiera.
    fn notify(&self) {
        let id = WPARAM(usize::from(command::BLOCK_OPENED) | 1 << 16);
        // SAFETY: solo deja un mensaje en la cola de la ventana principal.
        unsafe {
            if let Ok(parent) = GetParent(self.hwnd) {
                let _ = PostMessageW(Some(parent), WM_COMMAND, id, LPARAM(0));
            }
        }
    }

    /// Expande lo que haga falta para que se vea una selección.
    pub fn reveal(&self, from: i32, to: i32) {
        if self.is_empty() {
            return;
        }
        let opened = if from == to {
            let mut opened = false;
            while let Some(span) = self.around(from) {
                if !self.unfold(|start, end| (start, end) == span) {
                    break;
                }
                opened = true;
            }
            opened
        } else {
            // Seleccionar un bloque entero no obliga a expandirlo.
            self.unfold(|start, end| from < end && to > start && !(from <= start && end <= to))
        };
        if opened {
            self.notify();
        }
    }

    fn is_read_only(&self) -> bool {
        // SAFETY: consulta sin efectos sobre una ventana propia.
        unsafe { GetWindowLongW(self.hwnd, GWL_STYLE) & ES_READONLY != 0 }
    }

    /// Se llama antes de sustituir un tramo. Dice si expandió algún bloque.
    pub fn before_edit(&self, from: i32, to: i32) -> bool {
        if self.is_empty() || self.is_read_only() {
            return false;
        }
        let opened = if from == to {
            self.contains(from) && self.unfold(|start, end| start <= from && from <= end)
        } else {
            // Borrar el salto de la cabecera la uniría con lo contraído.
            self.unfold(|start, end| from < end && to >= start)
        };
        if opened {
            self.notify();
        }
        opened
    }

    /// Se llama antes de escribir, pegar o cortar.
    pub fn before_replacing_selection(&self) -> bool {
        self.selection()
            .is_some_and(|(a, b)| self.before_edit(a.min(b), a.max(b)))
    }

    /// Supr y Retroceso. Sin selección, si van a borrar algo contraído solo lo
    /// expanden; devuelve `true` si no hay que borrar.
    pub fn before_deleting(&self, forward: bool, word: bool) -> bool {
        if self.is_empty() {
            return false;
        }
        let Some((anchor, caret)) = self.selection() else {
            return false;
        };
        if anchor != caret {
            self.before_replacing_selection();
            return false;
        }
        let step = if forward { 1 } else { -1 };
        let mut other = caret + step;
        if word {
            // SAFETY: objetos COM del hilo de interfaz.
            let reached = unsafe {
                self.document.Range(caret, caret).and_then(|range| {
                    range.Move(tomWord.0, step)?;
                    range.GetStart()
                })
            };
            let reached = reached.unwrap_or(other);
            other = if forward {
                other.max(reached)
            } else {
                other.min(reached)
            };
        }
        self.before_edit(caret.min(other).max(0), caret.max(other))
    }

    /// Extremo fijo y extremo que se mueve.
    pub fn selection(&self) -> Option<(i32, i32)> {
        // SAFETY: objeto COM del hilo de interfaz.
        let selection = unsafe { self.document.GetSelection() }.ok()?;
        selection_ends(&selection).ok()
    }

    /// Se llama tras escribir. Lo escrito junto a un bloque contraído puede
    /// heredar su altura.
    pub fn after_typing(&self) {
        if self.is_empty() {
            return;
        }
        let has_wrong_size = || {
            let (_, caret) = self.selection()?;
            let (start, end) = self.line(caret).ok()?;
            // SAFETY: objetos COM del hilo de interfaz.
            unsafe {
                let line = self.document.Range(start, end).ok()?;
                let size = line.GetFont().ok()?.GetSize().ok()?;
                let rule = line.GetPara().ok()?.GetLineSpacingRule().ok()?;
                Some(size != FONT_POINTS as f32 || rule != NORMAL_SPACING.0)
            }
        };
        if self.drop_changed() || has_wrong_size() == Some(true) {
            self.format_all();
        }
    }

    /// Se llama tras deshacer, rehacer o sustituir varias líneas.
    pub fn after_edit(&self) {
        if self.used.get() {
            self.drop_changed();
            self.format_all();
        }
    }

    /// Olvida los bloques cuyo contenido o cuyos bordes ya no son los mismos.
    fn drop_changed(&self) -> bool {
        let before = self.list.borrow().len();
        self.list.borrow_mut().retain(|f| {
            // SAFETY: objetos COM del hilo de interfaz.
            let span = unsafe { f.range.GetStart().and_then(|s| Ok((s, f.range.GetEnd()?))) };
            span.is_ok_and(|(start, end)| {
                end - start == f.units
                    && self.unit(start - 1) == Some(CR)
                    && (self.unit(end - 1) == Some(CR) || self.is_last(end))
            })
        });
        let changed = self.list.borrow().len() < before;
        if changed {
            self.notify();
        }
        changed
    }

    fn is_last(&self, position: i32) -> bool {
        self.line(position)
            .is_ok_and(|(_, end)| end <= position + 1 && self.unit(end).is_none())
    }

    /// Si el cursor ha entrado en un bloque contraído, lo lleva al otro lado.
    pub fn leave(&self, before: i32, how: Move) {
        if self.is_empty() {
            return;
        }
        let Some((anchor, arrived)) = self.selection() else {
            return;
        };
        let mut forward = arrived > before;
        let mut caret = arrived;
        while let Some((start, end)) = self.around(caret) {
            // Detrás del último bloque puede no haber ninguna línea.
            forward &= !self.owns_its_end(end);
            caret = if forward { end } else { start - 1 };
        }
        if caret == arrived {
            return;
        }
        if how == Move::Lines
            && let (Ok((old, _)), Ok((start, end))) = (self.line(before), self.line(caret))
        {
            let last = if self.unit(end - 1) == Some(CR) {
                end - 1
            } else {
                end
            };
            caret = (start + (before - old)).min(last);
        }
        let fixed = if anchor == arrived { caret } else { anchor };
        // SAFETY: objeto COM del hilo de interfaz.
        unsafe {
            if let Ok(selection) = self.document.GetSelection() {
                let _ = selection.SetRange(fixed, caret);
                let edge = if forward { tomEnd } else { tomStart };
                let _ = selection.ScrollIntoView(edge.0);
            }
        }
    }
}
