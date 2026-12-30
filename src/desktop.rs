use crate::{
    config::{Preferences, Settings},
    job::{Control, Job},
    net::Net,
    paths, update, windows, worker,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{borrow::Cow, collections::HashSet, env, path::PathBuf, sync::Arc, thread};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::WindowBuilderExtWindows,
    window::{Icon, Window, WindowBuilder},
};
use wry::{
    NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    http::Response,
};

enum Message {
    ShowWindow,
    ExitTray,
    Request(String),
    Push(Value),
    Finished(Value),
    Plugins(Result<Value>),
    Checked(Result<Option<update::Release>>),
    Downloaded(Arc<AtomicBool>, Result<Vec<u8>>),
}
type Proxy = EventLoopProxy<Message>;

struct Surface {
    view: WebView,
    sleeping: std::cell::Cell<bool>,
    waiting: std::cell::RefCell<Vec<Value>>,
}
impl Surface {
    fn awake(&self, visible: bool) {
        use webview2_com::{
            Microsoft::Web::WebView2::Win32::ICoreWebView2_3, TrySuspendCompletedHandler,
        };
        use win_api::core::Interface;
        use wry::{MemoryUsageLevel, WebViewExtWindows};
        if self.sleeping.get() != visible {
            return;
        }
        self.sleeping.set(!visible);
        // SAFETY: all controller and COM operations run on the window's UI thread.
        unsafe {
            let core = self.view.webview().cast::<ICoreWebView2_3>();
            if visible {
                if let Ok(core) = core {
                    let _ = core.Resume();
                }
                let _ = self.view.set_memory_usage_level(MemoryUsageLevel::Normal);
                let _ = self.view.set_visible(true);
            } else {
                let _ = self.view.set_visible(false);
                let _ = self.view.set_memory_usage_level(MemoryUsageLevel::Low);
                if let Ok(core) = core {
                    let _ = core
                        .TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
                }
            }
        }
        if visible {
            for event in self.waiting.take() {
                send(self, &event)
            }
        }
    }
}
fn send(surface: &Surface, v: &Value) {
    if surface.sleeping.get() {
        let mut pending = surface.waiting.borrow_mut();
        if matches!(
            v["event"].as_str(),
            Some(
                "progress" | "data" | "pings" | "gameRunning" | "updateProgress" | "updateChecked"
            )
        ) {
            pending.retain(|p| p["event"] != v["event"] || p["key"] != v["key"]);
        }
        pending.push(v.clone());
    } else {
        let _ = surface
            .view
            .evaluate_script(&format!("window.receive?.({v})"));
    }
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
    plugin_busy: bool,
    checking: bool,
    manual_check: bool,
    updating: Option<Arc<AtomicBool>>,
    release: Option<update::Release>,
    status_exe: Option<PathBuf>,
    last_running: Option<bool>,
    pending: HashSet<String>,
    socials: HashSet<String>,
}

impl App {
    fn game_running(&self) -> bool {
        if self.testing || self.playing {
            return self.playing;
        }
        self.status_exe
            .as_ref()
            .is_some_and(|exe| windows::game_running(exe).unwrap_or(false))
    }

    fn ensure_idle(&self) -> Result<()> {
        ensure!(
            self.active.is_none() && !self.plugin_busy && self.updating.is_none(),
            "Дождитесь завершения операции"
        );
        ensure!(!self.game_running(), "Сначала закройте игру");
        Ok(())
    }

