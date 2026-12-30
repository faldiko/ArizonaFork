//! All paths used for game I/O pass through this module. Never resolve a
//! caller-supplied path into the official installation, even for a status check.
use crate::config::Game;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    env,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, GetDiskFreeSpaceExW,
};

pub const OFFICIAL: &str = "Arizona Games Launcher";
const MARKER: &str = "arizona-fork-library-v1";
const RESERVED: &[&str] = &["CON", "PRN", "AUX", "NUL", "CLOCK$", "CONIN$", "CONOUT$"];

pub fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

pub fn name_ok(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.starts_with(' ')
        || name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
        || name.encode_utf16().count() > 240
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return false;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(r) = stem.strip_prefix(prefix)
            && r.chars().count() == 1
            && "0123456789¹²³".contains(r)
        {
            return false;
        }
    }
    // Reject short-name aliases such as PROGRA~1 even when followed by an extension.
    !stem
        .rsplit_once('~')
        .is_some_and(|(_, x)| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
}

pub fn relative(s: &str) -> Result<()> {
    ensure!(
        s.len() <= 1024 && s.split('/').all(name_ok),
        "Недопустимый путь в списке файлов"
    );
    Ok(())
}

pub fn local_path(path: &Path) -> Result<()> {
    let path_str = path.to_str().context("Неверная кодировка пути")?;
    let b = path_str.as_bytes();
    ensure!(
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'),
        "Выберите папку на локальном диске Windows"
    );
    for part in path_str[3..].split(['\\', '/']).filter(|p| !p.is_empty()) {
        ensure!(name_ok(part), "Недопустимое имя папки или файла");
        ensure!(
            !part.eq_ignore_ascii_case(OFFICIAL),
            "Каталог официального лаунчера защищён. Выберите другую папку."
        );
    }
    Ok(())
}

/// Reject links *before* following any intermediate directory. A missing
/// component is OK here. Only the creation code is allowed to create it.
pub fn guard(path: &Path) -> Result<()> {
    local_path(path)?;
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part.as_os_str());
        if !matches!(part, Component::Normal(_)) {
            continue;
        }
        match fs::symlink_metadata(&prefix) {
            Ok(m) => ensure!(
                m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "Ссылки и точки соединения в каталоге игры не поддерживаются"
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e).context("Не удалось проверить путь"),
        }
    }
    Ok(())
}

