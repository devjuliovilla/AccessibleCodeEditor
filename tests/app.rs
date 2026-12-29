//! Pruebas del programa completo en un escritorio de Windows aparte: no
//! muestran ventanas ni interfieren con el lector de pantalla en uso.

#![expect(
    clippy::undocumented_unsafe_blocks,
    reason = "las pruebas llaman a Windows en casi todas las líneas"
)]

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use accessible_code_editor::app::{command, field};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::StationsAndDesktops::{
    CreateDesktopW, DESKTOP_CONTROL_FLAGS, EnumDesktopWindows, HDESK, SetThreadDesktop,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateProcessW, GetCurrentThreadId, GetExitCodeProcess,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE;
use windows::Win32::UI::Controls::RichEdit::{ITextDocument, tomAutoColor, tomLine};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetKeyboardState, VIRTUAL_KEY, VK_ADD, VK_CONTROL, VK_D, VK_DOWN, VK_F, VK_F6, VK_F12, VK_K,
    VK_MENU, VK_NUMPAD0, VK_O, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SUBTRACT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, BSTR, HSTRING, Interface, PWSTR, Ref, implement, w};

const TDM_CLICK_BUTTON: u32 = WM_USER + 102;
const GENERIC_ALL: u32 = 0x1000_0000;
const WAIT: Duration = Duration::from_secs(10);
const CANCEL: usize = 2;
const FIRST: usize = 1001;
const SECOND: usize = 1002;
const THIRD: usize = 1003;

struct App {
    process: PROCESS_INFORMATION,
    desktop: HDESK,
    window: Cell<HWND>,
    /// Carpeta de configuración propia, que se borra al terminar.
    config: Option<PathBuf>,
}

impl App {
    /// Abre varios archivos, cada uno en su pestaña.
    fn start_many(files: &[&TempFile]) -> Self {
        let paths: Vec<&Path> = files.iter().map(|f| f.0.as_path()).collect();
        let app = Self::launch_alone(&paths);
        app.wait_window();
        app
    }

