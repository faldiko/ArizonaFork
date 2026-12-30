//! Local ASI/Lua switches are simple, reversible, same-directory renames.
//! Never traverse subdirectories (in particular, moonloader/lib is not a script list).
use crate::paths::{self, Library};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{collections::BTreeMap, fs, io, os::windows::fs::MetadataExt};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const OFF: &str = ".disabled";

#[derive(Debug, Serialize)]
pub struct Plugin {
    name: String,
    kind: &'static str,
    enabled: bool,
    size: u64,
    blocked: Option<&'static str>,
}

fn kind(name: &str) -> Option<&'static str> {
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || !paths::name_ok(name) || !paths::name_ok(&format!("{name}{OFF}")) {
        return None;
    }
    match ext.to_ascii_lowercase().as_str() {
        "asi" => Some("asi"),
        "lua" | "luac" => Some("lua"),
        _ => None,
    }
}

fn protected(name: &str) -> bool {
    name.eq_ignore_ascii_case("core.asi")
}

fn rel(name: &str) -> Result<String> {
    match kind(name) {
        Some("asi") => Ok(name.into()),
        Some("lua") => Ok(format!("moonloader/{name}")),
        _ => anyhow::bail!("Недопустимое имя ASI или Lua"),
    }
}

fn bare_path(path: &str) -> &str {
    if path.to_ascii_lowercase().ends_with(OFF) {
        &path[..path.len() - OFF.len()]
    } else {
        path
    }
}

fn plugin_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    kind(name).is_some() && rel(name).is_ok_and(|expected| expected.eq_ignore_ascii_case(path))
}

pub fn is_disabled_path(path: &str) -> bool {
    let bare = bare_path(path);
    bare != path && plugin_path(bare)
}

pub fn has_disabled_copy(lib: &Library, path: &str) -> Result<bool> {
    Ok(plugin_path(path) && lib.file(&format!("{path}{OFF}"))?.is_file())
}

// Catalog updates must not silently enable a disabled script or leave a stale
// disabled copy behind when the user removes the catalog mod.
pub fn check_catalog_path(lib: &Library, path: &str) -> Result<()> {
    ensure!(
        !is_disabled_path(path) && !has_disabled_copy(lib, path)?,
        "Сначала включите {path} в разделе «Управление сборкой»"
    );
    Ok(())
}

pub fn list(lib: &Library) -> Result<Vec<Plugin>> {
    let mut entries: BTreeMap<String, Plugin> = BTreeMap::new();
    for (group, root) in [
        ("asi", lib.client.clone()),
        ("lua", lib.file("moonloader")?),
    ] {
        paths::guard(&root)?;
        let dir = match fs::read_dir(root) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).context("Не удалось прочитать папку сборки"),
        };
        for item in dir {
            let item = item?;
            let Ok(file) = item.file_name().into_string() else {
                continue;
            };
            let enabled = !file.to_ascii_lowercase().ends_with(OFF);
            let name = if enabled {
                &file
            } else {
                &file[..file.len() - OFF.len()]
            };
            if kind(name) != Some(group) {
                continue;
            }
            let meta = item.metadata()?;
            if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            let key = name.to_lowercase();
            if let Some(old) = entries.get_mut(&key) {
                old.enabled |= enabled;
                old.blocked = Some("Есть обе копии файла. Проверьте папку сборки.");
                continue;
            }
            entries.insert(
                key,
                Plugin {
                    name: name.into(),
                    kind: group,
                    enabled,
                    size: meta.len(),
                    blocked: protected(name).then_some("Системный компонент игры"),
                },
            );
        }
    }
    Ok(entries.into_values().collect())
}

pub fn set_enabled(lib: &Library, name: &str, enabled: bool) -> Result<()> {
    ensure!(!protected(name), "Системный компонент игры");
    let file = rel(name)?;
    let on = lib.file(&file)?;
    let off = lib.file(&format!("{file}{OFF}"))?;
    let (src, dst) = if enabled { (off, on) } else { (on, off) };
    ensure!(src.is_file(), "Файл изменился. Обновите список.");
    ensure!(!dst.try_exists()?, "Файл с таким именем уже существует");
    paths::move_new(&src, &dst)
        .with_context(|| format!("Не удалось переключить {name}. Проверьте, не занят ли файл."))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Game;

    #[test]
    fn only_direct_scripts_and_plugins_are_listed() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::create_dir_all(root.join("moonloader/lib"))?;
        for file in [
            "main.ASI",
            "bad.lua",
            "moonloader/Foo.LuA",
            "moonloader/тест.luac.disabled",
            "moonloader/other.asi",
            "moonloader/lib/skip.lua",
            "other.dll",
            "test.asi.bak",
        ] {
            fs::write(root.join(file), "sample")?;
        }
        let lib = Library::at(root, Game::Arizona)?;
        let items = list(&lib)?;
        assert_eq!(items.len(), 3);
        assert!(items.iter().any(|v| v.name == "тест.luac" && !v.enabled));
        for file in ["main.ASI", "Foo.LuA"] {
            let target = rel(file)?;
            set_enabled(&lib, file, false)?;
            assert!(!root.join(&target).exists());
            assert!(check_catalog_path(&lib, &target).is_err());
            set_enabled(&lib, file, true)?;
            assert_eq!(fs::read(root.join(&target))?, b"sample");
        }
        Ok(())
    }

    #[test]
    fn never_clobbers_or_accepts_path_input() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let lib = Library::at(root, Game::Arizona)?;
        assert!(list(&lib)?.is_empty());
        assert!(!root.join("moonloader").exists());
        for name in ["mod.asi", "mod.asi.disabled", "core.asi"] {
            fs::write(root.join(name), name)?;
        }
        for name in [
            "CORE.ASI",
            "mod.asi",
            r"..\hack.asi",
            "nested/x.lua",
            "x.asi.disabled",
            "C:evil.asi",
            "gta_sa.exe",
        ] {
            assert!(set_enabled(&lib, name, false).is_err());
        }
        assert!(set_enabled(&lib, "mod.asi", true).is_err());
        assert!(list(&lib)?.iter().all(|v| v.blocked.is_some()));
        assert_eq!(
            fs::read(root.join("mod.asi.disabled"))?,
            b"mod.asi.disabled"
        );
        Ok(())
    }
}
