use crate::{
    config::Game,
    download::{self, Download},
    game::Engine,
    library::{InstalledMod, ModFile, State, Transaction, part_ref},
    paths::Library,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
struct Mod {
    title: String,
    version: String,
    dependencies: Vec<u32>,
    conflicts: Vec<u32>,
    flag: Option<String>,
}

fn ids(value: &Value) -> Vec<u32> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_u64()?.try_into().ok())
        .collect()
}

fn catalog(data: &Value) -> BTreeMap<u32, Mod> {
    ["topOfMonth", "mods"]
        .into_iter()
        .filter_map(|key| data[key].as_array())
        .flatten()
        .filter(|m| m["visible"] != false)
        .filter_map(|m| {
            let id = u32::try_from(m["id"].as_u64()?).ok()?;
            let flag = m["flag"]
                .as_str()
                .filter(|v| matches!(*v, "-enable_skygfx" | "-enable_grass"))
                .map(str::to_string);
            let version = match &m["version"] {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            Some((
                id,
                Mod {
                    title: m["title"].as_str()?.to_owned(),
                    version,
                    dependencies: ids(&m["dependencyModsIds"]),
                    conflicts: ids(&m["conflictModsIds"]),
                    flag,
                },
            ))
        })
        .collect()
}

fn resolve(root: u32, list: &BTreeMap<u32, Mod>, state: &State) -> Result<Vec<u32>> {
    fn walk(
        id: u32,
        list: &BTreeMap<u32, Mod>,
        stack: &mut BTreeSet<u32>,
        ordered: &mut Vec<u32>,
    ) -> Result<()> {
        if ordered.contains(&id) {
            return Ok(());
        }
        ensure!(
            stack.len() < 64 && stack.insert(id),
            "Обнаружена циклическая зависимость модов"
        );
        let item = list
            .get(&id)
            .with_context(|| format!("Мод №{id} недоступен"))?;
        for dep in &item.dependencies {
            walk(*dep, list, stack, ordered)?;
        }
        stack.remove(&id);
        ordered.push(id);
        Ok(())
    }
    let mut order = vec![];
    walk(root, list, &mut BTreeSet::new(), &mut order)?;
    for id in &order {
        let m = &list[id];
        for other in state.mods.keys().chain(order.iter()) {
            if other == id {
                continue;
            }
            if m.conflicts.contains(other)
                || list.get(other).is_some_and(|o| o.conflicts.contains(id))
            {
                let name = list
                    .get(other)
                    .map(|m| m.title.as_str())
                    .or_else(|| state.mods.get(other).map(|m| m.title.as_str()))
                    .unwrap_or("другой мод");
                bail!("Моды «{}» и «{}» несовместимы", m.title, name);
            }
        }
    }
    order.retain(|id| {
        *id == root
            || state
                .mods
                .get(id)
                .is_none_or(|old| old.version != list[id].version)
    });
    Ok(order)
}

fn mod_path_ok(rel: &str) -> bool {
    let path = rel.to_lowercase();
    !path.starts_with("drivers/")
        && !path.ends_with(".exe")
        && !path.ends_with(".lnk")
        && !path.ends_with(".url")
        && !matches!(path.as_str(), "samp.dll" | "core.asi" | "vorbisfile.dll")
}

fn remove_file(tx: &mut Transaction, lib: &Library, rel: &str, old: &ModFile) -> Result<()> {
    // When the underlying original is missing, a normal game update can restore
    // it. Never fabricate a replacement from the currently installed mod.
    crate::plugins::check_catalog_path(lib, rel)?;
    let mut source = None;
    if let Some(s) = &old.original {
        let p = lib.root.join(s);
        crate::paths::guard(&p)?;
        if p.is_file() {
            source = Some(s.clone());
        }
    }
    tx.add(lib, rel, source, true)?;
    Ok(())
}

pub fn install(engine: &Engine<'_>, id: u32) -> Result<State> {
    let Engine {
        lib,
        job,
        game,
        net,
        ..
    } = engine;
    ensure!(
        matches!(game, Game::Arizona),
        "Моды недоступны на этом проекте"
    );
    let mut state = State::load(lib)?;
    ensure!(state.installed, "Сначала установите игру");
    job.stage("mods", "Проверка зависимостей");
    let data = net.catalog(*game)?;
    let list = catalog(&data);
    let order = resolve(id, &list, &state)?;
    let mut reserved: BTreeMap<String, String> = state
        .mods
        .iter()
        .filter(|(k, _)| !order.contains(k))
        .flat_map(|(_, m)| m.files.keys().map(|p| (p.to_lowercase(), m.title.clone())))
        .collect();
    let mut downloads = Vec::new();
    let mut tx = Transaction::new();
    for mid in order {
        job.check()?;
        let row = &list[&mid];
        job.stage("mods", &format!("Проверка мода «{}»", row.title));
        let raw = data["mods"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == mid)
            .context("Мод не найден")?;
        let (manifest, base) = net.mod_manifest(raw, *game)?;
        let bases = [base.clone(), base];
        let old = state.mods.remove(&mid);
        let mut files = BTreeMap::new();
        for entry in manifest.files {
            let name = &entry.local;
            ensure!(
                mod_path_ok(name),
                "Мод пытается изменить защищённый файл {name}"
            );
            crate::plugins::check_catalog_path(lib, name)?;
            let key = name.to_lowercase();
            if let Some(other) = reserved.insert(key.clone(), row.title.clone()) {
                bail!("«{}» и «{}» заменяют один файл {}", row.title, other, name);
            }
            let previous = old.as_ref().and_then(|m| m.files.get(name));
            let original = if let Some(prev) = previous {
                prev.original.clone()
            } else if lib.file(name)?.is_file() {
                Some(tx.backup(name))
            } else {
                None
            };
            files.insert(
                name.clone(),
                ModFile {
                    hash: entry.hash.clone(),
                    original,
                },
            );
            let dl = Download {
                entry,
                bases: bases.clone(),
            };
            tx.add(lib, &dl.entry.local, Some(part_ref(&dl.part(lib))?), true)?;
            state.files.remove(&key);
            downloads.push(dl);
        }
        if let Some(old) = old {
            for (p, f) in &old.files {
                if !files.contains_key(p) {
                    remove_file(&mut tx, lib, p, f)?;
                }
            }
        }
        state.mods.insert(
            mid,
            InstalledMod {
                id: mid,
                title: row.title.clone(),
                version: row.version.clone(),
                dependencies: row.dependencies.clone(),
                flag: row.flag.clone(),
                files,
            },
        );
    }
    download::stage(net, lib, &downloads, engine.workers, job)?;
    job.check()?;
    job.stage("apply", "Установка модов");
    tx.commit(lib, state)
}

pub fn uninstall(engine: &Engine<'_>, id: u32) -> Result<State> {
    let mut state = State::load(engine.lib)?;
    for m in state.mods.values() {
        ensure!(
            !m.dependencies.contains(&id),
            "Сначала удалите зависимый мод «{}»",
            m.title
        );
    }
    let m = state.mods.remove(&id).context("Этот мод уже удалён")?;
    let mut tx = Transaction::new();
    for (p, f) in m.files {
        engine.job.check()?;
        remove_file(&mut tx, engine.lib, &p, &f)?;
        state.files.remove(&p.to_lowercase());
    }
    engine.job.stage("apply", "Восстановление исходных файлов");
    tx.commit(engine.lib, state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn resolves_dependencies_and_blocks_cycles() {
        let m = catalog(&json!({"mods":[{"id":1,"title":"Core","version":1},
           {"id":2,"title":"Addon","version":"2.2","dependencyModsIds":[1]},
           {"id":3,"title":"Another","dependencyModsIds":[4]},
           {"id":4,"title":"Bad","dependencyModsIds":[3]},
           {"id":5,"title":"Conflict","dependencyModsIds":[1],"conflictModsIds":[1]}]}));
        assert_eq!(resolve(2, &m, &State::default()).unwrap(), vec![1, 2]);
        for id in [3, 4, 5, 6] {
            assert!(resolve(id, &m, &State::default()).is_err());
        }
        assert!(!mod_path_ok("Drivers/tool.exe") && !mod_path_ok("GTA_SA.exe"));
    }
}
