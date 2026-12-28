//! Diálogos nativos. NVDA y Narrador los leen sin trabajo adicional.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Controls::{
    TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TDF_ALLOW_DIALOG_CANCELLATION,
    TDF_POSITION_RELATIVE_TO_WINDOW, TaskDialogIndirect,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog,
    SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

pub const APP_NAME: PCWSTR = w!("AccessibleCodeEditor");
/// Valor que devuelve `ask` con Escape o al cerrar el diálogo.
pub const CANCEL: i32 = 2;

/// Muestra una pregunta. El primer botón es el predeterminado.
pub fn ask(owner: Option<HWND>, question: &str, detail: &str, buttons: &[(i32, &str)]) -> i32 {
    let labels: Vec<HSTRING> = buttons.iter().map(|(_, l)| HSTRING::from(*l)).collect();
    let native: Vec<TASKDIALOG_BUTTON> = buttons
        .iter()
        .zip(&labels)
        .map(|((id, _), label)| TASKDIALOG_BUTTON {
            nButtonID: *id,
            pszButtonText: PCWSTR(label.as_ptr()),
        })
        .collect();
    let (question, detail) = (HSTRING::from(question), HSTRING::from(detail));
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner.unwrap_or_default(),
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
        pszWindowTitle: APP_NAME,
        pszMainInstruction: PCWSTR(question.as_ptr()),
        pszContent: PCWSTR(detail.as_ptr()),
        cButtons: native.len() as u32,
        pButtons: native.as_ptr(),
        nDefaultButton: buttons.first().map_or(0, |(id, _)| *id),
        ..Default::default()
    };
    let mut pressed = CANCEL;
    // SAFETY: las cadenas y los botones viven hasta que se cierra el diálogo.
    match unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, None) } {
        Ok(()) => pressed,
        // Ante la duda se cancela: nunca se descartan cambios por un fallo.
        Err(_) => CANCEL,
    }
}

pub fn error(owner: Option<HWND>, message: &str, detail: &str) {
    ask(owner, message, detail, &[(CANCEL, "Aceptar")]);
}

/// `None` si la persona cancela.
pub fn open_file(owner: HWND) -> Result<Option<PathBuf>> {
    // SAFETY: COM está inicializado en este hilo por `app::run`.
    let dialog: IFileDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }?;
    show(&dialog, owner)
}

/// `None` si la persona cancela.
pub fn open_folder(owner: HWND) -> Result<Option<PathBuf>> {
    // SAFETY: COM está inicializado en este hilo por `app::run`.
    unsafe {
        let dialog: IFileDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        dialog.SetTitle(w!("Abrir carpeta"))?;
        pick(&dialog, owner)
    }
}

/// `None` si la persona cancela. El propio diálogo confirma la sobrescritura.
pub fn save_file(owner: HWND, current: Option<&Path>) -> Result<Option<PathBuf>> {
    // SAFETY: COM está inicializado en este hilo por `app::run`.
    let dialog: IFileDialog =
        unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }?;
    let name = current
        .and_then(Path::file_name)
        .map_or_else(|| HSTRING::from("sin título.txt"), HSTRING::from);
    // SAFETY: la cadena vive durante la llamada.
    unsafe { dialog.SetFileName(&name) }?;
    show(&dialog, owner)
}

fn show(dialog: &IFileDialog, owner: HWND) -> Result<Option<PathBuf>> {
    let filter = COMDLG_FILTERSPEC {
        pszName: w!("Todos los archivos"),
        pszSpec: w!("*.*"),
    };
    // SAFETY: llamadas COM en el hilo de interfaz; la ruta se libera al copiarla.
    unsafe {
        dialog.SetFileTypes(&[filter])?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
    }
    pick(dialog, owner)
}

fn pick(dialog: &IFileDialog, owner: HWND) -> Result<Option<PathBuf>> {
    // SAFETY: llamadas COM en el hilo de interfaz; la ruta se libera al copiarla.
    unsafe {
        if let Err(e) = dialog.Show(Some(owner)) {
            let cancelled = e.code() == ERROR_CANCELLED.to_hresult();
            return if cancelled { Ok(None) } else { Err(e) };
        }
        let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = HSTRING::from_wide(raw.as_wide()).to_os_string();
        CoTaskMemFree(Some(raw.as_ptr().cast()));
        Ok(Some(path.into()))
    }
}
