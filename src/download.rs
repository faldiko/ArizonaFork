//! Network files are always staged on the destination volume. Files in the
//! client tree are not changed until every required download has been verified.
use crate::{
    job::Job,
    manifest::Entry,
    net::{Net, file_url},
    paths::{self, Library},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use md5::{Digest, Md5};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
};

pub const MAX_WORKERS: u8 = 24;
const CHUNK: usize = 256 * 1024;

#[derive(Clone, Debug)]
pub struct Download {
    pub entry: Entry,
    pub bases: [String; 2],
}

impl Download {
    pub fn part(&self, lib: &Library) -> PathBuf {
        let path_id = Md5::digest(self.entry.local.as_bytes());
        lib.meta
            .join("parts")
            .join(format!("{path_id:x}-{}.part", self.entry.hash))
    }
}

fn feed_hash(file: &mut File, hash: &mut Md5, job: &Job) -> Result<()> {
    let mut buffer = vec![0; CHUNK];
    loop {
        job.check()?;
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(())
}

pub fn hash_file(path: &Path, job: &Job) -> Result<String> {
    paths::guard(path)?;
    let mut hash = Md5::new();
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)
        .with_context(|| format!("Не удалось открыть {}", path.display()))?;
    feed_hash(&mut f, &mut hash, job)?;
    Ok(format!("{:x}", hash.finalize()))
}

// Adjust only at file boundaries: no active transfer is interrupted.
struct Parallelism {
    target: usize,
    previous: u64,
    cooldown: u8,
}
impl Parallelism {
    fn new() -> Self {
        Self {
            target: 8,
            previous: 0,
            cooldown: 0,
        }
    }
    fn cap(&self, mbps: u32) -> usize {
        if mbps == 0 {
            self.target
        } else {
            self.target.min((mbps.div_ceil(10) as usize).max(2))
        }
    }
    fn retry(&mut self) {
        if self.cooldown == 0 {
            self.target = (self.target / 2).max(2);
            self.cooldown = 4;
            self.previous = 0;
        }
    }
    fn sample(&mut self, rate: u64) {
        if rate == 0 {
            return;
        }
        if self.cooldown > 0 {
            self.cooldown -= 1;
        } else if rate < self.previous.saturating_mul(7) / 10 {
            self.target = (self.target * 3 / 4).max(2);
            self.cooldown = 2;
        } else {
            self.target = (self.target + 4).min(MAX_WORKERS as usize);
        }
        self.previous = rate;
    }
}
struct Meter {
    parallel: Parallelism,
    total: u64,
    done: u64,
    speed: u64,
    recent: u64,
    checked: u64,
    tick: Instant,
}
impl Meter {
    fn new(total: u64) -> Self {
        Self {
            total,
            parallel: Parallelism::new(),
            done: 0,
            speed: 0,
            recent: 0,
            checked: 0,
            tick: Instant::now(),
        }
    }
    fn report(&mut self, job: &Job, amount: u64, network: bool, label: &str) {
        self.done = self.done.saturating_add(amount);
        if network {
            self.recent += amount;
        }
        let d = self.tick.elapsed();
        if d >= Duration::from_millis(650) {
            self.speed = (self.recent as f64 / d.as_secs_f64()) as u64;
            self.parallel.sample(self.speed);
            self.recent = 0;
            self.tick = Instant::now();
        }
        if network {
            self.checked = self.checked.saturating_add(amount);
        }
        self.publish(job, label);
    }
    fn publish(&self, job: &Job, label: &str) {
        if self.done < self.total {
            job.progress("download", label, self.done, self.total, self.speed);
        } else if self.checked < self.total {
            job.progress("rehash", "Сверка с диском", self.checked, self.total, 0);
        }
    }
}

fn single_link(f: &File) -> Result<()> {
    // Refuse to append to hard-linked partials, even in a managed library.
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: f owns the live file handle and info points to a valid output.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    ensure!(
        info.nNumberOfLinks == 1,
        "Частичный файл имеет жёсткие ссылки"
    );
    Ok(())
}

struct Batch<'a> {
    job: &'a Job,
    net: &'a Net,
    meter: Mutex<Meter>,
    stop: AtomicBool,
}

