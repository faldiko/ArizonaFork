//! Durable, reversible changes to a managed client, including mod replacement.
//! The commit point is the atomic replacement of state.json. A journal left by
//! an interrupted process is inspected under the exclusive lock on next access.
use crate::{
    manifest::hash_ok,
    paths::{self, Library},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::UNIX_EPOCH,
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stamp {
    pub hash: String,
    pub size: u64,
    pub modified: u64,
}

impl Stamp {
    pub fn from(m: &fs::Metadata, hash: &str) -> Self {
        Self {
            hash: hash.to_owned(),
            size: m.len(),
            modified: modified(m),
        }
    }
    pub fn matches(&self, m: &fs::Metadata) -> bool {
        self.size == m.len() && self.modified != 0 && self.modified == modified(m)
    }
}

fn modified(m: &fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |t| t.as_nanos() as u64)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModFile {
    pub hash: String,
    pub original: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstalledMod {
    pub id: u32,
    pub title: String,
    pub version: String,
    pub flag: Option<String>,
    pub dependencies: Vec<u32>,
    pub files: BTreeMap<String, ModFile>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub files: BTreeMap<String, Stamp>,
    pub mods: BTreeMap<u32, InstalledMod>,
    pub updated: u64,
    pub installed: bool,
    pub last_tx: String,
}

impl State {
    // Home needs only installed mods. Skip the much larger checksum map without
    // building a tree and validating thousands of per-file paths on every switch.
    pub fn local_mods(lib: &Library) -> Result<Vec<serde_json::Value>> {
        #[derive(Deserialize)]
        struct Index {
            #[serde(default)]
            mods: BTreeMap<u32, InstalledMod>,
        }
        let path = lib.meta.join("state.json");
        paths::guard(&path)?;
        if !path.try_exists()? {
            return Ok(vec![]);
        }
        let index: Index = serde_json::from_slice(&paths::read_limited(&path, 64 * 1024 * 1024)?)?;
        Ok(Self {
            mods: index.mods,
            ..Self::default()
        }
        .summary())
    }

    pub fn load(lib: &Library) -> Result<Self> {
        let path = lib.meta.join("state.json");
        paths::guard(&path)?;
        if !path.try_exists()? {
            return Ok(Self {
                installed: lib.has_client()?,
                ..Self::default()
            });
        }
        let state: Self = serde_json::from_slice(&paths::read_limited(&path, 64 * 1024 * 1024)?)
            .context("Повреждён индекс установки. Файлы клиента оставлены на месте.")?;
        for (key, f) in &state.files {
            paths::relative(key)?;
            ensure!(hash_ok(&f.hash), "Некорректный индекс");
        }
        for (id, m) in &state.mods {
            ensure!(*id == m.id, "Неверный индекс модов");
            for (p, f) in &m.files {
                paths::relative(p)?;
                ensure!(hash_ok(&f.hash), "Неверный индекс файлов мода");
                if let Some(old) = &f.original {
                    validate_source(old)?;
                }
            }
        }
        Ok(state)
    }
    pub fn save(&self, lib: &Library) -> Result<()> {
        paths::save_json(&lib.meta.join("state.json"), self)
    }
    pub fn owned_by_mods(&self) -> BTreeSet<String> {
        self.mods
            .values()
            .flat_map(|m| m.files.keys().map(|p| p.to_lowercase()))
            .collect()
    }
    pub fn summary(&self) -> Vec<serde_json::Value> {
        self.mods
            .values()
            .map(|m| {
                serde_json::json!({"id":m.id,"title":m.title,"version":m.version,
            "dependencies":m.dependencies,"count":m.files.len()})
            })
            .collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Change {
    target: String,
    source: Option<String>,
    existed: bool,
    keep: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transaction {
    id: String,
    changes: Vec<Change>,
}

fn validate_source(src: &str) -> Result<()> {
    paths::relative(src)?;
    let fields = src.split('/').collect::<Vec<_>>();
    ensure!(
        (fields.len() == 3
            && fields[0] == ".launcher"
            && fields[1] == "parts"
            && fields[2].ends_with(".part"))
            || (fields.len() >= 4
                && fields[0] == "archive"
                && hash_ok(fields[1])
                && fields[2] == "before"),
        "Недопустимый источник замены"
    );
    Ok(())
}

pub fn part_ref(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Неверное имя временного файла")?;
    let rel = format!(".launcher/parts/{name}");
    validate_source(&rel)?;
    Ok(rel)
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
    paths::guard(from)?;
    paths::guard(to)?;
    ensure!(
        from.is_file() && !to.try_exists()?,
        "Файл занят или был изменён {}",
        from.display()
    );
    let parent = to.parent().context("Нет родительской папки")?;
    if !parent.is_dir() {
        paths::ensure_dir(parent)?;
    }
    fs::rename(from, to).with_context(|| format!("Не удалось переместить {}", from.display()))?;
    Ok(())
}

impl Transaction {
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            changes: vec![],
        }
    }
    pub fn backup(&self, rel: &str) -> String {
        format!("archive/{}/before/{rel}", self.id)
    }
    pub fn add(
        &mut self,
        lib: &Library,
        rel: &str,
        source: Option<String>,
        keep: bool,
    ) -> Result<bool> {
        let target = lib.file(rel)?;
        let existed = target.try_exists()?;
        ensure!(
            !existed || target.is_file(),
            "Вместо файла обнаружена папка {rel}"
        );
        if !existed && source.is_none() {
            return Ok(false);
        }
        if let Some(s) = &source {
            validate_source(s)?;
        }
        self.changes.push(Change {
            target: rel.to_string(),
            source,
            existed,
            keep,
        });
        Ok(existed)
    }

    fn validate(&self, lib: &Library) -> Result<()> {
        ensure!(hash_ok(&self.id), "Неверный номер транзакции");
        let mut targets = BTreeSet::new();
        let mut sources = BTreeSet::new();
        for change in &self.changes {
            let _ = lib.file(&change.target)?;
            ensure!(
                targets.insert(change.target.to_lowercase()),
                "Конфликт файлов {}",
                change.target
            );
            paths::guard(&lib.root.join(self.backup(&change.target)))?;
            if let Some(s) = &change.source {
                validate_source(s)?;
                ensure!(
                    sources.insert(s.to_lowercase()),
                    "Повторный источник замены"
                );
                paths::guard(&lib.root.join(s))?;
            }
        }
        Ok(())
    }

    fn apply(&self, lib: &Library, job: Option<&crate::job::Job>) -> Result<()> {
        for (i, c) in self.changes.iter().enumerate() {
            if let Some(j) = job {
                j.progress("apply", &c.target, i as u64, self.changes.len() as u64, 0);
            }
            let dest = lib.file(&c.target)?;
            if c.existed {
                move_file(&dest, &lib.root.join(self.backup(&c.target)))?;
            }
            if let Some(src) = &c.source {
                move_file(&lib.root.join(src), &dest)?;
            }
        }
        Ok(())
    }

    fn undo(&self, lib: &Library) -> Result<()> {
        for c in self.changes.iter().rev() {
            let dest = lib.file(&c.target)?;
            let backup = lib.root.join(self.backup(&c.target));
            paths::guard(&backup)?;
            if let Some(src) = &c.source {
                let staged = lib.root.join(src);
                paths::guard(&staged)?;
                if !staged.try_exists()?
                    && dest.try_exists()?
                    && (!c.existed || backup.try_exists()?)
                {
                    move_file(&dest, &staged)?;
                }
            }
            if c.existed && backup.try_exists()? {
                move_file(&backup, &dest)?;
            }
        }
        Ok(())
    }

    fn finish(&self, lib: &Library) -> Result<()> {
        for c in &self.changes {
            if c.existed && !c.keep {
                let old = lib.root.join(self.backup(&c.target));
                paths::guard(&old)?;
                if old.try_exists()? {
                    fs::remove_file(&old)?;
                }
                // Only remove now-empty directories of this transaction.
                let mut p = old.parent();
                while let Some(dir) = p {
                    if dir == lib.archive
                        || !dir.starts_with(&lib.archive)
                        || fs::remove_dir(dir).is_err()
                    {
                        break;
                    }
                    p = dir.parent();
                }
            }
        }
        Ok(())
    }

    pub fn commit(self, lib: &Library, next: State) -> Result<State> {
        self.commit_with_progress(lib, next, None)
    }
    pub fn commit_with_progress(
        self,
        lib: &Library,
        mut next: State,
        job: Option<&crate::job::Job>,
    ) -> Result<State> {
        self.validate(lib)?;
        let journal = lib.meta.join("pending.json");
        paths::guard(&journal)?;
        ensure!(
            !journal.try_exists()?,
            "Сначала нужно завершить предыдущее обновление"
        );
        for c in &self.changes {
            if let Some(src) = &c.source {
                ensure!(
                    lib.root.join(src).is_file(),
                    "Нет файла для установки {}",
                    c.target
                );
            }
        }
        paths::save_json(&journal, &self)?;
        next.last_tx = self.id.clone();
        let result = self.apply(lib, job).and_then(|_| {
            // Hashing happened during transfer. Confirm final files before committing the index.
            if let Some(job) = job {
                for (i, c) in self.changes.iter().enumerate() {
                    if c.source.is_none() {
                        continue;
                    }
                    let stamp = next
                        .files
                        .get(&c.target.to_lowercase())
                        .context("Нет записи установки")?;
                    let meta = fs::metadata(lib.file(&c.target)?)?;
                    ensure!(
                        meta.is_file() && meta.len() == stamp.size,
                        "Неполная установка: {}",
                        c.target
                    );
                    job.progress(
                        "apply",
                        "Проверка установки",
                        (i + 1) as u64,
                        self.changes.len() as u64,
                        0,
                    );
                }
            }
            next.save(lib)
        });
        if let Err(e) = result {
            self.undo(lib)
                .context("Не удалось завершить откат. Повторите проверку игры.")?;
            fs::remove_file(journal)?;
            bail!("Изменения отменены. {e:#}");
        }
        self.finish(lib)?;
        fs::remove_file(journal)?;
        Ok(next)
    }
}

pub fn recover(lib: &Library) -> Result<()> {
    let journal = lib.meta.join("pending.json");
    paths::guard(&journal)?;
    if !journal.try_exists()? {
        return Ok(());
    }
    let tx: Transaction =
        serde_json::from_slice(&paths::read_limited(&journal, 64 * 1024 * 1024)?)?;
    tx.validate(lib)?;
    if State::load(lib)?.last_tx == tx.id {
        tx.finish(lib)?;
    } else {
        tx.undo(lib)?;
    }
    fs::remove_file(journal)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Game;
    fn setup() -> Result<(
        tempfile::TempDir,
        Library,
        std::path::PathBuf,
        std::path::PathBuf,
    )> {
        let d = tempfile::tempdir()?;
        let lib = Library::from_base(d.path(), Game::Arizona)?;
        lib.prepare()?;
        let dest = lib.file("test.txt")?;
        fs::write(&dest, "before")?;
        let part = lib.meta.join("parts/one.part");
        paths::ensure_dir(part.parent().unwrap())?;
        fs::write(&part, "after")?;
        Ok((d, lib, dest, part))
    }

    #[test]
    fn restores_after_power_loss() -> Result<()> {
        let (_d, lib, dest, part) = setup()?;
        let mut tx = Transaction::new();
        tx.add(&lib, "test.txt", Some(part_ref(&part)?), false)?;
        paths::save_json(&lib.meta.join("pending.json"), &tx)?;
        tx.apply(&lib, None)?;
        assert_eq!(fs::read(&dest)?, b"after");
        recover(&lib)?;
        assert_eq!(fs::read(dest)?, b"before");
        assert_eq!(fs::read(part)?, b"after");
        Ok(())
    }
    #[test]
    fn mod_removal_restores_original() -> Result<()> {
        let (_d, lib, dest, part) = setup()?;
        let mut tx = Transaction::new();
        tx.add(&lib, "test.txt", Some(part_ref(&part)?), true)?;
        let before = tx.backup("test.txt");
        let state = tx.commit(&lib, State::default())?;
        assert_eq!(fs::read(&dest)?, b"after");
        let mut undo = Transaction::new();
        undo.add(&lib, "test.txt", Some(before), false)?;
        undo.commit(&lib, state)?;
        assert_eq!(fs::read(dest)?, b"before");
        Ok(())
    }
    #[test]
    fn missing_stage_leaves_old_file() -> Result<()> {
        let (_d, lib, dest, _) = setup()?;
        let mut tx = Transaction::new();
        tx.add(
            &lib,
            "test.txt",
            Some(".launcher/parts/missing.part".to_owned()),
            false,
        )?;
        assert!(tx.commit(&lib, State::default()).is_err());
        assert_eq!(fs::read(dest)?, b"before");
        Ok(())
    }
}
