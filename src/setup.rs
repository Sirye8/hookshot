//! Installing and removing Hookshot for the current user. The setup file is the program itself:
//! when its name says "setup" it copies itself into place instead of starting.
use crate::{
    app,
    config::{self, AccentMode, Config, Corners, Material},
    gfx::*,
    history, sys,
    theme::Theme,
    ui::{Input, Kind, Mem, Ui, glyph, hash},
    upload, win,
    win::{Next, View},
};
use std::{
    cell::RefCell,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::ID2D1Bitmap1, Gdi::MonitorFromPoint, Gdi::MONITOR_DEFAULTTONEAREST},
        System::{Com::*, Threading::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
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
            "\n\nsmooth\n\n", include_str!("../licenses/LICENSE-smooth"),
        ),
    ),
];

fn me() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
fn known(var: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(var).unwrap_or_default())
}
/// A test copy (HOOKSHOT_DATA set) installs into that folder and leaves Windows alone.
fn test() -> bool {
    app::test_copy()
}
fn home() -> PathBuf {
    if test() { known("HOOKSHOT_DATA").join("Programs\\Hookshot") } else { known("LOCALAPPDATA").join("Programs\\Hookshot") }
}
fn shortcut() -> PathBuf {
    if test() { known("HOOKSHOT_DATA").join("Hookshot.lnk") } else { known("APPDATA").join("Microsoft\\Windows\\Start Menu\\Programs\\Hookshot.lnk") }
}
fn register(to: &Path, kb: u32) {
    if !test() {
        sys::register_app(to, &home(), VERSION, kb);
    }
}
fn restore(c: &Config) {
    if !test() {
        sys::restore(c);
        if crate::helper::installed() {
            crate::helper::go(crate::helper::Do::Remove);
        }
    }
}
fn same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Is this copy the setup file? Browsers may add to its name, such as "setup (1)".
pub fn wanted(args: &[String]) -> bool {
    let name = me().file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.contains("setup") && args.iter().all(|a| a == "--silent")
}

const ICON: &[u8] = include_bytes!("../assets/hookshot.png");
const STOPPED: &str = "The running Hookshot didn't close. Quit it from its tray icon and try again.";

/// Ask a running copy to quit, and wait until it has.
fn stop_running() -> bool {
    app::forward(&["--quit".into()]);
    for _ in 0..80 {
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, app::lock_name()) } {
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
    if silent {
        let result = if stop_running() { put(&to) } else { Err(STOPPED.into()) };
        match result {
            Ok(()) => {
                let _ = Command::new(&to).arg("--background").current_dir(home()).spawn();
            }
            Err(e) => crate::log(&format!("install failed: {e}")),
        }
        return;
    }
    let job = if to.exists() { Job::Update } else { Job::Install };
    let v = Rc::new(RefCell::new(Setup::new(job, true)));
    show(v.clone());
    let s = v.borrow();
    if matches!(s.step, Step::Done) {
        let mut c = Command::new(&to);
        if !s.open {
            c.arg("--background");
        }
        let _ = c.current_dir(home()).spawn();
    }
}

fn copy_files(to: &Path) -> std::result::Result<u64, String> {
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
    Ok(size)
}

fn put(to: &Path) -> std::result::Result<(), String> {
    let size = copy_files(to)?;
    link(to).map_err(|e| e.message())?;
    register(to, (size / 1024) as u32);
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

/// Take Hookshot's files and Windows entries away. The program file itself goes after we quit.
fn remove_files(wipe: bool) {
    if wipe {
        let _ = std::fs::remove_dir_all(config::own_dir());
    }
    let _ = std::fs::remove_file(shortcut());
    if !test() {
        sys::unregister_app();
    }
    for (name, _) in TEXTS {
        let _ = std::fs::remove_file(home().join(name));
    }
}

/// A running program can't delete its own file, so leave that to a command that waits for it.
/// The path goes through the environment, where no character in it means anything.
fn remove_program() {
    let script = "for /l %i in (1,1,30) do @if exist \"%HOOKSHOT_HOME%\\Hookshot.exe\" (del /f /q \"%HOOKSHOT_HOME%\\Hookshot.exe\" & %SystemRoot%\\System32\\ping.exe -n 2 127.0.0.1 >nul) & rmdir \"%HOOKSHOT_HOME%\"";
    let cmd = sys::system_dir().join("cmd.exe");
    let _ = Command::new(cmd)
        .raw_arg(format!("/d /c {script}"))
        .env("HOOKSHOT_HOME", home())
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
}

/// Undo everything, and remove the program itself if it was installed.
pub fn uninstall(args: &[String]) {
    let silent = args.iter().any(|a| a == "--silent");
    let installed = same(&me(), &home().join("Hookshot.exe"));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if silent {
        if !stop_running() {
            return;
        }
        restore(&config::get());
        if installed {
            remove_files(false);
            remove_program();
        }
        return;
    }
    let v = Rc::new(RefCell::new(Setup::new(Job::Remove, installed)));
    show(v.clone());
    if installed && matches!(v.borrow().step, Step::Done) {
        remove_program();
    }
}

// ---- the setup window ----

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Install,
    Update,
    Remove,
}
enum Step {
    Ask,
    Working,
    Done,
    Failed(String),
}