    /// Nombres de las pestañas, leídos como lo haría un lector de pantalla.
    fn tab_names(&self) -> Vec<String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            let bar = automation.ElementFromHandle(self.tab_bar()).unwrap();
            assert_eq!(string(&bar.CurrentName().unwrap()), "Documentos abiertos");
            let tabs = automation
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &UIA_TabItemControlTypeId.0.into(),
                )
                .unwrap();
            let items = bar.FindAll(TreeScope_Children, &tabs).unwrap();
            (0..items.Length().unwrap())
                .map(|i| string(&items.GetElement(i).unwrap().CurrentName().unwrap()))
                .collect()
        }
    }

    /// Elementos de la lista del diálogo abierto, como los ve un lector.
    fn list_items(&self) -> Vec<String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let list = GetDlgItem(Some(self.dialog()), field::LIST.into()).unwrap();
            self.children(list, UIA_ListItemControlTypeId)
        }
    }

    /// Elementos a la vista del árbol.
    fn tree_items(&self) -> Vec<String> {
        self.children(self.tree(), UIA_TreeItemControlTypeId)
    }

    fn children(&self, window: HWND, kind: UIA_CONTROLTYPE_ID) -> Vec<String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            let parent = automation.ElementFromHandle(window).unwrap();
            let kind = automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &kind.0.into())
                .unwrap();
            let items = parent.FindAll(TreeScope_Descendants, &kind).unwrap();
            (0..items.Length().unwrap())
                .map(|i| string(&items.GetElement(i).unwrap().CurrentName().unwrap()))
                .collect()
        }
    }

    fn tree(&self) -> HWND {
        let parent = Some(self.window.get());
        unsafe { FindWindowExW(parent, None, w!("SysTreeView32"), None) }.unwrap()
    }

    fn focus(&self) -> HWND {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let thread = GetWindowThreadProcessId(self.window.get(), None);
            GetGUIThreadInfo(thread, &mut info).unwrap();
        }
        info.hwndFocus
    }

    fn wait_focus(&self, target: HWND) {
        self.wait_for("foco", || (self.focus() == target).then_some(()));
    }

    fn key(&self, target: HWND, key: VIRTUAL_KEY) {
        unsafe { PostMessageW(Some(target), WM_KEYDOWN, WPARAM(key.0.into()), LPARAM(1)) }.unwrap();
    }

    fn tab_bar(&self) -> HWND {
        let parent = Some(self.window.get());
        unsafe { FindWindowExW(parent, None, w!("SysTabControl32"), None) }.unwrap()
    }

    fn launch(path: Option<&Path>) -> Self {
        Self::launch_alone(path.as_slice())
    }

    /// Con una carpeta de configuración nueva: nunca la real ni la de otra prueba.
    fn launch_alone(paths: &[&Path]) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let config = std::env::temp_dir().join(format!(
            "ace-config-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut app = Self::launch_with(paths, &config);
        app.config = Some(config);
        app
    }

    fn launch_with(paths: &[&Path], config: &Path) -> Self {
        // Cada prueba corre en su hilo, que se une a su propio escritorio.
        let name = format!(
            "ace-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )
        .replace(['(', ')'], "");
        let desktop = unsafe {
            CreateDesktopW(
                &HSTRING::from(&name),
                None,
                None,
                DESKTOP_CONTROL_FLAGS(0),
                GENERIC_ALL,
                None,
            )
        }
        .unwrap();
        let _ = unsafe { SetThreadDesktop(desktop) };
        // ACE_EXE permite medir otra versión con las mismas pruebas.
        let exe = std::env::var("ACE_EXE")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_accessible-code-editor").into());
        let argument: String = paths
            .iter()
            .map(|p| format!(" \"{}\"", p.display()))
            .collect();
        let mut line: Vec<u16> = format!("\"{exe}\"{argument}\0").encode_utf16().collect();
        let mut desktop_name: Vec<u16> = format!("{name}\0").encode_utf16().collect();
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop_name.as_mut_ptr()),
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        // El programa hereda la variable; de una en una para no mezclarlas.
        static ENVIRONMENT: Mutex<()> = Mutex::new(());
        let _guard = ENVIRONMENT.lock().unwrap_or_else(PoisonError::into_inner);
        unsafe { std::env::set_var("ACCESSIBLE_CODE_EDITOR_CONFIG", config) };
        unsafe {
            CreateProcessW(
                None,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                PROCESS_CREATION_FLAGS(0),
                None,
                None,
                &startup,
                &mut process,
            )
        }
        .unwrap();
        Self {
            process,
            desktop,
            window: Cell::default(),
            config: None,
        }
    }

    /// Ejecuta un programa en el escritorio de la prueba. Devuelve su código.
    fn run_beside(&self, exe: &str, arguments: &str) -> u32 {
        let name = format!(
            "ace-{}-{:?}\0",
            std::process::id(),
            std::thread::current().id()
        )
        .replace(['(', ')'], "");
        let mut desktop: Vec<u16> = name.encode_utf16().collect();
        let line = format!("\"{exe}\" {arguments}\0");
        let mut line: Vec<u16> = line.encode_utf16().collect();
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop.as_mut_ptr()),
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        let mut code = 0;
        unsafe {
            CreateProcessW(
                None,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                PROCESS_CREATION_FLAGS(0),
                None,
                None,
                &startup,
                &mut process,
            )
            .unwrap();
            WaitForSingleObject(process.hProcess, 60_000);
            GetExitCodeProcess(process.hProcess, &mut code).unwrap();
            let _ = CloseHandle(process.hThread);
            let _ = CloseHandle(process.hProcess);
        }
        code
    }

    fn start(path: Option<&Path>) -> Self {
        let app = Self::launch(path);
        app.wait_window();
        app
    }

    /// Arranque que muestra un aviso antes que la ventana principal.
    fn start_with_dialog(path: &Path) -> Self {
        let app = Self::launch(Some(path));
        app.answer(CANCEL);
        app.wait_window();
        app
    }

    fn wait_window(&self) {
        self.window
            .set(self.wait_for("ventana", || self.find("AccessibleCodeEditorWindow")));
    }

    /// Ventana del editor de otro proceso en el mismo escritorio.
    fn other_window(&self) -> Option<HWND> {
        self.all_windows().into_iter().find_map(|(h, pid)| {
            let mut name = [0; 64];
            let n = unsafe { GetClassNameW(h, &mut name) } as usize;
            let editor = String::from_utf16_lossy(&name[..n]) == "AccessibleCodeEditorWindow";
            (editor && pid != self.process.dwProcessId).then_some(h)
        })
    }

    fn windows(&self) -> Vec<HWND> {
        let mine = |(h, pid)| (pid == self.process.dwProcessId).then_some(h);
        self.all_windows().into_iter().filter_map(mine).collect()
    }

    /// Ventanas visibles del escritorio de la prueba y su proceso.
    fn all_windows(&self) -> Vec<(HWND, u32)> {
        unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
            unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        let _ = unsafe {
            EnumDesktopWindows(
                Some(self.desktop),
                Some(collect),
                LPARAM(&raw mut all as isize),
            )
        };
        all.retain(|&h| unsafe { IsWindowVisible(h) }.as_bool());
        all.into_iter()
            .map(|h| {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                (h, pid)
            })
            .collect()
    }

    fn find(&self, class: &str) -> Option<HWND> {
        self.windows().into_iter().find(|&h| {
            let mut name = [0; 64];
            let n = unsafe { GetClassNameW(h, &mut name) } as usize;
            String::from_utf16_lossy(&name[..n]) == class
        })
    }

    fn wait_for<T>(&self, what: &str, check: impl Fn() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(value) = check() {
                return value;
            }
            assert!(start.elapsed() < WAIT, "tiempo agotado: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn title(&self) -> String {
        let mut text = [0; 512];
        let n = unsafe { GetWindowTextW(self.window.get(), &mut text) } as usize;
        String::from_utf16_lossy(&text[..n])
    }

    fn wait_title(&self, expected: &str) {
        let expected = format!("{expected} - AccessibleCodeEditor");
        self.wait_for(&format!("título {expected}, hay {}", self.title()), || {
            (self.title() == expected).then_some(())
        });
    }

    fn editor(&self) -> HWND {
        // Hay un control por pestaña y solo se ve el activo.
        self.wait_for("editor visible", || {
            let mut last = None;
            loop {
                let parent = Some(self.window.get());
                let next = unsafe { FindWindowExW(parent, last, w!("RICHEDIT50W"), None) }.ok()?;
                if unsafe { GetWindowLongW(next, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0 {
                    return Some(next);
                }
                last = Some(next);
            }
        })
    }

    fn command(&self, id: u16) {
        unsafe {
            PostMessageW(
                Some(self.window.get()),
                WM_COMMAND,
                WPARAM(id.into()),
                LPARAM(0),
            )
        }
        .unwrap();
    }

    fn type_text(&self, text: &str) {
        for unit in text.encode_utf16() {
            unsafe {
                SendMessageW(
                    self.editor(),
                    WM_CHAR,
                    Some(WPARAM(unit.into())),
                    Some(LPARAM(1)),
                )
            };
        }
    }

    fn color_checked(&self) -> bool {
        let menu = unsafe { GetMenu(self.window.get()) };
        let state = unsafe { GetMenuState(menu, command::COLOR.into(), MF_BYCOMMAND) };
        state & MF_CHECKED.0 != 0
    }

    /// Activa el color aunque Windows esté en alto contraste.
    fn enable_color(&self) {
        // El menú se actualiza al abrirse.
        let refresh = || unsafe {
            SendMessageW(self.window.get(), WM_INITMENUPOPUP, None, None);
        };
        refresh();
        if !self.color_checked() {
            self.command(command::COLOR);
            self.wait_for("color activado", || {
                refresh();
                self.color_checked().then_some(())
            });
        }
    }

    /// Modelo de texto a través de otro proceso, igual que NVDA.
    fn text_model(&self) -> ITextDocument {
        self.try_text_model().unwrap()
    }

    /// Falla si el control se sustituye justo mientras se consulta.
    fn try_text_model(&self) -> windows::core::Result<ITextDocument> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut raw = std::ptr::null_mut();
            AccessibleObjectFromWindow(
                self.editor(),
                OBJID_NATIVEOM.0 as u32,
                &ITextDocument::IID,
                &mut raw,
            )?;
            Ok(ITextDocument::from_raw(raw))
        }
    }

    fn color_at(&self, position: i32) -> i32 {
        let range = unsafe { self.text_model().Range(position, position + 1) }.unwrap();
        unsafe { range.GetFont().unwrap().GetForeColor() }.unwrap()
    }

    fn close(&self) {
        unsafe { PostMessageW(Some(self.window.get()), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    }

    fn dialog(&self) -> HWND {
        self.wait_for("diálogo", || self.find("#32770"))
    }

    fn answer(&self, button: usize) {
        let dialog = self.dialog();
        unsafe { PostMessageW(Some(dialog), TDM_CLICK_BUTTON, WPARAM(button), LPARAM(0)) }.unwrap();
        self.wait_for("cierre del diálogo", || {
            (!unsafe { IsWindow(Some(dialog)) }.as_bool()).then_some(())
        });
    }

    /// Escribe en un campo de un diálogo propio.
    fn fill(&self, id: u16, text: &str) {
        let field = unsafe { GetDlgItem(Some(self.dialog()), id.into()) }.unwrap();
        let text = HSTRING::from(text);
        unsafe {
            SendMessageW(
                field,
                WM_SETTEXT,
                None,
                Some(LPARAM(text.as_ptr() as isize)),
            )
        };
    }

    fn press(&self, button: u16) {
        let target = Some(self.dialog());
        unsafe { PostMessageW(target, WM_COMMAND, WPARAM(button.into()), LPARAM(0)) }.unwrap();
    }

    fn wait_no_dialog(&self) {
        self.wait_for("cierre del diálogo", || {
            self.find("#32770").is_none().then_some(())
        });
    }

    /// Pulsa una combinación y espera su efecto con las teclas aún pulsadas.
    fn chord(
        &self,
        target: HWND,
        modifiers: &[VIRTUAL_KEY],
        key: VIRTUAL_KEY,
        done: impl Fn() -> bool,
    ) {
        assert!(
            self.try_chord(target, modifiers, key, WAIT, done),
            "tiempo agotado: efecto del atajo"
        );
    }

    fn try_chord(
        &self,
        target: HWND,
        modifiers: &[VIRTUAL_KEY],
        key: VIRTUAL_KEY,
        limit: Duration,
        done: impl Fn() -> bool,
    ) -> bool {
        let mut state = [0u8; 256];
        modifiers
            .iter()
            .for_each(|m| state[usize::from(m.0)] = 0x80);
        unsafe {
            let (own, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(target, None));
            AttachThreadInput(own, other, true).unwrap();
            SetKeyboardState(&state).unwrap();
            // Como un teclado: antes llega la tecla Ctrl o Mayús. Sin ella,
            // Windows Server no aplica el estado a la primera combinación.
            for modifier in modifiers.iter().filter(|m| **m != VK_MENU) {
                let modifier = WPARAM(modifier.0.into());
                PostMessageW(Some(target), WM_KEYDOWN, modifier, LPARAM(1)).unwrap();
            }
            PostMessageW(Some(target), WM_KEYDOWN, WPARAM(key.0.into()), LPARAM(1)).unwrap();
            let start = Instant::now();
            let mut worked = done();
            while !worked && start.elapsed() < limit {
                std::thread::sleep(Duration::from_millis(5));
                worked = done();
            }
            SetKeyboardState(&[0; 256]).unwrap();
            let _ = AttachThreadInput(own, other, false);
            worked
        }
    }

    /// Texto de una opción del menú.
    fn menu_text(&self, id: u16) -> String {
        let mut text = [0; 128];
        let menu = unsafe { GetMenu(self.window.get()) };
        let n = unsafe { GetMenuStringW(menu, id.into(), Some(&mut text), MF_BYCOMMAND) };
        String::from_utf16_lossy(&text[..n as usize])
    }

    fn selected(&self) -> (i32, i32) {
        unsafe {
            let selection = self.text_model().GetSelection().unwrap();
            (selection.GetStart().unwrap(), selection.GetEnd().unwrap())
        }
    }

    fn select(&self, start: i32, end: i32) {
        unsafe {
            let selection = self.text_model().GetSelection().unwrap();
            selection.SetRange(start, end).unwrap();
        }
    }

    fn text(&self) -> windows::core::Result<String> {
        unsafe {
            let range = self.try_text_model()?.Range(0, i32::MAX)?;
            // El control añade siempre un salto final propio.
            let text = string(&range.GetText()?);
            Ok(text.strip_suffix('\r').unwrap_or(&text).to_owned())
        }
    }

    fn wait_text(&self, expected: &str) {
        self.wait_for(
            &format!("texto {expected:?}, hay {:?}", self.text()),
            || (self.text().ok()? == expected).then_some(()),
        );
    }

    fn has_exited(&self, wait: Duration) -> bool {
        unsafe { WaitForSingleObject(self.process.hProcess, wait.as_millis() as u32) }.0 == 0
    }

    fn memory(&self) -> PROCESS_MEMORY_COUNTERS_EX {
        let mut info = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of_val(&info) as u32;
        unsafe {
            GetProcessMemoryInfo(
                self.process.hProcess,
                (&raw mut info).cast::<PROCESS_MEMORY_COUNTERS>(),
                size,
            )
        }
        .unwrap();
        info
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateProcess(self.process.hProcess, 1);
            let _ = CloseHandle(self.process.hProcess);
            WaitForSingleObject(self.process.hProcess, 5000);
            let _ = CloseHandle(self.process.hThread);
        }
        if let Some(config) = &self.config {
            let _ = fs::remove_dir_all(config);
        }
    }
}

fn string(text: &BSTR) -> String {
    String::from_utf16_lossy(text)
}

struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str, bytes: &[u8]) -> Self {
        let folder = std::env::temp_dir().join(format!("ace app {} ñ", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        fs::write(&path, bytes).unwrap();
        Self(path)
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(&self.0).unwrap()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir(self.0.parent().unwrap());
    }
}

#[test]
fn edit_undo_and_save_track_the_modified_mark() {
    let file = TempFile::new("editar código.cs", b"class A\n{\n}\n");
    let app = App::start(Some(&file.0));
    app.wait_title("editar código.cs");
    app.type_text("// ñ\t");
    app.wait_title("*editar código.cs, modificado");
    app.command(command::UNDO);
    app.wait_title("editar código.cs");
    app.command(command::REDO);
    app.wait_title("*editar código.cs, modificado");
    app.command(command::SAVE);
    app.wait_title("editar código.cs");
    assert_eq!(file.bytes(), "// ñ\tclass A\n{\n}\n".as_bytes());
    app.command(command::UNDO);
    app.wait_title("*editar código.cs, modificado");
    app.command(command::REDO);
    app.wait_title("editar código.cs");
}

#[test]
fn coloring_does_not_mark_the_document() {
    let line = b"class A { string s = \"x\"; }\n";
    let file = TempFile::new("color.cs", &line.repeat(500));
    let app = App::start(Some(&file.0));
    app.enable_color();
    // La última palabra clave del archivo: el coloreado llegó al final.
    let last = (line.len() * 499) as i32;
    app.wait_for("color aplicado", || {
        (app.color_at(last) != tomAutoColor.0).then_some(())
    });
    app.command(command::COLOR);
    app.wait_for("color retirado", || {
        (app.color_at(last) == tomAutoColor.0).then_some(())
    });
    app.command(command::COLOR);
    app.wait_for("color repuesto", || {
        (app.color_at(last) != tomAutoColor.0).then_some(())
    });
    app.wait_title("color.cs");
    app.close();
    assert!(app.has_exited(WAIT), "cierra sin preguntar");
}

#[test]
fn closing_with_changes_can_cancel_save_or_discard() {
    let file = TempFile::new("cerrar.cs", b"x\r\n");
    let app = App::start(Some(&file.0));
    app.type_text("a");
    app.close();
    app.answer(CANCEL);
    app.wait_title("*cerrar.cs, modificado");
    assert_eq!(file.bytes(), b"x\r\n");
    app.close();
    app.answer(FIRST);
    assert!(app.has_exited(WAIT));
    assert_eq!(file.bytes(), b"ax\r\n");

    let app = App::start(Some(&file.0));
    app.type_text("b");
    app.close();
    app.answer(SECOND);
    assert!(app.has_exited(WAIT));
    assert_eq!(file.bytes(), b"ax\r\n");
}

#[test]
fn external_change_is_never_overwritten_silently() {
    let file = TempFile::new("externo.cs", b"original");
    let app = App::start(Some(&file.0));
    app.type_text("mio ");
    app.wait_title("*externo.cs, modificado");
    fs::write(&file.0, b"ajeno").unwrap();
    app.command(command::SAVE);
    app.answer(CANCEL);
    assert_eq!(file.bytes(), b"ajeno");
    app.wait_title("*externo.cs, modificado");
    app.command(command::SAVE);
    app.answer(THIRD);
    app.wait_title("externo.cs");
    assert_eq!(file.bytes(), b"mio original");
    fs::write(&file.0, b"otro").unwrap();
    app.command(command::SAVE);
    app.answer(FIRST);
    app.wait_text("otro");
    app.type_text("z");
    app.command(command::SAVE);
    app.wait_title("externo.cs");
    assert_eq!(file.bytes(), b"zotro");
}

#[test]
fn failed_save_keeps_changes_and_does_not_close() {
    use std::os::windows::fs::OpenOptionsExt;
    let file = TempFile::new("bloqueado.cs", b"original");
    let app = App::start(Some(&file.0));
    app.type_text("x");
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&file.0)
        .unwrap();
    app.close();
    app.answer(FIRST);
    app.answer(CANCEL);
    app.wait_title("*bloqueado.cs, modificado");
    assert!(!app.has_exited(Duration::from_millis(200)));
    drop(lock);
    assert_eq!(file.bytes(), b"original");
    app.command(command::SAVE);
    app.wait_title("bloqueado.cs");
    assert_eq!(file.bytes(), b"xoriginal");
}

