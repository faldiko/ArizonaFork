use crate::paths::{self, Library};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Game {
    #[default]
    Arizona,
    #[serde(rename = "arizona_staging")]
    Staging,
}

impl Game {
    pub const ALL: [Game; 2] = [Self::Arizona, Self::Staging];
    pub fn id(self) -> &'static str {
        match self {
            Self::Arizona => "arizona",
            Self::Staging => "arizona_staging",
        }
    }
    pub fn is_arizona(self) -> bool {
        matches!(self, Self::Arizona | Self::Staging)
    }
    pub fn executable(self) -> &'static str {
        "gta_sa.exe"
    }
    pub fn sources(self) -> [&'static str; 2] {
        match self {
            Self::Arizona => [
                "https://arz-pc.react-group.tech/release",
                "https://pc.az-ins.com/release",
            ],
            Self::Staging => [
                "https://pc.az-ins.com/staging",
                "https://arz-pc.react-group.tech/staging",
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub user_name: String,
    pub server: u32,
    pub favorites: Vec<u32>,
    pub memory: u32,
    pub wide_screen: bool,
    pub auto_login: bool,
    #[serde(rename = "shitPc")]
    pub low_spec: bool,
    pub old_resolution: bool,
    pub hdr_resolution: bool,
    pub grass: bool,
    pub new_graphics: bool,
    pub auto_clean: bool,
    pub preload: bool,
    pub windowed: bool,
    pub auth_cef: bool,
    pub cef_dirty_rects: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            user_name: String::new(),
            server: 0,
            favorites: vec![],
            memory: 2048,
            wide_screen: true,
            auto_login: true,
            low_spec: false,
            old_resolution: false,
            hdr_resolution: false,
            grass: true,
            new_graphics: true,
            auto_clean: false,
            preload: false,
            windowed: false,
            auth_cef: true,
            cef_dirty_rects: false,
        }
    }
}

