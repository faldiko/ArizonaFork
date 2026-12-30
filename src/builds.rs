//! Saved game directories. Selecting or forgetting a build never moves game files.
use crate::{
    config::{Game, Settings},
    paths::{self, Library},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Build {
    pub name: String,
    // None follows the launcher when it is moved to another disk.
    pub path: Option<PathBuf>,
}

fn same(a: &Path, b: &Path) -> bool {
    a.components()
        .map(|x| x.as_os_str().to_string_lossy().to_lowercase())
        .eq(b
            .components()
            .map(|x| x.as_os_str().to_string_lossy().to_lowercase()))
}

fn from_folder(path: PathBuf) -> Build {
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("Моя сборка");
    Build {
        name: name.chars().take(40).collect(),
        path: Some(path),
    }
}

impl Settings {
    pub fn import_builds(&mut self, game: Game) -> Result<()> {
        let base = paths::launcher_dir()?.join(game.id());
        let list = self.builds.entry(game).or_default();
        let mut first = Build {
            name: "Основная".into(),
            path: None,
        };
        if let Some(i) = list.iter().position(|b| b.path.is_none()) {
            first = list.remove(i);
        }
        let mut normalized = vec![first];
        for build in list.drain(..) {
            if let Some(path) = &build.path
                && !same(path, &base)
                && !normalized
                    .iter()
                    .any(|b| b.path.as_ref().is_some_and(|p| same(p, path)))
            {
                normalized.push(build);
            }
        }
        if let Some(path) = self.locations.get(&game) {
            if same(path, &base) {
                self.locations.remove(&game);
            } else if !normalized
                .iter()
                .any(|b| b.path.as_ref().is_some_and(|p| same(p, path)))
            {
                normalized.push(from_folder(path.clone()));
            }
        }
        *list = normalized;
        Ok(())
    }

    pub fn build_list(&self, game: Game) -> Vec<Value> {
        let default_path = paths::launcher_dir().unwrap_or_default().join(game.id());
        self.builds
            .get(&game)
            .into_iter()
            .flatten()
            .map(|b| {
                let path = b.path.as_ref().unwrap_or(&default_path);
                let active = self
                    .locations
                    .get(&game)
                    .map_or_else(|| b.path.is_none(), |p| same(p, path));
                json!({"name": b.name, "path":path,"active":active, "primary":b.path.is_none()})
            })
            .collect()
    }

    pub fn add_build(&mut self, game: Game, dir: PathBuf) -> Result<()> {
        let lib = Library::at(&dir, game)?;
        ensure!(dir.is_dir(), "Папка сборки недоступна");
        lib.check_destination()?;
        let base = paths::launcher_dir()?.join(game.id());
        let list = self.builds.entry(game).or_default();
        if same(&base, &dir) {
            self.locations.remove(&game);
        } else if let Some(b) = list
            .iter()
            .find(|b| b.path.as_ref().is_some_and(|p| same(p, &dir)))
        {
            self.locations.insert(game, b.path.clone().unwrap());
        } else {
            ensure!(list.len() < 64, "В списке уже 64 сборки");
            list.push(from_folder(dir.clone()));
            self.locations.insert(game, dir);
        }
        Ok(())
    }

    pub fn edit_build(&mut self, game: Game, index: usize, action: &str, name: &str) -> Result<()> {
        let list = self
            .builds
            .get_mut(&game)
            .context("Список сборок не найден")?;
        let build = list.get_mut(index).context("Сборка не найдена")?;
        match action {
            "renameBuild" => {
                let name = name.trim();
                ensure!(
                    (1..=40).contains(&name.chars().count()) && !name.chars().any(char::is_control),
                    "Введите название от 1 до 40 символов"
                );
                build.name = name.to_owned();
            }
            "selectBuild" => {
                if let Some(dir) = &build.path {
                    Library::at(dir, game)?;
                    ensure!(
                        dir.is_dir(),
                        "Папка сборки недоступна. Проверьте диск или добавьте её заново."
                    );
                    self.locations.insert(game, dir.clone());
                } else {
                    self.locations.remove(&game);
                }
            }
            "forgetBuild" => {
                let dir = build
                    .path
                    .as_ref()
                    .context("Основная папка всегда доступна в списке")?;
                if self.locations.get(&game).is_some_and(|p| same(dir, p)) {
                    self.locations.remove(&game);
                }
                list.remove(index);
            }
            _ => anyhow::bail!("Неизвестное действие со сборкой"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn imports_previous_folder_and_switches_without_touching_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (g, other) = (Game::Arizona, Game::Staging);
        let home = temp.path();
        let old = home.join("Сборка");
        let new = home.join("Lite");
        fs::create_dir(&old)?;
        fs::create_dir(&new)?;
        fs::write(old.join("gta_sa.exe"), "old")?;
        let mut cfg = Settings::default();
        cfg.locations.insert(g, old.clone());
        let mut raw = serde_json::to_value(cfg)?;
        raw.as_object_mut().unwrap().remove("builds");
        paths::save_json(&home.join("settings.json"), &raw)?;
        let mut cfg = Settings::load(home)?;
        assert_eq!(cfg.build_list(g)[1]["active"], true);
        cfg.add_build(g, new.clone())?;
        cfg.add_build(g, home.join("LITE"))?;
        assert_eq!(cfg.build_list(g).len(), 3);
        assert_eq!(cfg.build_list(other).len(), 1);
        cfg.edit_build(g, 2, "renameBuild", " Лёгкая ")?;
        cfg.save(home)?;
        let mut cfg = Settings::load(home)?;
        assert_eq!(cfg.build_list(g)[2]["name"], "Лёгкая");
        assert_eq!(cfg.library(home, g)?.client, new);
        cfg.edit_build(g, 1, "selectBuild", "")?;
        assert_eq!(cfg.library(home, g)?.client, old);
        cfg.edit_build(g, 1, "forgetBuild", "")?;
        assert!(cfg.locations.is_empty());
        assert_eq!(fs::read(old.join("gta_sa.exe"))?, b"old");
        assert!(cfg.edit_build(g, 0, "forgetBuild", "").is_err());
        assert!(cfg.edit_build(g, 1, "renameBuild", "  ").is_err());
        assert!(cfg.edit_build(g, 4, "selectBuild", "").is_err());
        Ok(())
    }
}
