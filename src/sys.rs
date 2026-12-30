//! Everything that touches Windows itself: registry, processes, files, sounds.
use crate::config::{Config, Editor};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Media::Audio::*,
    Security::{Authorization::ConvertSidToStringSidW, Cryptography::*, *},
    System::{Com::*, Registry::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows::core::*;

pub fn exe_of_window(h: HWND) -> String {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if pid == 0 { String::new() } else { exe_of_pid(pid) }
}
/// File name of a program, or empty when Windows won't say.
pub fn exe_of_pid(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return String::new();
        }
        String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().unwrap_or("").to_string()
    }
}

/// Programs with a visible window, for the app pickers.
pub fn running_apps() -> Vec<String> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).is_err() {
                (*(l.0 as *mut Vec<String>)).push(exe_of_window(h));
            }
        }
        true.into()
    }
    let mut v: Vec<String> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v.retain(|n| !n.is_empty() && !n.eq_ignore_ascii_case("Hookshot.exe") && n != "ApplicationFrameHost.exe");
    v.sort_by_key(|n| n.to_lowercase());
    v.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    v
}

/// Reads something from a process's access token.
fn token_info(process: HANDLE, what: TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut t).ok()?;
        // Eight bytes each, so that the structures inside are aligned.
        let (mut b, mut n) = (vec![0u64; 32], 0);
        let ok = GetTokenInformation(t, what, Some(b.as_mut_ptr() as _), 256, &mut n).is_ok();
        let _ = CloseHandle(t);
        ok.then_some(b)
    }
}
fn integrity(process: HANDLE) -> Option<u32> {
    let b = token_info(process, TokenIntegrityLevel)?;
    unsafe {
        let sid = (*(b.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        Some(*GetSidSubAuthority(sid, *GetSidSubAuthorityCount(sid) as u32 - 1))
    }
}
/// Does this window belong to a program with more rights than we have? Windows keeps its keys from us.
pub fn outranks_us(h: HWND) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(p) => {
                let theirs = integrity(p);
                let _ = CloseHandle(p);
                theirs.is_none_or(|t| integrity(GetCurrentProcess()).is_some_and(|m| t > m))
            }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}
/// Can this account run something as administrator without somebody else's password?
pub fn can_elevate() -> bool {
    let kind = token_info(unsafe { GetCurrentProcess() }, TokenElevationType).map(|b| b[0] as i32);
    kind.is_some_and(|k| k != TokenElevationTypeDefault.0)
}
/// The account we run as, such as S-1-5-21-...
pub fn user_sid() -> Option<String> {
    let b = token_info(unsafe { GetCurrentProcess() }, TokenUser)?;
    unsafe {
        let mut s = PWSTR::null();
        ConvertSidToStringSidW((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0 as _)));
        out
    }
}

/// Does this window reach every edge of its monitor?
pub fn covers_screen(h: HWND) -> bool {
    unsafe {
        let (mut w, mut m) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
        GetWindowRect(h, &mut w).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()
            && w.left <= m.rcMonitor.left
            && w.top <= m.rcMonitor.top
            && w.right >= m.rcMonitor.right
            && w.bottom >= m.rcMonitor.bottom
    }
}

/// Is a program running fullscreen in this window, over the taskbar? The desktop doesn't count.
pub fn is_fullscreen(h: HWND) -> bool {
    unsafe {
        if h.is_invalid() || h == GetShellWindow() || h == GetDesktopWindow() {
            return false;
        }
        let mut class = [0u16; 32];
        let n = GetClassNameW(h, &mut class) as usize;
        // Parts of the desktop, from Windows or from a replacement for its taskbar.
        let desktop = ["WorkerW", "Progman", "XamlExplorerHostIslandWindow", "SmoothShell"];
        if desktop.contains(&String::from_utf16_lossy(&class[..n]).as_str()) {
            return false;
        }
        // Programs that draw their own title bar have no caption either, and without a taskbar a maximised
        // window covers the screen as well. Those can still be resized, and a fullscreen one can't.
        let style = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        let maximised = style.contains(WS_MAXIMIZE) && (style.contains(WS_THICKFRAME) || style.contains(WS_MAXIMIZEBOX));
        !style.contains(WS_CAPTION) && !maximised && covers_screen(h)
    }
}

