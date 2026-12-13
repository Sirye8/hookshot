//! Installing and removing Hookshot for the current user. The setup file is the program itself:
//! when its name says "setup" it copies itself into place instead of starting.
use crate::{app, config, history, sys, upload};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Threading::*},
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"));
const TEXTS: &[(&str, &str)] = &[
    ("LICENSE.txt", include_str!("../LICENSE")),
    ("NOTICE.txt", include_str!("../NOTICE")),
    (
        "THIRD-PARTY.txt",
        concat!(
            "serde\n\n", include_str!("../licenses/LICENSE-serde"),
            "\n\nserde_json\n\n", include_str!("../licenses/LICENSE-serde_json"),
            "\n\nitoa\n\n", include_str!("../licenses/LICENSE-itoa"),
            "\n\nmemchr\n\n", include_str!("../licenses/LICENSE-memchr"),
            "\n\nzmij\n\n", include_str!("../licenses/LICENSE-zmij"),
            "\n\nwindows-rs\n\n", include_str!("../licenses/LICENSE-windows-rs"),
        ),
    ),
];

fn me() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
fn known(var: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(var).unwrap_or_default())
}
fn home() -> PathBuf {
    known("LOCALAPPDATA").join("Programs\\Hookshot")
}
fn shortcut() -> PathBuf {
    known("APPDATA").join("Microsoft\\Windows\\Start Menu\\Programs\\Hookshot.lnk")
}
fn same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Is this copy the setup file? Browsers may add to its name, such as "setup (1)".
pub fn wanted(args: &[String]) -> bool {
    let name = me().file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.contains("setup") && args.iter().all(|a| a == "--silent")
}

fn ask(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Hookshot"), style | MB_SETFOREGROUND) }
}

/// Ask a running copy to quit, and wait until it has.
fn stop_running() -> bool {
    app::forward(&["--quit".into()]);
    for _ in 0..80 {
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("Local\\Hookshot.Running")) } {
            Ok(m) => unsafe {
                let _ = CloseHandle(m);
            },
            Err(_) => return true,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

pub fn install(args: &[String]) {
    let silent = !args.is_empty();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let to = home().join("Hookshot.exe");
    if !silent {
        let text = if to.exists() {
            format!("Update Hookshot to version {VERSION}?\n\nYour settings and upload history stay as they are.")
        } else {
            format!("Install Hookshot {VERSION}?\n\nIt's installed for your account only and needs no administrator rights. You can remove it any time from Windows' installed apps.")
        };
        if ask(&text, MB_OKCANCEL | MB_ICONINFORMATION) != IDOK {
            return;
        }
    }
    let result = if stop_running() { put(&to) } else { Err("The running Hookshot didn't close. Quit it from its tray icon and try again.".into()) };
    match result {
        Ok(()) => {
            let mut c = Command::new(&to);
            if silent {
                c.arg("--background");
            }
            let _ = c.current_dir(home()).spawn();
        }
        Err(e) => {
            crate::log(&format!("install failed: {e}"));
            if !silent {
                ask(&format!("Hookshot couldn't be installed.\n\n{e}"), MB_OK | MB_ICONERROR);
            }
        }
    }
}

fn put(to: &Path) -> std::result::Result<(), String> {
    let dir = home();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut tries = 0;
    // Windows can hold on to the old file for a moment after it closed.
    while let Err(e) = std::fs::copy(me(), to) {
        tries += 1;
        if tries > 20 {
            return Err(e.to_string());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let mut size = std::fs::metadata(to).map_or(0, |m| m.len());
    for (name, text) in TEXTS {
        std::fs::write(dir.join(name), text).map_err(|e| e.to_string())?;
        size += text.len() as u64;
    }
    link(to).map_err(|e| e.message())?;
    sys::register_app(to, &dir, VERSION, (size / 1024) as u32);
    Ok(())
}

fn link(to: &Path) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(to))?;
        l.SetWorkingDirectory(&HSTRING::from(home().as_path()))?;
        l.SetDescription(w!("Upload, edit, read and translate your snips"))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(shortcut().as_path()), true)
    }
}

/// Undo everything, and remove the program itself if it was installed.
pub fn uninstall(args: &[String]) {
    let silent = args.iter().any(|a| a == "--silent");
    let installed = same(&me(), &home().join("Hookshot.exe"));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if installed && !silent {
        let left = history::list().iter().filter(|e| e.until.is_some() && upload::can_delete(e.service, &e.delete)).count();
        let mut text = String::from("Remove Hookshot from this PC?\n\nYour screenshots and your uploads online stay where they are.");
        if left > 0 {
            let what = if left == 1 { "1 upload is" } else { &format!("{left} uploads are") };
            text += &format!("\n\n{what} still waiting to be deleted by Hookshot and would stay online. Delete what you don't want to keep in Hookshot's uploads list first.");
        }
        if ask(&text, MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2) != IDOK {
            return;
        }
    }
    if !stop_running() {
        if !silent {
            ask("The running Hookshot didn't close. Quit it from its tray icon and try again.", MB_OK | MB_ICONERROR);
        }
        return;
    }
    sys::restore(&config::get());
    if !installed {
        return;
    }
    if !silent && ask("Also delete Hookshot's settings and its list of uploads?\n\nChoose No if you may install it again.", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES {
        let _ = std::fs::remove_dir_all(config::own_dir());
    }
    let _ = std::fs::remove_file(shortcut());
    sys::unregister_app();
    for (name, _) in TEXTS {
        let _ = std::fs::remove_file(home().join(name));
    }
    // A running program can't delete its own file, so leave that to a command that waits for it.
    // The path goes through the environment, where no character in it means anything.
    let script = "for /l %i in (1,1,30) do @if exist \"%HOOKSHOT_HOME%\\Hookshot.exe\" (del /f /q \"%HOOKSHOT_HOME%\\Hookshot.exe\" & %SystemRoot%\\System32\\ping.exe -n 2 127.0.0.1 >nul) & rmdir \"%HOOKSHOT_HOME%\"";
    let cmd = sys::system_dir().join("cmd.exe");
    let _ = Command::new(cmd)
        .raw_arg(format!("/d /c {script}"))
        .env("HOOKSHOT_HOME", home())
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
    if !silent {
        ask("Hookshot is removed.", MB_OK | MB_ICONINFORMATION);
    }
}
