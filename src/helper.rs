//! The optional PrtSc helper: a second, tiny copy of Hookshot that runs as administrator.
//!
//! Windows keeps keys pressed in an administrator's window away from normal programs. The helper only
//! ever listens for PrtSc while such a window is in front, and only tells Hookshot that it was pressed.
//! It takes no input, reads no settings and opens nothing itself. It has to live in Program Files, where
//! only administrators can change it: anything else would hand its rights to every program you run.
use crate::{app, sys};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::CoTaskMemFree, Threading::*},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// Set on Hookshot's own window while it wants the helper to take PrtSc.
const WANTED: PCWSTR = w!("HookshotPrtSc");
/// Sent to Hookshot when PrtSc was pressed.
pub const PRESSED: u32 = WM_APP + 3;
const LOCK: PCWSTR = w!("Local\\Hookshot.PrtScHelper");
const TASK: &str = "Hookshot PrtSc helper";

/// Called with the program's arguments. True if they were meant for the helper.
///
/// Nothing on this path may touch the user's own files, not even the log.
pub fn wanted(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("--prtsc-helper") => run(),
        Some("--helper-install") => std::process::exit(install().is_none() as i32),
        Some("--helper-remove") => std::process::exit(!remove() as i32),
        _ => return false,
    }
    true
}

// ---- running as the helper ----

const T_LOOK: usize = 1;

fn hookshot() -> Option<HWND> {
    unsafe { FindWindowW(app::class(), PCWSTR::null()) }.ok()
}

fn run() {
    unsafe {
        let _one = CreateMutexW(None, true, LOCK);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        extern "system" fn front(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
            // Hookshot looks at the new window 250 ms after the change.
            unsafe { SetTimer(Some(OWN.with(|o| o.get())), T_LOOK, 300, None) };
        }
        thread_local!(static OWN: std::cell::Cell<HWND> = const { std::cell::Cell::new(HWND(std::ptr::null_mut())) });
        let Ok(own) = CreateWindowExW(Default::default(), w!("STATIC"), None, Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
        else {
            return;
        };
        OWN.with(|o| o.set(own));
        let how = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(front), 0, 0, how);
        SetTimer(Some(own), T_LOOK, 300, None);
        let (mut on, mut tries) = (false, 0);
        sys::trim_memory();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            match m.message {
                WM_TIMER if m.hwnd == own => {
                    let _ = KillTimer(Some(own), T_LOOK);
                    let want = hookshot().is_some_and(|h| !GetPropW(h, WANTED).is_invalid());
                    if on && !want {
                        let _ = UnregisterHotKey(Some(own), 1);
                        on = false;
                    } else if want && !on {
                        on = RegisterHotKey(Some(own), 1, MOD_NOREPEAT, VK_SNAPSHOT.0 as u32).is_ok();
                        // Someone may still be letting go of the key.
                        tries = if on { 0 } else { tries + 1 };
                        if !on && tries < 8 {
                            SetTimer(Some(own), T_LOOK, 250, None);
                        } else {
                            tries = 0;
                        }
                    }
                }
                WM_HOTKEY => {
                    if let Some(h) = hookshot() {
                        let mut pid = 0;
                        GetWindowThreadProcessId(h, Some(&mut pid));
                        // The key press gave us the right to open a window; pass it on.
                        let _ = AllowSetForegroundWindow(pid);
                        let _ = PostMessageW(Some(h), PRESSED, WPARAM(0), LPARAM(0));
                    }
                }
                _ => {
                    DispatchMessageW(&m);
                }
            }
        }
    }
}

// ---- putting it there and taking it away, as administrator ----

fn folder() -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(|s| Path::new(&s).join("Hookshot PrtSc helper"))
    }
}
fn program() -> Option<PathBuf> {
    Some(folder()?.join("HookshotHelper.exe"))
}
fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    let exe = sys::system_dir().join("schtasks.exe");
    exe.is_absolute() && Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW.0).output().is_ok_and(|o| o.status.success())
}
/// Is a helper alive? It belongs to an administrator, so being refused also means yes.
fn alive() -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, LOCK) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}
/// Try again for up to three seconds: a program's file stays locked a little longer than it runs.
fn patient(done: impl Fn() -> bool) -> bool {
    (0..30).any(|_| {
        let ok = done();
        if !ok {
            std::thread::sleep(Duration::from_millis(100));
        }
        ok
    })
}
fn wait(for_it: bool) -> bool {
    patient(|| alive() == for_it)
}
fn stop() -> bool {
    schtasks(&["/End", "/TN", TASK]);
    wait(false)
}