/// Windows returns size and timestamps with the directory listing. Keep
/// this snapshot only for a read-only planning pass. Recheck paths on I/O.
#[derive(Default)]
pub struct ScanIndex(
    std::collections::HashMap<PathBuf, std::collections::HashMap<std::ffi::OsString, fs::Metadata>>,
);
impl ScanIndex {
    pub fn lookup(&mut self, path: &Path) -> Result<Option<fs::Metadata>> {
        local_path(path)?;
        let parent = path.parent().context("Нет папки")?;
        if !self.0.contains_key(parent) {
            guard(parent)?;
            let mut files = std::collections::HashMap::new();
            match fs::read_dir(parent) {
                Ok(entries) => {
                    for item in entries {
                        let item = item?;
                        files.insert(item.file_name(), item.metadata()?);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            self.0.insert(parent.to_owned(), files);
        }
        let meta = match self.0[parent].get(path.file_name().context("Нет имени")?) {
            Some(m) => m.clone(),
            None => {
                guard(path)?;
                match fs::symlink_metadata(path) {
                    Ok(m) => m,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(e) => return Err(e.into()),
                }
            }
        };
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Обнаружена ссылка в каталоге игры"
        );
        Ok(Some(meta))
    }
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    guard(path)?;
    fs::create_dir_all(path).with_context(|| format!("Не удалось создать {}", path.display()))?;
    guard(path)
}

pub fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>> {
    guard(path)?;
    let mut data = Vec::new();
    let f = File::open(path)?;
    f.take(max + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "Слишком большой файл настроек");
    Ok(data)
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("Нет родительской папки")?;
    ensure_dir(parent)?;
    guard(path)?;
    let tmp = parent.join(format!(".{}.tmp", Uuid::new_v4().simple()));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&tmp)?;
    let result = (|| -> Result<()> {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path).context("Файл занят или защищён от записи")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

/// Move on the same volume. MoveFileW never replaces an existing destination.
pub fn move_new(src: &Path, dst: &Path) -> Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    guard(src)?;
    guard(dst)?;
    let (a, b) = (wide(src.as_os_str()), wide(dst.as_os_str()));
    // SAFETY: both UTF-16 paths are terminated and live for the duration of the call.
    if unsafe { MoveFileW(a.as_ptr(), b.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn save_json<T: Serialize>(path: &Path, data: &T) -> Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(data)?)
}

pub fn launcher_dir() -> Result<PathBuf> {
    Ok(env::current_exe()?
        .parent()
        .context("Нет папки лаунчера")?
        .to_owned())
}
pub fn config_dir(base: &Path) -> Result<PathBuf> {
    let home = base.join("config");
    ensure_dir(&home)
        .context("Не удалось создать config рядом с лаунчером. Проверьте права на запись.")?;
    Ok(home)
}
pub fn app_dir() -> Result<PathBuf> {
    config_dir(&launcher_dir()?)
}

pub fn free_space(path: &Path) -> Result<u64> {
    guard(path)?;
    let root = path
        .ancestors()
        .find(|p| p.is_dir())
        .context("Диск недоступен")?;
    let dir = wide(root.as_os_str());
    let mut bytes = 0;
    // SAFETY: dir is null terminated and bytes is a writable u64.
    if unsafe {
        GetDiskFreeSpaceExW(
            dir.as_ptr(),
            &mut bytes,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(bytes)
}

#[derive(Clone, Debug)]
pub struct Library {
    pub root: PathBuf,
    pub client: PathBuf,
    pub meta: PathBuf,
    pub archive: PathBuf,
}

pub fn internal(rel: &str) -> bool {
    matches!(
        rel.split('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        ".fork-library" | ".launcher" | "archive"
    )
}
pub fn game_path(rel: &str) -> Result<()> {
    relative(rel)?;
    ensure!(!internal(rel), "Служебный путь лаунчера");
    Ok(())
}
impl Library {
    pub fn from_base(base: &Path, game: Game) -> Result<Self> {
        Self::at(&base.join(game.id()), game)
    }
    pub fn at(path: &Path, _game: Game) -> Result<Self> {
        guard(path)?;
        ensure!(
            path.file_name().is_some(),
            "Выберите отдельную папку, а не корень диска"
        );
        for parent in path.ancestors().skip(1) {
            let outer = parent.join(".launcher");
            guard(&outer)?;
            ensure!(
                !outer.try_exists()?,
                "Нельзя устанавливать одну сборку внутрь другой"
            );
        }
        let root = path.to_owned();
        // Only old layouts with a nested client can use the legacy marker.
        let exe = root.join("gta_sa.exe");
        guard(&exe)?;
        let legacy = if exe.is_file() {
            false
        } else {
            let nested = root.join("client");
            guard(&nested)?;
            nested.is_dir()
                && read_limited(&root.join(".fork-library"), 128)
                    .is_ok_and(|v| v == MARKER.as_bytes())
        };
        let client = if legacy {
            root.join("client")
        } else {
            root.clone()
        };
        let archive = root.join("archive");
        let meta = root.join(".launcher");
        for p in [&root, &client, &meta, &archive] {
            guard(p)?;
        }
        let lib = Self {
            root,
            client,
            meta,
            archive,
        };
        Ok(lib)
    }

    pub fn has_client(&self) -> Result<bool> {
        Ok(self.file("gta_sa.exe")?.is_file())
    }
    // Guard only writes. A game launch never needs a marker or a repair journal.
    pub fn check_destination(&self) -> Result<()> {
        if !self.root.try_exists()? || self.has_client()? || self.meta.is_dir() {
            return Ok(());
        }
        ensure!(
            fs::read_dir(&self.root)?.next().is_none(),
            "Для установки выберите пустую папку или папку игры с gta_sa.exe."
        );
        Ok(())
    }

    pub fn create_default_dir(&self) -> Result<()> {
        if !self.root.try_exists()? {
            ensure_dir(&self.root)?;
        }
        Ok(())
    }
    pub fn prepare(&self) -> Result<()> {
        self.check_destination()?;
        ensure_dir(&self.client)?;
        ensure_dir(&self.meta)?;
        Ok(())
    }

    pub fn file(&self, rel: &str) -> Result<PathBuf> {
        game_path(rel)?;
        let p = self.client.join(rel);
        guard(&p)?;
        Ok(p)
    }

    pub fn managed(&self) -> Result<bool> {
        Ok(self.meta.is_dir() || self.has_client()?)
    }

    pub fn lock(&self) -> Result<File> {
        self.prepare()?;
        let path = self.meta.join("busy.lock");
        guard(&path)?;
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .context("Файлы уже используются другим экземпляром лаунчера")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_official_folder_before_io() {
        for p in [
            r"C:\X\aRiZoNa GaMes LAUNCher",
            r"D:\Arizona Games Launcher.\data",
            r"C:\X\ARIZON~1",
            r"C:\safe\..\blocked",
            r"\\?\C:\games",
            r"\\server\share",
            r"C:relative",
            r"C:\x\AUX.txt",
        ] {
            assert!(local_path(Path::new(p)).is_err(), "{p}");
        }
        assert!(local_path(Path::new(r"D:\Игры\Arizona Launcher FORK")).is_ok());
    }
    #[test]
    fn rejects_windows_aliases_and_traversal() {
        for bad in [
            "..",
            r"a\b",
            "./x",
            "d:/x",
            "a//b",
            "/x",
            "f:stream",
            "CON.txt",
            "PRN",
            "com1.ini",
            "LPT²",
            "a.",
            "a ",
            "",
            "?",
            "file\u{0}",
        ] {
            assert!(relative(bad).is_err(), "{bad}");
        }
        assert!(relative("моё/SA-MP API/$fastman92.asi").is_ok());
    }
    #[test]
    fn direct_paths_and_metadata() -> Result<()> {
        let d = tempfile::tempdir()?;
        let lib = Library::from_base(d.path(), Game::Arizona)?;
        assert_eq!(lib.client, d.path().join("arizona"));
        let custom = d.path().join("Мой клиент");
        let l = Library::at(&custom, Game::Arizona)?;
        l.prepare()?;
        assert_eq!(l.file("gta_sa.exe")?, custom.join("gta_sa.exe"));
        assert!(!custom.join(".fork-library").exists());
        assert!(Library::at(&custom.join("nested"), Game::Arizona).is_err());
        for path in [".Launcher/state.json", "ARCHIVE/test", ".fork-library"] {
            assert!(l.file(path).is_err());
        }
        Ok(())
    }
    #[test]
    fn copied_game_without_marker_or_index() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().join("arizona");
        ensure_dir(&root.join("models"))?;
        for name in ["gta_sa.exe", "custom.asi"] {
            fs::write(root.join(name), b"sample")?;
        }
        let lib = Library::at(&root, Game::Arizona)?;
        assert!(crate::library::State::load(&lib)?.installed);
        assert!(lib.managed()?);
        assert!(!root.join(".fork-library").exists());
        lib.prepare()?;
        assert!(crate::library::State::load(&lib)?.installed);
        assert_eq!(fs::read(root.join("custom.asi"))?, b"sample");
        Ok(())
    }
    #[test]
    fn only_manages_owned_folders() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let l = Library::from_base(tmp.path(), Game::Arizona)?;
        ensure_dir(&l.root)?;
        fs::write(l.root.join("personal"), "keep")?;
        assert!(l.prepare().is_err());
        assert_eq!(fs::read(l.root.join("personal"))?, b"keep");
        Ok(())
    }
}