#[test]
fn mixed_line_endings_need_a_decision() {
    let file = TempFile::new("mixto.txt", b"a\nb\nc\r\n");
    let app = App::start(Some(&file.0));
    app.type_text("x");
    app.command(command::SAVE);
    app.answer(CANCEL);
    assert_eq!(file.bytes(), b"a\nb\nc\r\n");
    app.command(command::SAVE);
    app.answer(FIRST);
    app.wait_title("mixto.txt");
    assert_eq!(file.bytes(), b"xa\nb\nc\n");
}

#[test]
fn unsupported_files_are_refused_untouched() {
    for (name, bytes) in [("bin.dat", &b"a\0b"[..]), ("ansi.txt", b"ni\xF1o")] {
        let file = TempFile::new(name, bytes);
        let app = App::start_with_dialog(&file.0);
        app.wait_title("Sin título");
        assert_eq!(file.bytes(), bytes);
    }
}

#[test]
fn read_only_file_can_be_read_but_not_edited() {
    let file = TempFile::new("lectura.cs", b"abc");
    let set = |value| {
        let mut permissions = fs::metadata(&file.0).unwrap().permissions();
        permissions.set_readonly(value);
        fs::set_permissions(&file.0, permissions).unwrap();
    };
    set(true);
    let app = App::start_with_dialog(&file.0);
    app.wait_title("lectura.cs, solo lectura");
    app.type_text("x");
    std::thread::sleep(Duration::from_millis(100));
    app.wait_title("lectura.cs, solo lectura");
    drop(app);
    set(false);
    assert_eq!(file.bytes(), b"abc");
}

#[implement(IUIAutomationNotificationEventHandler)]
struct Listener(Sender<String>);

impl IUIAutomationNotificationEventHandler_Impl for Listener_Impl {
    fn HandleNotificationEvent(
        &self,
        _sender: Ref<IUIAutomationElement>,
        _kind: NotificationKind,
        _processing: NotificationProcessing,
        text: &BSTR,
        _activity: &BSTR,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(string(text));
        Ok(())
    }
}

fn listen(automation: &IUIAutomation, window: HWND) -> Receiver<String> {
    let (sender, receiver) = channel();
    let handler: IUIAutomationNotificationEventHandler = Listener(sender).into();
    unsafe {
        let element = automation.ElementFromHandle(window).unwrap();
        automation
            .cast::<IUIAutomation5>()
            .unwrap()
            .AddNotificationEventHandler(&element, TreeScope_Subtree, None, &handler)
            .unwrap();
    }
    receiver
}

#[test]
fn a_screen_reader_can_read_and_hear_the_editor() {
    let file = TempFile::new("lector.cs", "class Año\n{\n    int x = 1;\n}\n".as_bytes());
    let app = App::start(Some(&file.0));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        app.enable_color();
        let document = app.text_model();
        let range = document.Range(12, 12).unwrap();
        range.Expand(tomLine.0).unwrap();
        assert_eq!(string(&range.GetText().unwrap()), "    int x = 1;\r");

        // Lo que ven Narrador y las herramientas basadas en UIA.
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
        // Con el equipo ocupado, Windows puede fallar la primera vez.
        let element = app.wait_for("elemento accesible", || {
            automation.ElementFromHandle(app.editor()).ok()
        });
        println!(
            "UIA: nombre {:?}, tipo {:?}, clase {:?}, proveedor {:?}",
            element.CurrentName().unwrap(),
            element.CurrentLocalizedControlType().unwrap(),
            element.CurrentClassName().unwrap(),
            element.CurrentProviderDescription().unwrap(),
        );
        assert_eq!(
            string(&element.CurrentName().unwrap()),
            "lector.cs, editor de código"
        );
        assert!(element.CurrentIsKeyboardFocusable().unwrap().as_bool());
        let pattern: IUIAutomationTextPattern =
            element.GetCurrentPatternAs(UIA_TextPatternId).unwrap();
        let text = pattern.DocumentRange().unwrap().GetText(-1).unwrap();
        assert!(string(&text).starts_with("class Año"));

        std::thread::sleep(Duration::from_millis(1500));
        let heard = listen(&automation, app.window.get());
        app.type_text("//");
        app.command(command::SAVE);
        assert_eq!(heard.recv_timeout(WAIT).unwrap(), "Guardado lector.cs");
        // Por el atajo, no por el menú.
        PostMessageW(Some(app.editor()), WM_KEYDOWN, WPARAM(0x78), LPARAM(1)).unwrap();
        let report = heard.recv_timeout(WAIT).unwrap();
        println!("Estado: {report}");
        assert!(
            report.contains("línea 1, columna 3, C#, UTF-8, LF"),
            "{report}"
        );
        // Elegido en el menú, el aviso espera a que el menú se cierre.
        let start = Instant::now();
        app.command(command::COLOR);
        assert_eq!(heard.recv_timeout(WAIT).unwrap(), "Color desactivado");
        assert!(start.elapsed() > Duration::from_millis(300));
        app.command(command::COLOR);
        assert_eq!(heard.recv_timeout(WAIT).unwrap(), "Color activado");
        // Escribir y colorear no deben producir avisos.
        app.type_text("abc");
        std::thread::sleep(Duration::from_millis(800));
        assert!(heard.try_recv().is_err());
    }
}

#[test]
fn searching_and_replacing() {
    let file = TempFile::new("buscar.cs", b"uno dos\r\nUno tres\r\nuno\r\n");
    let app = App::start(Some(&file.0));
    app.command(command::FIND);
    // Sin texto y sin resultados, el diálogo sigue abierto.
    app.press(field::NEXT);
    app.fill(field::FIND, "nada");
    app.press(field::NEXT);
    std::thread::sleep(Duration::from_millis(100));
    app.fill(field::FIND, "uno");
    app.press(field::NEXT);
    app.wait_no_dialog();
    assert_eq!(app.selected(), (0, 3));
    app.command(command::FIND_NEXT);
    app.wait_for("segundo", || (app.selected() == (8, 11)).then_some(()));
    app.command(command::FIND_PREVIOUS);
    app.wait_for("primero", || (app.selected() == (0, 3)).then_some(()));
    app.command(command::FIND_PREVIOUS);
    app.wait_for("vuelta", || (app.selected() == (17, 20)).then_some(()));
    app.wait_title("buscar.cs");

    app.select(0, 0);
    app.command(command::REPLACE);
    app.fill(field::REPLACE, "1");
    app.press(field::NEXT);
    app.press(field::REPLACE_ONE);
    app.wait_text("1 dos\rUno tres\runo\r");
    app.press(field::REPLACE_ALL);
    // Primero se cancela la confirmación y después se acepta.
    let confirmation = || {
        app.wait_for("confirmación", || {
            let dialog = app.find("#32770")?;
            let own = unsafe { GetDlgItem(Some(dialog), field::FIND.into()) }.is_ok();
            (!own).then_some(dialog)
        })
    };
    let answer = |button: usize| {
        let dialog = confirmation();
        unsafe { PostMessageW(Some(dialog), TDM_CLICK_BUTTON, WPARAM(button), LPARAM(0)) }.unwrap();
        app.wait_for("respuesta", || {
            (!unsafe { IsWindow(Some(dialog)) }.as_bool()).then_some(())
        });
    };
    answer(CANCEL);
    app.wait_text("1 dos\rUno tres\runo\r");
    app.press(field::REPLACE_ALL);
    answer(FIRST);
    app.wait_no_dialog();
    app.wait_text("1 dos\r1 tres\r1\r");
    app.command(command::UNDO);
    app.wait_text("1 dos\rUno tres\runo\r");
    app.command(command::UNDO);
    app.wait_title("buscar.cs");
}

#[test]
fn going_to_a_line() {
    let file = TempFile::new("linea.cs", b"uno\ndos\ntres\n");
    let app = App::start(Some(&file.0));
    app.command(command::GO_TO_LINE);
    app.fill(field::LINE, "50");
    app.press(field::GO);
    std::thread::sleep(Duration::from_millis(100));
    app.fill(field::LINE, "3:2");
    app.press(field::GO);
    app.wait_no_dialog();
    assert_eq!(app.selected(), (9, 9));
    // Escape cierra sin mover el cursor.
    app.command(command::GO_TO_LINE);
    app.fill(field::LINE, "1");
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    assert_eq!(app.selected(), (9, 9));
}

#[test]
fn line_commands_are_announced() {
    let file = TempFile::new("lineas.cs", b"a\n  b\nc\n");
    let app = App::start(Some(&file.0));
    let automation: IUIAutomation = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap()
    };
    let heard = listen(&automation, app.window.get());
    let run = |id, text: &str, said: &str| {
        app.command(id);
        app.wait_text(text);
        assert_eq!(heard.recv_timeout(WAIT).unwrap(), said);
    };
    run(
        command::MOVE_DOWN,
        "  b\ra\rc\r",
        "Línea movida a la línea 2",
    );
    run(command::MOVE_UP, "a\r  b\rc\r", "Línea movida a la línea 1");
    run(
        command::MOVE_UP,
        "a\r  b\rc\r",
        "Ya está al principio del documento",
    );
    run(command::COMMENT, "// a\r  b\rc\r", "Línea comentada");
    run(command::COMMENT, "a\r  b\rc\r", "Línea descomentada");
    run(
        command::DUPLICATE,
        "a\ra\r  b\rc\r",
        "Línea duplicada en la línea 2",
    );
    run(
        command::DELETE_LINE,
        "a\r  b\rc\r",
        "Línea eliminada. Ahora, línea 2: b",
    );
    // Tab con varias líneas seleccionadas no las sustituye por un tabulador.
    app.select(0, 6);
    app.type_text("\t");
    app.wait_text("  a\r    b\rc\r");
    assert_eq!(heard.recv_timeout(WAIT).unwrap(), "Sangría aumentada");
    run(command::OUTDENT, "a\r  b\rc\r", "Sangría reducida");
    app.select(0, 0);
    app.command(command::FIND);
    app.fill(field::FIND, "B");
    app.press(field::NEXT);
    assert_eq!(heard.recv_timeout(WAIT).unwrap(), "1 de 1, línea 2: b");
    app.command(command::FIND_NEXT);
    let again = heard.recv_timeout(WAIT).unwrap();
    assert_eq!(again, "Desde el principio. 1 de 1, línea 2: b");
}

#[test]
fn each_tab_keeps_its_own_state() {
    let a = TempFile::new("a & b.cs", b"uno\n");
    let b = TempFile::new("dos.cs", b"dos\n");
    // El tercer argumento repite el primero: no se duplica la pestaña.
    let app = App::start_many(&[&a, &b, &a]);
    app.wait_title("a & b.cs");
    assert_eq!(app.tab_names(), ["a & b.cs", "dos.cs"]);
    app.type_text("x");
    app.wait_title("*a & b.cs, modificado");
    app.command(command::NEXT_TAB);
    app.wait_title("dos.cs");
    app.wait_text("dos\r");
    app.select(2, 3);
    app.command(command::UNDO);
    app.command(command::PREVIOUS_TAB);
    app.wait_title("*a & b.cs, modificado");
    assert_eq!(app.tab_names(), ["a & b.cs, modificado", "dos.cs"]);
    assert_eq!(app.selected(), (1, 1));
    app.command(command::UNDO);
    app.wait_title("a & b.cs");
    app.command(command::PREVIOUS_TAB);
    app.wait_title("dos.cs");
    assert_eq!(app.selected(), (2, 3));

    // Documento nuevo, cierre y reapertura.
    app.command(command::NEW);
    app.wait_title("Sin título");
    assert_eq!(app.tab_names().len(), 3);
    app.command(command::CLOSE);
    app.wait_title("dos.cs");
    app.command(command::CLOSE);
    app.wait_title("a & b.cs");
    app.command(command::CLOSE);
    app.wait_title("Sin título");
    app.command(command::REOPEN);
    app.wait_title("a & b.cs");
    // Sustituye al documento vacío.
    assert_eq!(app.tab_names(), ["a & b.cs"]);
    app.command(command::REOPEN);
    app.wait_title("dos.cs");
}

