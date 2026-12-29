//! Trabajo en otro hilo que siempre avisa al terminar, también si falla.

use std::io;
use std::sync::mpsc::{Receiver, channel};

/// Llama a la función al soltarse, incluso si el hilo termina por un error.
struct OnDrop<F: Fn()>(F);

impl<F: Fn()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// Ejecuta `work` en otro hilo y después llama a `notify` desde él. Si el
/// trabajo falla, el canal queda desconectado y `notify` se llama igualmente.
pub fn spawn<T: Send + 'static>(
    notify: impl Fn() + Send + 'static,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<Receiver<T>> {
    let (sender, receiver) = channel();
    std::thread::Builder::new().spawn(move || {
        let _done = OnDrop(notify);
        // Se suelta antes que `_done`: al avisar, el resultado ya se conoce.
        let sender = sender;
        // Si nadie espera el resultado, no hace falta.
        let _ = sender.send(work());
    })?;
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::TryRecvError;

    #[test]
    fn always_notifies_when_the_result_is_known() {
        let (notified, wait) = channel();
        let done = notified.clone();
        let result = spawn(move || done.send(()).unwrap(), || 7).unwrap();
        wait.recv().unwrap();
        assert_eq!(result.try_recv(), Ok(7));

        let result = spawn(
            move || notified.send(()).unwrap(),
            || -> u8 { panic!("fallo provocado por la prueba") },
        )
        .unwrap();
        wait.recv().unwrap();
        assert_eq!(result.try_recv(), Err(TryRecvError::Disconnected));
    }
}
