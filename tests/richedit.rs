//! Comportamiento del control RichEdit real, en ventanas que no se muestran.
//! No sustituye la prueba manual con NVDA.

#![expect(
    clippy::undocumented_unsafe_blocks,
    reason = "las pruebas llaman a Windows en casi todas las líneas"
)]

use std::cell::Cell;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use accessible_code_editor::document::{decode, encode, normalize};
use accessible_code_editor::editor::{Editor, Selection};
use accessible_code_editor::highlight::{Ack, Engine, Job, Span};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SendMessageW, WINDOW_EX_STYLE, WM_CHAR, WM_KEYDOWN,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::w;

/// RichEdit falla a veces si varios hilos crean controles a la vez. El editor
/// solo crea uno, así que las pruebas también van de una en una.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

thread_local! {
    static HAS_TURN: Cell<bool> = const { Cell::new(false) };
}

struct Host {
    window: HWND,
    editor: Editor,
}

impl Host {
    fn new() -> Self {
        assert!(HAS_TURN.get(), "falta tomar el turno con turn()");
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                800,
                600,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let editor = Editor::create(window, 1).unwrap();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MoveWindow(
                editor.hwnd(),
                0,
                0,
                780,
                500,
                false,
            )
        }
        .unwrap();
        // Las teclas que alguien pulse de verdad no deben afectar a la prueba.
        unsafe { SetKeyboardState(&[0; 256]) }.unwrap();
        Self { window, editor }
    }

    fn with(text: &str) -> Self {
        let host = Self::new();
        host.editor.load(&units(text)).unwrap();
        host
    }

    fn key(&self, message: u32, code: usize) {
        unsafe {
            SendMessageW(
                self.editor.hwnd(),
                message,
                Some(WPARAM(code)),
                Some(LPARAM(1)),
            )
        };
    }

    fn type_text(&self, text: &str) {
        text.encode_utf16()
            .for_each(|u| self.key(WM_CHAR, usize::from(u)));
    }

    fn string(&self) -> String {
        String::from_utf16(&self.editor.text()).unwrap()
    }

    /// Colorea todo como haría la aplicación.
    fn paint(&self, name: &str) -> usize {
        let mut count = 0;
        let painter = self.editor.paint().unwrap();
        Engine::default().run(
            &Job {
                revision: 1,
                text: self.editor.text(),
                file_name: name.into(),
                reset: true,
                ack: Ack::default(),
                background: 0x00FF_FFFF,
            },
            || false,
            |batch| {
                painter.reset(batch.start, batch.end).unwrap();
                batch.spans.iter().for_each(|s| painter.span(s).unwrap());
                count += batch.spans.len();
            },
        );
        count
    }
}

fn turn() -> Turn {
    let guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    HAS_TURN.set(true);
    Turn(guard)
}

/// Turno de una prueba, hasta que termina.
struct Turn(
    #[expect(dead_code, reason = "se conserva para no soltar el turno")] MutexGuard<'static, ()>,
);

