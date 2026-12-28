//! Árbol de carpetas nativo. Cada carpeta se lee al expandirla.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_TAB};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR, Result, w};

use crate::app::command;
use crate::files;

/// Más elementos en una sola carpeta harían lento el árbol.
const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Debug)]
struct Node {
    path: PathBuf,
    is_dir: bool,
    loaded: bool,
}

pub struct Tree {
    hwnd: HWND,
    root: RefCell<Option<PathBuf>>,
    /// Cada elemento guarda su posición en esta lista.
    nodes: RefCell<Vec<Node>>,
}

impl Tree {
    pub fn create(parent: HWND, id: u16) -> Result<Self> {
        let look = TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT | TVS_SHOWSELALWAYS;
        // SAFETY: creación en el hilo de interfaz.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_TREEVIEWW,
                w!(""),
                WS_CHILD | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(look),
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(id as usize as *mut _)),
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let _ = SetWindowSubclass(hwnd, Some(keys), 1, 0);
            Ok(Self {
                hwnd,
                root: RefCell::default(),
                nodes: RefCell::default(),
            })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn root(&self) -> Option<PathBuf> {
        self.root.borrow().clone()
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

    fn next(&self, relation: u32, item: HTREEITEM) -> Option<HTREEITEM> {
        let item = HTREEITEM(self.send(TVM_GETNEXTITEM, relation as usize, item.0));
        (item.0 != 0).then_some(item)
    }

    fn insert(&self, parent: HTREEITEM, text: &str, node: Node) -> HTREEITEM {
        let mut nodes = self.nodes.borrow_mut();
        let text = HSTRING::from(text);
        let insert = TVINSERTSTRUCTW {
            hParent: parent,
            hInsertAfter: TVI_LAST,
            Anonymous: TVINSERTSTRUCTW_0 {
                item: TVITEMW {
                    mask: TVIF_TEXT | TVIF_PARAM | TVIF_CHILDREN,
                    pszText: PWSTR(text.as_ptr().cast_mut()),
                    cChildren: TVITEMEXW_CHILDREN(i32::from(node.is_dir)),
                    lParam: LPARAM(nodes.len() as isize),
                    ..Default::default()
                },
            },
        };
        nodes.push(node);
        drop(nodes);
        HTREEITEM(self.send(TVM_INSERTITEMW, 0, &raw const insert as isize))
    }

    fn index(&self, item: HTREEITEM) -> Option<usize> {
        let mut query = TVITEMW {
            mask: TVIF_PARAM | TVIF_HANDLE,
            hItem: item,
            ..Default::default()
        };
        let found = self.send(TVM_GETITEMW, 0, &raw mut query as isize) != 0;
        found.then_some(query.lParam.0 as usize)
    }

    fn node(&self, item: HTREEITEM) -> Option<Node> {
        self.nodes.borrow().get(self.index(item)?).cloned()
    }

    fn select(&self, item: HTREEITEM) {
        self.send(TVM_SELECTITEM, TVGN_CARET as usize, item.0);
    }

    fn is_expanded(&self, item: HTREEITEM) -> bool {
        let state = self.send(TVM_GETITEMSTATE, item.0 as usize, TVIS_EXPANDED.0 as isize);
        state as u32 & TVIS_EXPANDED.0 != 0
    }

    pub fn clear(&self) {
        self.send(TVM_DELETEITEM, 0, TVI_ROOT.0);
        self.nodes.borrow_mut().clear();
        *self.root.borrow_mut() = None;
    }

    /// Muestra una carpeta. Si no se puede leer, el árbol no cambia.
    pub fn open(&self, folder: &Path) -> std::io::Result<()> {
        std::fs::read_dir(folder)?;
        self.build(folder);
        Ok(())
    }

    fn build(&self, folder: &Path) -> HTREEITEM {
        self.clear();
        *self.root.borrow_mut() = Some(folder.to_path_buf());
        let node = Node {
            path: folder.to_path_buf(),
            is_dir: true,
            loaded: false,
        };
        let root = self.insert(TVI_ROOT, &folder_name(folder), node);
        // TVM_EXPAND no avisa, así que la carpeta se lee antes.
        let _ = self.load(root);
        self.send(TVM_EXPAND, TVE_EXPAND.0 as usize, root.0);
        self.select(root);
        root
    }

    /// Lee una carpeta la primera vez que se expande. Devuelve un aviso para
    /// la persona si no hay nada que mostrar o no se muestra todo.
    pub fn load(&self, item: HTREEITEM) -> std::result::Result<(), String> {
        let Some(index) = self.index(item) else {
            return Ok(());
        };
        let Some(node) = self.nodes.borrow().get(index).cloned() else {
            return Ok(());
        };
        if !node.is_dir || node.loaded {
            return Ok(());
        }
        let entries = files::list(&node.path).map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => {
                "Windows negó el acceso a la carpeta".to_owned()
            }
            _ => format!("No se pudo leer la carpeta. {e}"),
        })?;
        if entries.is_empty() {
            return Err("Carpeta vacía".into());
        }
        self.nodes.borrow_mut()[index].loaded = true;
        let total = entries.len();
        for entry in entries.into_iter().take(MAX_ENTRIES) {
            let text = if entry.is_link {
                format!("{}, vínculo", entry.name)
            } else {
                entry.name
            };
            let node = Node {
                path: entry.path,
                is_dir: entry.is_dir,
                loaded: false,
            };
            self.insert(item, &text, node);
        }
        if total > MAX_ENTRIES {
            return Err(format!(
                "Se muestran {MAX_ENTRIES} de {total} elementos. Usa la búsqueda por nombre para el resto"
            ));
        }
        Ok(())
    }

    pub fn has_children(&self, item: HTREEITEM) -> bool {
        self.next(TVGN_CHILD, item).is_some()
    }

    pub fn selected_is_folder(&self) -> bool {
        self.next(TVGN_CARET, HTREEITEM(0))
            .and_then(|item| self.node(item))
            .is_some_and(|n| n.is_dir)
    }

    /// Archivo elegido. Si es una carpeta, la expande o la contrae.
    pub fn activate(&self) -> std::result::Result<Option<PathBuf>, String> {
        let Some(item) = self.next(TVGN_CARET, HTREEITEM(0)) else {
            return Ok(None);
        };
        let Some(node) = self.node(item) else {
            return Ok(None);
        };
        if !node.is_dir {
            return Ok(Some(node.path));
        }
        let result = self.load(item);
        self.send(TVM_EXPAND, TVE_TOGGLE.0 as usize, item.0);
        result.map(|()| None)
    }

    /// Vuelve a leer lo que está a la vista y conserva la posición.
    pub fn refresh(&self) {
        let Some(folder) = self.root() else {
            return;
        };
        let mut expanded = HashSet::new();
        let mut pending: Vec<HTREEITEM> = self.next(TVGN_ROOT, HTREEITEM(0)).into_iter().collect();
        while let Some(item) = pending.pop() {
            pending.extend(self.next(TVGN_NEXT, item));
            if self.is_expanded(item) {
                expanded.extend(self.node(item).map(|n| n.path));
                pending.extend(self.next(TVGN_CHILD, item));
            }
        }
        let selected = self
            .next(TVGN_CARET, HTREEITEM(0))
            .and_then(|item| self.node(item))
            .map(|n| n.path);
        self.send(WM_SETREDRAW, 0, 0);
        let root = self.build(&folder);
        let mut pending = vec![root];
        while let Some(item) = pending.pop() {
            pending.extend(self.next(TVGN_NEXT, item));
            let Some(node) = self.node(item) else {
                continue;
            };
            if expanded.contains(&node.path) {
                let _ = self.load(item);
                self.send(TVM_EXPAND, TVE_EXPAND.0 as usize, item.0);
                pending.extend(self.next(TVGN_CHILD, item));
            }
            if selected.as_ref() == Some(&node.path) {
                self.select(item);
            }
        }
        self.send(WM_SETREDRAW, 1, 0);
    }
}

/// Nombre de una carpeta; en un disco, su letra.
pub fn folder_name(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Intro abre, y Escape y Tab llevan al texto.
unsafe extern "system" fn keys(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let pressed = |key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| {
        wparam.0 == usize::from(key.0)
    };
    let order = if pressed(VK_RETURN) {
        Some(command::TREE_OPEN)
    } else if pressed(VK_ESCAPE) || pressed(VK_TAB) {
        Some(command::FOCUS_EDITOR)
    } else {
        None
    };
    // SAFETY: la ventana principal es de este mismo hilo.
    unsafe {
        if let Some(order) = order {
            if message == WM_KEYDOWN
                && let Ok(parent) = GetParent(hwnd)
            {
                // Se envía a la cola: la orden puede cambiar el foco.
                let id = WPARAM(usize::from(order) | 1 << 16);
                let _ = PostMessageW(Some(parent), WM_COMMAND, id, LPARAM(0));
            }
            // WM_CHAR se descarta para que no suene un aviso.
            if matches!(message, WM_KEYDOWN | WM_CHAR) {
                return LRESULT(0);
            }
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}