fn install() -> Option<()> {
    let (dir, exe) = (folder()?, program()?);
    stop();
    std::fs::create_dir_all(&dir).ok()?;
    let me = std::env::current_exe().ok()?;
    if !patient(|| std::fs::copy(&me, &exe).is_ok()) {
        return None;
    }
    let user = sys::user_sid()?;
    let xml = task_xml(&user, &exe.to_string_lossy());
    let file = dir.join("task.xml");
    let utf16: Vec<u8> = std::iter::once(0xFEFF).chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    std::fs::write(&file, utf16).ok()?;
    let made = schtasks(&["/Create", "/TN", TASK, "/XML", &file.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&file);
    (made && schtasks(&["/Run", "/TN", TASK]) && wait(true)).then_some(())
}
fn task_xml(user: &str, exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Lets PrtSc open the snipping overlay over programs that run as administrator. Added by Hookshot; its Capture settings remove it.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="A"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>6</Priority></Settings>
  <Actions Context="A"><Exec><Command>{exe}</Command><Arguments>--prtsc-helper</Arguments></Exec></Actions>
</Task>"#
    )
}
/// Take away exactly what `install` put there.
fn remove() -> bool {
    stop();
    schtasks(&["/Delete", "/TN", TASK, "/F"]);
    if let (Some(dir), Some(exe)) = (folder(), program()) {
        patient(|| std::fs::remove_file(&exe).is_ok() || !exe.exists());
        let _ = std::fs::remove_file(dir.join("task.xml"));
        let _ = std::fs::remove_dir(dir);
    }
    !installed()
}

// ---- Hookshot's side ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Missing,
    /// This Windows account can't run anything as administrator by itself.
    NoAdmin,
    Running,
    Stopped,
    /// From another version of Hookshot.
    Old,
}

pub fn installed() -> bool {
    program().is_some_and(|p| p.exists())
}
/// Reads two files the first time after a change, so ask from another thread.
pub fn status() -> Status {
    let Some(exe) = program().filter(|p| p.exists()) else {
        return if sys::can_elevate() { Status::Missing } else { Status::NoAdmin };
    };
    let me = std::env::current_exe().unwrap_or_default();
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let same = size(&exe) == size(&me) && std::fs::read(&exe).ok() == std::fs::read(&me).ok();
    match (same, alive()) {
        (false, _) => Status::Old,
        (true, true) => Status::Running,
        (true, false) => Status::Stopped,
    }
}
/// Tell the helper whether to take PrtSc right now.
pub fn want(on: bool) {
    let h = app::main_hwnd();
    unsafe {
        if on {
            let _ = SetPropW(h, WANTED, Some(HANDLE(1 as _)));
        } else {
            let _ = RemovePropW(h, WANTED);
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Install,
    Remove,
    Restart,
}
/// Takes a while, and putting it there or taking it away asks for permission. Not on the main thread.
pub fn go(what: Do) -> bool {
    let ask = |arg| std::env::current_exe().is_ok_and(|me| sys::elevate(&me, arg));
    match what {
        Do::Install => ask("--helper-install"),
        Do::Remove => ask("--helper-remove"),
        Do::Restart => {
            stop();
            schtasks(&["/Run", "/TN", TASK]) && wait(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_task_is_valid_and_only_starts_the_helper() {
        let x = task_xml("S-1-5-21-1", r"C:\A & B\h.exe");
        assert!(x.contains(r"<Command>C:\A &amp; B\h.exe</Command><Arguments>--prtsc-helper</Arguments>"));
        assert_eq!(x.matches("S-1-5-21-1").count(), 2);
        assert!(!wanted(&["--background".into()]) && !wanted(&[]));
    }
}