    fn check_update(&mut self, manual: bool) {
        if self.testing || self.updating.is_some() {
            return;
        }
        self.manual_check |= manual;
        if self.checking {
            return;
        }
        self.checking = true;
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let _ = proxy.send_event(Message::Checked(update::check()));
        });
    }

    fn start_update(&mut self, version: &str) -> Result<()> {
        self.ensure_idle()?;
        let release = self
            .release
            .clone()
            .filter(|r| r.version.to_string() == version)
            .context("Проверьте обновления ещё раз")?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.updating = Some(cancel.clone());
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let result = release.download(&cancel, |done, total| {
                let _ = proxy.send_event(Message::Push(
                    json!({"event":"updateProgress","done":done,"total":total}),
                ));
            });
            let _ = proxy.send_event(Message::Downloaded(cancel, result));
        });
        Ok(())
    }

    fn load_plugins(&mut self, cmd: Value) -> Result<()> {
        ensure!(
            !self.plugin_busy && self.updating.is_none(),
            "Дождитесь окончания операции"
        );
        if cmd["cmd"] == "togglePlugin" {
            self.ensure_idle()?;
        } else {
            ensure!(
                self.playing || self.active.is_none(),
                "Дождитесь окончания операции"
            );
        }
        let (home, cfg, proxy) = (self.home.clone(), self.cfg.clone(), self.proxy.clone());
        self.plugin_busy = true;
        thread::spawn(move || {
            let result = worker::plugins(&home, &cfg, &cmd);
            let _ = proxy.send_event(Message::Plugins(result));
        });
        Ok(())
    }

    fn snapshot(&mut self) -> Value {
        let game = self.cfg.prefs.active;
        let lib = self.cfg.library(&self.home, game).and_then(|lib| {
            if !self.testing && !self.cfg.locations.contains_key(&game) {
                lib.create_default_dir()?;
            }
            Ok(lib)
        });
        self.status_exe = lib.as_ref().ok().map(|l| l.client.join(game.executable()));
        let running = self.game_running();
        self.last_running = Some(running);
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
        json!({"event":"settings","gameRunning":running,"builds":self.cfg.build_list(game),"prefs":self.cfg.prefs,"path":path,"archive":available,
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
        ensure!(
            self.active.is_none() && !self.plugin_busy && self.updating.is_none(),
            "Дождитесь завершения операции"
        );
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
        view: &Surface,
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
                self.check_update(false);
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
                if switched {
                    self.ensure_idle()?;
                }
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
            "pick" | "selectBuild" | "renameBuild" | "forgetBuild" | "defaultPath" => {
                self.ensure_idle()?;
                let mut next = self.cfg.clone();
                if action == "pick" {
                    let Some(dir) = rfd::FileDialog::new()
                        .set_title("Выберите пустую папку или сборку с gta_sa.exe")
                        .set_parent(win)
                        .pick_folder()
                    else {
                        return Ok(());
                    };
                    next.add_build(game, dir)?;
                } else {
                    let (op, index) = if action == "defaultPath" {
                        ("selectBuild", 0)
                    } else {
                        (
                            action,
                            v["index"].as_u64().context("Выберите сборку")? as usize,
                        )
                    };
                    next.edit_build(game, index, op, v["name"].as_str().unwrap_or(""))?;
                }
                let changed = next.locations != self.cfg.locations;
                next.save(&self.home)?;
                self.cfg = next;
                if changed {
                    send(view, &self.snapshot());
                } else {
                    send(
                        view,
                        &json!({"event":"builds","builds":self.cfg.build_list(game)}),
                    );
                }
            }
            "ping" => {
                let all = v["all"] == true;
                let id = if all { "pingList" } else { "pingOne" };
                if !win.is_visible() || self.playing || !self.pending.insert(id.to_owned()) {
                    return Ok(());
                }
                let (servers, proxy, selected) = (
                    self.servers.clone(),
                    self.proxy.clone(),
                    self.cfg.prefs.profiles[&game].server,
                );
                thread::spawn(move || {
                    let mut data = crate::ping::sample(&servers, game, selected, all);
                    data["key"] = id.into();
                    let _ = proxy.send_event(Message::Push(data));
                });
            }
            "localMods" => {
                let (home, cfg, proxy) = (self.home.clone(), self.cfg.clone(), self.proxy.clone());
                let request_id = v["requestId"].as_u64().unwrap_or(0);
                thread::spawn(move || {
                    let result = cfg
                        .library(&home, game)
                        .and_then(|lib| crate::library::State::local_mods(&lib));
                    let value = match result {
                        Ok(items) => {
                            json!({"event":"localMods","requestId":request_id,"items":items})
                        }
                        Err(e) => {
                            json!({"event":"localMods","requestId":request_id,"error":format!("{e:#}")})
                        }
                    };
                    let _ = proxy.send_event(Message::Push(value));
                });
            }
            "plugins" | "togglePlugin" => self.load_plugins(v)?,
            "checkUpdate" => self.check_update(true),
            "cancelUpdate" => {
                if let Some(cancel) = self.updating.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            "installUpdate" => self.start_update(v["version"].as_str().unwrap_or(""))?,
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
            "closeGame" => {
                let lib = self.cfg.library(&self.home, game)?;
                windows::close_game(&lib.file(game.executable())?)?;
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
            "close" => self.hide_to_tray(win),
            #[cfg(feature = "qa")]
            "capture" if self.testing => {
                let name = v["name"].as_str().context("Нет имени снимка")?;
                capture(&view.view, &self.home, name, self.proxy.clone())?;
            }
            "selfTest" if self.testing => {
                paths::save_json(&self.home.join("result.json"), &v["result"])?;
                *flow = ControlFlow::Exit;
            }
            _ => bail!("Неизвестная команда"),
        }
        Ok(())
    }
    fn hide_to_tray(&mut self, win: &Window) {
        if !win.is_maximized() {
            let s = win.inner_size().to_logical::<u32>(win.scale_factor());
            if s.width >= 800 && s.height >= 500 {
                self.cfg.bounds = (s.width, s.height);
                let _ = self.cfg.save(&self.home);
            }
        }
        win.set_visible(false);
    }
    fn exit(&mut self, win: &Window, flow: &mut ControlFlow) {
        self.hide_to_tray(win);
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
        "/desert.svg" => ("image/svg+xml", include_bytes!("../assets/desert.svg")),
        "/logo.png" => ("image/png", include_bytes!("../assets/logo.png")),
        "/style.css" => ("text/css; charset=utf-8", include_bytes!("../ui/style.css")),
        "/controls.css" => (
            "text/css; charset=utf-8",
            include_bytes!("../ui/controls.css"),
        ),
        "/controls.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/controls.js"),
        ),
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
    let activation = home.join("show-window");
    let Some(lock) = update::acquire(&home)? else {
        return paths::write_atomic(&activation, b"");
    };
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
    let icon = Icon::from_rgba(include_bytes!("../assets/tray.rgba").to_vec(), 32, 32)
        .context("Не удалось загрузить иконку окна")?;
    let win = WindowBuilder::new()
        .with_window_icon(Some(icon.clone()))
        .with_taskbar_icon(Some(icon))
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
    let images = crate::art::pool(&home)?;
    let web = WebViewBuilder::new_with_web_context(&mut context)
        .with_https_scheme(true)
        .with_background_color((23, 26, 34, 255))
        .with_asynchronous_custom_protocol("azfork".into(), move |_, request, responder| {
            if request.uri().path() == "/art" {
                let query = request.uri().query().unwrap_or_default();
                if let Err(e) = images.try_send((query.to_owned(), responder)) {
                    let (_, responder) = match e {
                        std::sync::mpsc::TrySendError::Full(v)
                        | std::sync::mpsc::TrySendError::Disconnected(v) => v,
                    };
                    responder.respond(Response::builder().status(503).body(Vec::new()).unwrap());
                }
            } else {
                responder.respond(asset(request.uri().path()))
            }
        })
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
    let web = Surface {
        view: web,
        sleeping: Default::default(),
        waiting: Default::default(),
    };
    let tray = if testing {
        None
    } else {
        use tray_icon::menu::{Menu, MenuEvent, MenuItem};
        let menu = Menu::new();
        let show = MenuItem::new("Открыть Arizona Fork", true, None);
        let exit = MenuItem::new("Выйти", true, None);
        menu.append_items(&[&show, &exit])?;
        let (show_id, exit_id) = (show.id().clone(), exit.id().clone());
        let menu_proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if event.id == show_id {
                let _ = menu_proxy.send_event(Message::ShowWindow);
            } else if event.id == exit_id {
                let _ = menu_proxy.send_event(Message::ExitTray);
            }
        }));
        let tray_proxy = proxy.clone();
        tray_icon::TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                tray_icon::TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    button_state: tray_icon::MouseButtonState::Up,
                    ..
                }
            ) {
                let _ = tray_proxy.send_event(Message::ShowWindow);
            }
        }));
        let icon =
            tray_icon::Icon::from_rgba(include_bytes!("../assets/tray.rgba").to_vec(), 32, 32)?;
        Some(
            tray_icon::TrayIconBuilder::new()
                .with_tooltip("Arizona Fork")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_icon(icon)
                .build()?,
        )
    };
    let net = Net::new()?;
    if !testing {
        let probe = net.clone();
        thread::spawn(move || probe.prepare_cdn());
    }
    let mut initialized = false;
    let mut app = App {
        home,
        cfg,
        net,
        proxy,
        servers: Arc::new(json!({})),
        active: None,
        closing: false,
        playing: false,
        testing,
        plugin_busy: false,
        checking: false,
        manual_check: false,
        updating: None,
        release: None,
        status_exe: None,
        last_running: None,
        pending: HashSet::new(),
        socials: HashSet::new(),
    };
    if !testing {
        win.set_visible(true);
        if env::args().any(|a| a == "--minimized") {
            win.set_visible(false);
        }
    }
    // Native deadline also works while WebView2 is minimized.
    let interval = std::time::Duration::from_secs(600);
    let mut next_activation = std::time::Instant::now();
    let mut next_game_status = std::time::Instant::now();
    let mut next_catalog = std::time::Instant::now() + interval;
    let update_interval = std::time::Duration::from_secs(2 * 60 * 60);
    let mut next_release = std::time::Instant::now() + update_interval;
    events.run(move |event, _, flow| {
        let _keep_alive = (&lock, &context, &tray);
        let now = std::time::Instant::now();
        if initialized && !testing {
            web.awake(win.is_visible());
        }
        if now >= next_release {
            if !app.testing && !app.closing && app.active.is_none() && !app.game_running() {
                app.check_update(false);
                next_release = now + update_interval;
            } else {
                next_release = now + interval;
            }
        }
        if now >= next_catalog {
            next_catalog = now + interval;
            if !app.testing && !app.closing {
                app.feed("mods");
            }
        }
        if now >= next_activation {
            next_activation = now + std::time::Duration::from_millis(250);
            if !testing
                && !app.closing
                && activation.exists()
                && paths::guard(&activation).is_ok()
                && std::fs::remove_file(&activation).is_ok()
            {
                win.set_visible(true);
                win.set_minimized(false);
                win.set_focus();
                next_game_status = now;
            }
        }
        if now >= next_game_status {
            next_game_status = now + std::time::Duration::from_secs(2);
            if !testing && !app.closing && !app.playing && win.is_visible() {
                let running = app.game_running();
                if app.last_running != Some(running) {
                    app.last_running = Some(running);
                    send(&web, &json!({"event":"gameRunning","running":running}));
                }
            }
        }
        *flow = ControlFlow::WaitUntil(next_catalog.min(next_activation).min(next_game_status));
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => app.hide_to_tray(&win),
            Event::UserEvent(Message::ShowWindow) if !app.closing => {
                win.set_visible(true);
                win.set_minimized(false);
                win.set_focus();
                next_game_status = now;
            }
            Event::UserEvent(Message::ExitTray) => app.exit(&win, flow),
            Event::UserEvent(Message::Request(txt)) => {
                initialized = true;
                let res = serde_json::from_str(&txt)
                    .map_err(anyhow::Error::from)
                    .and_then(|v| app.request(v, &win, &web, flow));
                if let Err(e) = res {
                    let cmd = serde_json::from_str::<Value>(&txt)
                        .ok()
                        .map(|v| v["cmd"].clone());
                    send(
                        &web,
                        &json!({"event":"error","cmd":cmd,"error":format!("{e:#}")}),
                    );
                }
            }
            Event::UserEvent(Message::Plugins(result)) => {
                app.plugin_busy = false;
                match result {
                    Ok(v) => send(&web, &v),
                    Err(e) => send(&web, &json!({"event":"plugins","error":format!("{e:#}")})),
                }
            }
            Event::UserEvent(Message::Checked(result)) => {
                app.checking = false;
                let manual = std::mem::take(&mut app.manual_check);
                match result {
                    Ok(available) => {
                        app.release = available;
                        let release = app
                            .release
                            .as_ref()
                            .map(|r| json!({"version":r.version.to_string(),"size":r.size}));
                        send(
                            &web,
                            &json!({"event":"updateChecked","manual":manual,"release":release}),
                        );
                    }
                    Err(e) if manual => send(
                        &web,
                        &json!({"event":"updateChecked","manual":true,"error":format!("{e}")}),
                    ),
                    Err(_) => {}
                }
            }
            Event::UserEvent(Message::Downloaded(cancel, result)) => {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                app.updating = None;
                if app.closing {
                    return;
                }
                let installed = result.and_then(|data| {
                    app.ensure_idle()?;
                    app.cfg.save(&app.home)?;
                    update::install(&app.home, &data)
                });
                match installed {
                    Ok(()) => {
                        app.closing = true;
                        *flow = ControlFlow::Exit;
                    }
                    Err(e) => send(
                        &web,
                        &json!({"event":"updateError","error":format!("{e:#}")}),
                    ),
                }
            }
            Event::UserEvent(Message::Push(v)) => {
                if v["event"] == "pings" {
                    app.pending.remove(v["key"].as_str().unwrap_or_default());
                }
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
                    app.hide_to_tray(&win);
                }
                send(&web, &v);
            }
            Event::UserEvent(Message::Finished(v)) => {
                app.active = None;
                if app.closing {
                    *flow = ControlFlow::Exit;
                    return;
                }
                if v["action"] == "play" {
                    app.playing = false;
                    app.last_running = None;
                    next_game_status = now;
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
