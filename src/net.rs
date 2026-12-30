use crate::{config::Game, manifest::Manifest, paths};
use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::{
    StatusCode, Url,
    blocking::{Client, Response},
    header,
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io::Read, path::Path, time::Duration};

const API: [&str; 2] = [
    "https://api.arizona-five.com",
    "https://arz-api-reserve.s-amp.com",
];
const THEME: [&str; 2] = [
    "https://pc.rod-ins.com/resource/pc-launcher/theme",
    "https://rod-pc.react-group.tech/resource/pc-launcher/theme",
];
const PING: [[&str; 2]; 3] = [
    [
        "https://cdn.azresources.cloud",
        "https://resources.azgames-cdn.ru",
    ],
    ["https://cdn.azsounds.net", "https://azgamesound-cdn.ru"],
    [
        "https://server-api.arizona.games",
        "https://server-api.azgames-cdn.ru",
    ],
];
const CATALOG_URL: &str =
    "https://raw.githubusercontent.com/faldiko/ArizonaFork/refs/heads/main/1.%20MLS/launcher.json";
const API_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct Net {
    client: Client,
    cdn: std::sync::Arc<std::sync::OnceLock<String>>,
}

fn github(s: &str) -> Result<()> {
    let u = Url::parse(s)?;
    ensure!(
        trusted(&u)
            && u.host_str() == Some("raw.githubusercontent.com")
            && u.query().is_none()
            && u.fragment().is_none(),
        "Нужна прямая ссылка https://raw.githubusercontent.com/"
    );
    Ok(())
}
pub fn trusted(url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let host = url.host_str().unwrap_or("");
    matches!(
        host,
        "raw.githubusercontent.com"
            | "pc.az-ins.com"
            | "pc.rod-ins.com"
            | "api.arizona-five.com"
            | "api-samp.arizona-five.com"
            | "arz-api-reserve.s-amp.com"
            | "arz-api-samp-reserve.s-amp.com"
            | "cdn.azresources.cloud"
            | "resources.azgames-cdn.ru"
            | "cdn.azsounds.net"
            | "azgamesound-cdn.ru"
            | "server-api.arizona.games"
            | "server-api.azgames-cdn.ru"
    ) || host.ends_with(".react-group.tech")
}

pub fn file_url(base: &str, relative: &str) -> Result<Url> {
    paths::relative(relative)?;
    let mut url = Url::parse(base)?;
    url.path_segments_mut()
        .map_err(|_| anyhow!("Неверный URL сервера"))?
        .pop_if_empty()
        .extend(relative.split('/'));
    Ok(url)
}

impl Net {
    pub fn new() -> Result<Self> {
        let client = Client::builder()
            .user_agent(concat!(
                "ArizonaFork/",
                env!("CARGO_PKG_VERSION"),
                " (Windows)"
            ))
            .connect_timeout(Duration::from_secs(8))
            .pool_idle_timeout(Duration::from_secs(45))
            .redirect(Policy::custom(|p| {
                if p.previous().len() >= 5 || !trusted(p.url()) {
                    p.error("Недопустимое перенаправление CDN")
                } else {
                    p.follow()
                }
            }))
            .build()?;
        Ok(Self {
            client,
            cdn: Default::default(),
        })
    }

    fn get(&self, url: Url) -> Result<reqwest::blocking::RequestBuilder> {
        #[cfg(test)]
        if url.scheme() == "http" && url.host_str() == Some("127.0.0.1") {
            return Ok(self.client.get(url));
        }
        ensure!(trusted(&url), "Запрос к неизвестному источнику отклонён");
        Ok(self.client.get(url))
    }

    fn bytes(&self, address: &str, timeout: u64, limit: u64) -> Result<Vec<u8>> {
        let r = self
            .get(Url::parse(address)?)?
            .timeout(Duration::from_secs(timeout))
            .send()?
            .error_for_status()?;
        ensure!(
            r.content_length().unwrap_or(0) <= limit,
            "Ответ сервера слишком большой"
        );
        let mut buf = Vec::new();
        r.take(limit + 1).read_to_end(&mut buf)?;
        ensure!(buf.len() as u64 <= limit, "Превышен размер ответа");
        Ok(buf)
    }

