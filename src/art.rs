//! Same-origin image proxy for the theme and server badges only.
use crate::paths;
use anyhow::{Context, Result, ensure};
use reqwest::{Url, blocking::Client, redirect::Policy};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};
use wry::{RequestAsyncResponder, http::Response};
const LIMIT: u64 = 16 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(86400);
fn allowed(u: &Url) -> bool {
    let host = u.host_str().unwrap_or_default();
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && (host == "resources.azgames-cdn.ru"
            || [
                ".azresources.cloud",
                ".react-group.tech",
                ".az-ins.com",
                ".rod-ins.com",
                ".azgames-cdn.ru",
            ]
            .iter()
            .any(|suffix| host.ends_with(suffix)))
}
fn mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.get(4..12) == Some(b"ftypavif") {
        Some("image/avif")
    } else {
        None
    }
}
fn fetch(client: &Client, url: Url) -> Result<Vec<u8>> {
    let r = client.get(url).send()?.error_for_status()?;
    ensure!(
        r.content_length().unwrap_or_default() <= LIMIT,
        "Image too large"
    );
    let mut bytes = Vec::new();
    r.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= LIMIT && mime(&bytes).is_some(),
        "Invalid image"
    );
    Ok(bytes)
}
fn cached(dir: &Path, url: &Url, download: impl FnOnce() -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    ensure!(allowed(url), "Unknown image source");
    let mut key: String = Sha256::digest(url.as_str())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    key.push_str(".img");
    let file = dir.join(key);
    paths::guard(&file)?;
    let stale = fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_none_or(|age| age >= TTL);
    let local = || {
        paths::read_limited(&file, LIMIT)
            .ok()
            .filter(|v| mime(v).is_some())
    };
    if !stale && let Some(data) = local() {
        return Ok(data);
    }
    match download() {
        Ok(bytes) => {
            let _ = paths::write_atomic(&file, &bytes);
            Ok(bytes)
        }
        Err(e) => local().ok_or(e),
    }
}
fn trim(dir: &Path) -> Result<()> {
    paths::guard(dir)?;
    let mut files = Vec::new();
    let mut size = 0;
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "img")
            || !path
                .file_stem()
                .and_then(|v| v.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            continue;
        }
        if paths::guard(&path).is_err() {
            continue;
        }
        if let Ok(m) = entry.metadata()
            && m.is_file()
        {
            size += m.len();
            files.push((m.modified()?, m.len(), path));
        }
    }
    files.sort_unstable();
    for (_, n, path) in files {
        if size <= 96 * 1024 * 1024 {
            break;
        }
        if fs::remove_file(path).is_ok() {
            size -= n
        }
    }
    Ok(())
}
fn serve(dir: &Path, client: &Client, query: &str) -> Result<Response<Vec<u8>>> {
    let raw = reqwest::Url::parse(&format!("https://azfork.localhost/art?{query}"))?;
    let value = raw
        .query_pairs()
        .find(|(k, _)| k == "url")
        .context("Missing URL")?
        .1;
    let url = Url::parse(&value)?;
    let bytes = cached(dir, &url, || fetch(client, url.clone()))?;
    Ok(Response::builder()
        .header("Content-Type", mime(&bytes).context("Not an image")?)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "private, max-age=3600")
        .body(bytes)?)
}
fn image_client() -> Result<Client> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(4))
        .redirect(Policy::custom(|p| {
            if p.previous().len() < 4 && allowed(p.url()) {
                p.follow()
            } else {
                p.stop()
            }
        }))
        .build()?)
}
pub fn pool(home: &Path) -> Result<mpsc::SyncSender<(String, RequestAsyncResponder)>> {
    let dir = home.join("cache/images");
    let client = image_client()?;
    let (tx, rx) = mpsc::sync_channel::<(String, RequestAsyncResponder)>(96);
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..4 {
        let (rx, dir, client) = (rx.clone(), dir.clone(), client.clone());
        thread::spawn(move || {
            if i == 0 {
                let _ = trim(&dir);
            }
            loop {
                let request = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                let Ok((q, responder)) = request else { break };
                responder.respond(
                    serve(&dir, &client, &q).unwrap_or_else(|_| {
                        Response::builder().status(404).body(Vec::new()).unwrap()
                    }),
                );
            }
        });
    }
    Ok(tx)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Uses the public theme and game icon CDN"]
    fn live_images() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let client = image_client()?;
        for url in [
            "https://reserve-cdn.azresources.cloud/projects/arizona-rp/assets/images/project_icons/21.webp",
            "https://rod-pc.react-group.tech/resource/pc-launcher/theme/arizona-logo.png?v=3",
        ] {
            let query = Url::parse_with_params("https://azfork.localhost/art", &[("url", url)])?;
            let response = serve(dir.path(), &client, query.query().unwrap())?;
            println!(
                "{} {} bytes",
                response.headers()["Content-Type"].to_str()?,
                response.body().len()
            );
        }
        Ok(())
    }

    #[test]
    fn artwork_cache_reuses_bytes_and_rejects_foreign_hosts() -> Result<()> {
        let t = tempfile::tempdir()?;
        let u = Url::parse("https://reserve-cdn.azresources.cloud/icons/1.webp?v=1")?;
        let data = b"RIFF1234WEBPdata";
        cached(t.path(), &u, || Ok(data.to_vec()))?;
        assert_eq!(cached(t.path(), &u, || panic!("cache miss"))?, data);
        assert!(!allowed(&Url::parse(
            "https://azresources.cloud.example.org/a"
        )?));
        assert!(mime(b"<html>").is_none());
        Ok(())
    }
}
