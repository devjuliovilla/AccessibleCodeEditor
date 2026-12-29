//! Lectura y guardado seguro.
//!
//! Se escribe un temporal en la misma carpeta, se fuerza a disco y solo
//! entonces se sustituye el original con `ReplaceFileW`, que conserva permisos,
//! atributos y fecha de creación. Ante cualquier fallo el original permanece.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::hash::Hasher;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Storage::FileSystem::{
    MOVEFILE_WRITE_THROUGH, MoveFileExW, REPLACE_FILE_FLAGS, ReplaceFileW,
};
use windows::core::HSTRING;

/// Huella de los bytes en disco, para detectar cambios hechos por otros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    len: usize,
    hash: u64,
}

impl Stamp {
    pub fn of(bytes: &[u8]) -> Self {
        let mut hasher = std::hash::DefaultHasher::new();
        hasher.write(bytes);
        Self {
            len: bytes.len(),
            hash: hasher.finish(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskState {
    Same,
    Changed,
    Missing,
}

pub fn disk_state(path: &Path, expected: Stamp) -> io::Result<DiskState> {
    match fs::read(path) {
        Ok(bytes) if Stamp::of(&bytes) == expected => Ok(DiskState::Same),
        Ok(_) => Ok(DiskState::Changed),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(DiskState::Missing),
        Err(e) => Err(e),
    }
}

/// Indica si el sistema niega la escritura. Un bloqueo temporal de otro
/// programa no cuenta: el archivo se abre para editar y se avisa al guardar.
pub fn is_read_only(path: &Path) -> bool {
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => false,
        Err(e) => e.kind() == io::ErrorKind::PermissionDenied,
    }
}

/// Guarda `bytes` en `path`. Si devuelve error, el archivo previo sigue intacto.
pub fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Se sigue un enlace simbólico hasta su destino para no sustituir el enlace.
    let target = match fs::canonicalize(path) {
        Ok(real) => Some(real),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let destination = target.clone().unwrap_or_else(|| path.to_path_buf());
    let temp = write_temp(&destination, bytes)?;
    let result = match target {
        Some(_) => replace(&destination, &temp),
        None => move_new(&temp, &destination),
    };
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Ejecuta `change` mientras ningún otro proceso usa el mismo archivo de
/// bloqueo. Windows lo libera aunque el proceso termine de golpe.
pub fn with_lock<T>(
    lock: &Path,
    wait: Duration,
    change: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    let start = Instant::now();
    while let Err(e) = file.try_lock() {
        match e {
            TryLockError::Error(e) => return Err(e),
            TryLockError::WouldBlock if start.elapsed() >= wait => {
                return Err(io::ErrorKind::TimedOut.into());
            }
            TryLockError::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    change()
}

fn sibling(path: &Path, extension: &str) -> io::Result<PathBuf> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut sibling = std::ffi::OsString::from(".");
    sibling.push(name);
    sibling.push(format!(
        ".{}-{}.{extension}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    Ok(path.with_file_name(sibling))
}

fn write_temp(destination: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let temp = sibling(destination, "ace-tmp")?;
    let mut file = File::create_new(&temp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    Ok(temp)
}

fn replace(target: &Path, temp: &Path) -> io::Result<()> {
    // Con copia de respaldo, ningún fallo documentado de ReplaceFileW deja al
    // usuario sin el contenido original.
    let backup = sibling(target, "ace-bak")?;
    // SAFETY: las cadenas viven durante toda la llamada.
    let result = unsafe {
        ReplaceFileW(
            &HSTRING::from(target),
            &HSTRING::from(temp),
            &HSTRING::from(backup.as_path()),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    };
    match result {
        Ok(()) => {
            let _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(e) => {
            restore_backup(target, &backup)?;
            Err(to_io(&e))
        }
    }
}

/// `ReplaceFileW` puede fallar tras apartar el original (error 1177).
fn restore_backup(target: &Path, backup: &Path) -> io::Result<()> {
    if backup.exists() && !target.exists() {
        fs::rename(backup, target).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("el original quedó a salvo en {}: {e}", backup.display()),
            )
        })?;
    }
    Ok(())
}

fn move_new(temp: &Path, destination: &Path) -> io::Result<()> {
    // Sin MOVEFILE_REPLACE_EXISTING: si alguien creó el archivo mientras tanto,
    // falla en lugar de sobrescribirlo.
    // SAFETY: las cadenas viven durante toda la llamada.
    unsafe {
        MoveFileExW(
            &HSTRING::from(temp),
            &HSTRING::from(destination),
            MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| to_io(&e))
}

fn to_io(error: &windows::core::Error) -> io::Error {
    // Los errores Win32 llegan como HRESULT 0x8007xxxx.
    io::Error::from_raw_os_error(error.code().0 & 0xFFFF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ace-{}-{name} ñ", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_and_replaces_without_leftovers() {
        let dir = TempDir::new("replace");
        let file = dir.0.join("código 漢.cs");
        save(&file, b"uno").unwrap();
        save(&file, b"dos").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"dos");
        assert_eq!(dir.names(), ["código 漢.cs"]);
    }

    #[test]
    fn locked_file_fails_and_keeps_the_original() {
        let dir = TempDir::new("locked");
        let file = dir.0.join("a.cs");
        fs::write(&file, b"original").unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(save(&file, b"nuevo").is_err());
        drop(lock);
        assert_eq!(fs::read(&file).unwrap(), b"original");
        assert_eq!(dir.names(), ["a.cs"]);
    }

    #[test]
    fn read_only_file_is_detected_and_not_overwritten() {
        let dir = TempDir::new("readonly");
        let file = dir.0.join("a.cs");
        fs::write(&file, b"original").unwrap();
        assert!(!is_read_only(&file));
        let set = |value| {
            let mut permissions = fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(value);
            fs::set_permissions(&file, permissions).unwrap();
        };
        set(true);
        let detected = is_read_only(&file);
        let result = save(&file, b"nuevo");
        let content = fs::read(&file).unwrap();
        set(false);
        assert!(detected);
        assert!(result.is_err());
        assert_eq!(content, b"original");
        assert_eq!(dir.names(), ["a.cs"]);
    }

    #[test]
    fn missing_folder_fails() {
        let dir = TempDir::new("missing");
        assert!(save(&dir.0.join("no-existe").join("a.cs"), b"x").is_err());
    }

    #[test]
    fn move_never_overwrites_a_file_created_meanwhile() {
        let dir = TempDir::new("race");
        let (temp, file) = (dir.0.join("t"), dir.0.join("a.cs"));
        fs::write(&temp, b"mio").unwrap();
        fs::write(&file, b"ajeno").unwrap();
        assert!(move_new(&temp, &file).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"ajeno");
    }

    #[test]
    fn original_returns_from_backup_after_partial_failure() {
        let dir = TempDir::new("backup");
        let (file, backup) = (dir.0.join("a.cs"), dir.0.join("b"));
        fs::write(&backup, b"original").unwrap();
        restore_backup(&file, &backup).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"original");
        assert_eq!(dir.names(), ["a.cs"]);
    }

    #[test]
    fn external_changes_are_detected_even_with_equal_size() {
        let dir = TempDir::new("external");
        let file = dir.0.join("a.cs");
        fs::write(&file, b"abc").unwrap();
        let stamp = Stamp::of(b"abc");
        assert_eq!(disk_state(&file, stamp).unwrap(), DiskState::Same);
        fs::write(&file, b"abd").unwrap();
        assert_eq!(disk_state(&file, stamp).unwrap(), DiskState::Changed);
        fs::remove_file(&file).unwrap();
        assert_eq!(disk_state(&file, stamp).unwrap(), DiskState::Missing);
    }

    #[test]
    fn the_lock_keeps_every_change() {
        let folder = std::env::temp_dir().join(format!("ace-turno-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (lock, data) = (folder.join("x.lock"), folder.join("x.txt"));
        fs::write(&data, "0").unwrap();
        let add = || {
            for _ in 0..10 {
                with_lock(&lock, Duration::from_secs(10), || {
                    let count: u32 = fs::read_to_string(&data)?.parse().unwrap();
                    save(&data, (count + 1).to_string().as_bytes())
                })
                .unwrap();
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(add);
            }
        });
        assert_eq!(fs::read_to_string(&data).unwrap(), "40");

        // Si otro no lo suelta, se renuncia sin ejecutar el cambio.
        let result = with_lock(&lock, Duration::ZERO, || {
            with_lock(&lock, Duration::from_millis(30), || -> io::Result<()> {
                unreachable!("el archivo está bloqueado")
            })
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        fs::remove_dir_all(&folder).unwrap();
    }
}