/// What the worker thread has got to.
#[derive(Default)]
struct Work {
    at: usize,
    end: Option<std::result::Result<(), String>>,
}
type Shared = Arc<Mutex<Work>>;

fn reached(w: &Shared, at: usize) {
    if let Ok(mut w) = w.lock() {
        w.at = at;
    }
    // Long enough to read each step; the work itself takes a moment at most.
    std::thread::sleep(Duration::from_millis(260));
}

const W: f32 = 500.0;
const H: f32 = 380.0;

struct Setup {
    job: Job,
    step: Step,
    /// For removing: this copy is the installed one.
    installed: bool,
    from: Option<String>,
    left: usize,
    wipe: bool,
    open: bool,
    work: Option<Shared>,
    done_at: Option<Instant>,
    cfg: Config,
    theme: Theme,
    surface: Option<Surface>,
    icon: Option<ID2D1Bitmap1>,
    mem: Mem,
    input: Input,
    since: Instant,
}

impl Setup {
    fn new(job: Job, installed: bool) -> Setup {
        let cfg = (*config::get()).clone();
        // Hookshot's own orange, from its icon, whatever the Windows accent is.
        let look = Config { material: Material::Mica, accent_mode: AccentMode::Custom, accent: 0xFFB04D, ..cfg.clone() };
        let theme = Theme::resolve(&Config { smooth: false, ..look }, None);
        let left = if job == Job::Remove {
            history::list().iter().filter(|e| e.until.is_some() && upload::can_delete(e.service, &e.delete)).count()
        } else {
            0
        };
        Setup {
            job,
            step: Step::Ask,
            installed,
            from: if test() { None } else { sys::installed_version() },
            left,
            wipe: false,
            open: false,
            work: None,
            done_at: None,
            cfg,
            theme,
            surface: None,
            icon: None,
            mem: Mem::default(),
            input: Input::default(),
            since: Instant::now(),
        }
    }
    fn steps(&self) -> &'static [&'static str] {
        match self.job {
            Job::Remove => &["Closing Hookshot", "Putting Windows back as it was", "Removing its files"],
            _ => &["Getting ready", "Copying files", "Adding it to the Start menu", "Listing it in Installed apps"],
        }
    }
    fn go(&mut self, step: Step) {
        self.step = step;
        self.since = Instant::now();
        self.mem.start(hash("fade"), 0.0);
        self.mem.forget();
    }
    fn start(&mut self) {
        let w: Shared = Arc::default();
        self.work = Some(w.clone());
        self.done_at = None;
        self.mem.start(hash("bar"), 0.0);
        self.go(Step::Working);
        let (job, wipe, installed, cfg) = (self.job, self.wipe, self.installed, self.cfg.clone());
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let result = (|| -> std::result::Result<(), String> {
                reached(&w, 0);
                if !stop_running() {
                    return Err(STOPPED.into());
                }
                if job == Job::Remove {
                    reached(&w, 1);
                    restore(&cfg);
                    reached(&w, 2);
                    if installed {
                        remove_files(wipe);
                    }
                    return Ok(());
                }
                let to = home().join("Hookshot.exe");
                reached(&w, 1);
                let size = copy_files(&to)?;
                reached(&w, 2);
                link(&to).map_err(|e| e.message())?;
                reached(&w, 3);
                register(&to, (size / 1024) as u32);
                Ok(())
            })();
            if let Err(e) = &result {
                crate::log(&format!("setup failed: {e}"));
            }
            if let Ok(mut w) = w.lock() {
                w.end = Some(result);
            }
        });
    }
    fn heading(&self) -> (String, String) {
        let what = match self.job {
            Job::Install => "installed",
            Job::Update => "updated",
            Job::Remove => "removed",
        };
        match (&self.step, self.job) {
            (Step::Ask, Job::Install) => ("Install Hookshot".into(), format!("Version {VERSION}, about 1.3 MB")),
            (Step::Ask, Job::Update) => (
                "Update Hookshot".into(),
                match &self.from {
                    Some(f) if f != VERSION => format!("From version {f} to {VERSION}"),
                    _ => format!("Version {VERSION} is already here. This puts it in again."),
                },
            ),
            (Step::Ask, Job::Remove) => ("Remove Hookshot".into(), "Take it off this PC".into()),
            (Step::Working, Job::Install) => ("Installing Hookshot".into(), "This takes a few seconds.".into()),
            (Step::Working, Job::Update) => ("Updating Hookshot".into(), "This takes a few seconds.".into()),
            (Step::Working, Job::Remove) => ("Removing Hookshot".into(), "This takes a few seconds.".into()),
            (Step::Done, Job::Remove) => (format!("Hookshot is {what}"), "Thanks for giving it a try.".into()),
            (Step::Done, _) => (format!("Hookshot is {what}"), format!("Version {VERSION}")),
            (Step::Failed(_), Job::Remove) => ("Hookshot couldn't be removed".into(), "Nothing else was changed.".into()),
            (Step::Failed(_), _) => (format!("Hookshot couldn't be {what}"), "You can try again.".into()),
        }
    }
}

