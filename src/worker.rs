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
        workers: crate::download::MAX_WORKERS,
    };
    // Opening the window only reads our own index. No manifest or game writes.
    if action == "check" {
        let installed = lib.has_client()?;
        let state = State::load(&lib).unwrap_or_default();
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
            "free":crate::paths::free_space(&lib.root)?,"mods":state.summary()}}),
        );
    }
    let running = windows::game_running(&lib.file(game.executable())?)?;
    if action == "play" && running {
        return Ok(json!({"gameRunning":true}));
    }
    ensure!(
        !running,
        "Игра уже запущена. Изменения файлов отключены до выхода из игры."
    );
    if action == "play" {
        ensure!(valid_nick(&profile.user_name), "Укажите ник в профиле");
        let server = Server::select(&servers, game, profile.server)?;
        job.check()?;
        let child = launch::start(
            &engine,
            &server,
            &cfg.installation_id,
            cmd["password"].as_str().unwrap_or(""),
        )?;
        (job.emit)(json!({"event":"playing"}));
        child.wait()?;
        return Ok(json!({}));
    }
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
    let report = match action {
        "install" => {
            ensure!(!lib.has_client()?, "Игра уже установлена");
            engine.run(Mode::Sync)?
        }
        "repair" => engine.run(Mode::Repair)?,
        "reset" => engine.run(Mode::Reset)?,
        _ => bail!("Неизвестный режим проверки"),
    };
    Ok(json!({"report":report}))
}

pub fn fetch(home: &Path, net: &Net, key: &str, game: Game) -> Value {
    let name = if key == "mods" {
        "github-mls".to_owned()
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
        Err(e) => {
            json!({"event":"data","key":key,"data":net::cached(home,&name),"game":game,"cached":true,"error":format!("{e:#}")})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
