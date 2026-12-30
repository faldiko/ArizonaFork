use crate::{
    config::{Game, Settings, valid_nick},
    game::{Engine, Mode},
    job::Job,
    launch, library, mods,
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
    // The launcher needs only the executable and interrupted download sizes.
    // Installed mods are read separately when their catalog is opened.
    if action == "check" {
        let installed = lib.has_client()?;
        let dir = lib.meta.join("parts");
        if !installed {
            crate::paths::guard(&dir)?;
        }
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
        return Ok(
            json!({"report":{"installed":installed,"local":true,"resumed":resumed,
            "free":crate::paths::free_space(&lib.root)?}}),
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

pub fn plugins(home: &Path, cfg: &Settings, cmd: &Value) -> Result<Value> {
    let game = cfg.prefs.active;
    let lib = cfg.library(home, game)?;
    ensure!(
        cmd["path"].as_str() == lib.client.to_str(),
        "Сборка изменилась. Откройте список заново."
    );
    if cmd["cmd"] == "togglePlugin" {
        ensure!(lib.has_client()?, "Игра не установлена");
        let _lock = lib.lock()?;
        ensure!(
            !windows::game_running(&lib.file(game.executable())?)?,
            "Сначала закройте игру"
        );
        let name = cmd["name"].as_str().context("Укажите файл")?;
        let enabled = cmd["enabled"].as_bool().context("Не указано состояние")?;
        crate::plugins::set_enabled(&lib, name, enabled)?;
        return Ok(json!({"event":"plugins","name":name,"enabled":enabled}));
    }
    Ok(json!({"event":"plugins","items":crate::plugins::list(&lib)?}))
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
    fn plugin_requests_only_affect_the_selected_build() -> Result<()> {
        let home = tempfile::tempdir()?;
        let a = home.path().join("one");
        let b = home.path().join("two");
        for folder in [&a, &b] {
            std::fs::create_dir_all(folder.join("moonloader"))?;
            std::fs::write(folder.join("gta_sa.exe"), b"fixture")?;
            std::fs::write(folder.join("moonloader/helper.lua"), b"local")?;
        }
        let mut cfg = Settings::load(home.path())?;
        cfg.add_build(Game::Arizona, a.clone())?;
        let cmd = json!({"cmd":"togglePlugin","name":"helper.lua","enabled":false,"path":a});
        let reply = plugins(home.path(), &cfg, &cmd)?;
        assert_eq!(reply["enabled"], false);
        assert!(a.join("moonloader/helper.lua.disabled").is_file());
        cfg.add_build(Game::Arizona, b.clone())?;
        assert!(plugins(home.path(), &cfg, &cmd).is_err());
        let reply = plugins(home.path(), &cfg, &json!({"cmd":"plugins","path":b}))?;
        assert_eq!(reply["items"][0]["enabled"], true);
        assert!(!b.join(".launcher").exists());
        cfg.edit_build(Game::Arizona, 1, "selectBuild", "")?;
        let reply = plugins(home.path(), &cfg, &json!({"cmd":"plugins","path":a}))?;
        assert_eq!(reply["items"][0]["enabled"], false);
        Ok(())
    }

    #[test]
    fn installed_home_does_not_open_or_parse_the_index() -> Result<()> {
        use std::{fs, os::windows::fs::OpenOptionsExt};
        let home = tempfile::tempdir()?;
        let root = home.path().join("custom");
        fs::create_dir_all(root.join(".launcher"))?;
        fs::write(root.join("gta_sa.exe"), b"custom")?;
        let index = root.join(".launcher/state.json");
        let _held = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(index)?;
        let mut cfg = Settings::load(home.path())?;
        cfg.add_build(Game::Arizona, root)?;
        let out = run(
            home.path(),
            &cfg,
            &Net::new()?,
            &Job::silent(),
            &json!({"action":"check"}),
            Arc::new(Value::Null),
        )?;
        assert_eq!(out["report"]["installed"], true);
        assert!(out["report"].get("mods").is_none());
        Ok(())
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