impl Batch<'_> {
    fn stopped(&self) -> Result<()> {
        self.job.check()?;
        ensure!(!self.stop.load(Ordering::Acquire), "Загрузка остановлена");
        Ok(())
    }

    fn attempt(&self, item: &Download, part: &Path, base: &str, credited: &mut u64) -> Result<()> {
        self.stopped()?;
        let e = &item.entry;
        paths::guard(part)?;
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(
                FILE_FLAG_OPEN_REPARSE_POINT
                    | windows_sys::Win32::Storage::FileSystem::FILE_FLAG_SEQUENTIAL_SCAN,
            )
            .open(part)
            .context("Не удалось открыть временный файл")?;
        single_link(&f)?;
        let mut start = f.metadata()?.len();
        if start > e.size {
            f.set_len(0)?;
            start = 0;
        }
        let mut digest = Md5::new();
        if start > 0 {
            let mut buf = vec![0; CHUNK];
            loop {
                self.stopped()?;
                let count = f.read(&mut buf)?;
                if count == 0 {
                    break;
                }
                digest.update(&buf[..count]);
                let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
                m.checked += count as u64;
                if m.done >= m.total {
                    m.publish(self.job, &e.local);
                }
            }
        }
        if start == e.size && format!("{:x}", digest.clone().finalize()) != e.hash {
            f.set_len(0)?;
            start = 0;
            digest = Md5::new();
        }
        let mut done = start;
        if start < e.size {
            while done < e.size {
                start = done;
                let url = file_url(base, &e.remote)?;
                let end = if base.starts_with("https://raw.") {
                    e.size
                } else {
                    e.size.min(
                        start
                            + if self.job.control.limited() {
                                128 * 1024
                            } else {
                                8 * 1024 * 1024
                            },
                    )
                };
                let (mut stream, offset, until) = self.net.stream(url, start, e.size, end)?;
                if offset != start {
                    f.set_len(0)?;
                    digest = Md5::new();
                    done = 0;
                }
                f.seek(SeekFrom::Start(offset))?;
                let mut buffer = vec![0; CHUNK];
                loop {
                    self.stopped()?;
                    let count = stream.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    ensure!(
                        done + count as u64 <= e.size,
                        "Сервер прислал лишние данные"
                    );
                    self.job.control.throttle(count)?;
                    f.write_all(&buffer[..count])?;
                    digest.update(&buffer[..count]);
                    done += count as u64;
                    let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
                    if *credited != done - count as u64 {
                        m.done = m.done.saturating_sub(*credited);
                        *credited = done - count as u64;
                        m.done += *credited;
                    }
                    m.report(self.job, count as u64, true, &e.local);
                    *credited += count as u64;
                }
                ensure!(done == until, "Неполный диапазон");
            }
        } else {
            self.meter.lock().unwrap_or_else(|e| e.into_inner()).report(
                self.job,
                start.saturating_sub(*credited),
                false,
                &e.local,
            );
            *credited = start;
        }
        ensure!(done == e.size, "Файл получен не полностью");
        if format!("{:x}", digest.finalize()) != e.hash {
            f.set_len(0)?;
            bail!("Контрольная сумма не совпадает");
        }
        f.sync_all()?;
        Ok(())
    }

    fn fetch(&self, item: &Download, part: &Path) -> Result<()> {
        let mut last = anyhow!("Нет источника файла");
        for round in 0..6 {
            self.stopped()?;
            let mut credited = 0u64;
            if round == 0 {
                let previous = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
                if previous <= item.entry.size {
                    credited = previous;
                }
            }
            match self.attempt(item, part, &item.bases[round % 2], &mut credited) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last = e;
                    let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
                    m.parallel.retry();
                    m.done = m.done.saturating_sub(credited);
                }
            }
            if round < 3 {
                for _ in 0..(2 + round * 3) {
                    self.stopped()?;
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        Err(last).with_context(|| format!("Ошибка загрузки {}", item.entry.local))
    }
}