// ---- registry ----

fn set_value(path: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> bool {
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    let r = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, &path, &name, kind.0, Some(data.as_ptr() as _), data.len() as u32)
    };
    if r != ERROR_SUCCESS {
        crate::log(&format!("registry write failed: {path:?} {name:?}: {r:?}"));
    }
    r == ERROR_SUCCESS
}
fn set_text(path: &str, name: &str, v: &str) -> bool {
    let b: Vec<u8> = v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    set_value(path, name, REG_SZ, &b)
}
fn delete_value(path: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(path), &HSTRING::from(name));
    }
}

fn me() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub fn set_autostart(on: bool) {
    if on {
        set_text(RUN, "Hookshot", &format!("\"{}\" --background", me()));
    } else {
        delete_value(RUN, "Hookshot");
    }
}

const MENU: &str = "Software\\Classes\\SystemFileAssociations\\image\\shell\\Hookshot";
const MENU_EDIT: &str = "Software\\Classes\\SystemFileAssociations\\image\\shell\\HookshotEdit";
pub fn set_explorer_menu(on: bool) {
    if on {
        for (key, label, arg) in [(MENU, "Upload with Hookshot", "--upload"), (MENU_EDIT, "Edit with Hookshot", "--edit")] {
            set_text(key, "", label);
            set_text(key, "Icon", &format!("\"{}\"", me()));
            set_text(&format!("{key}\\command"), "", &format!("\"{}\" {arg} \"%1\"", me()));
        }
    } else {
        for key in [MENU, MENU_EDIT] {
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
            }
        }
    }
}

const TOASTS: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\Microsoft.ScreenSketch_8wekyb3d8bbwe!App";
/// The same switch as Settings > Notifications > Snipping Tool.
pub fn mute_snipping_tool(on: bool) {
    if on {
        set_value(TOASTS, "Enabled", REG_DWORD, &0u32.to_le_bytes());
    } else {
        delete_value(TOASTS, "Enabled");
    }
}

const APPS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Hookshot";
/// Show up in Windows' list of installed apps.
pub fn register_app(exe: &Path, dir: &Path, version: &str, kb: u32) {
    let exe = exe.to_string_lossy();
    for (name, v) in [
        ("DisplayName", "Hookshot"),
        ("DisplayVersion", version),
        ("Publisher", "Youssef M."),
        ("DisplayIcon", &exe),
        ("InstallLocation", &dir.to_string_lossy()),
        ("UninstallString", &format!("\"{exe}\" --uninstall")),
        ("QuietUninstallString", &format!("\"{exe}\" --uninstall --silent")),
        ("URLInfoAbout", env!("CARGO_PKG_REPOSITORY")),
    ] {
        set_text(APPS, name, v);
    }
    for (name, n) in [("EstimatedSize", kb), ("NoModify", 1), ("NoRepair", 1)] {
        set_value(APPS, name, REG_DWORD, &n.to_le_bytes());
    }
}
/// The version Windows lists as installed, if any.
pub fn installed_version() -> Option<String> {
    let (mut b, mut n) = ([0u16; 64], 128u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(APPS), w!("DisplayVersion"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n))
    };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}
pub fn unregister_app() {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(APPS));
    }
}
/// Asked from Windows, because anyone can change a variable.
pub fn system_dir() -> PathBuf {
    let mut dir = [0u16; 260];
    let n = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut dir)) } as usize;
    PathBuf::from(String::from_utf16_lossy(&dir[..n.min(dir.len())]))
}

/// Undo everything Hookshot changed in Windows. The uninstaller runs this.
pub fn restore(c: &Config) {
    set_autostart(false);
    set_explorer_menu(false);
    if c.mute_native && !c.was_muted {
        mute_snipping_tool(false);
    }
}

/// Whether Windows will show Snipping Tool's own notification.
pub fn snipping_tool_notifies() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let key = HSTRING::from(TOASTS);
        let _ = RegGetValueW(HKEY_CURRENT_USER, &key, w!("Enabled"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n));
    }
    v != 0
}

// ---- secrets ----

