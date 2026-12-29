//! Avisos breves para el lector de pantalla, sin mover el foco ni usar voz propia.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::core::{BSTR, Error, IUnknown, Result, implement};

/// Origen de los avisos. Windows ignora los que se lanzan directamente con el
/// proveedor que él mismo crea para la ventana, así que hace falta uno propio.
/// No sustituye al proveedor del editor ni al de la ventana.
#[implement(IRawElementProviderSimple)]
struct Source(
    /// Identificador de la ventana, como número para poder usarlo en otro hilo.
    usize,
);

impl IRawElementProviderSimple_Impl for Source_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        // Sin error y sin objeto: el patrón no se admite.
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, _property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: la ventana es del mismo proceso.
        unsafe { UiaHostProviderFromHwnd(HWND(self.0 as *mut _)) }
    }
}

pub struct Announcer(IRawElementProviderSimple);

impl Announcer {
    pub fn new(window: HWND) -> Self {
        Self(Source(window.0 as usize).into())
    }

    /// Sustituye al aviso anterior.
    pub fn say(&self, text: &str) {
        self.raise(text, NotificationProcessing_ImportantMostRecent);
    }

    /// Se oye detrás de lo que se esté diciendo, sin cortarlo.
    pub fn add(&self, text: &str) {
        self.raise(text, NotificationProcessing_All);
    }

    fn raise(&self, text: &str, processing: NotificationProcessing) {
        // SAFETY: el proveedor vive tanto como `self`.
        // Un fallo solo significa que no hay lector escuchando.
        let _ = unsafe {
            UiaRaiseNotificationEvent(
                &self.0,
                NotificationKind_ActionCompleted,
                processing,
                &BSTR::from(text),
                &BSTR::from("AccessibleCodeEditor.Estado"),
            )
        };
    }
}
