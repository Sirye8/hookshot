#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Hookshot sits next to the Windows Snipping Tool and offers to upload each snip.

mod app;
mod canvas;
mod clip;
mod config;
mod editor;
mod flyout;
mod gfx;
mod glass;
mod helper;
mod history;
mod hotkeys;
mod marks;
mod meta;
mod net;
mod ocr;
mod panel;
mod pin;
mod popup;
mod reader;
mod setup;
mod smooth;
mod store;
mod sys;
mod theme;
mod translate;
mod ui;
mod upload;
mod win;

use windows::{
    Win32::{
        Foundation::*,
        System::{Ole::OleInitialize, Recovery::*, Threading::CreateMutexW},
        UI::HiDpi::*,
    },
    core::*,
};

/// Append to hookshot.log. Never write links, keys or picture contents here.
pub fn log(msg: &str) {
    use std::io::Write;
    let path = config::dir().join("hookshot.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {msg}", history::now());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // First, because it may run as administrator and must not go near the user's files.
    if helper::wanted(&args) {
        return;
    }
    std::panic::set_hook(Box::new(|p| log(&format!("crashed: {p}"))));
    if args.first().is_some_and(|a| a == "--uninstall") {
        return setup::uninstall(&args);
    }
    if setup::wanted(&args) {
        return setup::install(&args);
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _one = CreateMutexW(None, true, app::lock_name());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // The other copy may still be starting up.
            for _ in 0..20 {
                if app::forward(&args) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            return;
        }
        let _ = OleInitialize(None);
        // Windows starts us again if we ever crash or hang.
        let _ = RegisterApplicationRestart(w!("--background"), RESTART_NO_PATCH | RESTART_NO_REBOOT);
        if let Err(e) = app::run(args) {
            log(&format!("could not start: {e}"));
        }
    }
}