fn crypt(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    unsafe {
        let src = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as _ };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        if lock {
            CryptProtectData(&src, PCWSTR::null(), None, None, None, flags, &mut out).ok()?;
        } else {
            CryptUnprotectData(&src, None, None, None, None, flags, &mut out).ok()?;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        Some(v)
    }
}
pub fn protect(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    crypt(s.as_bytes(), true).map_or(String::new(), |v| v.iter().map(|b| format!("{b:02x}")).collect())
}
pub fn unprotect(hex: &str) -> String {
    let b: Option<Vec<u8>> =
        hex.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
    b.filter(|b| !b.is_empty()).and_then(|b| crypt(&b, false)).and_then(|v| String::from_utf8(v).ok()).unwrap_or_default()
}

// ---- files ----

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}
pub fn screenshots_dir() -> Option<PathBuf> {
    known(&FOLDERID_Screenshots)
}

/// The file Windows saved for a capture that just happened.
pub fn recent_screenshot(within: Duration) -> Option<PathBuf> {
    let now = SystemTime::now();
    std::fs::read_dir(screenshots_dir()?)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(t, _)| now.duration_since(*t).map_or(true, |d| d <= within))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

pub fn pictures_dir() -> PathBuf {
    known(&FOLDERID_Pictures).unwrap_or_else(std::env::temp_dir)
}
fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("Hookshot")
}
pub fn is_temp(p: &Path) -> bool {
    p.starts_with(temp_dir())
}

/// A private copy for when Snipping Tool isn't set to save. Cleared out after a while.
pub fn temp_copy(png: &[u8], id: u64) -> Option<PathBuf> {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let p = dir.join(format!(
        "Snip {}-{:02}-{:02} {:02}{:02}{:02}-{:03}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, id % 1000
    ));
    std::fs::write(&p, png).ok()?;
    Some(p)
}
pub fn clean_temp(days: f32) {
    for e in std::fs::read_dir(temp_dir()).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if old.is_some_and(|d| d > Duration::from_secs_f32(days * 86_400.0)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Open a web link or file with its default program. Callers check links first.
/// Starting another program can take as long as that program likes, so never do it on the main thread.
pub fn aside(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        f();
        CoUninitialize();
    });
}
fn open_now(target: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}
pub fn open(target: &str) {
    let target = target.to_string();
    aside(move || open_now(&target));
}
pub fn new_snip() {
    open("ms-screenclip:");
}
pub fn show_in_folder(p: &Path) {
    let p = p.to_path_buf();
    aside(move || unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(p.as_path()), None, &mut pidl, 0, None).is_ok() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            CoTaskMemFree(Some(pidl as _));
        }
    });
}
pub fn recycle(p: &Path) -> bool {
    unsafe {
        let go = || -> Result<()> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(p), None)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()
        };
        go().inspect_err(|e| crate::log(&format!("could not recycle the file: {e}"))).is_ok()
    }
}

pub fn edit(p: &Path, with: Editor) {
    let p = p.to_path_buf();
    aside(move || edit_now(&p, with));
}
fn edit_now(p: &Path, with: Editor) {
    let quoted = format!("\"{}\"", p.display());
    match with {
        Editor::Paint => {
            if std::process::Command::new("mspaint.exe").raw_arg(&quoted).spawn().is_err() {
                open_now(&p.to_string_lossy());
            }
        }
        Editor::Default | Editor::Hookshot => open_now(&p.to_string_lossy()),
    }
}