#[test]
fn leaving_with_several_changed_documents() {
    let a = TempFile::new("varios1.cs", b"a");
    let b = TempFile::new("varios2.cs", b"b");
    let c = TempFile::new("varios3.cs", b"c");
    let change = |app: &App| {
        app.type_text("1");
        app.command(command::NEXT_TAB);
        app.wait_title("varios1.cs");
        app.type_text("2");
        app.wait_title("*varios1.cs, modificado");
        app.close();
    };
    let app = App::start_many(&[&a, &b, &c]);
    change(&app);
    app.answer(CANCEL);
    assert!(!app.has_exited(Duration::from_millis(100)));
    assert_eq!(app.tab_names().len(), 3);
    app.close();
    app.answer(SECOND);
    assert!(app.has_exited(WAIT));
    assert_eq!((a.bytes(), c.bytes()), (b"a".to_vec(), b"c".to_vec()));
    let app = App::start_many(&[&a, &b, &c]);
    change(&app);
    app.answer(FIRST);
    assert!(app.has_exited(WAIT));
    let saved = (a.bytes(), b.bytes(), c.bytes());
    assert_eq!(saved, (b"2a".to_vec(), b"b".to_vec(), b"1c".to_vec()));
}

#[test]
fn saving_every_document() {
    let a = TempFile::new("todo1.cs", b"a");
    let b = TempFile::new("todo2.cs", b"b");
    let mixed = TempFile::new("todo3.txt", b"1\r\n2\n");
    let app = App::start_many(&[&a, &b, &mixed]);
    let change = |file: &str| {
        app.type_text("x");
        app.wait_title(&format!("*{file}, modificado"));
    };
    change("todo3.txt");
    app.command(command::NEXT_TAB);
    app.wait_title("todo1.cs");
    change("todo1.cs");
    app.command(command::NEXT_TAB);
    app.wait_title("todo2.cs");
    change("todo2.cs");
    app.command(command::SAVE_ALL);
    // Solo se muestra el que necesita una respuesta; al cancelar no se toca.
    app.dialog();
    app.wait_title("*todo3.txt, modificado");
    app.answer(CANCEL);
    app.wait_title("todo2.cs");
    assert_eq!((a.bytes(), b.bytes()), (b"xa".to_vec(), b"xb".to_vec()));
    assert_eq!(mixed.bytes(), b"1\r\n2\n");
    let names = ["todo1.cs", "todo2.cs", "todo3.txt, modificado"];
    assert_eq!(app.tab_names(), names);
    app.command(command::SAVE_ALL);
    app.answer(FIRST);
    app.wait_title("todo2.cs");
    assert_eq!(mixed.bytes(), b"x1\r\n2\r\n");
}

#[test]
fn blocks_fold_in_other_languages() {
    let page = TempFile::new(
        "pagina.html",
        b"<main>\r\n<p>\r\nuno\r\n</p>\r\n</main>\r\n",
    );
    let app = App::start(Some(&page.0));
    app.select(8, 8);
    app.command(command::BLOCK);
    app.wait_for("final de la etiqueta", || {
        (app.selected() == (15, 15)).then_some(())
    });
    app.command(command::BLOCK);
    app.wait_for("principio de la etiqueta", || {
        (app.selected() == (7, 7)).then_some(())
    });
    app.command(command::FOLD);
    app.key(app.editor(), VK_DOWN);
    // Bajo la cabecera se salta hasta el final de `main`.
    app.wait_for("salto", || (app.selected() == (20, 20)).then_some(()));
}

#[test]
fn a_change_in_a_hidden_tab_is_not_lost_on_exit() {
    let a = TempFile::new("oculta1.cs", b"a");
    let b = TempFile::new("oculta2.cs", b"b");
    let app = App::start_many(&[&a, &b]);
    app.type_text("x");
    app.command(command::NEXT_TAB);
    app.wait_title("oculta1.cs");
    app.close();
    app.dialog();
    // Al preguntar se muestra el documento del que se habla.
    app.wait_title("*oculta2.cs, modificado");
    app.answer(FIRST);
    assert!(app.has_exited(WAIT));
    assert_eq!(b.bytes(), b"xb");
}

#[test]
fn tabs_can_be_used_with_the_keyboard() {
    let a = TempFile::new("teclado1.cs", b"a");
    let b = TempFile::new("teclado2.cs", b"b");
    let app = App::start_many(&[&a, &b]);
    let focus = || unsafe {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let thread = GetWindowThreadProcessId(app.window.get(), None);
        GetGUIThreadInfo(thread, &mut info).unwrap();
        info.hwndFocus
    };
    let wait_focus = |target: HWND| {
        app.wait_for("foco", || (focus() == target).then_some(()));
    };
    let press = |target, key: VIRTUAL_KEY| unsafe {
        PostMessageW(Some(target), WM_KEYDOWN, WPARAM(key.0.into()), LPARAM(1)).unwrap();
    };
    let (editor, bar) = (app.editor(), app.tab_bar());
    app.chord(editor, &[VK_CONTROL], VK_TAB, || {
        app.title().starts_with("teclado1")
    });
    wait_focus(app.editor());
    press(app.editor(), VK_F6);
    wait_focus(bar);
    // Las flechas cambian de documento sin salir de la barra.
    press(bar, VK_RIGHT);
    app.wait_title("teclado2.cs");
    wait_focus(bar);
    press(bar, VK_RETURN);
    wait_focus(app.editor());
    app.type_text("z");
    app.wait_title("*teclado2.cs, modificado");
}

#[test]
fn colors_are_kept_or_updated_when_switching_tabs() {
    let a = TempFile::new("color1.cs", b"class A { }\n");
    let b = TempFile::new("color2.cs", b"class B { }\n");
    let app = App::start_many(&[&a, &b]);
    app.enable_color();
    let colored = |expected: bool| {
        app.wait_for("color", || {
            ((app.color_at(0) != tomAutoColor.0) == expected).then_some(())
        });
    };
    colored(true);
    app.command(command::NEXT_TAB);
    app.wait_title("color1.cs");
    colored(true);
    app.command(command::COLOR);
    colored(false);
    app.command(command::NEXT_TAB);
    app.wait_title("color2.cs");
    colored(false);
    app.command(command::COLOR);
    colored(true);
    app.command(command::NEXT_TAB);
    app.wait_title("color1.cs");
    colored(true);
    app.type_text("class ");
    colored(true);
    app.wait_title("*color1.cs, modificado");
}

/// `cargo test --release --test app measure_tabs -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn measure_tabs() {
    let files: Vec<TempFile> = (0..20)
        .map(|i| {
            let line = "    private int valor = 12345; // comentario\r\n";
            TempFile::new(&format!("pestaña{i}.cs"), line.repeat(220).as_bytes())
        })
        .collect();
    for count in [1, 5, 20] {
        let app = App::start_many(&files.iter().take(count).collect::<Vec<_>>());
        app.enable_color();
        std::thread::sleep(Duration::from_secs(2));
        for _ in 0..count * 2 {
            app.command(command::NEXT_TAB);
        }
        std::thread::sleep(Duration::from_millis(count as u64 * 100));
        let m = app.memory();
        println!(
            "{count} pestañas de 10 KiB: working set {:.1} MiB, privada {:.1} MiB",
            m.WorkingSetSize as f64 / 1_048_576.0,
            m.PrivateUsage as f64 / 1_048_576.0
        );
    }
}