impl Drop for Turn {
    fn drop(&mut self) {
        HAS_TURN.set(false);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

fn units(text: &str) -> Vec<u16> {
    normalize(&text.encode_utf16().collect::<Vec<_>>())
}

const CODE: &str = "using System;\n// ñandú 😀 漢字\nclass A\n{\n\tstring s = \"é\";  \n}\n";

#[test]
fn text_survives_the_control_unchanged() {
    let _turn = turn();
    for text in [
        "",
        "\n",
        "una línea sin salto final",
        CODE,
        "e\u{301} 👩‍👩‍👧 🇲🇽 \u{202B}עברית\u{202C} \u{FEFF}fin",
        "{\\rtf1\\ansi{\\b texto}}",
        "{urtf no es formato}",
        "a\u{B}b\u{C}c\u{A0}f\u{AD}g",
        "\u{1}\u{1B}[0m",
    ] {
        let host = Host::new();
        let loaded = host.editor.load(&units(text));
        // Si el control altera algo, la carga debe avisar, nunca callarlo.
        assert_eq!(loaded.is_ok(), host.editor.text() == units(text));
        assert!(loaded.is_ok(), "{text:?} -> {:?}", host.string());
        assert_eq!(host.editor.len(), units(text).len());
    }
}

#[test]
fn text_the_control_cannot_keep_is_refused() {
    let _turn = turn();
    for text in ["a\u{2028}b", "a\u{2029}b", "a\u{7}b"] {
        assert!(Host::new().editor.load(&units(text)).is_err(), "{text:?}");
    }
}

#[test]
fn every_fixture_round_trips_through_the_control() {
    let _turn = turn();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut checked = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        let Ok(decoded) = decode(&bytes) else {
            let name = path.file_name().unwrap().to_string_lossy();
            assert!(name.starts_with("rechazar"), "{name}");
            continue;
        };
        let host = Host::new();
        host.editor.load(&decoded.text).unwrap();
        if !decoded.format.mixed_eol {
            let saved = encode(&host.editor.text(), decoded.format).unwrap();
            assert_eq!(saved, bytes, "{}", path.display());
        }
        checked += 1;
    }
    assert!(checked >= 8, "faltan fixtures: {checked}");
}

#[test]
fn coloring_leaves_text_selection_scroll_and_undo_alone() {
    let _turn = turn();
    let text = CODE.repeat(200);
    let host = Host::with(&text);
    let editor = &host.editor;
    editor.select(Selection {
        start: 9000,
        end: 9000,
    });
    host.type_text("xyz");
    let selection = Selection {
        start: 8000,
        end: 8123,
    };
    editor.select(selection);
    let before = (
        editor.text(),
        editor.scroll_position(),
        editor.first_visible_line(),
    );

    assert!(host.paint("a.cs") > 500);

    let after = (
        editor.text(),
        editor.scroll_position(),
        editor.first_visible_line(),
    );
    assert_eq!(before, after);
    assert_eq!(editor.selection(), selection);
    // Un solo deshacer quita lo escrito, no el color.
    assert!(editor.undo());
    assert_eq!(editor.text(), units(&text));
    assert!(!editor.can_undo());
}

#[test]
fn appearance_changes_leave_text_and_undo_alone() {
    let _turn = turn();
    let host = Host::with(CODE);
    let editor = &host.editor;
    host.type_text("abc");
    let edited = editor.text();
    type Change = fn(&Editor);
    let changes: [(&str, Change); 6] = [
        ("letra", |e| e.set_font_name("Courier New")),
        ("tamaño", |e| e.set_font_size(30)),
        ("tabulador", |e| e.set_tab_width(2, "Courier New")),
        ("ajuste", |e| e.set_wrap(true)),
        ("tema", |e| e.set_colors(Some((0x00E6_E6E6, 0x001E_1E1E)))),
        ("sistema", |e| e.set_colors(None)),
    ];
    for (name, change) in changes {
        change(editor);
        assert_eq!(editor.text(), edited, "{name}");
        assert!(editor.undo(), "{name}");
        assert_eq!(editor.text(), units(CODE), "{name}");
        assert!(!editor.can_undo(), "{name}");
        change(editor);
        assert!(editor.can_redo(), "{name}");
        editor.redo();
        assert_eq!(editor.text(), edited, "{name}");
    }
}

#[test]
fn redo_survives_coloring_after_undo() {
    let _turn = turn();
    let host = Host::with(CODE);
    host.type_text("abc");
    let edited = host.editor.text();
    host.editor.undo();
    host.paint("a.cs");
    assert!(host.editor.can_redo());
    host.editor.redo();
    assert_eq!(host.editor.text(), edited);
}

#[test]
fn removing_colors_keeps_the_text() {
    let _turn = turn();
    let host = Host::with(CODE);
    host.paint("a.cs");
    host.editor
        .paint()
        .unwrap()
        .reset(0, host.editor.len())
        .unwrap();
    assert_eq!(host.editor.text(), units(CODE));
    assert!(!host.editor.can_undo());
}

#[test]
fn positions_match_the_text_offsets() {
    let _turn = turn();
    let host = Host::with(CODE);
    let text = units(CODE);
    let start = text.iter().position(|&u| u == 0xD83D).unwrap();
    assert_eq!(
        host.editor.text_range(start, start + 2),
        text[start..start + 2]
    );
    assert_eq!(host.editor.line_of(start), 1);
    // Cada posición, incluida la final, frente a un recuento directo.
    for position in 0..=text.len() {
        let before = &text[..position];
        let line = before.iter().filter(|&&u| u == 13).count();
        let line_start = before.iter().rposition(|&u| u == 13).map_or(0, |i| i + 1);
        assert_eq!(host.editor.line_of(position), line, "{position}");
        assert_eq!(host.editor.line_start(position), line_start, "{position}");
    }
    assert_eq!(host.editor.line_count(), 7);
}

#[test]
fn long_lines_count_as_one() {
    let _turn = turn();
    let host = Host::with(&format!("{}\nfin", "palabra ".repeat(20_000)));
    assert_eq!(host.editor.line_count(), 2);
}

#[test]
fn typing_enter_tab_and_unicode() {
    let _turn = turn();
    let host = Host::with("");
    host.type_text("a");
    host.key(WM_KEYDOWN, 0x0D);
    host.type_text("\tñ😀");
    assert_eq!(host.string(), "a\r\tñ😀");
    host.key(WM_KEYDOWN, 0x08);
    assert_eq!(host.string(), "a\r\tñ", "retroceso no parte un emoji");
}

#[test]
fn enter_repeats_the_indentation() {
    let _turn = turn();
    let host = Host::with("\t  class A\nfin");
    host.editor.select(Selection { start: 10, end: 10 });
    host.key(WM_KEYDOWN, 0x0D);
    host.key(WM_CHAR, 0x0D);
    assert_eq!(host.string(), "\t  class A\r\t  \rfin");
    host.type_text("x");
    assert_eq!(host.string(), "\t  class A\r\t  x\rfin");
    host.editor.undo();
    host.editor.undo();
    assert_eq!(host.string(), "\t  class A\rfin");
    // En medio de la sangría solo se repite lo que queda a la izquierda.
    host.editor.select(Selection { start: 1, end: 1 });
    host.key(WM_KEYDOWN, 0x0D);
    assert_eq!(host.string(), "\t\r\t  class A\rfin");
    host.editor.set_read_only(true);
    host.key(WM_KEYDOWN, 0x0D);
    assert_eq!(host.string(), "\t\r\t  class A\rfin");
}

#[test]
fn home_goes_to_the_first_character_and_then_to_the_start() {
    let _turn = turn();
    const HOME: usize = 0x24;
    let host = Host::with("a\n\t  bcd\n   \nsin");
    let caret = |at| Selection { start: at, end: at };
    let press = |from| {
        host.editor.select(caret(from));
        host.key(WM_KEYDOWN, HOME);
        host.editor.selection()
    };
    assert_eq!(press(8), caret(5), "desde el final");
    assert_eq!(press(5), caret(2), "desde la primera letra");
    assert_eq!(press(2), caret(5), "desde el principio");
    assert_eq!(press(3), caret(5), "dentro de la sangría");
    assert_eq!(press(12), caret(9), "línea con solo espacios");
    assert_eq!(press(15), caret(13), "sin sangría, última línea");
    // Con Mayús se conserva el otro extremo de la selección.
    host.editor.select(caret(8));
    let shift = |down| unsafe {
        let mut keys = [0u8; 256];
        keys[0x10] = if down { 0x80 } else { 0 };
        SetKeyboardState(&keys).unwrap();
    };
    shift(true);
    host.key(WM_KEYDOWN, HOME);
    let first = host.editor.selection();
    host.key(WM_KEYDOWN, HOME);
    let second = host.editor.selection();
    shift(false);
    assert_eq!(first, Selection { start: 5, end: 8 });
    assert_eq!(second, Selection { start: 2, end: 8 });
}

#[test]
fn shift_end_leaves_the_line_break_out() {
    let _turn = turn();
    const END: usize = 0x23;
    let host = Host::with("\tuno\n\nfin");
    let press = |from, times| {
        host.editor.select(Selection {
            start: from,
            end: from,
        });
        let shift = |down| unsafe {
            let mut keys = [0u8; 256];
            keys[0x10] = if down { 0x80 } else { 0 };
            SetKeyboardState(&keys).unwrap();
        };
        shift(true);
        (0..times).for_each(|_| host.key(WM_KEYDOWN, END));
        shift(false);
        host.editor.selection()
    };
    assert_eq!(press(0, 1), Selection { start: 0, end: 4 });
    assert_eq!(press(0, 2), Selection { start: 0, end: 4 }, "repetido");
    assert_eq!(press(5, 1), Selection { start: 5, end: 5 }, "línea vacía");
    assert_eq!(press(7, 1), Selection { start: 7, end: 9 }, "última línea");
}

#[test]
fn copying_a_line_adds_nothing() {
    let _turn = turn();
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::UI::Controls::RichEdit::{CHARRANGE, EM_GETOLEINTERFACE, IRichEditOle};
    use windows::core::{IUnknown, Interface};
    let host = Host::with("uno 😀\ndos\n");
    // Lo mismo que se copiaría, sin tocar el portapapeles.
    let copied = |start, end| unsafe {
        let mut ole: Option<IUnknown> = None;
        SendMessageW(
            host.editor.hwnd(),
            EM_GETOLEINTERFACE,
            None,
            Some(LPARAM(&raw mut ole as isize)),
        );
        let ole: IRichEditOle = ole.unwrap().cast().unwrap();
        let mut range = CHARRANGE {
            cpMin: start,
            cpMax: end,
        };
        let mut data = None;
        ole.GetClipboardData(&mut range, 1, &mut data).unwrap();
        let format = FORMATETC {
            cfFormat: 13,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let medium = data.unwrap().GetData(&format).unwrap();
        let memory = medium.u.hGlobal;
        let units =
            std::slice::from_raw_parts(GlobalLock(memory).cast::<u16>(), GlobalSize(memory) / 2);
        let text = String::from_utf16_lossy(units.split(|&u| u == 0).next().unwrap());
        let _ = GlobalUnlock(memory);
        text
    };
    assert_eq!(copied(0, 6), "uno 😀");
    assert_eq!(copied(0, 7), "uno 😀\r\n");
}

#[test]
fn control_characters_and_overwrite_mode_are_blocked() {
    let _turn = turn();
    let host = Host::with("abc");
    host.key(WM_KEYDOWN, 0x2D);
    host.type_text("\u{B}\u{C}\u{1}X");
    assert_eq!(host.string(), "Xabc");
}

#[test]
fn inserted_text_is_plain_and_one_undo_step() {
    let _turn = turn();
    let host = Host::with("fin");
    host.editor.insert(
        &"{\\rtf1 {\\b x}}\r\ny\nz"
            .encode_utf16()
            .collect::<Vec<_>>(),
    );
    assert_eq!(host.string(), "{\\rtf1 {\\b x}}\ry\rzfin");
    host.editor.undo();
    assert_eq!(host.string(), "fin");
}

#[test]
fn read_only_rejects_typing() {
    let _turn = turn();
    let host = Host::with("abc");
    host.editor.set_read_only(true);
    host.type_text("X");
    assert_eq!(host.string(), "abc");
}

#[test]
fn large_file_loads_completely() {
    let _turn = turn();
    let text = "let valor = 12345; // comentario\n".repeat(160_000);
    let host = Host::with(&text);
    assert_eq!(host.editor.len(), units(&text).len());
}

/// `cargo test --release --test richedit -- --ignored --nocapture`
#[test]
#[ignore = "medición"]
fn measure_painting() {
    let _turn = turn();
    for kib in [10, 100, 1024] {
        let text = CODE.repeat(kib * 1024 / CODE.len());
        let host = Host::with(&text);
        let mut spans: Vec<Span> = Vec::new();
        let start = std::time::Instant::now();
        Engine::default().run(
            &Job {
                revision: 1,
                text: host.editor.text(),
                file_name: "a.cs".into(),
                reset: true,
                ack: Ack::default(),
                background: 0x00FF_FFFF,
            },
            || false,
            |b| spans.extend(b.spans),
        );
        let parsed = start.elapsed();
        let start = std::time::Instant::now();
        let painter = host.editor.paint().unwrap();
        spans.iter().for_each(|s| painter.span(s).unwrap());
        drop(painter);
        println!(
            "{kib} KiB: {} rangos, análisis {parsed:?}, aplicación {:?}",
            spans.len(),
            start.elapsed()
        );
    }
}

#[test]
fn line_commands_match_the_control_and_undo_at_once() {
    let _turn = turn();
    use accessible_code_editor::lines::{self, Edit};
    type Command = fn(&[u16], Selection) -> Option<Edit>;
    let commands: [(&str, Command); 7] = [
        ("subir", lines::move_up),
        ("bajar", lines::move_down),
        ("duplicar", |t, s| Some(lines::duplicate(t, s))),
        ("eliminar", lines::delete),
        ("sangrar", |t, s| lines::indent(t, s, &units("  "))),
        ("quitar sangría", |t, s| lines::outdent(t, s, &units("  "))),
        ("comentar", |t, s| {
            lines::toggle_comment(t, s, "//").map(|r| r.0)
        }),
    ];
    for source in ["a\r  b😀\r\r\tc", "a\r", "\r\r", "{\\rtf1 x}\rñ\r"] {
        let text = units(source);
        let host = Host::with(source);
        // Un par sustituto no se puede partir con el cursor.
        let valid = |p: usize| text.get(p).is_none_or(|u| !(0xDC00..=0xDFFF).contains(u));
        let places: Vec<usize> = (0..=text.len()).filter(|&p| valid(p)).collect();
        for &start in &places {
            for &end in places.iter().filter(|&&p| p >= start) {
                let selection = Selection { start, end };
                for (name, command) in commands {
                    let Some(edit) = command(&text, selection) else {
                        continue;
                    };
                    let case = format!("{name} en {source:?}, {selection:?}");
                    let expected = [&text[..edit.start], &edit.text, &text[edit.end..]].concat();
                    host.editor.apply(&edit).unwrap();
                    assert_eq!(host.editor.text(), expected, "{case}");
                    assert_eq!(host.editor.selection(), edit.selection, "{case}");
                    if expected != text {
                        assert!(host.editor.undo(), "{case}");
                    }
                    assert_eq!(host.editor.text(), text, "{case}");
                }
            }
        }
    }
}

#[test]
fn replacing_everything_is_one_undo_step() {
    let _turn = turn();
    use accessible_code_editor::lines::Edit;
    use accessible_code_editor::search::{Query, find_all, replace_all};
    let source = "uno dos\runo 😀 uno\rfin";
    let host = Host::with(source);
    let query = Query {
        text: units("uno"),
        ..Default::default()
    };
    let text = host.editor.text();
    let (span, out) = replace_all(&text, &find_all(&text, &query), &units("{\\rtf1 ñ}")).unwrap();
    host.editor
        .apply(&Edit {
            start: span.start,
            end: span.end,
            text: out,
            selection: Selection { start: 0, end: 0 },
        })
        .unwrap();
    assert_eq!(host.string(), source.replace("uno", "{\\rtf1 ñ}"));
    assert!(host.editor.undo());
    assert_eq!(host.string(), source);
    assert!(!host.editor.can_undo());
}

#[test]
fn scrolling_keeps_the_caret_and_the_text() {
    let _turn = turn();
    let source = "línea\r".repeat(200);
    let host = Host::with(&source);
    let caret = Selection { start: 3, end: 3 };
    host.editor.select(caret);
    host.editor.scroll_lines(1);
    host.editor.scroll_lines(1);
    assert_eq!(host.editor.first_visible_line(), 2);
    host.editor.scroll_lines(-1);
    assert_eq!(host.editor.first_visible_line(), 1);
    host.editor.scroll_lines(-1);
    host.editor.scroll_lines(-1);
    assert_eq!(host.editor.first_visible_line(), 0);
    assert_eq!(host.editor.selection(), caret);
    assert_eq!(host.string(), source);
    assert!(!host.editor.can_undo());
}