pub fn pick_file(title: PCWSTR, save: Option<&str>, kinds: &[(PCWSTR, PCWSTR)]) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    unsafe {
        let class = if save.is_some() { &FileSaveDialog } else { &FileOpenDialog };
        let d: IFileDialog = CoCreateInstance(class, None, CLSCTX_INPROC_SERVER).ok()?;
        let f: Vec<COMDLG_FILTERSPEC> = kinds.iter().map(|k| COMDLG_FILTERSPEC { pszName: k.0, pszSpec: k.1 }).collect();
        d.SetTitle(title).ok()?;
        d.SetFileTypes(&f).ok()?;
        if let Some(n) = save {
            d.SetFileName(&HSTRING::from(n)).ok()?;
            let ext = HSTRING::from(n.rsplit('.').next().unwrap_or(""));
            d.SetDefaultExtension(&ext).ok()?;
        }
        d.Show(None).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

pub fn pick_folder(title: PCWSTR, start: &Path) -> Option<PathBuf> {
    unsafe {
        let d: IFileDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetTitle(title).ok()?;
        d.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        if let Ok(at) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start), None) {
            let _ = d.SetFolder(&at);
        }
        d.Show(None).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

// ---- small things ----

/// A short, quiet tick, made on the spot instead of shipping a sound file.
pub fn chime(up: bool, volume: f32) {
    const RATE: u32 = 22_050;
    // Windows reads the sound while it plays, so it has to stay put until the next one.
    static SOUND: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());
    let make = |notes: [f32; 2]| {
        let n = RATE as usize / 4;
        let pcm = (0..n).flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let v: f32 = notes
                .iter()
                .enumerate()
                .map(|(k, f)| {
                    let t = t - k as f32 * 0.06;
                    if t < 0.0 { 0.0 } else { (t * f * std::f32::consts::TAU).sin() * (-t * 26.0).exp() * (t * 400.0).min(1.0) }
                })
                .sum();
            ((v * 0.26 * volume * 32767.0) as i16).to_le_bytes()
        });
        let data: Vec<u8> = pcm.collect();
        let mut w = b"RIFF".to_vec();
        w.extend((36 + data.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        w.extend(RATE.to_le_bytes());
        w.extend((RATE * 2).to_le_bytes());
        w.extend(b"\x02\0\x10\0data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(data);
        w
    };
    let new = make([660.0, if up { 880.0 } else { 520.0 }]);
    let mut s = SOUND.lock().unwrap();
    unsafe {
        let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
        *s = new;
        let _ = PlaySoundW(PCWSTR(s.as_ptr() as _), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

/// Hand memory back to Windows once the windows are closed.
pub fn trim_memory() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Bring the registry in line with the settings.
pub fn apply(new: &Config, old: Option<&Config>) {
    let differs = |f: fn(&Config) -> bool| old.is_none_or(|o| f(o) != f(new));
    if differs(|c| c.autostart) {
        set_autostart(new.autostart);
    }
    if differs(|c| c.explorer_menu) {
        set_explorer_menu(new.explorer_menu);
    }
    // Never touch this unless the user flipped it: it is Windows' setting, not ours.
    if old.is_some_and(|o| o.mute_native != new.mute_native) {
        // Leave it off if it was off before Hookshot came along.
        mute_snipping_tool(new.mute_native || new.was_muted);
    }
}

/// Windows' own add-on for reading a language. Asks for administrator rights; true when it worked.
pub fn add_language(tag: &str) -> bool {
    // Only ever one of our own tags: this ends up on a command line.
    if !crate::ocr::ADDONS.iter().any(|a| a.0 == tag) {
        return false;
    }
    // This starts with administrator rights.
    let exe = system_dir().join("WindowsPowerShell\\v1.0\\powershell.exe");
    if !exe.is_absolute() {
        return false;
    }
    let args = format!(
        "-NoProfile -NonInteractive -WindowStyle Hidden -Command \"$c = Get-WindowsCapability -Online -Name 'Language.OCR~~~{tag}~*'; if (-not $c) {{ exit 2 }}; $c | Add-WindowsCapability -Online -ErrorAction Stop\""
    );
    elevate(&exe, &args)
}
/// Run a program as administrator, after Windows asked for permission, and wait for it. True if it worked.
pub fn elevate(exe: &Path, args: &str) -> bool {
    unsafe {
        let (file, args) = (HSTRING::from(exe), HSTRING::from(args));
        let mut i = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if ShellExecuteExW(&mut i).is_err() || i.hProcess.is_invalid() {
            return false;
        }
        let mut code = 1;
        WaitForSingleObject(i.hProcess, INFINITE);
        let _ = GetExitCodeProcess(i.hProcess, &mut code);
        let _ = CloseHandle(i.hProcess);
        code == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secrets_round_trip() {
        let p = protect("tøken");
        assert!(p.len() > 20 && !p.contains("ken"));
        assert_eq!(unprotect(&p), "tøken");
        assert_eq!((protect("").as_str(), unprotect("zz").as_str(), unprotect("abc").as_str()), ("", "", ""));
    }
}
