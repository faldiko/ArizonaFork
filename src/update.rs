//! Self-update uses only this project's stable GitHub Releases. No paths,
//! download URLs or digests are accepted from the web UI or the mod catalog.
use crate::{paths, windows};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Url, blocking::Client, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const API: &str = "https://api.github.com/repos/faldiko/ArizonaFork/releases/latest";
const DOWNLOAD: &str = "https://github.com/faldiko/ArizonaFork/releases/download";
const ASSET: &str = "ArizonaFork.exe";
const LIMIT: u64 = 64 * 1024 * 1024;
const RESTART: &str = "ARIZONA_FORK_UPDATE_ID";

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub size: u64,
    hash: String,
}

fn trusted_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        )
}

fn client(download: bool) -> Result<Client> {
    let policy = if download {
        Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && trusted_redirect(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("Недопустимое перенаправление GitHub")
            }
        })
    } else {
        Policy::none()
    };
    Ok(Client::builder()
        .https_only(true)
        .redirect(policy)
        .user_agent(concat!("ArizonaFork/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(if download { 180 } else { 15 }))
        .build()?)
}

fn parse(bytes: &[u8], current: &Version) -> Result<Option<Release>> {
    let release: GitHubRelease = serde_json::from_slice(bytes).context("Неверный ответ GitHub")?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let version = Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .context("Неверная метка релиза")?,
    )?;
    if version <= *current || !version.pre.is_empty() || !version.build.is_empty() {
        return Ok(None);
    }
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == ASSET)
        .context("В релизе пока нет ArizonaFork.exe")?;
    ensure!(
        asset.browser_download_url == format!("{DOWNLOAD}/v{version}/{ASSET}")
            && (512..=LIMIT).contains(&asset.size),
        "Неверный файл релиза"
    );
    let hash = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .context("GitHub не предоставил контрольную сумму SHA-256")?;
    Ok(Some(Release {
        version,
        size: asset.size,
        hash: hash.to_lowercase(),
    }))
}

fn fetch(current: &Version) -> Result<Option<Release>> {
    const MAX_METADATA: u64 = 1024 * 1024;
    let response = client(false)?
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .context("Нет соединения с GitHub")?;
    ensure!(
        response.status().is_success(),
        "GitHub временно недоступен ({})",
        response.status()
    );
    let mut bytes = Vec::new();
    response.take(MAX_METADATA + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_METADATA,
        "Слишком большой ответ GitHub"
    );
    parse(&bytes, current)
}

pub fn check() -> Result<Option<Release>> {
    fetch(&Version::parse(env!("CARGO_PKG_VERSION"))?)
}

impl Release {
    fn verify(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() as u64 == self.size && bytes.len() >= 64,
            "Обновление загружено не полностью"
        );
        let sum = Sha256::digest(bytes);
        let hash: String = sum.iter().map(|b| format!("{b:02x}")).collect();
        ensure!(
            hash == self.hash,
            "Контрольная сумма обновления не совпала. Повторите загрузку."
        );
        let offset = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
        ensure!(
            bytes.starts_with(b"MZ")
                && bytes
                    .get(offset..)
                    .is_some_and(|p| p.starts_with(b"PE\0\0\x64\x86")),
            "Релиз не содержит приложение Windows x64"
        );
        Ok(())
    }

    pub fn download(&self, cancel: &AtomicBool, progress: impl Fn(u64, u64)) -> Result<Vec<u8>> {
        let url = format!("{DOWNLOAD}/v{}/{ASSET}", self.version);
        let response = client(true)?
            .get(url)
            .send()
            .context("Не удалось скачать обновление")?;
        ensure!(
            response.status() == reqwest::StatusCode::OK
                && response.content_length().is_none_or(|n| n == self.size),
            "GitHub вернул неполный файл обновления"
        );
        let mut reader = response.take(self.size + 1);
        let mut data = Vec::with_capacity(self.size as usize);
        let mut buf = [0; 64 * 1024];
        let mut last = Instant::now();
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "Обновление отменено");
            let n = reader
                .read(&mut buf)
                .context("Загрузка обновления прервалась")?;
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if last.elapsed() >= Duration::from_millis(100) {
                progress(data.len() as u64, self.size);
                last = Instant::now();
            }
        }
        self.verify(&data)?;
        progress(self.size, self.size);
        Ok(data)
    }
}

