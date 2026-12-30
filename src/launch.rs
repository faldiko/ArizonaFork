use crate::{
    config::{Game, Profile, valid_nick},
    game::{Engine, installed_exe},
    library::State,
    net::{Server, valid_host},
    windows,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    net::ToSocketAddrs,
    process::{Child, Command},
};

fn address(server: &Server) -> Result<String> {
    for host in std::iter::once(&server.ip).chain(server.additional_ips.iter().take(6)) {
        if !valid_host(host) {
            continue;
        }
        if let Ok(mut addrs) = (host.as_str(), server.port).to_socket_addrs()
            && addrs.any(|a| a.is_ipv4() && !a.ip().is_loopback() && !a.ip().is_unspecified())
        {
            return Ok(host.clone());
        }
    }
    bail!("Адрес сервера не удалось определить. Обновите список серверов.")
}

struct Arguments<'a> {
    game: Game,
    profile: &'a Profile,
    server: &'a Server,
    install_id: &'a str,
    cdn: &'a str,
    password: &'a str,
    state: &'a State,
    crash: Option<bool>,
}
fn arguments(input: &Arguments<'_>, host: &str) -> Result<Vec<String>> {
    let Arguments {
        game,
        profile: p,
        server,
        install_id,
        cdn,
        password,
        state,
        crash,
    } = input;
    p.validate()?;
    ensure!(valid_nick(&p.user_name), "Введите ник игрока");
    ensure!(valid_host(host), "Неизвестный адрес");
    ensure!(
        password.len() <= 96
            && !password
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            && !password.starts_with('-'),
        "Пароль тестового сервера не должен содержать пробелы или начинаться с минуса"
    );
    let mut args = vec![
        "-c".into(),
        "-h".into(),
        host.to_string(),
        "-p".into(),
        server.port.to_string(),
        "-n".into(),
        p.user_name.clone(),
        "-mem".into(),
        p.memory.to_string(),
        "-window".into(),
    ];
    let az = game.is_arizona();
    for (flag, on) in [
        ("-modern_scale", !p.windowed),
        ("-x", p.auto_login),
        ("-widescreen", p.wide_screen),
        ("-ldo", p.preload),
        ("-trees_new", az && p.new_graphics),
        ("-t", p.low_spec),
        ("-cef_dirty_rects", p.cef_dirty_rects),
        ("-auth_cef_enable", az && p.auth_cef),
        ("-enable_grass", az && p.grass),
        ("-16bpp", az && p.old_resolution),
        ("-allow_hdr", az && p.hdr_resolution),
        ("-arizona", *game == Game::Arizona),
        ("-after_crash", crash.is_some()),
        ("-after_crash_azasi", *crash == Some(true)),
    ] {
        if on {
            args.push(flag.into());
        }
    }
    if *game == Game::Staging && !password.is_empty() {
        args.extend(["-z".into(), password.to_string()]);
    }
    args.extend(["-userId".into(), install_id.to_string()]);
    for m in state.mods.values() {
        if let Some(flag) = &m.flag
            && matches!(flag.as_str(), "-enable_skygfx" | "-enable_grass")
            && !args.contains(flag)
        {
            args.push(flag.clone());
        }
    }
    args.extend(["-cdn".into(), cdn.to_string()]);
    Ok(args)
}

pub struct Running {
    child: Child,
}
impl Running {
    pub fn wait(mut self) -> Result<()> {
        let status = self.child.wait()?;
        ensure!(
            status.success(),
            "Игра завершилась с ошибкой ({status}). Проверьте файлы в настройках."
        );
        Ok(())
    }
}
pub fn start(
    engine: &Engine<'_>,
    server: &Server,
    install_id: &str,
    password: &str,
    crash: Option<bool>,
) -> Result<Running> {
    server.validate()?;
    let game = engine.game;
    ensure!(
        !windows::game_running(game)?,
        "Игра уже запущена. Закройте её перед новым запуском."
    );
    let exe = installed_exe(engine.lib, game)?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(&engine.lib.client);
    {
        engine.job.stage("connect", "Выбор сервера ресурсов");
        let state = State::load(engine.lib)?;
        let cdn = engine.net.cdn_indices();
        let host = address(server)?;
        let args = arguments(
            &Arguments {
                game,
                profile: engine.profile,
                server,
                install_id,
                cdn: &cdn,
                password,
                state: &state,
                crash,
            },
            &host,
        )?;
        cmd.args(args);
    }
    engine.job.check()?;
    engine.job.stage("launch", "Запуск игры");
    let child = cmd.spawn().context("Windows не удалось запустить клиент")?;
    Ok(Running { child })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flags_are_separate_and_project_specific() {
        let mut p = Profile {
            user_name: "Player_Test".to_owned(),
            hdr_resolution: true,
            windowed: true,
            ..Default::default()
        };
        let server = Server {
            number: 1,
            name: "Test".into(),
            ip: "example.com".into(),
            port: 7777,
            maxplayers: 1000,
            additional_ips: vec![],
        };
        let state = State::default();
        for game in [Game::Arizona, Game::Staging] {
            let a = arguments(
                &Arguments {
                    game,
                    profile: &p,
                    server: &server,
                    install_id: "id",
                    cdn: "0,1,1",
                    password: "secret",
                    state: &state,
                    crash: None,
                },
                "example.com",
            )
            .unwrap();
            assert!(
                a.contains(&"Player_Test".to_owned()) && !a.contains(&"-modern_scale".to_owned())
            );
            assert_eq!(a.contains(&"-allow_hdr".to_owned()), true);
            assert_eq!(a.contains(&"secret".to_owned()), game == Game::Staging);
        }
        p.user_name = "Test -h x".into();
        assert!(p.validate().is_err());
    }
}
