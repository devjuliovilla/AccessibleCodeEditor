//! Coloreado: pide el análisis y aplica los colores por tramos.

use super::*;

impl App {
    pub(super) fn request_highlight(&self) {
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

    pub(super) fn receive_batches(&self) {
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
    pub(super) fn paint_slice(&self) {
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

    pub(super) fn remove_colors(&self) {
        self.painting.take();
        self.doc().color_reset.set(true);
        let doc = self.doc();
        if let Ok(painter) = doc.editor.paint() {
            let _ = painter.reset(0, self.doc().editor.len());
        }
    }

    /// Vuelve a colorear cuando los controles han perdido sus colores.
    pub(super) fn recolor_all(&self) {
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
}
