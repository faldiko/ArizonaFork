#![cfg_attr(not(test), windows_subsystem = "windows")]
mod builds;
mod config;
mod desktop;
mod download;
mod game;
mod job;
mod launch;
mod library;
mod manifest;
mod mods;
mod net;
mod paths;
mod plugins;
mod update;
mod windows;
mod worker;

fn main() {
    if let Err(e) = desktop::run() {
        let _ = rfd::MessageDialog::new()
            .set_title("Arizona Fork")
            .set_description(format!("{e:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
