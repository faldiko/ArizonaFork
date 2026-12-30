use crate::{
    config::{Preferences, Settings},
    job::{Control, Job},
    net::Net,
    paths::{self, Library},
    windows, worker,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::HashSet, env, path::PathBuf, sync::Arc, thread};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Window, WindowBuilder},
};
use wry::{
    NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    http::Response,
};

enum Message {
    Request(String),
    Push(Value),
    Finished(Value),
}
type Proxy = EventLoopProxy<Message>;

fn send(view: &WebView, v: &Value) {
    let _ = view.evaluate_script(&format!("window.receive?.({v})"));
}

struct App {
    home: PathBuf,
    cfg: Settings,
    net: Net,
    proxy: Proxy,
    servers: Arc<Value>,
    active: Option<Arc<Control>>,
    closing: bool,
    playing: bool,
    testing: bool,
    pending: HashSet<String>,
    socials: HashSet<String>,
}

impl App {
    fn snapshot(&self) -> Value {
        let game = self.cfg.prefs.active;
        let lib = self.cfg.library(&self.home, game).and_then(|lib| {
            if !self.testing && !self.cfg.locations.contains_key(&game) {
                lib.create_default_dir()?;
            }
            Ok(lib)
        });
        let (path, available, error) = match lib {
            Ok(lib) => (
                lib.client.display().to_string(),
                lib.archive.is_dir(),
                String::new(),
            ),
            Err(e) => (String::new(), false, format!("{e:#}")),
        };
        let startup = windows::startup_option()
            .ok()
            .and_then(|a| a.is_enabled().ok())
            .unwrap_or(false);
        json!({"event":"settings","prefs":self.cfg.prefs,"path":path,"archive":available,
            "pathError":error,"custom":self.cfg.locations.contains_key(&game),"startup":startup,
            "version":env!("CARGO_PKG_VERSION"),"seen":self.cfg.seen_notice,"testing":self.testing,"gallery":cfg!(feature="qa") && self.testing && env::args().any(|a|a=="--screens")})
    }
    fn feed(&mut self, key: &str) {
        let game = self.cfg.prefs.active;
        let ident = format!("{key}/{}", game.id());
        if !self.pending.insert(ident) {
            return;
        }
        let (home, net, proxy, key) = (
            self.home.clone(),
            self.net.clone(),
            self.proxy.clone(),
            key.to_owned(),
        );
        thread::spawn(move || {
            let v = worker::fetch(&home, &net, &key, game);
            let _ = proxy.send_event(Message::Push(v));
        });
    }
    fn operate(&mut self, cmd: Value) -> Result<()> {
        ensure!(self.active.is_none(), "Дождитесь завершения операции");
        let action = cmd["action"].as_str().context("Нет команды")?.to_owned();
        ensure!(
            !self.testing || action == "check",
            "В диагностическом режиме установка отключена"
        );
        let push = self.proxy.clone();
        let job = Job::new(Arc::new(move |v| {
            let _ = push.send_event(Message::Push(v));
        }));
        job.control.set_limit(self.cfg.prefs.limit_mbps);
        self.active = Some(job.control.clone());
        let (home, net, cfg, proxy, servers) = (
            self.home.clone(),
            self.net.clone(),
            self.cfg.clone(),
            self.proxy.clone(),
            self.servers.clone(),
        );
        thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                worker::run(&home, &cfg, &net, &job, &cmd, servers)
            }));
            let result = match result {
                Ok(Ok(v)) => {
                    json!({"event":"finished","action":action,"value":v,"game":cfg.prefs.active})
                }
                Ok(Err(e)) => {
                    json!({"event":"finished","action":action,"error":format!("{e:#}"),"cancelled":job.control.cancelled(),"game":cfg.prefs.active})
                }
                Err(_) => {
                    json!({"event":"finished","action":action,"error":"Внутренняя ошибка. Повторите проверку игры."})
                }
            };
            let _ = proxy.send_event(Message::Finished(result));
        });
        Ok(())
    }

    fn request(
        &mut self,
        v: Value,
        win: &Window,
        view: &WebView,
        flow: &mut ControlFlow,
    ) -> Result<()> {
        let game = self.cfg.prefs.active;
        let action = v["cmd"].as_str().unwrap_or("");
        if self.testing {
            ensure!(
                matches!(
                    action,
                    "init"
                        | "fetch"
                        | "job"
                        | "selfTest"
                        | "save"
                        | "cancel"
                        | "pause"
                        | "seen"
                        | "capture"
                ),
                "Недоступно в тесте"
            );
        }
        match action {
            "init" => {
                send(view, &self.snapshot());
                for key in ["servers", "theme", "mods"] {
                    self.feed(key);
                }
            }
            "fetch" => {
                let key = v["key"].as_str().unwrap_or("");
                ensure!(
                    matches!(key, "servers" | "theme" | "mods"),
                    "Неизвестный раздел"
                );
                self.feed(key);
            }
            "save" => {
                let prefs: Preferences = serde_json::from_value(v["prefs"].clone())?;
                prefs.validate()?;
                ensure!(
                    self.active.is_none() || prefs.active == game,
                    "Дождитесь окончания операции"
                );
                let switched = game != prefs.active;
                if let Some(ctrl) = &self.active {
                    ctrl.set_limit(prefs.limit_mbps);
                }
                let mut next = self.cfg.clone();
                next.prefs = prefs;
                next.save(&self.home)?;
                self.cfg = next;
                if switched || v["refresh"] == true {
                    send(view, &self.snapshot());
                }
            }
            "pick" | "defaultPath" => {
                ensure!(
                    self.active.is_none(),
                    "Остановите загрузку перед сменой папки"
                );
                let mut next = self.cfg.clone();
                if action == "pick" {
                    let Some(dir) = rfd::FileDialog::new()
                        .set_title(
                            "Выберите пустую папку или папку установленной игры Arizona Fork",
                        )
                        .set_parent(win)
                        .pick_folder()
                    else {
                        return Ok(());
                    };
                    Library::at(&dir, game)?;
                    next.locations.insert(game, dir);
                } else {
                    next.locations.remove(&game);
                }
                next.save(&self.home)?;
                self.cfg = next;
                send(view, &self.snapshot());
            }
            "folder" => {
                let lib = self.cfg.library(&self.home, game)?;
                if v["archive"] == true {
                    windows::open_folder(&lib.archive)?;
                } else {
                    windows::open_folder(&lib.client)?;
                }
            }
            "url" => {
                let raw = v["url"].as_str().unwrap_or("");
                if self.socials.contains(raw) {
                    windows::open_social(raw)?;
                } else {
                    windows::open_url(raw)?;
                }
            }
            "startup" => {
                let start = windows::startup_option()?;
                if v["value"] == true {
                    start.enable()?;
                } else {
                    start.disable()?;
                }
                send(
                    view,
                    &json!({"event":"startup","value":start.is_enabled()?}),
                );
            }
            "seen" => {
                self.cfg.seen_notice = self.cfg.seen_notice.max(v["id"].as_u64().unwrap_or(0));
                self.cfg.save(&self.home)?;
            }
            "job" => self.operate(v)?,
            "decision" => {
                if let Some(c) = &self.active {
                    c.choose(v["choice"].as_str().unwrap_or("cancel"));
                }
            }
            "pause" => {
                if let Some(c) = &self.active {
                    c.pause(v["value"] == true);
                }
            }
            "cancel" => {
                if let Some(c) = &self.active {
                    c.cancel();
                }
            }
            "drag" => {
                let _ = win.drag_window();
            }
            "minimize" => win.set_minimized(true),
            "maximize" => win.set_maximized(!win.is_maximized()),
            "close" => self.close(win, flow),
            #[cfg(feature = "qa")]
            "capture" if self.testing => {
                let name = v["name"].as_str().context("Нет имени снимка")?;
                capture(view, &self.home, name, self.proxy.clone())?;
            }
            "selfTest" if self.testing => {
                paths::save_json(&self.home.join("result.json"), &v["result"])?;
                *flow = ControlFlow::Exit;
            }
            _ => bail!("Неизвестная команда"),
        }
        Ok(())
    }
    fn close(&mut self, win: &Window, flow: &mut ControlFlow) {
        if !win.is_maximized() {
            let s = win.inner_size().to_logical::<u32>(win.scale_factor());
            if s.width >= 800 && s.height >= 500 {
                self.cfg.bounds = (s.width, s.height);
                let _ = self.cfg.save(&self.home);
            }
        }
        if let Some(active) = &self.active
            && !self.playing
        {
            active.cancel();
            self.closing = true;
            win.set_visible(false);
        } else {
            *flow = ControlFlow::Exit;
        }
    }
}