pub fn stage(
    net: &Net,
    lib: &Library,
    items: &[Download],
    workers: u8,
    job: &Job,
) -> Result<Vec<PathBuf>> {
    if items.is_empty() {
        return Ok(vec![]);
    }
    job.stage("download", "Подготовка загрузки");
    paths::ensure_dir(&lib.meta.join("parts"))?;
    let mut total = 0u64;
    let mut remaining = 0u64;
    let mut parts = Vec::with_capacity(items.len());
    let mut cached = Vec::new();
    let mut pending = Vec::new();
    let mut unique = std::collections::BTreeSet::new();
    for item in items {
        job.check()?;
        let path = item.part(lib);
        ensure!(
            unique.insert(path.clone()),
            "Дублирующийся элемент загрузки"
        );
        paths::guard(&path)?;
        let size = item.entry.size;
        let present = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        total = total
            .checked_add(size)
            .context("Слишком большой объём загрузки")?;
        remaining += size - if present <= size { present } else { 0 };
        if present == size && size > 0 {
            cached.push(parts.len())
        } else {
            pending.push((parts.len(), size.saturating_sub(present)))
        }
        parts.push(path);
    }
    let free = paths::free_space(&lib.root)?;
    ensure!(
        remaining + 32 * 1024 * 1024 <= free,
        "Недостаточно места на диске. Требуется {:.2} ГиБ, свободно {:.2} ГиБ",
        remaining as f64 / 1073741824.,
        free as f64 / 1073741824.
    );
    let mut meter = Meter::new(total);
    meter.done = total - remaining;
    meter.publish(job, "Проверка сохранённых частей");
    let batch = Batch {
        job,
        net,
        meter: Mutex::new(meter),
        stop: AtomicBool::new(false),
    };
    // One sequential reader for completed parts on HDD, in parallel with HTTP.
    pending.sort_by_key(|x| std::cmp::Reverse(x.1));
    let order: Vec<_> = pending.into_iter().map(|x| x.0).collect();
    let cursor = AtomicUsize::new(0);
    let disk = AtomicUsize::new(0);
    let error = Mutex::new(None);
    std::thread::scope(|s| {
        let network_workers = usize::from(workers.clamp(1, MAX_WORKERS)).min(order.len());
        for i in 0..network_workers + usize::from(!cached.is_empty()) {
            let (order, cursor) = if i == network_workers {
                (&cached, &disk)
            } else {
                (&order, &cursor)
            };
            let (batch, parts, error) = (&batch, &parts, &error);
            s.spawn(move || {
                loop {
                    if batch.stop.load(Ordering::Acquire) {
                        break;
                    }
                    if cursor.load(Ordering::Relaxed) >= order.len()
                        || batch.job.control.cancelled()
                    {
                        break;
                    }
                    if i < network_workers
                        && i >= batch
                            .meter
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .parallel
                            .cap(batch.job.control.limit_mbps())
                    {
                        std::thread::sleep(Duration::from_millis(120));
                        continue;
                    }
                    let Some(&index) = order.get(cursor.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    if let Err(e) = batch.fetch(item, &parts[index]) {
                        let mut first = error.lock().unwrap_or_else(|e| e.into_inner());
                        first.get_or_insert(e);
                        batch.stop.store(true, Ordering::Release);
                        break;
                    }
                }
            });
        }
    });
    job.check()?;
    if let Some(e) = error.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e);
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Game;
    use std::net::TcpListener;

    #[test]
    fn adaptive_connections_back_off_and_recover() {
        let mut p = Parallelism::new();
        for _ in 0..10 {
            p.sample(1000);
        }
        assert_eq!(p.cap(0), MAX_WORKERS as usize);
        assert_eq!(p.cap(12), 2);
        p.retry();
        let lower = p.cap(0);
        assert!(lower < MAX_WORKERS as usize);
        p.retry();
        assert_eq!(p.cap(0), lower);
        for _ in 0..6 {
            p.sample(1000)
        }
        assert!(p.cap(0) > lower);
        p.sample(200);
        assert!(p.cap(0) < MAX_WORKERS as usize);
    }

    fn fixture(addr: String) -> Download {
        Download {
            entry: Entry {
                local: "nested/hello.txt".into(),
                remote: "a b.txt".into(),
                hash: "5d41402abc4b2a76b9719d911017c592".into(),
                size: 5,
                user_file: false,
                check: false,
            },
            bases: [addr.clone(), addr],
        }
    }
    fn reply(responses: Vec<&'static str>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut requests = vec![];
            for response in responses {
                let (mut conn, _) = listener.accept().unwrap();
                let mut data = [0; 4096];
                let len = conn.read(&mut data).unwrap();
                requests.push(String::from_utf8_lossy(&data[..len]).to_lowercase());
                conn.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        (base, handle)
    }

    #[test]
    fn cached_files_never_switch_back_to_download() {
        use std::sync::Arc;
        let events = Arc::new(Mutex::new(Vec::new()));
        let copy = events.clone();
        let job = Job::new(Arc::new(move |v| copy.lock().unwrap().push(v)));
        let mut meter = Meter::new(100);
        meter.done = 99;
        meter.report(&job, 1, true, "last");
        std::thread::sleep(Duration::from_millis(115));
        meter.checked = 60;
        meter.report(&job, 0, false, "cached");
        std::thread::sleep(Duration::from_millis(115));
        meter.checked = 90;
        meter.report(&job, 0, false, "cached2");
        let list = events.lock().unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|v| v["phase"] == "rehash"));
        assert_eq!(list[1]["done"], 90);
    }
    #[test]
    fn partial_resume_and_cache_hit() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let lib = Library::from_base(tmp.path(), Game::Arizona)?;
        lib.prepare()?;
        let (base, t) = reply(vec![
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-4/5\r\nContent-Length: 3\r\nConnection: close\r\n\r\nllo",
        ]);
        let dl = fixture(base);
        let part = dl.part(&lib);
        paths::ensure_dir(part.parent().unwrap())?;
        fs::write(&part, "he")?;
        for _ in 0..2 {
            stage(
                &Net::new()?,
                &lib,
                std::slice::from_ref(&dl),
                1,
                &Job::silent(),
            )?;
        }
        assert_eq!(fs::read(part)?, b"hello");
        let req = t.join().unwrap();
        assert!(req[0].contains("range: bytes=2-") && req[0].contains("/a%20b.txt"));
        Ok(())
    }
    #[test]
    fn cached_and_partial_together() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let lib = Library::from_base(tmp.path(), Game::Arizona)?;
        lib.prepare()?;
        let (base, t) = reply(vec![
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-4/5\r\nContent-Length: 3\r\nConnection: close\r\n\r\nllo",
        ]);
        let dl = fixture(base);
        let mut cached = dl.clone();
        cached.entry.local = "cached.txt".into();
        paths::ensure_dir(dl.part(&lib).parent().unwrap())?;
        fs::write(dl.part(&lib), "he")?;
        fs::write(cached.part(&lib), "hello")?;
        let files = stage(&Net::new()?, &lib, &[cached, dl], 1, &Job::silent())?;
        assert_eq!(files.len(), 2);
        for f in files {
            assert_eq!(fs::read(f)?, b"hello");
        }
        assert_eq!(t.join().unwrap().len(), 1);
        Ok(())
    }
    #[test]
    fn bad_checksum_retries_other_mirror() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let lib = Library::from_base(tmp.path(), Game::Arizona)?;
        lib.prepare()?;
        let (a, t) = reply(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nworld",
        ]);
        let (b, u) = reply(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
        ]);
        let mut dl = fixture(a);
        dl.bases[1] = b;
        let p = stage(&Net::new()?, &lib, &[dl], 1, &Job::silent())?;
        assert_eq!(fs::read(&p[0])?, b"hello");
        t.join().unwrap();
        u.join().unwrap();
        Ok(())
    }
    #[test]
    fn cancel_does_not_replace_client() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let lib = Library::from_base(tmp.path(), Game::Arizona)?;
        lib.prepare()?;
        paths::ensure_dir(&lib.client.join("nested"))?;
        let target = lib.file("nested/hello.txt")?;
        fs::write(&target, b"old")?;
        let j = Job::silent();
        j.control.cancel();
        assert!(
            stage(
                &Net::new()?,
                &lib,
                &[fixture("https://pc.az-ins.com".into())],
                1,
                &j
            )
            .is_err()
        );
        assert_eq!(fs::read(target)?, b"old");
        Ok(())
    }
    #[test]
    #[ignore = "Downloads one small public .ini file from the official game CDN"]
    fn real_small_file() -> Result<()> {
        let net = Net::new()?;
        let lib_home = tempfile::tempdir()?;
        let lib = Library::from_base(lib_home.path(), Game::Arizona)?;
        let _lock = lib.lock()?;
        let m = net.manifest(Game::Arizona, true)?;
        let entry = m
            .files
            .into_iter()
            .find(|f| f.local == "arizona/UserLimits.ini" && f.size < 65536)
            .context("Fixture not available")?;
        let expected = entry.hash.clone();
        let dl = Download {
            entry,
            bases: Game::Arizona.sources().map(|b| format!("{b}/game")),
        };
        let j = Job::silent();
        let path = stage(&net, &lib, &[dl], 1, &j)?;
        assert_eq!(hash_file(&path[0], &j)?, expected);
        Ok(())
    }
}