    fn fetch_from_mirrors<T>(
        &self,
        urls: [String; 2],
        parse: impl Fn(&[u8]) -> Result<T>,
    ) -> Result<T> {
        let mut errs = vec![];
        for url in urls {
            match self.bytes(&url, 16, API_LIMIT).and_then(|b| parse(&b)) {
                Ok(data) => return Ok(data),
                Err(e) => errs.push(format!("{e:#}")),
            }
        }
        bail!(
            "Не удалось получить данные с двух серверов. {}",
            errs.join(" · ")
        )
    }

    pub fn manifest(&self, game: Game, future: bool) -> Result<Manifest> {
        self.fetch_from_mirrors(game.sources().map(|b| format!("{b}/game.json")), |b| {
            Manifest::parse(b, game, future, false)
        })
    }

    pub fn mod_manifest(&self, row: &Value, game: Game) -> Result<(Manifest, String)> {
        let base = row["baseUrl"]
            .as_str()
            .context("Укажите baseUrl для мода")?
            .trim_end_matches('/')
            .to_owned();
        github(&base)?;
        let mut files = vec![];
        for f in row["files"].as_array().context("Укажите files")? {
            let path = f["path"].as_str().context("Нет path")?;
            paths::relative(path)?;
            let entry = crate::manifest::Entry {
                local: path.to_owned(),
                remote: path.to_owned(),
                size: f["size"].as_u64().context("Нет size")?,
                hash: f["md5"].as_str().context("Нет md5")?.to_ascii_lowercase(),
                user_file: false,
                check: true,
            };
            ensure!(
                crate::manifest::hash_ok(&entry.hash) && entry.size <= 1024 * 1024 * 1024,
                "Неверная запись мода"
            );
            files.push(entry);
        }
        ensure!(
            !files.is_empty() && files.len() <= 5000 && game.is_arizona(),
            "Пустой или недопустимый мод"
        );
        Ok((
            Manifest {
                files,
                ..Default::default()
            },
            base,
        ))
    }

    pub fn stream(
        &self,
        url: Url,
        start: u64,
        expected: u64,
        end: u64,
    ) -> Result<(Response, u64, u64)> {
        let mut req = self
            .get(url)?
            .header(header::ACCEPT_ENCODING, "identity")
            .timeout(Duration::from_secs(40 + (end - start) / 1048576));
        if end < expected {
            req = req.header(header::RANGE, format!("bytes={start}-{}", end - 1));
        } else if start > 0 {
            req = req.header(header::RANGE, format!("bytes={start}-"));
        }
        let res = req.send()?.error_for_status()?;
        let offset = match res.status() {
            StatusCode::OK => 0,
            StatusCode::PARTIAL_CONTENT => {
                let range = res
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|h| h.to_str().ok())
                    .unwrap_or("");
                ensure!(
                    range == format!("bytes {start}-{}/{}", end.saturating_sub(1), expected),
                    "Сервер прислал неверный диапазон"
                );
                start
            }
            status => bail!("Неожиданный ответ CDN {status}"),
        };
        let actual_end = if res.status() == StatusCode::OK {
            expected
        } else {
            end
        };
        if let Some(len) = res.content_length() {
            ensure!(
                len == actual_end - offset,
                "Размер файла на CDN отличается от манифеста"
            );
        }
        Ok((res, offset, actual_end))
    }

    pub fn catalog(&self, _game: Game) -> Result<Value> {
        let bytes = self
            .bytes(CATALOG_URL, 10, API_LIMIT)
            .context("Не удалось загрузить каталог с GitHub")?;
        let mut v: Value =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .context("Ошибка в launcher.json на GitHub")?;
        for key in ["mods", "socials"] {
            ensure!(
                v[key]
                    .as_array()
                    .is_some_and(|rows| rows.iter().all(Value::is_object)),
                "Неверный раздел {key} в launcher.json"
            );
        }
        if v["topOfMonth"].is_null() {
            v["topOfMonth"] = json!([]);
        }
        ensure!(
            v["topOfMonth"]
                .as_array()
                .is_some_and(|rows| rows.iter().all(Value::is_object)),
            "Неверный раздел topOfMonth"
        );
        Ok(v)
    }

    pub fn feed(&self, name: &str) -> Result<Value> {
        let urls = match name {
            "servers" => API.map(|b| format!("{b}/launcher/servers")),
            "theme" => THEME.map(|b| format!("{b}/theme.json")),
            _ => bail!("Неизвестный раздел"),
        };
        self.fetch_from_mirrors(urls, |b| {
            let mut v: Value = serde_json::from_slice(b)?;
            match name {
                "servers" => {
                    ensure!(v["arizona"].is_array(), "Нет списка серверов");
                    let mut out = json!({});
                    for game in Game::ALL {
                        let group = v[game.id()]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|row| {
                                let mut t = row.clone();
                                t.as_object_mut()?.remove("plotPoints");
                                let srv: Server = serde_json::from_value(t.clone()).ok()?;
                                srv.validate().ok()?;
                                Some(t)
                            })
                            .collect::<Vec<_>>();
                        out[game.id()] = json!(group);
                    }
                    ensure!(
                        out["arizona"].as_array().is_some_and(|s| !s.is_empty()),
                        "Серверы недоступны"
                    );
                    v = out;
                }
                "theme" => ensure!(v["projects"].is_object(), "Нет сезонного оформления"),
                _ => unreachable!(),
            }
            Ok(v)
        })
    }

    pub fn cdn_indices(&self) -> &str {
        self.cdn.get().map(String::as_str).unwrap_or("0,0,0")
    }
    pub fn prepare_cdn(&self) {
        let _ = self.cdn.set(self.probe_cdn());
    }
    fn probe_cdn(&self) -> String {
        std::thread::scope(|scope| {
            let handles = PING.map(|pair| {
                scope.spawn(move || {
                    for (i, base) in pair.iter().enumerate() {
                        if let Ok(bytes) = self.bytes(&format!("{base}/ping.json"), 4, 4096)
                            && let Ok(v) = serde_json::from_slice::<Value>(&bytes)
                            && v["hash"] == "5aa4731d5d84e09e2f7e7141e560104f"
                        {
                            return i;
                        }
                    }
                    0
                })
            });
            handles.map(|h| h.join().unwrap_or(0).to_string()).join(",")
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub number: u32,
    pub name: String,
    pub ip: String,
    pub port: u16,
    pub maxplayers: u32,
    #[serde(default)]
    pub additional_ips: Vec<String>,
}

pub fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

impl Server {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_host(&self.ip) && self.port > 0 && self.number > 0,
            "Некорректный адрес сервера"
        );
        Ok(())
    }
    pub fn select(servers: &Value, game: Game, id: u32) -> Result<Self> {
        let rows = servers[game.id()]
            .as_array()
            .context("Нет информации о серверах")?;
        let row = rows
            .iter()
            .find(|r| r["number"] == id)
            .context("Выберите доступный сервер")?;
        let s: Self = serde_json::from_value(row.clone())?;
        s.validate()?;
        ensure!(s.maxplayers > 0, "Сервер отключён");
        Ok(s)
    }
}

