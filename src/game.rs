use crate::{
    config::{Game, Profile},
    download::{self, Download, hash_file},
    job::Job,
    library::{Stamp, State, Transaction, part_ref},
    manifest::Manifest,
    net::Net,
    paths::{self, Library},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{collections::BTreeSet, fs, path::Path, time::UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Check,  // No changes to the game
    Sync,   // Incremental update
    Repair, // Re-hash official files, preserve mods and personal settings
    Reset,  // Clean client, archive all other files and detach mods
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub resumed: u64,
    pub installed: bool,
    pub bytes: u64,
    pub count: usize,
    pub missing_bytes: u64,
    pub missing: usize,
    pub obsolete: usize,
    pub updated: u64,
    pub free: u64,
    pub archived: usize,
    pub changed: usize,
    pub mods: Vec<serde_json::Value>,
}

struct Plan {
    tasks: Vec<Download>,
    removed: BTreeSet<String>,
    keep_old: BTreeSet<String>,
}

pub struct Engine<'a> {
    pub game: Game,
    pub profile: &'a Profile,
    pub lib: &'a Library,
    pub net: &'a Net,
    pub job: &'a Job,
    pub workers: u8,
}

fn enumerate(dir: &Path, rel: &str, depth: u32, job: &Job, out: &mut Vec<String>) -> Result<()> {
    ensure!(
        depth <= 48 && out.len() <= 150_000,
        "Слишком много вложенных файлов"
    );
    job.check()?;
    paths::guard(dir)?;
    if !dir.try_exists()? {
        return Ok(());
    }
    for child in fs::read_dir(dir)? {
        job.check()?;
        let child = child?;
        if rel.is_empty() && paths::internal(&child.file_name().to_string_lossy()) {
            continue;
        }
        let path = child.path();
        paths::guard(&path)?;
        let name = child
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("Недопустимое имя файла"))?;
        let name = format!("{rel}{name}");
        if child.file_type()?.is_dir() {
            enumerate(&path, &format!("{name}/"), depth + 1, job, out)?;
        } else if child.file_type()?.is_file() {
            out.push(name);
        }
    }
    Ok(())
}