/// Carpeta de prueba con algunos archivos.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new(name: &str, files: &[&str]) -> Self {
        let root = std::env::temp_dir().join(format!("ace-{}-{name}", std::process::id()));
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        Self(root)
    }

    fn title(&self, file: &str) -> String {
        format!("{file} - {}", self.0.file_name().unwrap().display())
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn folder_tree_with_the_keyboard() {
    let folder = TempFolder::new("arbol", &["b.txt", "a\\uno.txt", "a\\dos.txt"]);
    fs::create_dir(folder.0.join("vacia")).unwrap();
    let app = App::start(Some(&folder.0));
    app.wait_title(&folder.title("Sin título"));
    let root = folder.0.file_name().unwrap().to_string_lossy().into_owned();
    let names = |extra: &[&str]| {
        let mut all = vec![root.clone(), "a".into()];
        all.extend(extra.iter().map(|s| (*s).to_owned()));
        all.extend(["vacia".into(), "b.txt".into()]);
        all
    };
    assert_eq!(app.tree_items(), names(&[]));
    // F6 pasa por el texto, la carpeta y las pestañas.
    let tree = app.tree();
    app.wait_focus(app.editor());
    app.key(app.editor(), VK_F6);
    app.wait_focus(tree);
    app.key(tree, VK_F6);
    app.wait_focus(app.tab_bar());
    app.key(app.tab_bar(), VK_F6);
    app.wait_focus(app.editor());
    app.command(command::FOCUS_TREE);
    app.wait_focus(tree);
    // Flecha derecha lee la carpeta; Intro abre el archivo.
    app.key(tree, VK_DOWN);
    app.key(tree, VK_RIGHT);
    app.wait_for("carpeta expandida", || {
        (app.tree_items() == names(&["dos.txt", "uno.txt"])).then_some(())
    });
    app.key(tree, VK_DOWN);
    app.key(tree, VK_RETURN);
    app.wait_title(&folder.title("dos.txt"));
    app.wait_focus(app.editor());
    // Al actualizar aparecen los archivos nuevos y nada se contrae.
    fs::write(folder.0.join("a\\tres.txt"), b"").unwrap();
    app.command(command::REFRESH_FOLDER);
    app.wait_for("archivo nuevo", || {
        (app.tree_items() == names(&["dos.txt", "tres.txt", "uno.txt"])).then_some(())
    });
    // Ocultar el árbol no deja el foco perdido.
    app.command(command::FOCUS_TREE);
    app.wait_focus(tree);
    app.command(command::TOGGLE_TREE);
    app.wait_focus(app.editor());
    app.command(command::CLOSE_FOLDER);
    app.wait_title("dos.txt");
}

#[test]
fn opening_a_file_by_name() {
    let files = [
        "src\\app.rs",
        "src\\apoyo.rs",
        "leeme.txt",
        "node_modules\\app.js",
    ];
    let folder = TempFolder::new("nombre", &files);
    let app = App::start(Some(&folder.0));
    app.command(command::QUICK_OPEN);
    let wait_list = |expected: &[&str]| {
        app.wait_for("lista", || (app.list_items() == expected).then_some(()));
    };
    wait_list(&["apoyo.rs, src", "app.rs, src", "leeme.txt"]);
    app.fill(field::FILTER, "zzz");
    wait_list(&[]);
    app.press(field::OPEN);
    // Sin resultados sigue abierto.
    std::thread::sleep(Duration::from_millis(100));
    app.fill(field::FILTER, "src ap");
    wait_list(&["apoyo.rs, src", "app.rs, src"]);
    // Flecha abajo lleva a la lista.
    let item = |id: u16| unsafe { GetDlgItem(Some(app.dialog()), id.into()) }.unwrap();
    app.key(item(field::FILTER), VK_DOWN);
    app.wait_focus(item(field::LIST));
    app.key(item(field::LIST), VK_DOWN);
    app.press(field::OPEN);
    app.wait_no_dialog();
    app.wait_title(&folder.title("app.rs"));
}

#[test]
fn two_step_shortcut_opens_the_folder_dialog() {
    let app = App::start(None);
    let ctrl = [VK_CONTROL];
    // El primer paso no tiene efecto visible: se da tiempo a que se lea.
    let settle = || {
        std::thread::sleep(Duration::from_millis(300));
        true
    };
    // Un segundo paso sin acción no hace nada ni escribe en el texto.
    app.chord(app.editor(), &ctrl, VK_K, settle);
    app.key(app.editor(), VK_D);
    std::thread::sleep(Duration::from_millis(100));
    assert!(app.find("#32770").is_none());
    app.wait_text("");
    let steps = || {
        app.chord(app.editor(), &ctrl, VK_K, settle);
        app.chord(app.editor(), &ctrl, VK_O, || app.find("#32770").is_some());
    };
    steps();
    let mut title = [0; 64];
    let n = unsafe { GetWindowTextW(app.dialog(), &mut title) } as usize;
    assert_eq!(String::from_utf16_lossy(&title[..n]), "Abrir carpeta");
}

#[test]
fn the_shortcut_list_can_be_read_line_by_line() {
    let app = App::start(None);
    app.command(command::SHORTCUTS);
    app.dialog();
    let items = app.list_items();
    assert!(items.contains(&"Ctrl+F: Buscar".to_owned()), "{items:?}");
    assert!(items.contains(&"Ctrl+K Ctrl+O: Abrir carpeta".to_owned()));
    assert!(items.len() > 35);
    let list = unsafe { GetDlgItem(Some(app.dialog()), field::LIST.into()) }.unwrap();
    app.wait_focus(list);
    let position = || unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0;
    assert_eq!(position(), 0);
    app.key(list, VK_DOWN);
    app.wait_for("segundo elemento", || (position() == 1).then_some(()));
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    app.wait_focus(app.editor());
}

#[test]
fn control_and_arrows_scroll_without_moving_the_caret() {
    let file = TempFile::new("largo.txt", &b"x\n".repeat(300));
    let app = App::start(Some(&file.0));
    let top = || unsafe { SendMessageW(app.editor(), 0x00CE, None, None) }.0;
    assert_eq!(top(), 0);
    // Windows Server pierde a veces el Ctrl de la primera combinación simulada,
    // y entonces el editor recibe solo la flecha.
    let limit = Duration::from_secs(3);
    let worked = (0..3).any(|_| {
        app.select(0, 0);
        app.try_chord(app.editor(), &[VK_CONTROL], VK_DOWN, limit, || top() == 1)
    });
    assert!(worked, "Ctrl+flecha abajo no desplaza");
    assert_eq!(app.selected(), (0, 0));
}

#[test]
fn replace_all_has_its_own_keys() {
    for modifiers in [[VK_CONTROL, VK_MENU], [VK_CONTROL, VK_SHIFT]] {
        let file = TempFile::new(&format!("todo{}.cs", modifiers[1].0), b"a a\n");
        let app = App::start(Some(&file.0));
        app.command(command::REPLACE);
        app.fill(field::FIND, "a");
        app.fill(field::REPLACE, "b");
        let own = app.dialog();
        let target = unsafe { GetDlgItem(Some(own), field::REPLACE.into()) }.unwrap();
        app.chord(target, &modifiers, VK_RETURN, || app.dialog() != own);
        app.answer(FIRST);
        app.wait_no_dialog();
        app.wait_text("b b\r");
    }
}

#[test]
fn shortcuts_can_be_changed_in_a_file() {
    let folder = std::env::temp_dir().join(format!("ace-atajos-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("atajos.json");
    let app = App::launch_with(&[], &folder);
    app.wait_window();
    assert_eq!(app.menu_text(command::FIND), "&Buscar…\tCtrl+F");
    assert_eq!(
        app.menu_text(command::EXIT),
        "&Salir\tAlt+F4 o Ctrl+Mayús+W"
    );

    // La primera vez crea el archivo con los atajos en uso y lo abre.
    app.command(command::EDIT_SHORTCUTS);
    app.wait_title("atajos.json");
    let json = fs::read_to_string(&file).unwrap();
    assert!(json.contains(r#""buscar": "Ctrl+F""#), "{json}");

    // Al volver a la ventana se aplican los cambios.
    let activate = || unsafe {
        PostMessageW(Some(app.window.get()), WM_ACTIVATE, WPARAM(1), LPARAM(0)).unwrap();
    };
    fs::write(&file, json.replace(r#""Ctrl+F""#, r#""Ctrl+D""#)).unwrap();
    activate();
    app.wait_for("menú nuevo", || {
        (app.menu_text(command::FIND) == "&Buscar…\tCtrl+D").then_some(())
    });
    app.chord(app.editor(), &[VK_CONTROL], VK_D, || {
        app.find("#32770").is_some()
    });
    app.press(CANCEL as u16);
    app.wait_no_dialog();

    // A un archivo de una versión anterior le añade lo que falta.
    let old = "{ \"buscar\": \"Ctrl+D\", \"buscarReferencias\": \"Alt+F12\" }";
    fs::write(&file, old).unwrap();
    activate();
    app.wait_for("referencias", || {
        let text = app.menu_text(command::REFERENCES);
        text.ends_with("\tAlt+F12").then_some(())
    });
    app.command(command::EDIT_SHORTCUTS);
    app.wait_for("archivo completo", || {
        let text = app.text().ok()?;
        (text.contains("  \"Código\": {\r") && text.contains("\"irAImplementacion\": \"Ctrl+F12\""))
            .then_some(())
    });
    let json = fs::read_to_string(&file).unwrap();
    assert!(json.contains(r#""buscar": "Ctrl+D""#) && json.contains(r#""Alt+F12""#));
    let copy = folder.join("atajos.anterior.json");
    assert_eq!(fs::read_to_string(&copy).unwrap(), old);
    fs::remove_file(copy).unwrap();
    assert_eq!(app.menu_text(command::FIND), "&Buscar…\tCtrl+D");

    // Un error se explica una sola vez y no deja sin atajos.
    fs::write(&file, "{ esto no es JSON").unwrap();
    activate();
    app.dialog();
    let errors = app.list_items();
    assert!(errors[0].contains("línea 1"), "{errors:?}");
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    assert_eq!(app.menu_text(command::FIND), "&Buscar…\tCtrl+F");
    app.chord(app.editor(), &[VK_CONTROL], VK_F, || {
        app.find("#32770").is_some()
    });
    assert_eq!(fs::read(&file).unwrap(), b"{ esto no es JSON");
    drop(app);
    fs::remove_file(&file).unwrap();
    fs::remove_dir(&folder).unwrap();
}

#[test]
fn preferences_are_applied_saved_and_remembered() {
    let folder = TempFolder::new("preferencias", &["proyecto\\a.txt"]);
    let config = folder.0.join("config");
    let project = folder.0.join("proyecto");
    let app = App::launch_with(&[&project], &config);
    app.wait_window();
    let left = |window: HWND| {
        let mut place = Default::default();
        unsafe { GetWindowRect(window, &mut place) }.unwrap();
        place.left
    };
    assert!(left(app.tree()) > left(app.editor()), "árbol a la derecha");

    app.command(command::PREFERENCES);
    let automation: IUIAutomation = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap()
    };
    let item = |id: u16| unsafe { GetDlgItem(Some(app.dialog()), id.into()) }.unwrap();
    for (id, name) in [
        (field::FONT, "Letra:"),
        (field::FONT_SIZE, "Tamaño, de 6 a 72:"),
        (field::TAB_WIDTH, "Ancho del tabulador:"),
        (field::THEME, "Tema:"),
        (field::COLOR, "Color de sintaxis:"),
        (field::TREE_SIDE, "Árbol de la carpeta:"),
        (field::IGNORED, "Carpetas ignoradas:"),
        (field::WRAP, "Ajustar las líneas al ancho de la ventana"),
    ] {
        let element = unsafe { automation.ElementFromHandle(item(id)) }.unwrap();
        assert_eq!(string(&unsafe { element.CurrentName() }.unwrap()), name);
    }
    // Un valor imposible no cierra el diálogo y lleva al campo.
    app.fill(field::FONT_SIZE, "500");
    app.press(field::SAVE);
    app.wait_focus(item(field::FONT_SIZE));
    assert!(!config.exists(), "no se guarda nada incorrecto");
    app.fill(field::FONT_SIZE, "20");
    app.fill(field::TAB_WIDTH, "2");
    unsafe {
        SendMessageW(item(field::TREE_SIDE), CB_SETCURSEL, Some(WPARAM(1)), None);
        SendMessageW(item(field::SPACES), BM_CLICK, None, None);
    }
    app.press(field::SAVE);
    app.wait_no_dialog();
    app.wait_for("árbol a la izquierda", || {
        (left(app.tree()) < left(app.editor())).then_some(())
    });
    // Tab usa espacios hasta la siguiente columna.
    app.type_text("a");
    app.key(app.editor(), VK_TAB);
    app.wait_text("a ");
    app.command(command::ZOOM_IN);
    let file = config.join("preferencias.json");
    app.wait_for("preferencias guardadas", || {
        let json = fs::read_to_string(&file).ok()?;
        (json.contains("\"puntos\": 21") && json.contains("izquierda")).then_some(())
    });
    drop(app);

    let again = App::launch_with(&[&project], &config);
    again.wait_window();
    assert!(left(again.tree()) < left(again.editor()), "se recuerda");
}

#[test]
fn changing_the_font_keeps_colors_and_undo() {
    let file = TempFile::new("letra.cs", b"class A { }\n");
    let app = App::start(Some(&file.0));
    app.enable_color();
    let colored = || {
        app.wait_for("color", || {
            (app.color_at(0) != tomAutoColor.0).then_some(())
        });
    };
    colored();
    app.type_text("class ");
    app.command(command::ZOOM_IN);
    app.command(command::WRAP);
    colored();
    app.command(command::UNDO);
    app.wait_text("class A { }\r");
    app.wait_title("letra.cs");
}

#[test]
fn language_and_read_only_can_be_chosen() {
    let file = TempFile::new("elegir.txt", b"class A { }\n");
    let app = App::start(Some(&file.0));
    app.enable_color();
    app.command(command::LANGUAGE);
    app.dialog();
    let position = app.wait_for("lenguajes", || {
        app.list_items().iter().position(|l| l == "C#")
    });
    let list = unsafe { GetDlgItem(Some(app.dialog()), field::LIST.into()) }.unwrap();
    unsafe { SendMessageW(list, LB_SETCURSEL, Some(WPARAM(position)), None) };
    app.press(field::OPEN);
    app.wait_no_dialog();
    app.wait_for("color de C#", || {
        (app.color_at(0) != tomAutoColor.0).then_some(())
    });
    app.command(command::READ_ONLY);
    app.wait_title("elegir.txt, solo lectura");
    app.type_text("x");
    app.command(command::READ_ONLY);
    app.wait_title("elegir.txt");
    app.type_text("y");
    app.wait_text("yclass A { }\r");
    // Recargar conserva el lenguaje elegido.
    fs::write(&file.0, b"class B { }\n").unwrap();
    app.command(command::SAVE);
    app.answer(FIRST);
    app.wait_text("class B { }\r");
    app.wait_for("color tras recargar", || {
        (app.color_at(0) != tomAutoColor.0).then_some(())
    });
}

#[test]
fn numeric_keypad_changes_the_font_size() {
    let app = App::start(None);
    let file = app.config.as_ref().unwrap().join("preferencias.json");
    for (key, size) in [
        (VK_ADD, 12),
        (VK_ADD, 13),
        (VK_SUBTRACT, 12),
        (VK_NUMPAD0, 11),
    ] {
        let expected = format!("\"puntos\": {size}");
        app.chord(app.editor(), &[VK_CONTROL], key, || {
            fs::read_to_string(&file).is_ok_and(|json| json.contains(&expected))
        });
    }
    app.wait_text("");
}

#[test]
fn the_window_opens_as_it_was_closed() {
    let folder = TempFolder::new("ventana", &["x.txt"]);
    let config = folder.0.join("config");
    let launch = || {
        let app = App::launch_with(&[], &config);
        app.wait_window();
        app
    };
    let place = |app: &App| {
        let mut rect = Default::default();
        unsafe { GetWindowRect(app.window.get(), &mut rect) }.unwrap();
        (rect.left, rect.top, rect.right, rect.bottom)
    };
    let maximized = |app: &App| unsafe { IsZoomed(app.window.get()) }.as_bool();
    let close = |app: App| {
        app.close();
        assert!(app.has_exited(WAIT));
    };

    let app = launch();
    assert!(!maximized(&app));
    unsafe { MoveWindow(app.window.get(), 60, 70, 700, 500, true) }.unwrap();
    let normal = place(&app);
    let _ = unsafe { ShowWindow(app.window.get(), SW_MAXIMIZE) };
    app.wait_for("maximizada", || maximized(&app).then_some(()));
    close(app);

    let app = launch();
    app.wait_for("sigue maximizada", || maximized(&app).then_some(()));
    app.wait_focus(app.editor());
    // Al restaurarla recupera su tamaño anterior.
    let _ = unsafe { ShowWindow(app.window.get(), SW_RESTORE) };
    app.wait_for("tamaño anterior", || (place(&app) == normal).then_some(()));
    close(app);

    let app = launch();
    assert!(!maximized(&app));
    assert_eq!(place(&app), normal);
}

#[test]
fn a_folder_remembers_its_open_files() {
    let folder = TempFolder::new("recordar", &["p\\a.txt", "p\\b.txt", "p\\c.txt"]);
    let (project, config) = (folder.0.join("p"), folder.0.join("config"));
    fs::write(project.join("b.txt"), "línea\n".repeat(300)).unwrap();
    let launch = |paths: &[&Path]| {
        let app = App::launch_with(paths, &config);
        app.wait_window();
        app
    };
    let title = |file: &str| format!("{file} - p");
    let close = |app: App| {
        app.close();
        assert!(app.has_exited(WAIT));
    };

    let app = launch(&[&project, &project.join("a.txt"), &project.join("b.txt")]);
    app.wait_title(&title("b.txt"));
    // Línea 201, columna 3.
    app.select(200 * 6 + 2, 200 * 6 + 2);
    app.command(command::NEW);
    app.command(command::PREVIOUS_TAB);
    app.wait_title(&title("b.txt"));
    close(app);

    // Vuelven los archivos, el activo y el cursor, que además está a la vista.
    let app = launch(&[&project]);
    app.wait_title(&title("b.txt"));
    assert_eq!(app.tab_names().len(), 2, "{:?}", app.tab_names());
    assert_eq!(app.selected(), (1202, 1202));
    app.wait_focus(app.editor());
    app.wait_for("vista en el cursor", || {
        let first = unsafe { SendMessageW(app.editor(), EM_GETFIRSTVISIBLELINE, None, None) }.0;
        (100..=200).contains(&first).then_some(())
    });
    close(app);

    // Sin carpeta no se recupera nada, y tampoco cambia lo recordado.
    let app = launch(&[]);
    app.wait_title("Sin título");
    close(app);

    // Un archivo borrado se omite sin diálogos.
    fs::remove_file(project.join("b.txt")).unwrap();
    let app = launch(&[&project]);
    app.wait_title(&title("a.txt"));
    assert_eq!(app.tab_names().len(), 1);
    assert!(app.find("#32770").is_none());
    close(app);

    // Se puede desactivar.
    let preferences = config.join("preferencias.json");
    fs::write(&preferences, r#"{ "recordarArchivos": false }"#).unwrap();
    let app = launch(&[&project]);
    app.wait_title(&title("Sin título"));
}

#[test]
fn code_navigation_between_files() {
    let folder = TempFolder::new("navegar", &["x.txt"]);
    let write = |name: &str, text: &str| fs::write(folder.0.join(name), text).unwrap();
    write(
        "a.cs",
        "class A {\n  void Uno() { Dos(); }\n  void Dos() { new Cliente(); }\n}\n",
    );
    write("b.cs", "namespace N;\nclass Cliente { }\n");
    write("c.cs", "class C { Cliente x; Nada y; void Dos() { } }\n");
    let app = App::launch_with(
        &[&folder.0, &folder.0.join("a.cs")],
        &folder.0.join("config"),
    );
    app.wait_window();
    app.wait_title(&folder.title("a.cs"));
    let text = fs::read_to_string(folder.0.join("a.cs")).unwrap();
    let at = |part: &str| text.find(part).unwrap() as i32;
    let wait_caret = |position: i32| {
        app.wait_for(
            &format!("cursor en {position}, está en {:?}", app.selected()),
            || (app.selected() == (position, position)).then_some(()),
        );
    };
    let go = |position: i32| app.select(position, position);

    // F12 en el mismo archivo y vuelta con Alt+Izquierda.
    go(at("Dos();"));
    app.key(app.editor(), VK_F12);
    wait_caret(at("Dos() {"));
    app.command(command::BACK);
    wait_caret(at("Dos();"));
    app.command(command::FORWARD);
    wait_caret(at("Dos() {"));

    // A otro archivo, que se abre en su pestaña, y vuelta.
    go(at("Cliente()"));
    app.command(command::DEFINITION);
    app.wait_title(&folder.title("b.cs"));
    wait_caret("namespace N;\nclass ".len() as i32);
    app.wait_focus(app.editor());
    app.command(command::BACK);
    app.wait_title(&folder.title("a.cs"));
    wait_caret(at("Cliente()"));

    // Las referencias se eligen en una lista.
    app.command(command::REFERENCES);
    app.dialog();
    let items = app.wait_for("referencias", || {
        let items = app.list_items();
        (items.len() == 3).then_some(items)
    });
    assert_eq!(items[0], "a.cs, línea 3: void Dos() { new Cliente(); }");
    assert_eq!(
        items[2],
        "c.cs, línea 1: class C { Cliente x; Nada y; void Dos() { } }"
    );
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    wait_caret(at("Cliente()"));

    // Símbolos: empieza en el actual, se filtra y se salta.
    app.command(command::SYMBOLS);
    app.dialog();
    let wait_list = |expected: &[&str]| {
        app.wait_for("símbolos", || (app.list_items() == expected).then_some(()));
    };
    wait_list(&[
        "A, clase, línea 1",
        "Uno, método de A, línea 2",
        "Dos, método de A, línea 3",
    ]);
    let list = unsafe { GetDlgItem(Some(app.dialog()), field::LIST.into()) }.unwrap();
    app.wait_for("símbolo actual", || {
        let position = unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0;
        (position == 2).then_some(())
    });
    app.fill(field::FILTER, "uno");
    wait_list(&["Uno, método de A, línea 2"]);
    app.press(field::OPEN);
    app.wait_no_dialog();
    wait_caret(at("Uno"));

    app.command(command::NEXT_SYMBOL);
    wait_caret(at("Dos() {"));
    app.command(command::PREVIOUS_SYMBOL);
    app.command(command::PREVIOUS_SYMBOL);
    wait_caret(at("A {"));
    app.command(command::BLOCK);
    wait_caret(text.rfind('}').unwrap() as i32);
    app.command(command::BLOCK);
    wait_caret(at("{"));
    app.wait_title(&folder.title("a.cs"));
}

#[test]
fn code_navigation_is_spoken() {
    let folder = TempFolder::new("oir", &["x.txt"]);
    fs::write(
        folder.0.join("a.cs"),
        "class A { void Uno() { Nada(); } }\n",
    )
    .unwrap();
    let app = App::launch_with(
        &[&folder.0, &folder.0.join("a.cs")],
        &folder.0.join("config"),
    );
    app.wait_window();
    let automation: IUIAutomation = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap()
    };
    let heard = listen(&automation, app.window.get());
    let expect = |id: u16, expected: &str| {
        app.command(id);
        let text = heard.recv_timeout(WAIT).unwrap();
        assert!(text.starts_with(expected), "{text}");
    };
    app.select(24, 24);
    expect(
        command::DEFINITION,
        "Definiciones de Nada: ninguna en la carpeta",
    );
    expect(command::REFERENCES, "No hay más referencias a Nada");
    // Un archivo que no se pudo revisar no se calla.
    let big = fs::File::create(folder.0.join("enorme.cs")).unwrap();
    big.set_len(3 * 1024 * 1024).unwrap();
    app.command(command::DEFINITION);
    let text = heard.recv_timeout(WAIT).unwrap();
    assert!(text.ends_with(". 1 archivo sin revisar"), "{text}");
    expect(command::CONTEXT, "método Uno, clase A");
    expect(command::BACK, "No hay una posición anterior");
    expect(command::BLOCK, "Final, línea 1");
    expect(command::PREVIOUS_SYMBOL, "método Uno, línea 1");
    app.select(8, 8);
    expect(command::DEFINITION, "No hay ningún nombre");
    app.command(command::NEW);
    let _ = heard.recv_timeout(WAIT);
    expect(command::SYMBOLS, "La navegación de código funciona en");
}

#[test]
fn doubts_and_libraries_are_spoken() {
    let folder = TempFolder::new("dudas", &["x.txt"]);
    let text = "class A { string s; void F() { s.Trim(); raro.Dos(); raro.Tres(); } }\n";
    fs::write(folder.0.join("a.cs"), text).unwrap();
    let other = "class B { void Dos() { } void Tres() { } }\nclass C { void Tres() { } }\n";
    fs::write(folder.0.join("b.cs"), other).unwrap();
    let paths = [&*folder.0, &folder.0.join("a.cs")];
    let app = App::launch_with(&paths, &folder.0.join("config"));
    app.wait_window();
    app.wait_title(&folder.title("a.cs"));
    let automation: IUIAutomation = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap()
    };
    let heard = listen(&automation, app.window.get());
    let go = |part: &str| {
        let at = i32::try_from(text.find(part).unwrap()).unwrap();
        app.select(at, at);
        app.command(command::DEFINITION);
    };
    go("Trim");
    assert_eq!(
        heard.recv_timeout(WAIT).unwrap(),
        "Trim es de string, que no está en la carpeta"
    );
    // Sin conocer el tipo no se afirma que sea esa.
    go("Tres");
    app.dialog();
    app.wait_for("posibles", || (app.list_items().len() == 2).then_some(()));
    let mut title = [0; 100];
    let length = unsafe { GetWindowTextW(app.dialog(), &mut title) } as usize;
    let title = String::from_utf16_lossy(&title[..length]);
    assert_eq!(title, "Definiciones posibles de Tres: 2");
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    go("Dos");
    app.wait_title(&folder.title("b.cs"));
    let mut said = heard.iter();
    assert!(said.any(|t| t.starts_with("Posible definición, b.cs")));
}

#[test]
fn folding_and_implementations_are_spoken() {
    let folder = TempFolder::new("contraer", &["x.txt"]);
    let text = "interface I\n{\n    void Uno();\n}\nclass A : I\n{\n    public void Uno()\n    {\n        int b;\n    }\n}\nclass C { void F(I i) { i.Uno(); } }\n";
    let path = folder.0.join("a.cs");
    fs::write(&path, text).unwrap();
    let paths = [&*folder.0, &*path];
    let app = App::launch_with(&paths, &folder.0.join("config"));
    app.wait_window();
    app.wait_title(&folder.title("a.cs"));
    let automation: IUIAutomation = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap()
    };
    let heard = listen(&automation, app.window.get());
    let expect = |expected: &str| {
        let until = Instant::now() + WAIT;
        let mut said = Vec::new();
        while !said.iter().any(|t| t == expected) {
            let left = until.saturating_duration_since(Instant::now());
            match heard.recv_timeout(left) {
                Ok(t) => said.push(t),
                Err(_) => panic!("no se oyó {expected:?}, sino {said:?}"),
            }
        }
    };
    let go = |part: &str| {
        let at = i32::try_from(text.find(part).unwrap()).unwrap();
        app.select(at, at);
        at
    };
    go("Uno(); }");
    app.command(command::IMPLEMENTATION);
    expect("línea 7: public void Uno()");
    app.command(command::IMPLEMENTATION);
    expect("No hay otra implementación de Uno");
    go("int b");
    app.command(command::FOLD);
    expect("Bloque contraído, 3 líneas. Ahora, línea 7: public void Uno()");
    // Se sale y se vuelve con las flechas.
    app.key(
        app.editor(),
        windows::Win32::UI::Input::KeyboardAndMouse::VK_UP,
    );
    std::thread::sleep(Duration::from_millis(400));
    app.key(app.editor(), VK_DOWN);
    expect("Contraído, 3 líneas");
    app.command(command::SAVE);
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    app.command(command::FOLD);
    expect("Bloque expandido, 3 líneas");
    app.command(command::FOLD);
    expect("Bloque contraído, 3 líneas");
    // Supr al final de la cabecera avisa y no borra.
    let at = go("()\n    {") + 2;
    app.select(at, at);
    app.key(
        app.editor(),
        windows::Win32::UI::Input::KeyboardAndMouse::VK_DELETE,
    );
    expect("Bloque expandido");
    app.wait_text(&text.replace('\n', "\r"));
}

#[test]
fn dialog_fields_have_accessible_names() {
    let app = App::start(None);
    let automation: IUIAutomation = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap()
    };
    let check = |id: u16, name: &str, kind| unsafe {
        let field = GetDlgItem(Some(app.dialog()), id.into()).unwrap();
        let element = automation.ElementFromHandle(field).unwrap();
        assert_eq!(string(&element.CurrentName().unwrap()), name);
        assert_eq!(element.CurrentControlType().unwrap(), kind);
        assert!(element.CurrentIsKeyboardFocusable().unwrap().as_bool());
    };
    app.command(command::REPLACE);
    check(field::FIND, "Buscar:", UIA_EditControlTypeId);
    check(field::REPLACE, "Reemplazar por:", UIA_EditControlTypeId);
    check(
        field::MATCH_CASE,
        "Coincidir mayúsculas",
        UIA_CheckBoxControlTypeId,
    );
    check(
        field::WHOLE_WORD,
        "Solo palabras completas",
        UIA_CheckBoxControlTypeId,
    );
    check(
        field::REPLACE_ALL,
        "Reemplazar todo",
        UIA_ButtonControlTypeId,
    );
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    app.command(command::GO_TO_LINE);
    check(field::LINE, "Línea, de 1 a 1:", UIA_EditControlTypeId);
}

/// Impide que otro proceso lea el archivo mientras exista.
fn block(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = fs::OpenOptions::new();
    options.read(true).share_mode(0).open(path).unwrap()
}

#[test]
fn blocked_preferences_are_never_replaced() {
    let folder = TempFolder::new("bloqueadas", &["config\\x.txt"]);
    let config = folder.0.join("config");
    let file = config.join("preferencias.json");
    let original = "{ \"puntos\": 30, \"tema\": \"oscuro\" }";
    fs::write(&file, original).unwrap();

    // Bloqueadas al arrancar: no se pueden dar por inexistentes.
    let lock = block(&file);
    let app = App::launch_with(&[], &config);
    app.wait_window();
    app.command(command::WRAP);
    app.answer(CANCEL);
    app.command(command::PREFERENCES);
    app.answer(CANCEL);
    drop(lock);
    assert_eq!(fs::read_to_string(&file).unwrap(), original);

    let saved = |points: &str| {
        app.wait_for("preferencias guardadas", || {
            let json = fs::read_to_string(&file).ok()?;
            (json.contains(points) && json.contains("oscuro")).then_some(())
        });
    };
    app.command(command::ZOOM_IN);
    saved("\"puntos\": 31");

    // Bloqueadas con el programa abierto.
    let lock = block(&file);
    let check_config = WM_APP + 2;
    unsafe { SendMessageW(app.window.get(), check_config, None, None) };
    drop(lock);
    app.command(command::ZOOM_IN);
    saved("\"puntos\": 32");
}

#[test]
fn blocked_sessions_are_never_replaced() {
    let folder = TempFolder::new("sesiones", &["p\\a.txt", "config\\x.txt"]);
    let config = folder.0.join("config");
    let file = config.join("sesiones.json");
    let original = r#"{ "carpetas": [{ "carpeta": "C:\\otra", "archivos": [] }] }"#;
    fs::write(&file, original).unwrap();
    let app = App::launch_with(&[&folder.0.join("p")], &config);
    app.wait_window();
    let lock = block(&file);
    app.close();
    assert!(app.has_exited(WAIT));
    drop(lock);
    let after = fs::read_to_string(&file).unwrap();
    assert!(after.contains("otra"), "{after}");
}

#[test]
fn windows_closed_together_keep_every_session() {
    let names = ["p1", "p2", "p3", "p4"];
    let folder = TempFolder::new("juntas", &["p1\\a", "p2\\a", "p3\\a", "p4\\a"]);
    let config = folder.0.join("config");
    let apps = names.map(|name| {
        let project = folder.0.join(name);
        let app = App::launch_with(&[&project, &project.join("a")], &config);
        app.wait_window();
        app.wait_title(&format!("a - {name}"));
        app
    });
    apps.iter().for_each(App::close);
    assert!(apps.iter().all(|app| app.has_exited(WAIT)));
    let json = fs::read_to_string(config.join("sesiones.json")).unwrap();
    for name in names {
        assert!(json.contains(&format!("{name}\\\\a")), "{name}: {json}");
    }
}

#[test]
fn changes_are_found_even_without_notifications() {
    let file = TempFile::new("sin avisos.txt", b"x");
    let app = App::start(Some(&file.0));
    let mute = || unsafe {
        // EM_SETEVENTMASK
        SendMessageW(app.editor(), WM_USER + 69, None, Some(LPARAM(0)));
    };
    mute();
    app.type_text("a");
    app.command(command::SAVE);
    // Mientras el editor sustituye el archivo, un instante no se puede leer.
    app.wait_for("guardado", || {
        fs::read(&file.0).is_ok_and(|b| b == b"ax").then_some(())
    });
    mute();
    app.type_text("b");
    app.close();
    app.answer(FIRST);
    assert!(app.has_exited(WAIT));
    assert_eq!(file.bytes(), b"abx");
}

#[test]
fn a_very_large_file_is_confirmed_first() {
    let file = TempFile::new("enorme.txt", b"");
    let big = fs::OpenOptions::new().write(true).open(&file.0).unwrap();
    big.set_len(21 * 1024 * 1024).unwrap();
    drop(big);
    let app = App::launch(Some(&file.0));
    app.answer(CANCEL);
    app.wait_window();
    app.wait_title("Sin título");
    assert!(app.find("#32770").is_none(), "cancelar no muestra errores");
    drop(app);

    // Al aceptar se intenta abrir: son ceros, así que se rechaza por binario.
    let app = App::launch(Some(&file.0));
    app.answer(FIRST);
    app.answer(CANCEL);
    app.wait_window();
}

#[test]
fn a_result_waits_for_the_open_dialog() {
    let folder = TempFolder::new("esperar", &["x.txt"]);
    fs::write(folder.0.join("a.cs"), "class A { Otra x; }\n").unwrap();
    fs::write(folder.0.join("b.cs"), "class Otra { }\n").unwrap();
    let paths = [&*folder.0, &folder.0.join("a.cs")];
    let app = App::launch_with(&paths, &folder.0.join("config"));
    app.wait_window();
    app.wait_title(&folder.title("a.cs"));
    app.select(10, 10);
    app.command(command::DEFINITION);
    app.command(command::FIND);
    app.dialog();
    std::thread::sleep(Duration::from_millis(300));
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    app.wait_title(&folder.title("b.cs"));
}

/// El mensaje que provoca el fallo solo existe al compilar para desarrollo.
#[cfg(debug_assertions)]
#[test]
fn an_internal_error_keeps_a_copy_of_the_changes() {
    let folder = TempFolder::new("fallo", &["a.txt", "b.txt"]);
    let config = folder.0.join("config");
    let paths = [&*folder.0.join("a.txt"), &folder.0.join("b.txt")];
    let before = fs::read(paths[0]).unwrap();
    let app = App::launch_with(&paths, &config);
    app.wait_window();
    app.command(command::PREVIOUS_TAB);
    app.wait_title("a.txt");
    app.type_text("nuevo");
    app.wait_title("*a.txt, modificado");
    let fail = WM_APP + 99;
    unsafe { PostMessageW(Some(app.window.get()), fail, WPARAM(0), LPARAM(0)) }.unwrap();
    app.answer(CANCEL);
    assert!(app.has_exited(WAIT));
    assert_eq!(fs::read(paths[0]).unwrap(), before, "el original no cambia");
    let copies = fs::read_dir(config.join("recuperados")).unwrap();
    let copy = copies.map(|c| c.unwrap().path()).next().unwrap();
    let names: Vec<_> = fs::read_dir(&copy).unwrap().collect();
    assert_eq!(names.len(), 1, "solo el que tenía cambios");
    let text = fs::read(copy.join("1-a.txt")).unwrap();
    assert_eq!(text, [b"nuevo", before.as_slice()].concat());
}

#[test]
fn new_window_is_another_process() {
    let app = App::start(None);
    app.command(command::NEW_WINDOW);
    let other = app.wait_for("segunda ventana", || app.other_window());
    unsafe { PostMessageW(Some(other), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    app.wait_for("cierre de la segunda", || {
        app.other_window().is_none().then_some(())
    });
    assert!(!app.has_exited(Duration::ZERO), "la primera sigue abierta");
}

/// `cargo test --release --test app -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "medición"]
fn measure_start() {
    let mib = |bytes: usize| bytes as f64 / 1_048_576.0;
    let mut starts: Vec<f64> = (0..10)
        .map(|_| {
            let start = Instant::now();
            let app = App::start(None);
            unsafe { SendMessageW(app.window.get(), WM_NULL, None, None) };
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    starts.sort_by(f64::total_cmp);
    println!(
        "arranque caliente: mediana {:.0} ms, p95 {:.0} ms",
        (starts[4] + starts[5]) / 2.0,
        starts[9]
    );
    let app = App::start(None);
    std::thread::sleep(Duration::from_secs(2));
    let m = app.memory();
    println!(
        "vacía: working set {:.1} MiB, privada {:.1} MiB",
        mib(m.WorkingSetSize),
        mib(m.PrivateUsage)
    );
}

/// `cargo test --release --test app measure_files -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn measure_files() {
    let mib = |bytes: usize| bytes as f64 / 1_048_576.0;
    let line = "    private int valor = 12345; // comentario \"x\"\r\n";
    let extreme = "x = 1; ".repeat(1_048_576 / 7);
    for (name, content) in [
        ("10 KiB", line.repeat(10 * 1024 / line.len())),
        ("100 KiB", line.repeat(100 * 1024 / line.len())),
        ("1 MiB", line.repeat(1_048_576 / line.len())),
        ("5 MiB", line.repeat(5 * 1_048_576 / line.len())),
        ("línea única de 1 MiB", extreme),
    ] {
        let file = TempFile::new("medir.cs", content.as_bytes());
        let start = Instant::now();
        let app = App::start(Some(&file.0));
        unsafe { SendMessageW(app.window.get(), WM_NULL, None, None) };
        app.enable_color();
        let open = start.elapsed().as_millis();
        let mut keys: Vec<f64> = (0..60)
            .map(|_| {
                let start = Instant::now();
                app.type_text("a");
                let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                std::thread::sleep(Duration::from_millis(30));
                elapsed
            })
            .collect();
        keys.sort_by(f64::total_cmp);
        std::thread::sleep(Duration::from_secs(6));
        let m = app.memory();
        println!(
            "{name}: apertura {open} ms, tecla mediana {:.2} ms, máxima {:.1} ms, \
             working set {:.1} MiB, privada {:.1} MiB, pico {:.1} MiB",
            keys[30],
            keys[59],
            mib(m.WorkingSetSize),
            mib(m.PrivateUsage),
            mib(m.PeakWorkingSetSize)
        );
    }
}

/// `cargo test --release --test app measure_dialog -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn measure_dialog_memory() {
    let app = App::start(None);
    let show = |moment: &str| {
        std::thread::sleep(Duration::from_secs(3));
        let m = app.memory();
        println!(
            "{moment}: working set {:.1} MiB, privada {:.1} MiB",
            m.WorkingSetSize as f64 / 1_048_576.0,
            m.PrivateUsage as f64 / 1_048_576.0
        );
    };
    show("antes");
    for round in 1..=3 {
        app.command(command::OPEN);
        let dialog = app.dialog();
        std::thread::sleep(Duration::from_secs(2));
        unsafe { PostMessageW(Some(dialog), WM_COMMAND, WPARAM(CANCEL), LPARAM(0)) }.unwrap();
        app.wait_for("cierre", || app.find("#32770").is_none().then_some(()));
        show(&format!("tras abrir el diálogo {round} veces"));
    }
}

/// Revisa cada ventana con las reglas de Accessibility Insights:
/// `AXE_CLI=ruta\\AxeWindowsCLI.exe AXE_OUT=carpeta cargo test --test app
/// check_accessibility_rules -- --ignored --nocapture`
#[test]
#[ignore = "necesita AxeWindowsCLI"]
fn check_accessibility_rules() {
    let tool = std::env::var("AXE_CLI").expect("AXE_CLI");
    let output = std::env::var("AXE_OUT").expect("AXE_OUT");
    let folder = TempFolder::new("axe", &["a.cs", "b\\c.txt"]);
    let config = folder.0.join("config");
    let app = App::launch_with(&[&folder.0, &folder.0.join("a.cs")], &config);
    app.wait_window();
    let mut failed = Vec::new();
    for (name, id) in [
        ("principal", None),
        ("preferencias", Some(command::PREFERENCES)),
        ("buscar", Some(command::FIND)),
        ("reemplazar", Some(command::REPLACE)),
        ("linea", Some(command::GO_TO_LINE)),
        ("abrir-por-nombre", Some(command::QUICK_OPEN)),
        ("lenguaje", Some(command::LANGUAGE)),
        ("atajos", Some(command::SHORTCUTS)),
    ] {
        if let Some(id) = id {
            app.command(id);
            app.dialog();
        }
        let window = id.map_or(app.window.get(), |_| app.dialog());
        let scan = || {
            let arguments = format!(
                "--processid {} --scanid {name} \
                 --outputdirectory \"{output}\"",
                app.process.dwProcessId
            );
            app.run_beside(&tool, &arguments)
        };
        let code = scan();
        println!("{name}: código {code}");
        if code != 0 {
            failed.push(name);
        }
        // Control: un botón sin nombre debe detectarse en ese mismo diálogo.
        if id.is_some() {
            let button = unsafe { GetDlgItem(Some(window), CANCEL as i32) }.unwrap();
            unsafe {
                SendMessageW(
                    button,
                    WM_SETTEXT,
                    None,
                    Some(LPARAM(w!("").as_ptr() as isize)),
                )
            };
            assert_ne!(scan(), 0, "{name}: el analizador no ve el diálogo");
        }
        if id.is_some() {
            app.press(CANCEL as u16);
            app.wait_no_dialog();
        }
    }
    assert!(failed.is_empty(), "revisar en {output}: {failed:?}");
}

/// `cargo test --release --test app measure_folder -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn measure_folder() {
    let app = App::start(Some(Path::new(env!("CARGO_MANIFEST_DIR"))));
    let show = |moment: &str| {
        std::thread::sleep(Duration::from_secs(1));
        let m = app.memory();
        println!(
            "{moment}: working set {:.1} MiB, privada {:.1} MiB",
            m.WorkingSetSize as f64 / 1_048_576.0,
            m.PrivateUsage as f64 / 1_048_576.0
        );
    };
    show("carpeta abierta");
    let start = Instant::now();
    app.command(command::QUICK_OPEN);
    app.wait_for("lista", || (!app.list_items().is_empty()).then_some(()));
    println!("lista de archivos en {} ms", start.elapsed().as_millis());
    app.press(CANCEL as u16);
    app.wait_no_dialog();
    show("tras abrir por nombre");
}

/// Memoria con un proyecto grande: `NAV_DIR` es su carpeta. Solo lee.
#[test]
#[ignore = "medición"]
fn measure_heavy_use() {
    let Some(root) = std::env::var_os("NAV_DIR").map(PathBuf::from) else {
        return;
    };
    let never = std::sync::atomic::AtomicBool::new(false);
    let ignored = accessible_code_editor::preferences::Preferences::default().ignored;
    let (files, _) = accessible_code_editor::files::walk(&root, &ignored, &never);
    let mut code: Vec<(u64, PathBuf)> = files
        .iter()
        .map(|f| f.path.clone())
        .filter(|p| p.extension().is_some_and(|e| e == "cs" || e == "ts"))
        .filter_map(|p| Some((fs::metadata(&p).ok()?.len(), p)))
        .filter(|f| f.0 < 200_000)
        .collect();
    code.sort();
    let largest: Vec<PathBuf> = code.into_iter().rev().take(10).map(|f| f.1).collect();
    let mut paths = vec![root.as_path()];
    paths.extend(largest.iter().map(PathBuf::as_path));
    let app = App::launch_alone(&paths);
    app.wait_window();
    let show = |moment: &str| {
        let m = app.memory();
        let mib = |bytes: usize| bytes as f64 / 1_048_576.0;
        println!(
            "{moment}: working set {:.1} MiB, privada {:.1} MiB, pico de working set {:.1} MiB",
            mib(m.WorkingSetSize),
            mib(m.PrivateUsage),
            mib(m.PeakWorkingSetSize)
        );
    };
    std::thread::sleep(Duration::from_secs(4));
    app.enable_color();
    println!("{} archivos en la carpeta", files.len());
    show("diez archivos abiertos");
    for _ in 0..10 {
        app.command(command::NEXT_TAB);
        std::thread::sleep(Duration::from_millis(1200));
    }
    show("tras recorrerlos todos");
    for id in [
        command::DEFINITION,
        command::REFERENCES,
        command::IMPLEMENTATION,
    ] {
        for step in 1..=3 {
            // Una llamada a un método: el nombre que sigue a un punto.
            let text = app.text().unwrap();
            let calls: Vec<usize> = text.match_indices('.').map(|m| m.0).collect();
            if let Some(&at) = calls.get(calls.len() * step / 4) {
                let at = text[..=at].encode_utf16().count() as i32;
                app.select(at, at);
                app.command(id);
            }
            std::thread::sleep(Duration::from_millis(2500));
            if app.find("#32770").is_some() {
                app.press(CANCEL as u16);
                app.wait_no_dialog();
            }
        }
    }
    show("tras nueve búsquedas de código");
    for _ in 0..4 {
        app.command(command::FOLD);
        std::thread::sleep(Duration::from_millis(300));
    }
    std::thread::sleep(Duration::from_secs(3));
    show("tras contraer y expandir");
    // Si se repite lo mismo, no debe seguir creciendo.
    for round in 1..=3 {
        for _ in 0..10 {
            app.command(command::NEXT_TAB);
            std::thread::sleep(Duration::from_millis(700));
        }
        let text = app.text().unwrap();
        let dot = text.rfind('.').unwrap_or(0);
        let at = text[..dot].encode_utf16().count() as i32 + 1;
        app.select(at, at);
        app.command(command::REFERENCES);
        std::thread::sleep(Duration::from_millis(3000));
        if app.find("#32770").is_some() {
            app.press(CANCEL as u16);
            app.wait_no_dialog();
        }
        show(&format!("repetición {round}"));
    }
    // El color libera su memoria tras un rato sin trabajo.
    std::thread::sleep(Duration::from_secs(33));
    show("en reposo");
}