// Both moves use unique names on the same volume. Restore the original if
// either the second move or CreateProcess fails. Never overwrite another file.
fn swap(
    exe: &Path,
    staged: &Path,
    backup: &Path,
    launch: impl FnOnce() -> Result<()>,
) -> Result<()> {
    paths::move_new(exe, backup)
        .context("Не удалось переименовать лаунчер. Проверьте права на папку.")?;
    let result = paths::move_new(staged, exe).and_then(|_| {
        if let Err(e) = launch() {
            paths::move_new(exe, staged)?;
            return Err(e);
        }
        Ok(())
    });
    if let Err(error) = result {
        paths::move_new(backup, exe)
            .with_context(|| format!("Предыдущая версия осталась в {}", backup.display()))?;
        return Err(error).context("Не удалось запустить обновление. Старая версия восстановлена.");
    }
    Ok(())
}

// Pin the verified file through CreateProcess. The file opened at the final
// name must be byte-for-byte identical to the already verified GitHub asset.
fn start_verified(
    exe: &Path,
    expected: &[u8],
    command: &mut Command,
) -> Result<std::process::Child> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    paths::guard(exe)?;
    let mut image = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(exe)?;
    ensure!(
        image.metadata()?.len() == expected.len() as u64,
        "Изменился размер файла обновления"
    );
    let mut buf = [0u8; 64 * 1024];
    for chunk in expected.chunks(buf.len()) {
        image.read_exact(&mut buf[..chunk.len()])?;
        ensure!(
            &buf[..chunk.len()] == chunk,
            "Файл обновления изменился на диске"
        );
    }
    let child = command.spawn()?;
    drop(image);
    Ok(child)
}