impl Engine<'_> {
    fn plan(&self, m: &Manifest, state: &mut State, mode: Mode) -> Result<Plan> {
        let mut plan = Plan {
            tasks: vec![],
            removed: BTreeSet::new(),
            keep_old: BTreeSet::new(),
        };
        let mut protected = BTreeSet::new();
        if mode != Mode::Reset {
            protected = state.owned_by_mods();
        }
        let mut seen = protected.clone();
        let full = matches!(mode, Mode::Repair | Mode::Reset);
        let mut index_cache = paths::ScanIndex::default();
        let fresh = !self.lib.managed()?;
        self.job.stage("check", "Проверка файлов");
        let bases = self.game.sources().map(|b| format!("{b}/game"));
        for (index, e) in m.files.iter().enumerate() {
            self.job.check()?;
            self.job.progress(
                "check",
                &e.local,
                (index + 1) as u64,
                m.files.len() as u64,
                0,
            );
            let key = e.local.to_lowercase();
            seen.insert(key.clone());
            if mode == Mode::Repair && crate::plugins::has_disabled_copy(self.lib, &e.local)? {
                // A manual repair must not reactivate an intentionally disabled plugin.
                continue;
            }
            if protected.contains(&key) {
                continue;
            }
            if !fresh {
                paths::game_path(&e.local)?;
                let path = self.lib.client.join(&e.local);
                if let Some(meta) = index_cache.lookup(&path)? {
                    ensure!(meta.is_file(), "Файл {} заменён папкой", e.local);
                    if e.user_file && mode != Mode::Reset {
                        continue;
                    }
                    let old = state.files.get(&key);
                    let trusted = old.is_some_and(|s| s.matches(&meta));
                    if meta.len() == e.size {
                        if !full
                            && trusted
                            && old.is_some_and(|s| s.hash == e.hash)
                            && !(e.check
                                && mode != Mode::Check
                                && e.local.eq_ignore_ascii_case(self.game.executable()))
                        {
                            continue;
                        }
                        let actual = hash_file(&path, self.job)?;
                        if actual == e.hash {
                            state.files.insert(key, Stamp::from(&meta, &actual));
                            continue;
                        }
                        if !old.is_some_and(|s| s.hash == actual) {
                            plan.keep_old.insert(key.clone());
                        }
                    } else if !trusted {
                        plan.keep_old.insert(key.clone());
                    }
                    if mode == Mode::Reset {
                        plan.keep_old.insert(key.clone());
                    }
                }
            }
            plan.tasks.push(Download {
                entry: e.clone(),
                bases: bases.clone(),
            });
        }
        if !fresh {
            for (p, cutoff) in &m.deletions {
                let key = p.to_lowercase();
                if seen.contains(&key)
                    || (mode != Mode::Reset && crate::plugins::is_disabled_path(p))
                {
                    continue;
                }
                paths::game_path(p)?;
                let Some(meta) = index_cache.lookup(&self.lib.client.join(p))? else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let was_ours = state.files.contains_key(&key);
                let is_old = cutoff.is_some_and(|ts| {
                    meta.modified()
                        .ok()
                        .and_then(|d| d.duration_since(UNIX_EPOCH).ok())
                        .is_some_and(|d| d.as_secs() < ts)
                });
                if was_ours || is_old {
                    plan.removed.insert(p.clone());
                }
            }
            let mut candidates = Vec::new();
            if mode == Mode::Reset {
                enumerate(&self.lib.client, "", 0, self.job, &mut candidates)?;
            } else {
                for dir in &m.pure_dirs {
                    enumerate(
                        &self.lib.file(dir)?,
                        &format!("{dir}/"),
                        0,
                        self.job,
                        &mut candidates,
                    )?;
                }
            }
            for p in candidates {
                if seen.contains(&p.to_lowercase())
                    || (mode != Mode::Reset && crate::plugins::is_disabled_path(&p))
                {
                    continue;
                }
                plan.removed.insert(p);
            }
        }
        Ok(plan)
    }

    pub fn run(&self, mode: Mode) -> Result<Report> {
        self.job.stage("manifest", "Получение списка файлов");
        let m = self.net.manifest(self.game, self.profile.new_graphics)?;
        self.execute(&m, mode)
    }

    pub(crate) fn execute(&self, m: &Manifest, mode: Mode) -> Result<Report> {
        let mut state = State::load(self.lib)?;
        let plan = self.plan(m, &mut state, mode)?;
        let resumed: u64 = plan
            .tasks
            .iter()
            .map(|d| {
                let p = d.part(self.lib);
                paths::guard(&p)?;
                Ok::<u64, anyhow::Error>(
                    fs::metadata(p)
                        .map(|m| m.len())
                        .unwrap_or(0)
                        .min(d.entry.size),
                )
            })
            .sum::<Result<_>>()?;
        let mut report = Report {
            resumed,
            installed: state.installed && self.lib.file(self.game.executable())?.is_file(),
            bytes: m.bytes,
            count: m.files.len(),
            missing_bytes: plan.tasks.iter().map(|x| x.entry.size).sum(),
            missing: plan.tasks.len(),
            obsolete: plan.removed.len(),
            updated: m.updated,
            free: paths::free_space(&self.lib.root)?,
            changed: 0,
            archived: 0,
            mods: state.summary(),
        };
        report.missing_bytes -= resumed;
        if mode == Mode::Check {
            return Ok(report);
        }
        self.job.check()?;
        let parts = download::stage(self.net, self.lib, &plan.tasks, self.workers, self.job)?;
        self.job.check()?;
        self.job.stage("apply", "Установка проверенных файлов");
        let mut tx = Transaction::new();
        for dir in &m.directories {
            let path = self.lib.file(dir)?;
            if !path.is_dir() {
                paths::ensure_dir(&path)?;
            }
        }
        for (dl, part) in plan.tasks.iter().zip(&parts) {
            let key = dl.entry.local.to_lowercase();
            let keep = plan.keep_old.contains(&key);
            if tx.add(self.lib, &dl.entry.local, Some(part_ref(part)?), keep)? && keep {
                report.archived += 1;
            }
            state
                .files
                .insert(key, Stamp::from(&fs::metadata(part)?, &dl.entry.hash));
        }
        for p in plan.removed {
            if tx.add(self.lib, &p, None, true)? {
                report.archived += 1;
            }
            state.files.remove(&p.to_lowercase());
        }
        if mode == Mode::Reset {
            state.mods.clear();
        }
        state.updated = m.updated;
        state.installed = true;
        self.job.check()?;
        if report.missing == 0 && report.obsolete == 0 {
            state.save(self.lib)?;
        } else {
            state = tx.commit_with_progress(self.lib, state, Some(self.job))?;
        }
        report.installed = true;
        report.changed = report.missing;
        report.missing = 0;
        report.missing_bytes = 0;
        report.obsolete = 0;
        report.mods = state.summary();
        report.free = paths::free_space(&self.lib.root)?;
        self.job.progress("ready", "Готово к игре", 1, 1, 0);
        Ok(report)
    }
}

