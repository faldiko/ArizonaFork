//! Windows integration. The embedded web UI never supplies a shell command.
use crate::paths::{self, wide};
use anyhow::{Context, Result, ensure};
use reqwest::Url;
use std::{
    env,
    ffi::OsStr,
    fs::File,
    io,
    mem::size_of,
    os::windows::{
        fs::OpenOptionsExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr,
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::*,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::w,
};

pub fn close_game(exe: &Path) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        },
    };
    let Some((pid, _process)) = game_process(exe)? else {
        return Ok(());
    };
    struct CloseRequest {
        pid: u32,
        sent: bool,
    }
    unsafe extern "system" fn close_window(window: HWND, data: LPARAM) -> windows_sys::core::BOOL {
        let request = unsafe { &mut *(data as *mut CloseRequest) };
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
            if pid == request.pid && IsWindowVisible(window) != 0 {
                request.sent |= PostMessageW(window, WM_CLOSE, 0, 0) != 0;
            }
        }
        1
    }
    let mut request = CloseRequest { pid, sent: false };
    unsafe {
        EnumWindows(
            Some(close_window),
            &mut request as *mut CloseRequest as LPARAM,
        );
    }
    ensure!(request.sent, "Не удалось закрыть окно игры");
    Ok(())
}

pub fn startup_option() -> Result<auto_launch::AutoLaunch> {
    let path = env::current_exe()?;
    paths::guard(&path)?;
    Ok(auto_launch::AutoLaunch::new(
        "Arizona Fork",
        path.to_str().context("Неверное имя программы")?,
        auto_launch::WindowsEnableMode::CurrentUser,
        &["--minimized"],
    ))
}

pub fn lock_instance(home: &Path) -> Result<Option<File>> {
    let path = home.join("instance.lock");
    paths::guard(&path)?;
    match File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .share_mode(0)
        .open(path)
    {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.raw_os_error() == Some(32) => Ok(None),
        Err(error) => Err(error).context("Папка настроек недоступна"),
    }
}

pub fn game_running(exe: &Path) -> Result<bool> {
    Ok(game_process(exe)?.is_some())
}

fn game_process(exe: &Path) -> Result<Option<(u32, OwnedHandle)>> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    paths::guard(exe)?;
    let expected = exe.to_string_lossy().replace('/', "\\").to_lowercase();
    let target: Vec<u16> = exe
        .file_name()
        .context("Нет имени игры")?
        .to_string_lossy()
        .to_ascii_lowercase()
        .encode_utf16()
        .collect();
    // SAFETY: the snapshot is owned until CloseHandle. The API fills the
    // fixed-size PROCESSENTRY32W buffer using the size supplied here.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let mut item = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(snap, &mut item);
        let mut result = None;
        while next != 0 {
            let len = item
                .szExeFile
                .iter()
                .position(|v| *v == 0)
                .unwrap_or(item.szExeFile.len());
            if len == target.len()
                && item.szExeFile[..len].iter().zip(&target).all(|(&c, &t)| {
                    c == t || (c <= 127 && u16::from((c as u8).to_ascii_lowercase()) == t)
                })
            {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, item.th32ProcessID);
                if !process.is_null() {
                    let mut image = vec![0u16; 32768];
                    let mut size = image.len() as u32;
                    let ok = QueryFullProcessImageNameW(process, 0, image.as_mut_ptr(), &mut size);
                    let process = OwnedHandle::from_raw_handle(process);
                    if ok != 0
                        && String::from_utf16_lossy(&image[..size as usize]).to_lowercase()
                            == expected
                    {
                        result = Some((item.th32ProcessID, process));
                        break;
                    }
                }
            }
            next = Process32NextW(snap, &mut item);
        }
        CloseHandle(snap);
        Ok(result)
    }
}

fn open_item(item: &OsStr) -> Result<()> {
    let item = wide(item);
    // SAFETY: item is a null-terminated local path or a validated HTTPS URL.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            w!("open"),
            item.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        (result as isize) > 32,
        "Не удалось открыть ссылку или папку"
    );
    Ok(())
}

pub fn open_folder(path: &Path) -> Result<()> {
    paths::guard(path)?;
    ensure!(path.is_dir(), "Эта папка ещё не создана");
    open_item(path.as_os_str())
}

pub fn external_link(raw: &str) -> Result<Url> {
    ensure!(
        raw.len() < 2000 && !raw.chars().any(|c| c.is_control()),
        "Некорректная ссылка"
    );
    let url = Url::parse(raw)?;
    let host = url.host_str().unwrap_or("");
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && matches!(
                host,
                "arizona-rp.com"
                    | "forum.arizona-rp.com"
                    | "help.arizona-rp.com"
                    | "github.com"
                    | "discord.com"
                    | "telegram.me"
                    | "arizona-v.com"
                    | "forum.arizona-v.com"
                    | "vk.com"
                    | "t.me"
                    | "discord.gg"
                    | "www.youtube.com"
                    | "youtube.com"
                    | "youtu.be"
                    | "www.tiktok.com"
                    | "www.instagram.com"
                    | "www.microsoft.com"
                    | "learn.microsoft.com"
            ),
        "Ссылка не относится к поддерживаемым сайтам"
    );
    Ok(url)
}

pub fn configured_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw)?;
    ensure!(
        raw.len() < 2000
            && !raw.chars().any(|c| c.is_control())
            && url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "Нужна корректная ссылка HTTPS"
    );
    Ok(url)
}
pub fn open_social(raw: &str) -> Result<()> {
    let url = configured_url(raw)?;
    open_item(OsStr::new(url.as_str()))
}
pub fn open_url(raw: &str) -> Result<()> {
    let url = external_link(raw)?;
    open_item(OsStr::new(url.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_external_sites() {
        assert!(configured_url("https://example.org/community").is_ok());
        assert!(configured_url("file:///C:/test").is_err());
        assert!(external_link("https://arizona-rp.com/posts/snezhnyj_rubezh").is_ok());
        for v in [
            "file:///C:/",
            "https://arizona-rp.com.evil.example",
            "https://me@arizona-rp.com",
            "javascript:void(0)",
            "http://vk.com",
        ] {
            assert!(external_link(v).is_err());
        }
    }
}