pub fn install(home: &Path, data: &[u8]) -> Result<()> {
    let exe = env::current_exe()?;
    let token = Uuid::new_v4().simple().to_string();
    let staged = home.join(format!("ArizonaFork-{token}.new"));
    let backup = home.join(format!("ArizonaFork-{token}.previous"));
    paths::guard(&staged)?;
    let mut file = File::options().write(true).create_new(true).open(&staged)?;
    let result = (|| -> Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        swap(&exe, &staged, &backup, || {
            start_verified(
                &exe,
                data,
                Command::new(&exe)
                    .env(RESTART, &token)
                    .current_dir(exe.parent().context("Нет папки лаунчера")?),
            )?;
            Ok(())
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

// The replacement waits only for its own predecessor. Normal launches retain
// the existing single-instance behaviour, including activation from the tray.
pub fn acquire(home: &Path) -> Result<Option<File>> {
    let token = env::var(RESTART)
        .ok()
        .filter(|v| v.len() == 32 && v.bytes().all(|c| c.is_ascii_hexdigit()));
    let Some(token) = token else {
        return windows::lock_instance(home);
    };
    let start = Instant::now();
    loop {
        if let Some(lock) = windows::lock_instance(home)? {
            let backup = home.join(format!("ArizonaFork-{token}.previous"));
            if paths::guard(&backup).is_ok() {
                thread::spawn(move || {
                    for _ in 0..30 {
                        if fs::remove_file(&backup).is_ok() || !backup.exists() {
                            break;
                        }
                        thread::sleep(Duration::from_millis(150));
                    }
                });
            }
            return Ok(Some(lock));
        }
        if start.elapsed() > Duration::from_secs(15) {
            bail!("Предыдущий процесс лаунчера ещё не завершился")
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn metadata(tag: &str) -> serde_json::Value {
        json!({"tag_name":tag,"draft":false,"prerelease":false,
          "assets":[{"name":ASSET,"browser_download_url":format!("{DOWNLOAD}/{tag}/{ASSET}"),
          "size":4096,"digest":format!("sha256:{}","f".repeat(64))}]})
    }

    #[test]
    fn stable_newer_release_only() -> Result<()> {
        let v = Version::new(1, 3, 0);
        let read = |obj: serde_json::Value| parse(obj.to_string().as_bytes(), &v);
        for tag in ["v1.2.9", "v1.3.0", "v2.0.0-beta.2", "v1.3.0+build"] {
            assert!(read(metadata(tag))?.is_none());
        }
        let m = metadata("v1.10.0");
        assert_eq!(read(m.clone())?.unwrap().version, Version::new(1, 10, 0));
        for key in ["draft", "prerelease"] {
            let mut bad = m.clone();
            bad[key] = true.into();
            assert!(read(bad)?.is_none());
        }
        for (key, value) in [
            ("size", json!(LIMIT + 1)),
            ("digest", json!(null)),
            ("digest", json!("sha256:xyz")),
            ("name", json!("other.exe")),
            (
                "browser_download_url",
                json!("https://example.com/ArizonaFork.exe"),
            ),
        ] {
            let mut bad = m.clone();
            bad["assets"][0][key] = value;
            assert!(read(bad).is_err());
        }
        for url in [
            "http://github.com/x",
            "https://github.com.example.com/x",
            "https://x@github.com/x",
            "https://github.com:1234/x",
        ] {
            assert!(!trusted_redirect(&Url::parse(url)?));
        }
        Ok(())
    }

    // Optional Windows integration check. Run two copies of the Rust test
    // harness in an isolated folder, never the actual launcher or an asset.
    #[test]
    #[ignore = "Starts temporary test processes to exercise Win32 image locking"]
    fn running_image_handoff() -> Result<()> {
        const NAME: &str = "update::tests::running_image_handoff";
        const FIXTURE: &str = "ARIZONA_FORK_HANDOFF_TEST";
        fn wait_for(file: &Path) -> Result<()> {
            let since = Instant::now();
            while !file.exists() {
                ensure!(
                    since.elapsed() < Duration::from_secs(12),
                    "Timeout waiting for {}",
                    file.display()
                );
                thread::sleep(Duration::from_millis(40));
            }
            Ok(())
        }
        let harness = env::current_exe()?;
        if env::var_os(FIXTURE).is_some() {
            ensure!(
                harness.file_name().unwrap() == "Test Fork.exe",
                "Test fixture only"
            );
            let home = paths::app_dir()?;
            let _lock = acquire(&home)?.context("lock unavailable")?;
            if env::var_os(RESTART).is_some() {
                fs::write(home.join("new-ready"), "ok")?;
                wait_for(&home.join("finish"))?;
            } else {
                fs::write(home.join("old-ready"), "ok")?;
                wait_for(&home.join("release"))?;
            }
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let home = paths::config_dir(dir.path())?;
        let exe = dir.path().join("Test Fork.exe");
        let body = fs::read(harness)?;
        fs::write(&exe, &body)?;
        let token = Uuid::new_v4().simple().to_string();
        let backup = home.join(format!("ArizonaFork-{token}.previous"));
        let stage = home.join("ArizonaFork.new");
        fs::write(&stage, &body)?;
        let process = || {
            let mut cmd = Command::new(&exe);
            cmd.env(FIXTURE, "1").args(["--ignored", "--exact", NAME]);
            cmd
        };
        let mut old = process().spawn()?;
        wait_for(&home.join("old-ready"))?;
        let mut child = None;
        swap(&exe, &stage, &backup, || {
            child = Some(start_verified(&exe, &body, process().env(RESTART, token))?);
            Ok(())
        })?;
        let mut new = child.unwrap();
        let handoff = (|| -> Result<()> {
            thread::sleep(Duration::from_millis(200));
            assert!(!home.join("new-ready").exists());
            fs::write(home.join("release"), "")?;
            assert!(old.wait()?.success());
            wait_for(&home.join("new-ready"))?;
            let since = Instant::now();
            while backup.exists() && since.elapsed() < Duration::from_secs(5) {
                thread::sleep(Duration::from_millis(50));
            }
            fs::write(home.join("finish"), "")?;
            Ok(())
        })();
        let exit = new.wait()?;
        handoff?;
        assert!(exit.success());
        assert!(!backup.exists());
        assert!(windows::lock_instance(&home)?.is_some());
        Ok(())
    }

    #[test]
    fn rejects_changed_or_partial_binary() -> Result<()> {
        let mut bytes = vec![0; 512];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 128;
        bytes[128..134].copy_from_slice(b"PE\0\0\x64\x86");
        let release = Release {
            version: Version::new(2, 0, 0),
            size: 512,
            hash: Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        };
        release.verify(&bytes)?;
        assert!(release.verify(&bytes[1..]).is_err());
        bytes[64] ^= 1;
        assert!(release.verify(&bytes).is_err());
        Ok(())
    }

    #[test]
    fn swap_restores_on_missing_stage_or_failed_launch() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let exe = tmp.path().join("Мой Arizona Fork.exe");
        let backup = tmp.path().join("previous");
        let stage = tmp.path().join("new");
        fs::write(&exe, "v1")?;
        assert!(swap(&exe, &stage, &backup, || Ok(())).is_err());
        assert_eq!(fs::read(&exe)?, b"v1");
        fs::write(&stage, "v2")?;
        assert!(swap(&exe, &stage, &backup, || bail!("launch failed")).is_err());
        assert_eq!(fs::read(&exe)?, b"v1");
        assert_eq!(fs::read(&stage)?, b"v2");
        assert!(!backup.exists());
        swap(&exe, &stage, &backup, || Ok(()))?;
        assert_eq!(fs::read(&exe)?, b"v2");
        assert_eq!(fs::read(&backup)?, b"v1");
        Ok(())
    }

    #[test]
    #[ignore = "Uses the public release API and verifies the live download without running it"]
    fn github_release_smoke() -> Result<()> {
        let release = fetch(&Version::new(0, 0, 0))?.context("Нет релиза")?;
        let bytes = release.download(&AtomicBool::new(false), |_, _| {})?;
        println!("v{}, verified {} bytes", release.version, bytes.len());
        Ok(())
    }
}