pub fn valid_nick(name: &str) -> bool {
    (3..=20).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

impl Profile {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.memory, 1024 | 2048 | 3072 | 4096),
            "Выберите объём памяти из списка"
        );
        ensure!(
            self.user_name.is_empty() || valid_nick(&self.user_name),
            "Ник должен содержать от 3 до 20 латинских букв, цифр или знаков _"
        );
        ensure!(
            self.favorites.len() <= 256,
            "Слишком много избранных серверов"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub active: Game,
    pub profiles: BTreeMap<Game, Profile>,
    pub minimize_on_play: bool,
    pub limit_mbps: u32,
    pub nicknames: Vec<String>,
    pub seasonal_theme: bool,
    pub parallel: u8,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            active: Game::Arizona,
            profiles: Game::ALL.map(|g| (g, Profile::default())).into(),
            minimize_on_play: true,
            limit_mbps: 0,
            nicknames: vec![],
            seasonal_theme: true,
            parallel: 12,
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=24).contains(&self.parallel),
            "Некорректное число загрузок"
        );
        ensure!(
            self.limit_mbps <= 10000
                && self.nicknames.len() <= 500
                && self.nicknames.iter().all(|n| valid_nick(n)),
            "Проверьте лимит и ники"
        );
        for game in Game::ALL {
            self.profiles
                .get(&game)
                .context("Не найден профиль проекта")?
                .validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub prefs: Preferences,
    #[serde(rename = "gameFolders")]
    pub locations: BTreeMap<Game, PathBuf>,
    pub installation_id: String,
    pub bounds: (u32, u32),
    pub seen_notice: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            prefs: Preferences::default(),
            locations: BTreeMap::new(),
            installation_id: Uuid::new_v4().simple().to_string(),
            bounds: (1280, 746),
            seen_notice: 0,
        }
    }
}
impl Settings {
    pub fn load(home: &Path) -> Result<Self> {
        let path = home.join("settings.json");
        paths::guard(&path)?;
        if path.try_exists()? {
            let mut raw: serde_json::Value =
                serde_json::from_slice(&paths::read_limited(&path, 512 * 1024)?)?;
            for key in ["profiles", "gameFolders"] {
                let obj = if key == "profiles" {
                    &mut raw["prefs"][key]
                } else {
                    &mut raw[key]
                };
                if let Some(map) = obj.as_object_mut() {
                    map.retain(|id, _| Game::ALL.iter().any(|g| g.id() == id));
                }
            }
            if !Game::ALL.iter().any(|g| raw["prefs"]["active"] == g.id()) {
                raw["prefs"]["active"] = "arizona".into();
            }
            if raw["prefs"]["limitMbps"].is_null() {
                raw["prefs"]["limitMbps"] = 0.into();
                raw["prefs"]["parallel"] = 12.into();
            }
            if raw["gameFolders"].is_null() {
                let mut folders = BTreeMap::new();
                for game in Game::ALL {
                    let base = raw["locations"][game.id()]
                        .as_str()
                        .map(Path::new)
                        .unwrap_or(home);
                    let old = base.join("Arizona Fork Games").join(game.id());
                    let marker = old.join(".fork-library");
                    if paths::guard(&marker).is_ok() && marker.is_file() {
                        folders.insert(game, old);
                    }
                }
                raw["gameFolders"] = serde_json::to_value(folders)?;
            }
            let mut cfg: Self = serde_json::from_value(raw)
                .context("Не удалось прочитать settings.json. Файл сохранён без изменений.")?;
            for game in Game::ALL {
                cfg.prefs.profiles.entry(game).or_default();
            }
            cfg.prefs.validate()?;
            ensure!(
                cfg.installation_id.len() == 32
                    && cfg.installation_id.bytes().all(|c| c.is_ascii_hexdigit()),
                "Некорректный идентификатор установки"
            );
            return Ok(cfg);
        }
        let cfg = Self::default();
        cfg.save(home)?;
        Ok(cfg)
    }
    pub fn save(&self, home: &Path) -> Result<()> {
        self.prefs.validate()?;
        paths::save_json(&home.join("settings.json"), self)
    }
    pub fn library(&self, _home: &Path, game: Game) -> Result<Library> {
        if let Some(dir) = self.locations.get(&game) {
            return Library::at(dir, game);
        }
        Library::from_base(&paths::launcher_dir()?, game)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrate_old_settings() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().join("Arizona Fork Games").join("arizona");
        std::fs::create_dir_all(root.join("client"))?;
        std::fs::write(root.join(".fork-library"), "arizona-fork-library-v1")?;
        let mut raw = serde_json::to_value(Settings::default())?;
        raw.as_object_mut().unwrap().remove("gameFolders");
        raw["locations"] = serde_json::json!({"arizona":home.path()});
        for value in [
            None,
            Some(serde_json::Value::Null),
            Some(serde_json::json!({})),
        ] {
            if let Some(v) = value {
                raw["gameFolders"] = v;
            }
            paths::save_json(&home.path().join("settings.json"), &raw)?;
            let cfg = Settings::load(home.path())?;
            if raw["gameFolders"].is_null() {
                assert_eq!(
                    cfg.library(home.path(), Game::Arizona)?.client,
                    root.join("client")
                );
            } else {
                assert!(cfg.locations.is_empty());
            }
        }
        Ok(())
    }
    #[test]
    fn separate_launcher_folders() -> Result<()> {
        let home = tempfile::tempdir()?;
        let a = home.path().join("A");
        let b = home.path().join("B");
        let custom = home.path().join("Games");
        let ca = paths::config_dir(&a)?;
        let cb = paths::config_dir(&b)?;
        let mut cfg = Settings::load(&ca)?;
        cfg.locations.insert(Game::Arizona, custom.clone());
        cfg.save(&ca)?;
        assert!(Settings::load(&cb)?.locations.is_empty());
        assert!(b.join("config/settings.json").is_file());
        let lib = Library::from_base(&b, Game::Arizona)?;
        lib.create_default_dir()?;
        assert!(b.join("arizona").is_dir());
        assert_eq!(std::fs::read_dir(&lib.root)?.count(), 0);
        assert_eq!(Settings::load(&ca)?.locations[&Game::Arizona], custom);
        Ok(())
    }
    #[test]
    fn custom_folder_survives_reload() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut cfg = Settings::default();
        let folder = home.path().join("mygame");
        cfg.locations.insert(Game::Arizona, folder.clone());
        cfg.save(home.path())?;
        let restored = Settings::load(home.path())?;
        assert_eq!(restored.library(home.path(), Game::Arizona)?.client, folder);
        assert_eq!(
            restored.library(home.path(), Game::Staging)?.client,
            std::env::current_exe()?
                .parent()
                .unwrap()
                .join("arizona_staging")
        );
        Ok(())
    }
    #[test]
    fn new_profile_is_independent() {
        let d = tempfile::tempdir().unwrap();
        let cfg = Settings::load(d.path()).unwrap();
        assert!(
            cfg.prefs
                .profiles
                .values()
                .all(|p| p.user_name.is_empty() && p.server == 0)
        );
        assert!(cfg.locations.is_empty());
    }
    #[test]
    fn checks_nicknames() {
        assert!(valid_nick("Player_01"));
        for bad in [
            "ab",
            "Player_Name -p 123",
            "Юзер",
            "User&",
            "xxxxxxxxxxxxxxxxxxxxx",
        ] {
            assert!(!valid_nick(bad));
        }
    }
}
