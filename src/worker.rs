use crate::{
    config::{Game, Settings, valid_nick},
    game::{Engine, Mode},
    job::Job,
    launch,
    library::{self, State},
    mods,
    net::{self, Net, Server},
    windows,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

pub fn run(
    home: &Path,
    cfg: &Settings,
    net: &Net,
    job: &Job,
    cmd: &Value,
    servers: Arc<Value>,
) -> Result<Value> {
    let action = cmd["action"].as_str().context("Нет команды")?;
    let game = cfg.prefs.active;
    let profile = &cfg.prefs.profiles[&game];
    let lib = cfg.library(home, game)?;
    let engine = Engine {
        lib: &lib,
        net,
        game,
        profile,
        job,
        workers: cfg.prefs.parallel,
    };
    // Opening the window only reads our own index. No manifest or game writes.
    if action == "check" {
        let state = State::load(&lib)?;
        let installed = state.installed && lib.file(game.executable())?.is_file();
        let crashed = installed
            && crate::game::crash_info(&lib, &state)
                .ok()
                .flatten()
                .is_some();
        let dir = lib.meta.join("parts");
        crate::paths::guard(&dir)?;
        let mut resumed = 0u64;
        if !installed && dir.is_dir() {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && entry.path().extension().is_some_and(|x| x == "part")
                {
                    resumed = resumed.saturating_add(entry.metadata()?.len());
                }
            }
        }
        let bytes: u64 = state.files.values().map(|f| f.size).sum();
        return Ok(
            json!({"report":{"installed":installed,"local":true,"bytes":bytes,"count":state.files.len(),"resumed":resumed,
            "free":crate::paths::free_space(&lib.root)?,"mods":state.summary()},"crashed":crashed}),
        );
    }
    ensure!(
        !windows::game_running(game)?,
        "Игра уже запущена. Изменения файлов отключены до выхода из игры."
    );
    if action == "preview" {
        return Ok(json!({"preview":engine.run(Mode::Check)?}));
    }
    let _lock = lib.lock()?;
    library::recover(&lib)?;
    let id = cmd["id"].as_u64().unwrap_or(0) as u32;
    match action {
        "modInstall" | "modRemove" => {
            let s = if action == "modInstall" {
                mods::install(&engine, id)?
            } else {
                mods::uninstall(&engine, id)?
            };
            return Ok(json!({"mods":s.summary()}));
        }
        _ => {}
    }
    let mut chosen = None;
    if action == "play" {
        ensure!(valid_nick(&profile.user_name), "Укажите ник в профиле");
        ensure!(
            !windows::game_running(game)?,
            "Игра уже запущена. Закройте её перед новым запуском."
        );
        chosen = Some(Server::select(&servers, game, profile.server)?);
    }
    let mut state = State::load(&lib)?;
    let crash = crate::game::crash_info(&lib, &state).ok().flatten();
    let report = match action {
        "play" => {
            ensure!(
                state.installed && lib.file(game.executable())?.is_file(),
                "Установите игровой клиент"
            );
            job.stage("manifest", "Проверка обновлений");
            let manifest = net.manifest(game, profile.new_graphics)?;
            let scan = engine.execute(&manifest, Mode::Check)?;
            let changes = scan.missing > 0 || scan.obsolete > 0;
            let skip =
                changes && !approve_update(job, scan.missing, scan.missing_bytes, scan.obsolete)?;
            job.check()?;
            ensure!(!windows::game_running(game)?, "Игра уже запущена");
            if skip {
                // Deliberately skip all mutations, including cleanup and repair.
                scan
            } else if cmd["repairCrash"] == true {
                engine.execute(&manifest, Mode::Repair)?
            } else if profile.auto_clean {
                engine.execute(&manifest, Mode::Clean)?
            } else if changes {
                engine.execute(&manifest, Mode::Sync)?
            } else {
                scan
            }
        }
        "install" => {
            ensure!(
                !state.installed || !lib.file(game.executable())?.is_file(),
                "Игра уже установлена"
            );
            engine.run(Mode::Sync)?
        }
        "repair" => engine.run(Mode::Repair)?,
        "reset" => engine.run(Mode::Reset)?,
        _ => bail!("Неизвестный режим проверки"),
    };
    if let Some(server) = chosen {
        job.check()?;
        let child = launch::start(
            &engine,
            &server,
            &cfg.installation_id,
            cmd["password"].as_str().unwrap_or(""),
            crash.map(|v| v.1),
        )?;
        if let Some((stamp, _)) = crash {
            state = State::load(&lib)?;
            state.last_crash = stamp;
            let _ = state.save(&lib);
        }
        (job.emit)(
            json!({"event":"playing","report":report,"minimize":cfg.prefs.minimize_on_play}),
        );
        child.wait()?;
    }
    Ok(json!({"report":report}))
}

pub fn fetch(home: &Path, net: &Net, key: &str, game: Game) -> Value {
    let name = if key == "mods" {
        format!("mods-{}", game.project())
    } else {
        key.to_string()
    };
    let result = if key == "mods" {
        net.catalog(game)
    } else {
        net.feed(key)
    };
    match result {
        Ok(v) => {
            let _ = net::cache(home, &name, &v);
            json!({"event":"data","key":key,"data":v,"game":game,"cached":false})
        }
        Err(e) if key == "mods" => {
            json!({"event":"data","key":key,"data":null,"game":game,"cached":true,"error":format!("{e:#}")})
        }
        Err(e) => {
            json!({"event":"data","key":key,"data":net::cached(home,&name),"game":game,"cached":true,"error":format!("{e:#}")})
        }
    }
}

fn approve_update(job: &Job, files: usize, bytes: u64, obsolete: usize) -> Result<bool> {
    (job.emit)(json!({"event":"updateChoice","files":files,"bytes":bytes,"obsolete":obsolete}));
    job.control.wait_choice()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_requires_a_decision() {
        for (choice, expected) in [
            ("skip", Some(false)),
            ("update", Some(true)),
            ("cancel", None),
        ] {
            let job = Job::silent();
            job.control.choose(choice);
            assert_eq!(approve_update(&job, 1, 42, 0).ok(), expected);
        }
    }
    #[test]
    fn opening_does_not_create_a_game_folder() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Settings::default();
        let out = run(
            dir.path(),
            &cfg,
            &Net::new().unwrap(),
            &Job::silent(),
            &json!({"action":"check"}),
            Arc::new(Value::Null),
        )
        .unwrap();
        assert_eq!(out["report"]["local"], true);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