pub fn cache(home: &Path, key: &str, data: &Value) -> Result<()> {
    ensure!(paths::name_ok(key), "Некорректный ключ");
    paths::save_json(&home.join("cache").join(format!("{key}.json")), data)
}

pub fn cached(home: &Path, key: &str) -> Option<Value> {
    if !paths::name_ok(key) {
        return None;
    }
    serde_json::from_slice(
        &paths::read_limited(&home.join("cache").join(format!("{key}.json")), API_LIMIT).ok()?,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builds_cdn_urls() {
        let u = file_url("https://pc.az-ins.com/release/game", "dir/a file#2%.txt").unwrap();
        assert_eq!(
            u.as_str(),
            "https://pc.az-ins.com/release/game/dir/a%20file%232%25.txt"
        );
        assert!(trusted(&u));
        for s in [
            "https://pc.az-ins.com.evil.example/a",
            "http://pc.az-ins.com",
            "https://user@pc.az-ins.com",
            "https://127.0.0.1/a",
        ] {
            assert!(!trusted(&Url::parse(s).unwrap()));
        }
    }
    #[test]
    fn validates_game_host() {
        for h in ["queencreek.arizona-rp.com", "213.239.204.104"] {
            assert!(valid_host(h));
        }
        for h in ["", "-h", "x..y", "http://bad", "evil & foo", "a/b"] {
            assert!(!valid_host(h));
        }
    }
}

#[cfg(test)]
mod live {
    use super::*;
    #[test]
    #[ignore = "Uses live public Arizona endpoints"]
    fn feeds_and_manifests() -> Result<()> {
        let n = Net::new()?;
        for key in ["servers", "theme"] {
            let v = n.feed(key)?;
            if key == "servers" {
                println!("{} servers", v["arizona"].as_array().unwrap().len());
            }
        }
        for g in Game::ALL {
            let m = n.manifest(g, true)?;
            println!("{} {} files {} bytes", g.id(), m.files.len(), m.bytes);
        }
        Ok(())
    }
}