pub fn installed_exe(lib: &Library, game: Game) -> Result<std::path::PathBuf> {
    let p = lib.file(game.executable())?;
    ensure!(p.is_file(), "Клиент ещё не установлен");
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Entry;
    use md5::{Digest, Md5};
    fn manifest(bytes: &[u8]) -> Manifest {
        Manifest {
            bytes: bytes.len() as u64,
            files: vec![Entry {
                local: "gta_sa.exe".into(),
                remote: "gta_sa.exe".into(),
                size: bytes.len() as u64,
                hash: format!("{:x}", Md5::digest(bytes)),
                user_file: false,
                check: true,
            }],
            ..Manifest::default()
        }
    }

    #[test]
    fn repair_keeps_disabled_plugins_and_scripts() -> Result<()> {
        let home = tempfile::tempdir()?;
        let lib = Library::from_base(home.path(), Game::Arizona)?;
        let _lock = lib.lock()?;
        paths::ensure_dir(&lib.file("moonloader")?)?;
        let engine = Engine {
            lib: &lib,
            net: &Net::new()?,
            game: Game::Arizona,
            profile: &Profile::default(),
            job: &Job::silent(),
            workers: 1,
        };
        for name in ["visual.asi", "moonloader/tool.lua"] {
            let mut m = manifest(b"sample");
            m.files[0].local = name.into();
            m.pure_dirs.push("moonloader".into());
            let disabled = format!("{name}.disabled");
            fs::write(lib.file(&disabled)?, "keep")?;
            let plan = engine.plan(&m, &mut State::default(), Mode::Repair)?;
            assert!(plan.tasks.is_empty() && plan.removed.is_empty());
            let reset = engine.plan(&m, &mut State::default(), Mode::Reset)?;
            assert_eq!(reset.tasks.len(), 1);
            assert!(reset.removed.contains(&disabled));
        }
        Ok(())
    }

    #[test]
    fn install_check_repair_and_clean() -> Result<()> {
        let home = tempfile::tempdir()?;
        let lib = Library::from_base(home.path(), Game::Arizona)?;
        let net = Net::new()?;
        let profile = Profile::default();
        let job = Job::silent();
        let e = Engine {
            lib: &lib,
            game: Game::Arizona,
            net: &net,
            profile: &profile,
            job: &job,
            workers: 2,
        };
        let m = manifest(b"sample");
        let first = e.execute(&m, Mode::Check)?;
        assert_eq!(first.missing, 1);
        assert!(!lib.root.exists(), "read-only check created a game folder");
        let _lock = lib.lock()?;
        let task = Download {
            entry: m.files[0].clone(),
            bases: [String::new(), String::new()],
        };
        paths::ensure_dir(&lib.meta.join("parts"))?;
        fs::write(task.part(&lib), "sample")?;
        assert_eq!(e.execute(&m, Mode::Sync)?.changed, 1);
        assert_eq!(e.execute(&m, Mode::Check)?.missing, 0);
        let exe = lib.file("gta_sa.exe")?;
        // A newer manifest must not replace the client while the user is deciding.
        let newer = manifest(b"sample-v2");
        let before = fs::read(lib.meta.join("state.json"))?;
        let preview = e.execute(&newer, Mode::Check)?;
        assert_eq!(preview.missing, 1);
        assert_eq!(fs::read(&exe)?, b"sample");
        assert_eq!(fs::read(lib.meta.join("state.json"))?, before);
        fs::write(&exe, "broken")?;
        fs::write(task.part(&lib), "sample")?;
        let result = e.execute(&m, Mode::Repair)?;
        assert_eq!(result.changed, 1);
        assert_eq!(fs::read(&exe)?, b"sample");
        fs::write(lib.file("custom.txt")?, "keep")?;
        assert_eq!(e.execute(&m, Mode::Sync)?.archived, 0);
        assert_eq!(e.execute(&m, Mode::Reset)?.archived, 1);
        assert!(!lib.file("custom.txt")?.exists());
        let state = State::load(&lib)?;
        assert_eq!(
            fs::read(lib.archive.join(state.last_tx).join("before/custom.txt"))?,
            b"keep"
        );
        Ok(())
    }
}

#[cfg(test)]
mod local_diagnostics {
    use super::*;
    #[test]
    #[ignore = "Read-only check of a selected fork library and an 8 MiB CDN range"]
    fn saved_download_report() -> Result<()> {
        let Some(base) = std::env::var_os("ARIZONA_TEST_LIBRARY") else {
            return Ok(());
        };
        let lib = Library::from_base(Path::new(&base), Game::Arizona)?;
        let net = Net::new()?;
        let p = Profile::default();
        let job = Job::silent();
        let engine = Engine {
            lib: &lib,
            game: Game::Arizona,
            net: &net,
            profile: &p,
            job: &job,
            workers: 12,
        };
        let m = net.manifest(Game::Arizona, true)?;
        let now = std::time::Instant::now();
        let report = engine.execute(&m, Mode::Check)?;
        println!(
            "scan {:?} files {} missing {}",
            now.elapsed(),
            m.files.len(),
            report.missing
        );
        println!(
            "Saved {}, remaining {}, installed {}",
            report.resumed, report.missing_bytes, report.installed
        );
        let entry = m.files.iter().find(|f| f.local == "frontend.zip").unwrap();
        let url = crate::net::file_url(
            &format!("{}/game", Game::Arizona.sources()[0]),
            &entry.remote,
        )?;
        let start = 41855291;
        let (mut stream, offset, end) = net.stream(url, start, entry.size, start + 8388608)?;
        assert_eq!(offset, start);
        assert_eq!(
            std::io::copy(&mut stream, &mut std::io::sink())?,
            end - offset
        );
        Ok(())
    }
}