fn asset(path: &str) -> Response<Cow<'static, [u8]>> {
    let (mime, bytes): (&'static str, &'static [u8]) = match path {
        "/" | "/index.html" => (
            "text/html; charset=utf-8",
            include_bytes!("../ui/index.html"),
        ),
        "/style.css" => ("text/css; charset=utf-8", include_bytes!("../ui/style.css")),
        "/app.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/app.js"),
        ),
        _ => {
            return Response::builder()
                .status(404)
                .body(Cow::Borrowed(&[][..]))
                .unwrap();
        }
    };
    Response::builder()
        .header("Content-Type",mime).header("Cache-Control","no-store")
        .header("X-Content-Type-Options","nosniff")
        .header("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https://*.react-group.tech https://*.az-ins.com https://*.rod-ins.com https://*.azresources.cloud https://resources.azgames-cdn.ru https://raw.githubusercontent.com; base-uri 'none'; object-src 'none'; form-action 'none'; frame-src 'none'")
        .body(Cow::Borrowed(bytes)).unwrap()
}

pub fn run() -> Result<()> {
    let testing = env::args().any(|a| a == "--self-test");
    let home = if testing {
        let dir = env::current_dir()?.join(format!("fork-test-{}", std::process::id()));
        paths::ensure_dir(&dir)?;
        dir
    } else {
        paths::app_dir()?
    };
    let lock = windows::lock_instance(&home)?;
    let cfg = if testing {
        Settings::default()
    } else {
        Settings::load(&home)?
    };
    let events = EventLoopBuilder::<Message>::with_user_event().build();
    let proxy = events.create_proxy();
    let (w, h) = cfg.bounds;
    let size = events
        .primary_monitor()
        .map(|m| m.size().to_logical::<u32>(m.scale_factor()))
        .unwrap_or(LogicalSize::new(1366, 800));
    let win = WindowBuilder::new()
        .with_title("Arizona Fork")
        .with_decorations(false)
        .with_visible(false)
        .with_resizable(true)
        .with_inner_size(LogicalSize::new(
            w.min(size.width.saturating_sub(32)).max(810),
            h.min(size.height.saturating_sub(70)).max(520),
        ))
        .with_min_inner_size(LogicalSize::new(810, 520))
        .build(&events)?;
    let webdata = home.join("WebView");
    paths::ensure_dir(&webdata)?;
    let mut context = WebContext::new(Some(webdata));
    let ipc = proxy.clone();
    let web = WebViewBuilder::new_with_web_context(&mut context)
        .with_https_scheme(true)
        .with_background_color((23, 26, 34, 255))
        .with_custom_protocol("azfork".into(), |_, request| asset(request.uri().path()))
        .with_navigation_handler(|s| {
            matches!(
                s.as_str(),
                "https://azfork.localhost/" | "azfork://localhost/" | "about:blank"
            )
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_browser_accelerator_keys(false)
        .with_devtools(false)
        .with_drag_drop_handler(|_| true)
        .with_ipc_handler(move |req| {
            if req.body().len() < 128 * 1024
                && matches!(
                    req.uri().host(),
                    Some("azfork.localhost") | Some("localhost")
                )
            {
                let _ = ipc.send_event(Message::Request(req.into_body()));
            }
        })
        .with_url("azfork://localhost/")
        .build(&win)
        .context("Не удалось запустить Microsoft Edge WebView2")?;
    let mut app = App {
        home,
        cfg,
        net: Net::new()?,
        proxy,
        servers: Arc::new(json!({})),
        active: None,
        closing: false,
        playing: false,
        testing,
        pending: HashSet::new(),
        socials: HashSet::new(),
    };
    if !testing {
        win.set_visible(true);
        if env::args().any(|a| a == "--minimized") {
            win.set_minimized(true);
        }
    }
    // Native deadline also works while WebView2 is minimized.
    let interval = std::time::Duration::from_secs(600);
    let mut next_catalog = std::time::Instant::now() + interval;
    events.run(move |event, _, flow| {
        let _keep_alive = (&lock, &context);
        let now = std::time::Instant::now();
        if now >= next_catalog {
            next_catalog = now + interval;
            if !app.testing && !app.closing {
                app.feed("mods");
            }
        }
        *flow = ControlFlow::WaitUntil(next_catalog);
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => app.close(&win, flow),
            Event::UserEvent(Message::Request(txt)) => {
                let res = serde_json::from_str(&txt)
                    .map_err(anyhow::Error::from)
                    .and_then(|v| app.request(v, &win, &web, flow));
                if let Err(e) = res {
                    send(&web, &json!({"event":"error","error":format!("{e:#}")}));
                }
            }
            Event::UserEvent(Message::Push(v)) => {
                if v["event"] == "data" {
                    let name = format!(
                        "{}/{}",
                        v["key"].as_str().unwrap_or(""),
                        v["game"].as_str().unwrap_or("")
                    );
                    app.pending.remove(&name);
                    if v["key"] == "mods" && !v["data"].is_null() {
                        app.socials = v["data"]["socials"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|row| row["url"].as_str().map(str::to_owned))
                            .collect();
                    }
                    if v["key"] == "servers" && !v["data"].is_null() {
                        app.servers = Arc::new(v["data"].clone());
                    }
                }
                if v["event"] == "playing" {
                    app.playing = true;
                    if v["minimize"] == true {
                        win.set_minimized(true);
                    }
                }
                send(&web, &v);
            }
            Event::UserEvent(Message::Finished(v)) => {
                app.active = None;
                if app.closing {
                    *flow = ControlFlow::Exit;
                    return;
                }
                if app.playing {
                    app.playing = false;
                    win.set_minimized(false);
                    win.set_focus();
                }
                send(&web, &v);
            }
            _ => {}
        }
    })
}

#[cfg(feature = "qa")]
fn capture(view: &WebView, home: &std::path::Path, name: &str, proxy: Proxy) -> Result<()> {
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use win_api::{Win32::UI::Shell::SHCreateStreamOnFileW, core::PCWSTR};
    use wry::WebViewExtWindows;
    ensure!(
        matches!(name, "home" | "servers" | "settings" | "mods" | "install"),
        "Неизвестный экран"
    );
    let path = home.join(format!("{name}.png"));
    paths::guard(&path)?;
    let wide = paths::wide(path.as_os_str());
    // SAFETY: this is a test-only preview of the isolated application webview.
    // The local stream and completion handler are retained by WebView2.
    unsafe {
        let stream = SHCreateStreamOnFileW(PCWSTR(wide.as_ptr()), 0x1011)?;
        view.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &CapturePreviewCompletedHandler::create(Box::new(move |_| {
                let _ = proxy.send_event(Message::Push(json!({"event":"captured"})));
                Ok(())
            })),
        )?;
    }
    Ok(())
}