fn show(v: Rc<RefCell<Setup>>) {
    let (title, theme) = {
        let s = v.borrow();
        (if s.job == Job::Remove { w!("Remove Hookshot") } else { w!("Hookshot Setup") }, s.theme)
    };
    unsafe {
        let (info, k) = win::monitor_info(MonitorFromPoint(win::cursor(), MONITOR_DEFAULTTONEAREST));
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut rc = RECT { left: 0, top: 0, right: (W * k) as i32, bottom: (H * k) as i32 };
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WINDOW_EX_STYLE(0), (k * 96.0) as u32);
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let a = info.rcWork;
        let (x, y) = ((a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2);
        let at = RECT { left: x, top: y, right: x + w, bottom: y + h };
        let Ok(hwnd) = win::create(v, title, WINDOW_EX_STYLE(0), style, at) else { return };
        win::dress(hwnd, &theme, Corners::Round, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        win::redraw(hwnd);
        let (mut m, mut t) = (MSG::default(), MSG::default());
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
            // Timers wait while there is painting to do, and an animation always has some.
            while m.message == WM_PAINT && PeekMessageW(&mut t, None, WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                DispatchMessageW(&t);
            }
        }
    }
}

enum Act {
    None,
    Start,
    Close,
    Open,
}

impl View for Setup {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
    fn message(&mut self, _h: HWND, m: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        match m {
            // Half a setup is worse than a slow one.
            WM_CLOSE if matches!(self.step, Step::Working) => Some(LRESULT(0)),
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                None
            }
            _ => None,
        }
    }
    fn frame(&mut self, h: HWND) -> Next {
        // News from the worker.
        if let Some(w) = &self.work {
            let end = w.lock().ok().and_then(|mut w| w.end.take());
            match end {
                Some(Ok(())) => self.done_at = Some(Instant::now()),
                Some(Err(e)) => {
                    self.work = None;
                    self.go(Step::Failed(e));
                }
                None => {}
            }
        }
        let at = self.work.as_ref().and_then(|w| w.lock().ok().map(|w| w.at)).unwrap_or(0);
        let finished = self.done_at.is_some();
        // Let the bar fill up before saying it's done.
        if self.done_at.is_some_and(|d| d.elapsed() > Duration::from_millis(450)) {
            self.work = None;
            self.done_at = None;
            self.go(Step::Done);
        }
        let working = matches!(self.step, Step::Working);
        let enter = !self.mem.keyboard && self.input.take(VK_RETURN);
        let esc = self.input.take(VK_ESCAPE) && !working;

        let (pw, ph) = win::client_px(h);
        let k = win::dpi(h);
        let ok = match &mut self.surface {
            Some(s) => s.resize(pw, ph, k),
            none => Surface::new(h, pw, ph, k).map(|s| *none = Some(s)),
        };
        if ok.is_err() {
            return Next::Close;
        }
        let s = self.surface.as_ref().unwrap();
        if self.icon.is_none() {
            self.icon = decode(ICON, 256).ok().and_then(|(p, _)| s.bitmap(&p).ok());
        }
        let t = self.theme;
        let (w, ht) = s.size();
        let (title, sub) = self.heading();
        let steps = self.steps();
        let mut act = Act::None;
        s.begin();
        s.fill(r(0.0, 0.0, w, ht), 0.0, t.backdrop(t.bg));
        let mut ui = Ui::new(s, &t, &mut self.mem, &mut self.input);
        let fade = ui.m.ease(hash("fade"), 1.0, 260.0);
        let lift = (1.0 - fade) * 8.0;
        let c = |c: Rgba| c.fade(fade);

        // Heading, with the app's own icon.
        let icon = r(32.0, 30.0, 60.0, 60.0);
        if let Some(b) = &self.icon {
            s.image(b, icon, 1.0);
        }
        if matches!(self.step, Step::Done) {
            let (x, y) = (icon.right() - 6.0, icon.bottom() - 6.0);
            let pop = 0.6 + 0.4 * fade;
            s.circle(x, y, 13.0 * pop, t.bg);
            s.circle(x, y, 11.0 * pop, if self.job == Job::Remove { t.text2 } else { t.good });
            s.icon(glyph::CHECK, r(x - 11.0, y - 11.0, 22.0, 22.0), 11.0 * pop, t.bg);
        }
        s.text(&title, r(110.0, 30.0 + lift, w - 142.0, 34.0), TITLE, c(t.text));
        s.text(&sub, r(110.0, 64.0 + lift, w - 142.0, 22.0), BODY, c(t.text2));

        let y0 = 122.0 + lift;
        // The first line of text sits level with the middle of its icon.
        let line = s.measure("Ag", BODY, 400.0).1;
        let row = |i: f32, g: char, text: &str, gc: Rgba, tc: Rgba| {
            let y = y0 + i * 42.0;
            s.fill(r(32.0, y, 30.0, 30.0), 7.0, c(gc.alpha(0.14)));
            s.icon(g, r(32.0, y, 30.0, 30.0), 14.0, c(gc));
            s.text(text, r(76.0, y + (30.0 - line) / 2.0, w - 108.0, 60.0), BODY.wrap(), c(tc));
        };
        let foot = ht - 68.0;
        match &self.step {
            Step::Ask => match self.job {
                Job::Install => {
                    row(0.0, glyph::UPLOAD, "Upload a snip and get its link in one click", t.accent_text, t.text);
                    row(1.0, glyph::EDIT, "Mark it up, or read and translate the text in it", t.accent_text, t.text);
                    row(2.0, glyph::CHECK, "Installed just for you, and ready without a restart", t.accent_text, t.text);
                }
                Job::Update => {
                    row(0.0, glyph::CHECK, "Your settings and list of uploads stay as they are", t.accent_text, t.text);
                    row(1.0, glyph::PLAY, "Hookshot closes for a moment and starts again after", t.accent_text, t.text);
                }
                Job::Remove => {
                    row(0.0, glyph::PICTURE, "Your screenshots stay in their folders", t.accent_text, t.text);
                    row(1.0, glyph::CLOUD, "Your uploads stay online until they expire or you delete them", t.accent_text, t.text);
                    let mut n = 2.0;
                    if self.left > 0 {
                        let what = if self.left == 1 { "1 upload is".to_string() } else { format!("{} uploads are", self.left) };
                        row(n, glyph::WARN, &format!("{what} waiting for Hookshot to delete it, and would stay online"), t.danger, t.text);
                        n += 1.0;
                    }
                    if self.installed {
                        let a = r(32.0, y0 + n * 42.0 + 4.0, w - 64.0, 30.0);
                        s.text("Also delete its settings and list of uploads", r(a.x, a.y, a.w - 56.0, a.h), BODY, c(t.text));
                        ui.toggle("wipe", &mut self.wipe, a);
                    }
                }
            },
            Step::Working | Step::Done if working => {
                let n = steps.len() as f32;
                let target = if finished { 1.0 } else { (at as f32 + 0.6) / n };
                let v = ui.m.ease(hash("bar"), target, 420.0);
                let bar = r(32.0, y0 + 4.0, w - 64.0, 6.0);
                s.fill(bar, 3.0, t.text.alpha(0.1));
                let fill = r(bar.x, bar.y, (bar.w * v).max(6.0), bar.h);
                s.fill(fill, 3.0, t.accent);
                // A soft light that runs along the bar while it works.
                let el = self.since.elapsed().as_secs_f32();
                let band = 90.0;
                let x = fill.x - band + ((el * 0.8) % 1.0) * (fill.w + band);
                s.clip(fill);
                for i in 0..6 {
                    let d = i as f32 * 9.0;
                    s.fill(r(x + d, bar.y, band - 2.0 * d, bar.h), 3.0, Rgba(1.0, 1.0, 1.0, 0.07));
                }
                s.unclip();
                s.text(&format!("{}%", (v * 100.0).round()), r(32.0, y0 - 26.0, w - 64.0, 20.0), CAPTION.right(), t.text2);
                for (i, name) in steps.iter().enumerate() {
                    let y = y0 + 30.0 + i as f32 * 30.0;
                    let dot = r(34.0, y + 3.0, 18.0, 18.0);
                    let (mx, my) = dot.mid();
                    let (done, now) = (finished || i < at, !finished && i == at);
                    if done {
                        s.circle(mx, my, 9.0, t.good.alpha(0.18));
                        s.icon(glyph::CHECK, dot, 10.0, t.good);
                    } else if now {
                        let p = 0.5 + 0.5 * (el * 5.0).sin();
                        s.circle(mx, my, 9.0, t.accent.alpha(0.16 + 0.14 * p));
                        s.circle(mx, my, 4.0, t.accent);
                    } else {
                        s.circle(mx, my, 4.0, t.text.alpha(0.22));
                    }
                    let tc = if now { t.text } else if done { t.text2 } else { t.text2.alpha(0.55) };
                    s.text(name, r(64.0, y, w - 96.0, 24.0), if now { STRONG } else { BODY }, tc);
                }
            }
            Step::Done => match self.job {
                Job::Remove => {
                    row(0.0, glyph::CHECK, "Everything Hookshot changed in Windows is back as it was", t.good, t.text);
                    if !self.wipe && self.installed {
                        row(1.0, glyph::FOLDER, "Its settings are kept, in case you install it again", t.accent_text, t.text);
                    }
                }
                _ => {
                    row(0.0, glyph::CROP, "Take a snip with PrtSc or Win + Shift + S", t.accent_text, t.text);
                    row(1.0, glyph::GEAR, "Open it any time from the Start menu or the tray", t.accent_text, t.text);
                }
            },
            Step::Failed(e) => row(0.0, glyph::WARN, e, t.danger, t.text),
            Step::Working => {}
        }

        // Footer with the actions.
        if !working {
            s.fill(r(0.0, foot, w, ht - foot), 0.0, t.text.alpha(if t.dark { 0.035 } else { 0.03 }));
            s.fill(r(0.0, foot, w, 1.0), 0.0, t.line);
            let main = r(w - 32.0 - 128.0, foot + 18.0, 128.0, 32.0);
            let other = r(main.x - 8.0 - 104.0, main.y, 104.0, 32.0);
            let (label, kind, second) = match (&self.step, self.job) {
                (Step::Ask, Job::Install) => ("Install", Kind::Primary, Some("Cancel")),
                (Step::Ask, Job::Update) => ("Update", Kind::Primary, Some("Cancel")),
                (Step::Ask, Job::Remove) => ("Remove", Kind::Danger, Some("Cancel")),
                (Step::Done, Job::Remove) => ("Close", Kind::Primary, None),
                (Step::Done, _) => ("Open Hookshot", Kind::Primary, Some("Close")),
                (Step::Failed(_), _) => ("Try again", Kind::Primary, Some("Close")),
                _ => ("", Kind::Normal, None),
            };
            if let Some(l) = second
                && (ui.button("second", l, other, Kind::Normal) || esc)
            {
                act = Act::Close;
            }
            if ui.button("main", label, main, kind) || enter {
                act = match &self.step {
                    Step::Ask | Step::Failed(_) => Act::Start,
                    Step::Done if self.job != Job::Remove => Act::Open,
                    _ => Act::Close,
                };
            }
            if second.is_none() && esc {
                act = Act::Close;
            }
            if matches!(self.step, Step::Ask) && self.job == Job::Install {
                s.text("Free and open source", r(32.0, foot + 18.0, other.x - 40.0, 32.0), CAPTION, t.text2);
            }
        }
        let (busy, wake) = (ui.m.busy, ui.m.wake);
        ui.finish();
        if s.end().is_err() {
            return Next::Close;
        }
        match act {
            Act::Start => self.start(),
            Act::Close => return Next::Close,
            Act::Open => {
                self.open = true;
                return Next::Close;
            }
            Act::None => {}
        }
        if matches!(self.step, Step::Working) {
            Next::After(16)
        } else if busy {
            Next::Now
        } else {
            wake.map_or(Next::Idle, Next::After)
        }
    }
}
