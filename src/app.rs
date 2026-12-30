//! The background program: one hidden window that reacts to the clipboard, shortcuts and the tray.
//! Between snips it does nothing at all; there is no polling.
use crate::{
    clip,
    config::{self, Choice, Config, Expire, Service, TextAction, TrayClick},
    editor::{self, Out, Why},
    flyout::{self, item, line},
    gfx, helper,
    history::{self, Entry},
    hotkeys::{self, Key, Keys},
    meta, ocr, panel,
    panel::{Page, Panel},
    pin,
    popup::{Popup, State},
    reader::{self, Shot, To},
    store::{self, Kind as Keep},
    sys,
    ui::glyph,
    upload, win,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    System::{Com::*, DataExchange::*},
    UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
};
use windows::core::*;

/// One captured picture.
pub struct Snip {
    pub id: u64,
    pub data: Vec<u8>,
    pub ext: String,
    pub name: String,
    pub w: u32,
    pub h: u32,
    /// The program that was in front.
    pub app: String,
    pub file: Mutex<Option<PathBuf>>,
    pub edited: bool,
    /// Came from the clipboard, as opposed to a file the user picked.
    pub captured: bool,
    /// Where the mouse was when it was taken.
    pub at: POINT,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Upload(Option<Service>),
    /// To the usual service, and gone after this long.
    UploadFor(Expire),
    Choose,
    Edit,
    Text,
    Translate,
    Pin,
    Folder,
    Recycle,
    View,
    Drag,
    Open,
    CopyImage,
    DeleteUpload,
    /// Pick when the finished upload goes away.
    Time,
    Cancel,
    Dismiss,
}

pub enum Ev {
    /// A picture from the clipboard, the clipboard's state, the program it shows, and whether it was edited.
    Snipped(Vec<u8>, u32, String, bool),
    Act(u64, Act),
    Progress(u64, f32),
    Fallback(u64, Service),
    Uploaded(u64, Option<Expire>, std::result::Result<(upload::Done, u64), String>),
    /// The same picture is online already: the link and its place in the list.
    Reused(u64, upload::Done, u64),
    Text(u64, std::result::Result<String, String>),
    Problem(u64, &'static str, String),
    Deleted(u64, std::result::Result<(), String>),
    Closed(isize),
    Edited(Box<Out>),
    Shot(Box<Shot>),
    /// Offer times for an upload in the list, and set the chosen one.
    Times(u64),
    Until(u64, Expire),
    EditFile(PathBuf),
    EditClipboard,
    PickFolder,
    OpenFolder,
    AddLanguage(&'static str),
    Added(&'static str, bool),
    Config(Box<Config>),
    Panel(Page),
    PanelClosed,
    NewSnip,
    /// The wallpaper was looked at for the smooth look.
    Retheme,
    /// Look at the PrtSc helper, after changing it if asked, and tell the settings window.
    Helper(Option<helper::Do>),
    HelperIs(helper::Status, Option<helper::Do>),
    UploadFile(PathBuf),
    UploadClipboard,
    PickFile,
    Sample,
    Pause(Option<u64>),
    Forget(u64),
    CheckUpdate,
    Update(std::result::Result<Option<String>, String>),
    OpenReleases,
    Export,
    Import,
    Quit,
}

/// Counts what lands on the clipboard, so that nobody waits for a picture that is gone.
static LANDED: AtomicU64 = AtomicU64::new(0);
static MAIN: AtomicIsize = AtomicIsize::new(0);
static QUEUE: Mutex<VecDeque<Ev>> = Mutex::new(VecDeque::new());

pub fn main_hwnd() -> HWND {
    HWND(MAIN.load(Ordering::Relaxed) as _)
}
/// Hand something to the app from any window or thread. Handled after the current message.
pub fn post(e: Ev) {
    QUEUE.lock().unwrap().push_back(e);
    unsafe {
        let _ = PostMessageW(Some(main_hwnd()), WM_EVENT, WPARAM(0), LPARAM(0));
    }
}

const WM_EVENT: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
/// A copy started with its own data folder (HOOKSHOT_DATA) runs beside an installed one.
pub fn test_copy() -> bool {
    std::env::var_os("HOOKSHOT_DATA").is_some()
}
/// The lock that keeps a second copy from starting.
pub fn lock_name() -> PCWSTR {
    if test_copy() { w!("Local\\Hookshot.Test") } else { w!("Local\\Hookshot.Running") }
}
pub fn class() -> PCWSTR {
    if test_copy() { w!("HookshotTest") } else { w!("HookshotMain") }
}
const T_CLIP: usize = 1;
const T_FILE: usize = 2;
const T_HOUR: usize = 3;
const T_PAUSE: usize = 4;
const T_TRIM: usize = 5;
const T_FRONT: usize = 6;

const RELEASES: &str = "https://github.com/Sirye8/hookshot/releases/latest";
const LATEST: &str = "https://api.github.com/repos/Sirye8/hookshot/releases/latest";

type PopupRef = (HWND, Rc<RefCell<Popup>>);

#[derive(Default)]
struct App {
    popups: Vec<PopupRef>,
    panel: Option<(HWND, Rc<RefCell<Panel>>)>,
    keys: Keys,
    /// The most recent snips, so popups and shortcuts can still use them.
    snips: VecDeque<Arc<Snip>>,
    jobs: HashMap<u64, Arc<AtomicBool>>,
    links: HashMap<u64, (upload::Done, u64)>,
    last_print: Option<(u64, Instant)>,
    /// Waiting for Windows to save the file of this snip, and the clipboard state it had.
    file_wait: Option<(Arc<Snip>, u32, u32)>,
    front: String,
    /// The last program in front that wasn't Snipping Tool.
    before: String,
    /// When Snipping Tool last put something on the clipboard.
    snipped: Option<Instant>,
    /// When the clipboard last changed.
    changed: Option<Instant>,
    paused: bool,
    tray: bool,
    update: Option<String>,
    updating: bool,
    /// Newest version from each open editor, and the snip made from it.
    outs: HashMap<u64, (u64, Option<Arc<Snip>>)>,
}

thread_local! {
    static APP: RefCell<App> = RefCell::default();
    static TASKBAR: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

fn next_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    // Time-based so history entries stay unique across restarts.
    history::now() * 1000 + N.fetch_add(1, Ordering::Relaxed) % 1000
}

pub fn run(first: Vec<String>) -> Result<()> {
    unsafe {
        let c = WNDCLASSW {
            lpfnWndProc: Some(main_proc),
            hInstance: win::instance(),
            lpszClassName: class(),
            ..Default::default()
        };
        RegisterClassW(&c);
        let style = WINDOW_STYLE(0);
        let h = CreateWindowExW(WS_EX_TOOLWINDOW, class(), w!("Hookshot"), style, 0, 0, 0, 0, None, None, Some(c.hInstance), None)?;
        MAIN.store(h.0 as isize, Ordering::Relaxed);
        AddClipboardFormatListener(h)?;
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(front_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        SetTimer(Some(h), T_HOUR, 3_600_000, None);
        let cfg = config::get();
        sys::apply(&cfg, None);
        APP.with_borrow_mut(|a| {
            a.keys.sync(&cfg, false);
            a.sync_tray(&cfg);
        });
        sys::clean_temp(cfg.temp_days);
        hourly();
        if first.is_empty() || first[0] != "--background" || !cfg.welcomed {
            command(&first, !cfg.welcomed);
        }
        config::set(Config { welcomed: true, ..(*cfg).clone() });
        SetTimer(Some(h), T_TRIM, 3000, None);

        let (mut m, mut t) = (MSG::default(), MSG::default());
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
            // Windows lets the front window paint first, every time. Two that move at once take turns.
            if m.message == WM_PAINT {
                win::paint_others(m.hwnd);
            }
            // Windows holds timers back while there is painting to do, and an animation always has some.
            while m.message == WM_PAINT && PeekMessageW(&mut t, None, WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                DispatchMessageW(&t);
            }
        }
        APP.with_borrow_mut(|a| a.remove_tray());
    }
    Ok(())
}

/// What a start of the program asks for. A second start sends this to the first one.
fn command(args: &[String], new_user: bool) {
    match args.first().map(String::as_str) {
        Some("--quit") => post(Ev::Quit),
        Some("--edit") => args[1..].iter().take(5).for_each(|p| post(Ev::EditFile(p.into()))),
        Some("--upload") => args[1..].iter().take(10).for_each(|p| post(Ev::UploadFile(p.into()))),
        _ => {
            show_panel(if new_user { Page::General } else { Page::Uploads }, new_user);
        }
    }
}
/// Pass our arguments to the copy that is already running.
pub fn forward(args: &[String]) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(class(), PCWSTR::null()) else { return false };
        if args.first().is_some_and(|a| a == "--background") {
            return true;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let text: Vec<u16> = args.join("\0").encode_utf16().collect();
        let d = COPYDATASTRUCT { dwData: 0x484F4F4B, cbData: text.len() as u32 * 2, lpData: text.as_ptr() as _ };
        let mut out = 0;
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut out));
        true
    }
}

extern "system" fn front_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let exe = sys::exe_of_window(unsafe { GetForegroundWindow() });
    if !clip::is_snipping_tool(&exe) {
        // Windows may call this while something else of ours waits, so never insist.
        APP.with(|a| {
            if let Ok(mut a) = a.try_borrow_mut() {
                a.before = exe;
            }
        });
    }
    // A program often becomes fullscreen just after it comes to the front.
    unsafe { SetTimer(Some(main_hwnd()), T_FRONT, 250, None) };
}

extern "system" fn main_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_EVENT => loop {
                let Some(e) = QUEUE.lock().unwrap().pop_front() else { return LRESULT(0) };
                handle(e);
            },
            WM_CLIPBOARDUPDATE => {
                let now = clip::landed();
                APP.with_borrow_mut(|a| a.changed = Some(Instant::now()));
                // What we put there ourselves is the same snip again.
                if !now.owner.eq_ignore_ascii_case("Hookshot.exe") {
                    LANDED.fetch_add(1, Ordering::Relaxed);
                }
                // Snipping Tool writes twice per snip, and every stroke in its editor writes again.
                if now.has_image && !now.owner.eq_ignore_ascii_case("Hookshot.exe") {
                    let editing = now.editing;
                    APP.with_borrow_mut(|a| {
                        a.front = if editing || !clip::is_snipping_tool(&now.front) { now.front } else { a.before.clone() };
                        if clip::is_snipping_tool(&now.owner) {
                            a.snipped = Some(Instant::now());
                        }
                    });
                    // Win+PrtSc needs a moment to save the file we recognise it by.
                    let snipping = now.owner.eq_ignore_ascii_case("SnippingTool.exe");
                    let wait = if editing { 900 } else if snipping { 120 } else { 400 };
                    SetTimer(Some(h), T_CLIP, wait, None);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                match w.0 {
                    T_CLIP => {
                        let _ = KillTimer(Some(h), T_CLIP);
                        captured();
                    }
                    T_FILE => find_file(),
                    T_HOUR => hourly(),
                    T_PAUSE => post(Ev::Pause(None)),
                    T_FRONT => {
                        let _ = KillTimer(Some(h), T_FRONT);
                        let popups = APP.with_borrow_mut(|a| {
                            a.keys.sync(&config::get(), a.paused);
                            a.popups.clone()
                        });
                        for (h, p) in popups.iter().rev() {
                            if let Ok(p) = p.try_borrow() {
                                p.raise(*h);
                            }
                        }
                    }
                    T_TRIM => {
                        let _ = KillTimer(Some(h), T_TRIM);
                        if win::count() == 0 {
                            sys::trim_memory();
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                if let Some(k) = hotkeys::ALL.iter().find(|k| **k as usize == w.0) {
                    hotkey(*k);
                }
                LRESULT(0)
            }
            helper::PRESSED => {
                if APP.with_borrow(|a| a.keys.away) {
                    sys::new_snip();
                }
                LRESULT(0)
            }
            WM_TRAY => {
                match l.0 as u32 & 0xFFFF {
                    WM_CONTEXTMENU => tray_menu(),
                    // Keyboard and mouse both arrive here with the newer tray version.
                    x if x == NIN_SELECT || x == NIN_SELECT + 1 => match config::get().tray_click {
                        TrayClick::Uploads => show_panel(Page::Uploads, false),
                        TrayClick::Settings => show_panel(Page::General, false),
                        TrayClick::Snip => sys::new_snip(),
                        TrayClick::Menu => tray_menu(),
                    },
                    _ => {}
                }
                LRESULT(0)
            }
            WM_COPYDATA => {
                let d = &*(l.0 as *const COPYDATASTRUCT);
                if d.dwData == 0x484F4F4B && d.cbData < 64 * 1024 {
                    let t = if d.cbData == 0 { &[][..] } else { std::slice::from_raw_parts(d.lpData as *const u16, d.cbData as usize / 2) };
                    let args: Vec<String> = String::from_utf16_lossy(t).split('\0').filter(|s| !s.is_empty()).map(Into::into).collect();
                    command(&args, false);
                }
                LRESULT(1)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                retheme();
                LRESULT(0)
            }
            WM_ENDSESSION => LRESULT(0),
            _ if m == TASKBAR.with(|t| *t) => {
                // Explorer restarted and forgot our icon.
                APP.with_borrow_mut(|a| {
                    a.tray = false;
                    a.sync_tray(&config::get());
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

// ---- snips arriving ----

/// How long a snip waits for the clipboard before we give up on it.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long the clipboard has to be left alone before we add the file to it.
const QUIET: Duration = Duration::from_millis(900);

/// Did this come from Snipping Tool? After a big snip it sometimes leaves the clipboard without an owner,
/// so one without any still counts when Snipping Tool wrote just before.
fn from_snipping_tool(owner: &str, last: Option<Duration>) -> bool {
    clip::is_snipping_tool(owner) || owner.is_empty() && last.is_some_and(|t| t < PATIENCE)
}

fn captured() {
    let c = config::get();
    let now = clip::landed();
    let snipping = from_snipping_tool(&now.owner, APP.with_borrow(|a| a.snipped.map(|t| t.elapsed())));
    // Win+PrtSc has no telltale owner, but it always saves a file at the same moment.
    let wanted = if snipping { c.snips } else { c.winprtsc && sys::recent_screenshot(Duration::from_secs(2)).is_some() };
    let (paused, front) = APP.with_borrow(|a| (a.paused, a.front.clone()));
    // We couldn't have PrtSc, so Windows copied the whole screen. That still tells us it was pressed.
    if !snipping && !wanted && !paused && now.owner.is_empty() && APP.with_borrow(|a| a.keys.away) && clip::is_whole_desktop() {
        return sys::new_snip();
    }
    if !now.has_image || !wanted || paused {
        return;
    }
    let edited = snipping && front.eq_ignore_ascii_case("SnippingTool.exe");
    if edited && !c.edits {
        return;
    }
    let (mine, start) = (LANDED.load(Ordering::Relaxed), Instant::now());
    sys::aside(move || {
        let current = || LANDED.load(Ordering::Relaxed) == mine;
        match clip::wait_for_image(|| current() && start.elapsed() < PATIENCE) {
            Some((png, seq)) => post(Ev::Snipped(png, seq, front, edited)),
            // Whatever came after it gets a turn of its own.
            None if !current() => {}
            None => crate::log("gave up on a snip: another program kept the clipboard"),
        }
    });
}

/// We have our own copy of a snip. From here on it doesn't matter what happens to the clipboard.
fn snipped(png: Vec<u8>, seq: u32, front: String, edited: bool) {
    let c = config::get();
    let print = history::fingerprint(&png);
    let keep_file = c.paste_file || c.btn_folder || c.btn_delete;
    // Opening a snip to edit copies it again before anything was drawn on it.
    let untouched = edited && APP.with_borrow(|a| a.snips.front().cloned()).is_some_and(|s| same_picture(&s.data, &png));
    let repeat = APP.with_borrow_mut(|a| {
        let same = untouched || a.last_print.is_some_and(|(p, t)| p == print && t.elapsed() < Duration::from_secs(3));
        a.last_print = Some((print, Instant::now()));
        // Snipping Tool's second copy of the same snip replaced ours, so add the file again.
        if same && keep_file && let Some(s) = a.snips.front().cloned() {
            a.file_wait = Some((s, seq, 0));
        }
        same
    });
    if repeat {
        return find_file();
    }
    let Some(snip) = make_snip(png, "png", "", &front, None, edited, true) else { return };
    if keep_file {
        APP.with_borrow_mut(|a| a.file_wait = Some((snip.clone(), seq, 0)));
        find_file();
    }
    if c.folder_on && c.save_snips && !edited {
        let (s, c) = (snip.clone(), (*c).clone());
        sys::aside(move || drop(store::keep(&c, Keep::Snip, &s.data, &s.ext, &s.app)));
    }
    if (snip.w.min(snip.h) as f32) < c.min_size {
        return;
    }
    match c.rule_for(&front) {
        config::Action::Ignore => {}
        config::Action::Upload if c.uploads => {
            show_popup(&snip, State::Ask);
            start_upload(&snip, None, None);
        }
        _ if !c.popup => {}
        _ => {
            let full = c.hide_fullscreen && sys::is_fullscreen(unsafe { GetForegroundWindow() });
            if full {
                return;
            }
            // Keep editing in the popup that is already there.
            let open = edited
                .then(|| APP.with_borrow(|a| a.popups.iter().find(|p| p.1.borrow().snip.captured && p.1.borrow().state == State::Ask).cloned()))
                .flatten();
            match open {
                Some((h, p)) => p.borrow_mut().replace(h, snip),
                None => show_popup(&snip, State::Ask),
            }
            if c.sound && c.sound_snip {
                sys::chime(false, c.volume);
            }
        }
    }
}

fn make_snip(data: Vec<u8>, ext: &str, name: &str, app: &str, file: Option<PathBuf>, edited: bool, captured: bool) -> Option<Arc<Snip>> {
    let (_, (w, h)) = gfx::decode(&data, 16).inspect_err(|e| crate::log(&format!("unreadable picture: {e}"))).ok()?;
    let name = if name.is_empty() { "Screenshot.png".into() } else { name.to_string() };
    let s = Arc::new(Snip {
        id: next_id(),
        data,
        ext: ext.into(),
        name,
        w,
        h,
        app: app.into(),
        file: Mutex::new(file),
        edited,
        captured,
        at: win::cursor(),
    });
    APP.with_borrow_mut(|a| {
        a.snips.push_front(s.clone());
        // Enough for every popup on screen, without holding on to old pictures.
        a.snips.truncate(6);
    });
    Some(s)
}

fn same_picture(a: &[u8], b: &[u8]) -> bool {
    let px = |d| gfx::decode(d, u32::MAX).ok().map(|(p, _)| p);
    a == b || matches!((px(a), px(b)), (Some(a), Some(b)) if a.w == b.w && a.data == b.data)
}

/// Windows saves the screenshot a moment after copying it. Look for it briefly, then make our own.
fn find_file() {
    let Some((snip, seq, tries)) = APP.with_borrow_mut(|a| a.file_wait.take()) else { return };
    let h = Some(main_hwnd());
    let known = snip.file.lock().unwrap().clone().filter(|f| f.exists());
    let found = if snip.edited || known.is_some() {
        known
    } else {
        // The name can be older than the snip if saving is off, so compare the picture too.
        sys::recent_screenshot(Duration::from_secs(4)).filter(|p| {
            std::fs::read(p).ok().and_then(|b| gfx::decode(&b, 16).ok()).is_some_and(|(_, d)| d == (snip.w, snip.h))
        })
    };
    if found.is_none() && !snip.edited && tries < 6 {
        APP.with_borrow_mut(|a| a.file_wait = Some((snip, seq, tries + 1)));
        unsafe { SetTimer(h, T_FILE, 200, None) };
        return;
    }
    unsafe {
        let _ = KillTimer(h, T_FILE);
    }
    let file = found.or_else(|| sys::temp_copy(&snip.data, snip.id));
    *snip.file.lock().unwrap() = file.clone();
    // Only if nothing else was copied in the meantime, and after everyone who reads what is copied,
    // like a clipboard history, had a chance to: what we put there asks them to leave it out.
    if config::get().paste_file && clip::sequence() == seq {
        let calm = APP.with_borrow(|a| a.changed.is_none_or(|t| t.elapsed() > QUIET));
        if clip::busy() || !calm {
            // `tries` no longer counts: the file is known now.
            APP.with_borrow_mut(|a| a.file_wait = Some((snip, seq, u32::MAX)));
            unsafe { SetTimer(h, T_FILE, 150, None) };
            return;
        }
        clip::set_snip(&snip.data, file.as_deref(), None);
    }
}

fn file_of(s: &Snip) -> Option<PathBuf> {
    let mut f = s.file.lock().unwrap();
    if f.as_ref().is_none_or(|p| !p.exists()) {
        *f = sys::temp_copy(&s.data, s.id);
    }
    f.clone()
}

// ---- popups ----

fn popup_of(id: u64) -> Option<PopupRef> {
    APP.with_borrow(|a| a.popups.iter().find(|p| p.1.borrow().snip.id == id).cloned())
}
fn snip_of(id: u64) -> Option<Arc<Snip>> {
    popup_of(id).map(|p| p.1.borrow().snip.clone()).or_else(|| APP.with_borrow(|a| a.snips.iter().find(|s| s.id == id).cloned()))
}
fn show_popup(snip: &Arc<Snip>, state: State) {
    match Popup::open(snip.clone(), state) {
        Ok(p) => {
            let old = APP.with_borrow_mut(|a| {
                a.popups.insert(0, p);
                let max = config::get().max_stack as usize;
                // Never push out one that is still uploading.
                let idle: Vec<_> = a.popups.iter().filter(|p| !matches!(p.1.borrow().state, State::Uploading { .. })).cloned().collect();
                idle.into_iter().skip(max).collect::<Vec<_>>()
            });
            for (h, p) in old {
                p.borrow_mut().close(h);
            }
            stack();
        }
        Err(e) => crate::log(&format!("could not show the popup: {e}")),
    }
}
fn stack() {
    let all = APP.with_borrow(|a| a.popups.clone());
    let mut y = 0;
    for (h, p) in all {
        let mut p = p.borrow_mut();
        p.stacked = y;
        y += p.height_px();
        win::redraw(h);
    }
}
fn say(id: u64, s: State) {
    match popup_of(id) {
        Some((h, p)) => p.borrow_mut().set(h, s),
        None => {
            if let Some(snip) = snip_of(id) {
                show_popup(&snip, s);
            }
        }
    }
}

// ---- uploading ----

fn start_upload(snip: &Arc<Snip>, to: Option<Service>, keep: Option<Expire>) {
    let c = (*config::get()).clone();
    let service = to.unwrap_or(c.service);
    let id = snip.id;
    if APP.with_borrow(|a| a.jobs.contains_key(&id)) {
        return;
    }
    let print = history::fingerprint(&snip.data);
    // A picked time asks for a fresh upload with exactly that time.
    let limit = life_for(&c, service, None).map(|l| history::now() + l);
    let old = (c.reuse && keep.is_none())
        .then(|| history::same_image(print, service))
        .flatten()
        // Not one that stays online longer than uploads should now.
        .filter(|e| limit.is_none_or(|l| e.until.is_some_and(|u| u <= l)));
    let cancel = Arc::new(AtomicBool::new(false));
    APP.with_borrow_mut(|a| a.jobs.insert(id, cancel.clone()));
    say(id, State::Uploading { to: service, k: if old.is_some() { crate::popup::CHECKING } else { 0.0 } });
    let snip = snip.clone();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // The service may have removed it since.
        match old.filter(|e| !c.check_link || upload::works(e.service, &e.link).is_ok()) {
            Some(e) => post(Ev::Reused(id, upload::Done { service: e.service, link: e.link, delete: e.delete, warn: None }, e.id)),
            None => post(Ev::Uploaded(id, keep, upload_job(&snip, service, to.is_none(), keep, &c, &cancel))),
        }
        unsafe { CoUninitialize() };
    });
}

/// Seconds an upload to this service should live. Services with fixed times have their own setting
/// unless a time was picked for this one.
fn life_for(c: &Config, s: Service, keep: Option<Expire>) -> Option<u64> {
    let fixed = matches!(s, Service::Litterbox | Service::Tmpfiles);
    keep.or((!fixed).then_some(c.expire)).and_then(|e| c.lifetime(e))
}

/// Runs on a worker thread. Returns the result and how many bytes went out.
fn upload_job(
    snip: &Snip,
    first: Service,
    may_fall_back: bool,
    keep: Option<Expire>,
    c: &Config,
    cancel: &AtomicBool,
) -> std::result::Result<(upload::Done, u64), String> {
    let (mut data, mut ext) = (snip.data.clone(), snip.ext.clone());
    if c.strip_exif {
        match meta::strip(&data) {
            Some(clean) => data = clean,
            // Claims to be a type we clean but can't be read: redraw it rather than leak anything.
            None if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") => {
                let (px, _) = gfx::decode(&data, u32::MAX).map_err(|_| "This picture can't be read.")?;
                (data, ext) = (gfx::encode_png(&px).map_err(|_| "This picture can't be read.")?, "png".into());
            }
            None => {}
        }
    }
    if let Some(max) = c.shrink.max_width()
        && snip.w > max
        && ext != "gif"
    {
        // `decode` limits the longer side, so work out what that is at the wanted width.
        let long = (snip.w.max(snip.h) as u64 * max as u64 / snip.w as u64) as u32;
        if let Ok(small) = gfx::decode(&data, long).and_then(|(p, _)| gfx::encode_png(&p)) {
            (data, ext) = (small, "png".into());
        }
    }
    if c.up_format != config::UpFormat::Original && ext == "png"
        && let Ok(jpg) = gfx::decode(&data, u32::MAX).and_then(|(p, _)| gfx::encode_jpeg(&p, c.up_quality))
        && (c.up_format == config::UpFormat::Jpeg || jpg.len() < data.len())
    {
        (data, ext) = (jpg, "jpg".into());
    }
    let size = data.len() as u64;
    let stem = snip.name.rsplit_once('.').map_or(snip.name.as_str(), |n| n.0);
    let name = format!("{stem}.{ext}");
    let mut shown = Instant::now();
    let mut progress = |k: f32| {
        if k >= 1.0 || shown.elapsed() > Duration::from_millis(40) {
            shown = Instant::now();
            post(Ev::Progress(snip.id, k));
        }
    };
    let stopped = || cancel.load(Ordering::Relaxed);
    let mut send = |s: Service| -> std::result::Result<upload::Done, String> {
        let job = upload::Job { data: &data, name: &name, ext: &ext, life: life_for(c, s, keep) };
        let mut tries = 0.0;
        let mut done = loop {
            match upload::send(s, c, &job, cancel, &mut progress) {
                Ok(d) => break d,
                Err(e) if e.again && tries < c.retries && !stopped() => {
                    crate::log(&format!("trying the upload again: {}", e.why));
                    tries += 1.0;
                    std::thread::sleep(Duration::from_millis(700 * tries as u64));
                }
                Err(e) => return Err(e.why),
            }
        };
        if c.check_link {
            post(Ev::Progress(snip.id, crate::popup::CHECKING));
            if let Err(e) = upload::check(s, &done.link) {
                crate::log(&format!("the new link doesn't work: {e}"));
                done.warn = Some(("The link may not work", e));
            }
        }
        if let Err(e) = upload::to_album(c, &done) {
            crate::log(&format!("could not add the upload to the album: {e}"));
            done.warn = done.warn.or(Some(("Not added to your album", e)));
        }
        Ok(done)
    };
    let first_try = send(first);
    let second = c.fallback.service().filter(|s| may_fall_back && *s != first);
    match (first_try, second) {
        (Ok(d), _) => Ok((d, size)),
        (Err(e), Some(s)) if !stopped() => {
            crate::log(&format!("{} failed, trying {}: {e}", Service::ITEMS[first.index()].1, Service::ITEMS[s.index()].1));
            post(Ev::Fallback(snip.id, s));
            send(s).map(|d| (d, size)).map_err(|_| e)
        }
        (Err(e), _) => Err(e),
    }
}

fn entry_of(s: &Snip, d: &upload::Done, id: u64, size: u64, until: Option<u64>) -> Entry {
    Entry {
        id,
        service: d.service,
        link: d.link.clone(),
        delete: d.delete.clone(),
        when: history::now(),
        until,
        w: s.w,
        h: s.h,
        size,
        app: s.app.clone(),
        print: history::fingerprint(&s.data),
    }
}
/// Delete an upload online. It stays in the list until that worked, so it's tried again otherwise.
fn take_down(s: &Arc<Snip>, d: upload::Done, entry: u64) {
    let c = (*config::get()).clone();
    if !history::list().iter().any(|e| e.id == entry) {
        let e = entry_of(s, &d, entry, s.data.len() as u64, Some(history::now()));
        history::add(e, &s.data, c.history_max as usize, false);
    }
    let id = s.id;
    std::thread::spawn(move || {
        let r = upload::delete(&d.service, &d.link, &d.delete, &c);
        if let Err(e) = &r {
            post(Ev::Problem(id, "The upload is still online", e.clone()));
        }
        post(Ev::Deleted(entry, r));
    });
}

fn uploaded(id: u64, keep: Option<Expire>, r: std::result::Result<(upload::Done, u64), String>) {
    let cancelled = APP.with_borrow_mut(|a| a.jobs.remove(&id)).is_some_and(|c| c.load(Ordering::Relaxed));
    let c = config::get();
    match r {
        // Cancelled when it was already online.
        Ok((d, _)) if cancelled && upload::can_delete(d.service, &d.delete) && snip_of(id).is_some() => {
            if let Some((h, p)) = popup_of(id) {
                p.borrow_mut().close(h);
            }
            take_down(&snip_of(id).unwrap(), d, next_id());
        }
        Ok((d, size)) => {
            let entry = next_id();
            let until = upload::lifetime(&c, &d, life_for(&c, d.service, keep));
            if let Some(s) = snip_of(id)
                && c.folder_on
                && c.save_uploaded
            {
                let c = (*c).clone();
                sys::aside(move || drop(store::keep(&c, Keep::Uploaded, &s.data, &s.ext, &s.app)));
            }
            // Something Hookshot has to delete later is remembered even when history is off.
            let due = until.is_some() && upload::can_delete(d.service, &d.delete);
            if (c.history || due)
                && let Some(s) = snip_of(id)
            {
                let e = entry_of(&s, &d, entry, size, until.map(|u| history::now() + u));
                history::add(e, &s.data, c.history_max as usize, c.thumbs);
                alarm();
            }
            if cancelled {
                refresh_panel();
                let why = format!("The picture is already online, and {} can't delete it.", Service::ITEMS[d.service.index()].1);
                return say(id, State::Problem("Too late to cancel".into(), why));
            }
            finish(id, d, entry);
        }
        Err(_) if cancelled => {
            if let Some((h, p)) = popup_of(id) {
                p.borrow_mut().close(h);
            }
        }
        Err(e) => {
            crate::log(&format!("upload failed: {e}"));
            say(id, State::Failed(e));
        }
    }
}

const BUSY: &str = "Another program is using the clipboard.";

/// The link is ready: copy it and say so.
fn finish(id: u64, d: upload::Done, entry: u64) {
    let c = config::get();
    let text = upload::format_link(&d.link, c.format);
    let both = (c.after == config::AfterUpload::Both).then(|| snip_of(id)).flatten();
    let copied = match both {
        Some(s) => clip::set_snip(&s.data, file_of(&s).as_deref(), Some(&text)),
        None if c.after == config::AfterUpload::Nothing => true,
        None => clip::set_text(&text),
    };
    if c.open_after {
        sys::open(&d.link);
    }
    if c.sound && c.sound_done {
        sys::chime(true, c.volume);
    }
    APP.with_borrow_mut(|a| a.links.insert(id, (d.clone(), entry)));
    say(id, if copied { State::Done(d) } else { State::Problem("Uploaded, but not copied".into(), format!("{BUSY} The link is in your uploads.")) });
    refresh_panel();
}

/// Read a picture file the user picked. Says so when Hookshot can't use it.
fn open_file(path: &Path) -> Option<Arc<Snip>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let big = std::fs::metadata(path).map_or(true, |m| m.len() > 200 * 1024 * 1024);
    let known = ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&ext.as_str());
    let snip = (!big && known)
        .then(|| std::fs::read(path).ok())
        .flatten()
        .and_then(|data| make_snip(data, &ext, &name, "", Some(path.into()), false, false));
    if snip.is_none() {
        tell(&format!("Hookshot can't open \u{201C}{name}\u{201D}. It takes PNG, JPEG, GIF, WebP and BMP pictures up to 200 MB."));
    }
    snip
}
/// For the few things that have no window of their own to say it in.
fn tell(t: &str) {
    let t = HSTRING::from(t);
    // Off the main thread, so snips keep working while the message is open.
    std::thread::spawn(move || unsafe {
        MessageBoxW(None, &t, w!("Hookshot"), MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND);
    });
}
fn upload_file(path: &Path) {
    if let Some(s) = open_file(path) {
        show_popup(&s, State::Ask);
        start_upload(&s, None, None);
    }
}

// ---- editor and text preview ----

fn open_editor(s: &Arc<Snip>) {
    if let Err(e) = editor::open(s.clone()) {
        crate::log(&format!("could not open the editor: {e}"));
        say(s.id, State::Problem("Can't edit this picture".into(), "It couldn't be opened.".into()));
    }
}
fn open_reader(s: &Arc<Snip>, translate: bool) {
    if let Err(e) = reader::open(s.clone(), translate) {
        crate::log(&format!("could not open the text preview: {e}"));
        say(s.id, State::Problem("Can't read this picture".into(), "It couldn't be opened.".into()));
    }
}
fn save_dialog(png: &[u8], kind: Keep, app: &str, (w, h): (u32, u32)) {
    let c = config::get();
    let jpg = c.file_format == config::FileFormat::Jpeg;
    let name = format!("{}.{}", store::name(&c.file_name, kind, app, w, h), if jpg { "jpg" } else { "png" });
    let mut kinds = [(w!("PNG picture"), w!("*.png")), (w!("JPEG picture"), w!("*.jpg"))];
    if jpg {
        kinds.swap(0, 1);
    }
    if let Some(p) = sys::pick_file(w!("Save picture"), Some(&name), &kinds) {
        if store::save_as(&c, &p, png).is_none() {
            tell(&format!("Hookshot couldn't save the picture as {}. Check that you can write to that folder.", p.display()));
        }
    }
}

/// The editor has something for us: a change to copy, or the finished picture.
fn edited(o: Out) {
    let c = config::get();
    let last = APP.with_borrow_mut(|a| {
        let slot = a.outs.entry(o.editor).or_default();
        (slot.0 <= o.rev).then(|| {
            slot.0 = o.rev;
            slot.1.take()
        })
    });
    let Some(last) = last else { return };
    let finished = matches!(o.why, Why::Done | Why::Upload);
    // Each version replaces the one before it.
    if let Some(old) = last {
        APP.with_borrow_mut(|a| a.snips.retain(|s| s.id != old.id));
        if let Some(f) = old.file.lock().unwrap().take().filter(|f| sys::is_temp(f)) {
            let _ = std::fs::remove_file(f);
        }
    }
    let snip = if o.changed {
        let Some(s) = make_snip(o.png, "png", "", &o.src.app, None, true, o.src.captured) else { return };
        s
    } else {
        o.src.clone()
    };
    if finished && o.changed {
        let original = o.src.file.lock().unwrap().clone();
        let saved = store::after_edit(&c, original.as_deref(), &snip.data);
        let kept = store::keep(&c, Keep::Edited, &snip.data, "png", &snip.app);
        *snip.file.lock().unwrap() = saved.or(kept);
    }
    if o.changed && !finished {
        APP.with_borrow_mut(|a| a.outs.insert(o.editor, (o.rev, Some(snip.clone()))));
    } else if finished {
        // Older versions can still be on their way, and they must not count any more.
        APP.with_borrow_mut(|a| a.outs.insert(o.editor, (u64::MAX, None)));
    }
    let copy = || clip::set_snip(&snip.data, file_of(&snip).filter(|_| c.paste_file).as_deref(), None);
    match o.why {
        Why::Change | Why::Copy => drop(copy()),
        Why::Save => save_dialog(&snip.data, if o.changed { Keep::Edited } else { Keep::Snip }, &snip.app, (snip.w, snip.h)),
        Why::Upload => {
            show_popup(&snip, State::Ask);
            start_upload(&snip, None, None);
        }
        Why::Done => {
            if o.changed {
                copy();
            }
            if c.ed_offer && c.popup {
                show_popup(&snip, State::Ask);
            }
        }
    }
}

/// A picture from the text preview.
fn shot(o: Shot) {
    let c = config::get();
    match o.to {
        To::Folder => drop(store::keep(&c, o.kind, &o.png, "png", &o.app)),
        To::File => {
            let size = gfx::decode(&o.png, 16).map_or((0, 0), |d| d.1);
            save_dialog(&o.png, o.kind, &o.app, size);
        }
        To::Clipboard => {
            let file = sys::temp_copy(&o.png, next_id()).filter(|_| c.paste_file);
            clip::set_snip(&o.png, file.as_deref(), None);
        }
        To::Upload => {
            if let Some(s) = make_snip(o.png, "png", "", &o.app, None, true, true) {
                show_popup(&s, State::Ask);
                start_upload(&s, None, None);
            }
        }
    }
}

fn forget(entry: u64) {
    let Some(e) = history::list().into_iter().find(|e| e.id == entry) else { return };
    if upload::can_delete(e.service, &e.delete) {
        let c = (*config::get()).clone();
        std::thread::spawn(move || post(Ev::Deleted(e.id, upload::delete(&e.service, &e.link, &e.delete, &c))));
    } else {
        // Some services only delete through a page of their own.
        if upload::is_link(&e.delete) {
            sys::open(&e.delete);
        }
        history::remove(entry);
        refresh_panel();
    }
}

/// Wake up when the next upload has to go, or within the hour.
fn alarm() {
    let next = history::next_due().unwrap_or(3600).clamp(1, 3600);
    unsafe { SetTimer(Some(main_hwnd()), T_HOUR, next as u32 * 1000, None) };
}

fn hourly() {
    for e in history::due() {
        if upload::can_delete(e.service, &e.delete) {
            forget(e.id);
        } else {
            history::remove(e.id);
        }
    }
    alarm();
    let c = config::get();
    // Kept in a file, so restarting the PC doesn't start the wait over.
    let mark = config::dir().join("update-check");
    let last = std::fs::read_to_string(&mark).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    let now = history::now();
    if c.updates && (now.saturating_sub(last) >= c.update_every.seconds() || last > now) {
        let _ = std::fs::write(&mark, now.to_string());
        check_update();
    }
}

// ---- everything else ----

fn check_update() {
    if APP.with_borrow_mut(|a| std::mem::replace(&mut a.updating, true)) {
        return;
    }
    std::thread::spawn(|| {
        let no = AtomicBool::new(false);
        let r = crate::net::request("GET", LATEST, "Accept: application/vnd.github+json", &[], &no, |_| ());
        post(Ev::Update(r.and_then(|r| match r.status {
            200 => {
                let v: serde_json::Value = serde_json::from_str(&r.body).map_err(|e| e.to_string())?;
                let tag = v["tag_name"].as_str().unwrap_or("").to_string();
                Ok(newer(&tag, env!("CARGO_PKG_VERSION")).then_some(tag))
            }
            404 => Ok(None),
            n => Err(format!("GitHub answered {n}.")),
        })));
    });
}
fn newer(tag: &str, mine: &str) -> bool {
    let n = |s: &str| {
        let mut p = s.trim_start_matches('v').split('.').map(|x| x.parse::<u32>().ok());
        Some((p.next()??, p.next()??))
    };
    matches!((n(tag), n(mine)), (Some(a), Some(b)) if a > b)
}

fn refresh_panel() {
    if let Some((h, _)) = APP.with_borrow(|a| a.panel.clone()) {
        win::redraw(h);
    }
}
fn show_panel(page: Page, new_user: bool) {
    let (open, update, taken) = APP.with_borrow(|a| (a.panel.clone(), a.update.clone(), a.keys.taken.clone()));
    let (h, p) = match open {
        Some((h, p)) => {
            p.borrow_mut().go(h, page);
            unsafe {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
            }
            (h, p)
        }
        None => match panel::open(page, new_user) {
            Ok(w) => {
                APP.with_borrow_mut(|a| a.panel = Some(w.clone()));
                w
            }
            Err(e) => return crate::log(&format!("could not open the window: {e}")),
        },
    };
    let mut p = p.borrow_mut();
    (p.update, p.taken) = (update, taken);
    win::redraw(h);
}
fn retheme() {
    let (popups, panel) = APP.with_borrow(|a| (a.popups.clone(), a.panel.clone()));
    for (h, p) in popups {
        p.borrow_mut().retheme(h);
    }
    if let Some((h, p)) = panel {
        p.borrow_mut().retheme(h);
    }
    win::tell_all(win::RETHEME);
}

fn set_config(mut new: Config) {
    let old = config::get();
    if new.mute_native && !old.mute_native {
        new.was_muted = !sys::snipping_tool_notifies();
    }
    if !config::set(new) {
        return;
    }
    let c = config::get();
    sys::apply(&c, Some(&old));
    let panel = APP.with_borrow_mut(|a| {
        a.keys.sync(&c, a.paused);
        a.sync_tray(&c);
        a.panel.clone().map(|p| (p, a.keys.taken.clone()))
    });
    if let Some(((_, p), taken)) = panel {
        p.borrow_mut().taken = taken;
    }
    retheme();
    stack();
}

fn hotkey(k: Key) {
    match k {
        Key::PrtSc => {
            if !APP.with_borrow_mut(|a| a.keys.pass_prtsc(&config::get())) {
                sys::new_snip();
            }
        }
        Key::Upload => {
            let s = APP.with_borrow(|a| {
                let asking = a.popups.iter().find(|p| p.1.borrow().state == State::Ask).map(|p| p.1.borrow().snip.clone());
                asking.or_else(|| a.snips.front().cloned())
            });
            match s {
                Some(s) => start_upload(&s, None, None),
                None => post(Ev::UploadClipboard),
            }
        }
        Key::Dismiss => {
            for (h, p) in APP.with_borrow(|a| a.popups.clone()) {
                let mut p = p.borrow_mut();
                if !matches!(p.state, State::Uploading { .. }) {
                    p.close(h);
                }
            }
        }
        Key::Pause => post(Ev::Pause(if APP.with_borrow(|a| a.paused) { None } else { Some(0) })),
        Key::Settings => post(Ev::Panel(Page::General)),
        Key::Snip => sys::new_snip(),
        Key::Edit | Key::Text | Key::Translate | Key::Pin | Key::Again => {
            let last = APP.with_borrow(|a| a.snips.front().cloned());
            let last = last.or_else(|| clip::get_image().and_then(|png| make_snip(png, "png", "", "", None, false, true)));
            let Some(s) = last else { return };
            match k {
                Key::Edit => act(s.id, Act::Edit),
                Key::Text => act(s.id, Act::Text),
                Key::Translate => act(s.id, Act::Translate),
                Key::Pin => act(s.id, Act::Pin),
                _ if popup_of(s.id).is_none() => show_popup(&s, State::Ask),
                _ => {}
            }
        }
    }
}

fn services(id: u64) {
    let c = config::get();
    let items = Service::ITEMS
        .iter()
        // Leave out the ones that aren't set up yet.
        .filter(|(s, _)| match s {
            Service::Imgbb => !c.imgbb_key.0.is_empty(),
            Service::Custom => !c.custom_url.is_empty(),
            _ => true,
        })
        .map(|(s, n)| {
            let note = match s {
                Service::Litterbox => config::LitterTime::ITEMS[c.litter_time.index()].1.into(),
                Service::Tmpfiles => config::TmpTime::ITEMS[c.tmp_time.index()].1.into(),
                _ if *s == c.service => "Default".into(),
                _ => String::new(),
            };
            item(glyph::CLOUD, n, &note, Ev::Act(id, Act::Upload(Some(*s))))
        })
        .collect::<Vec<_>>();
    // Times only make sense where the upload can be taken down again.
    let timed = c.service != Service::Custom && (c.service != Service::Catbox || !c.catbox_hash.0.is_empty());
    let items = if timed { items.into_iter().chain([line()]).chain(times(|e| Ev::Act(id, Act::UploadFor(e)), "Upload for")).collect() } else { items };
    if let Err(e) = flyout::open(items, win::cursor(), 240.0) {
        crate::log(&format!("could not open the menu: {e}"));
    }
}

/// Menu entries for how long an upload stays.
fn times(ev: impl Fn(Expire) -> Ev, verb: &str) -> Vec<flyout::Item> {
    let c = config::get();
    let unit = config::Unit::ITEMS[c.expire_unit.index()].1;
    let own = format!("{:.0} {}", c.expire_n, if c.expire_n == 1.0 { unit.trim_end_matches('s') } else { unit });
    let all = [(Expire::M10, "10 minutes"), (Expire::H1, "1 hour"), (Expire::Day, "1 day"), (Expire::Week, "7 days"), (Expire::Month, "30 days")];
    let own = (c.expire == Expire::Custom).then_some((Expire::Custom, own.as_str()));
    all.into_iter().chain(own).map(|(e, n)| item(glyph::CLOCK, &format!("{verb} {n}"), "", ev(e))).collect()
}
fn choose_time(entry: u64) {
    let mut v = vec![item(glyph::CLOUD, "Keep it online", "", Ev::Until(entry, Expire::Never))];
    v.extend(times(|e| Ev::Until(entry, e), "Delete after"));
    if let Err(e) = flyout::open(v, win::cursor(), 240.0) {
        crate::log(&format!("could not open the menu: {e}"));
    }
}

fn tray_menu() {
    let (paused, update) = APP.with_borrow(|a| (a.paused, a.update.clone()));
    let mut v = vec![];
    if let Some(u) = update {
        v.push(item(glyph::UPLOAD, &format!("Get {u}"), "", Ev::OpenReleases));
        v.push(line());
    }
    v.push(item(glyph::CROP, "New snip", "", Ev::NewSnip));
    v.push(item(glyph::PASTE, "Upload copied picture", "", Ev::UploadClipboard));
    v.push(item(glyph::PICTURE, "Upload a file", "", Ev::PickFile));
    v.push(item(glyph::EDIT, "Edit copied picture", "", Ev::EditClipboard));
    v.push(line());
    if paused {
        v.push(item(glyph::PLAY, "Resume", "Paused", Ev::Pause(None)));
    } else {
        v.push(item(glyph::PAUSE, "Pause for 30 minutes", "", Ev::Pause(Some(30))));
        v.push(item(glyph::PAUSE, "Pause until I resume", "", Ev::Pause(Some(0))));
    }
    v.push(line());
    v.push(item(glyph::HISTORY, "Uploads", "", Ev::Panel(Page::Uploads)));
    v.push(item(glyph::GEAR, "Settings", "", Ev::Panel(Page::General)));
    v.push(item(glyph::POWER, "Quit", "", Ev::Quit));
    if let Err(e) = flyout::open(v, win::cursor(), 260.0) {
        crate::log(&format!("could not open the menu: {e}"));
    }
}

fn act(id: u64, a: Act) {
    let Some(s) = snip_of(id) else { return };
    let close = || {
        if let Some((h, p)) = popup_of(id) {
            p.borrow_mut().close(h);
        }
    };
    match a {
        Act::Upload(to) => start_upload(&s, to, None),
        Act::UploadFor(e) => start_upload(&s, None, Some(e)),
        Act::Choose => services(id),
        Act::Edit => {
            let with = config::get().editor;
            close();
            if with == config::Editor::Hookshot {
                open_editor(&s);
            } else if let Some(f) = file_of(&s) {
                sys::edit(&f, with);
            }
        }
        Act::Translate => {
            close();
            open_reader(&s, true);
        }
        Act::Text if config::get().text_action == TextAction::Preview => {
            close();
            open_reader(&s, false);
        }
        Act::Text => {
            let c = config::get();
            let (want, breaks) = (c.ocr_lang.clone(), c.text_breaks);
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                post(Ev::Text(id, ocr::read(&s.data, &want).map(|r| reader::plain(&r, breaks))));
                unsafe { CoUninitialize() };
            });
        }
        Act::Pin => {
            if let Err(e) = pin::open(&s) {
                crate::log(&format!("could not pin the snip: {e}"));
            }
            close();
        }
        Act::Folder => {
            if let Some(f) = file_of(&s) {
                sys::show_in_folder(&f);
            }
        }
        Act::Recycle => {
            let f = s.file.lock().unwrap().clone();
            if f.is_some_and(|f| sys::recycle(&f)) {
                say(id, State::Note("Screenshot deleted".into(), "It's in the Recycle Bin.".into()));
            } else {
                say(id, State::Problem("Not deleted".into(), "The screenshot file couldn't be moved to the Recycle Bin.".into()));
            }
        }
        Act::View => {
            if let Some(f) = file_of(&s) {
                sys::open(&f.to_string_lossy());
            }
        }
        Act::Drag => {
            if let Some(f) = file_of(&s) {
                // With the smooth look the picture hangs on the pointer.
                let ours = popup_of(id).filter(|(h, p)| p.borrow_mut().pick_up(*h));
                drag(&f, ours.is_some());
                if let Some((h, p)) = ours {
                    p.borrow_mut().let_go(h);
                }
            }
        }
        Act::Open => {
            if let Some(l) = APP.with_borrow(|a| a.links.get(&id).map(|d| d.0.link.clone())) {
                sys::open(&l);
            }
        }
        Act::CopyImage => {
            if clip::set_snip(&s.data, file_of(&s).as_deref(), None) {
                say(id, State::Note("Image copied".into(), "It replaced the link on your clipboard.".into()));
            } else {
                say(id, State::Problem("Image not copied".into(), BUSY.into()));
            }
        }
        Act::DeleteUpload => {
            if let Some((d, entry)) = APP.with_borrow_mut(|a| a.links.remove(&id)) {
                // Put the picture back, since the link is about to stop working.
                clip::set_snip(&s.data, file_of(&s).as_deref(), None);
                say(id, State::Note("Upload deleted".into(), "Your snip is back on the clipboard.".into()));
                take_down(&s, d, entry);
            }
        }
        Act::Time => {
            if let Some(entry) = APP.with_borrow(|a| a.links.get(&id).map(|d| d.1)) {
                choose_time(entry);
            }
        }
        Act::Cancel => {
            if let Some(c) = APP.with_borrow(|a| a.jobs.get(&id).cloned()) {
                c.store(true, Ordering::Relaxed);
            }
            close();
        }
        Act::Dismiss => close(),
    }
}

/// Drag the snip straight into another program.
fn drag(f: &Path, ours: bool) {
    unsafe {
        let go = || -> Result<()> {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(f), None)?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
            if ours {
                return crate::afloat::drag(&data);
            }
            SHDoDragDrop(None, &data, None, windows::Win32::System::Ole::DROPEFFECT_COPY).map(|_| ())
        };
        if let Err(e) = go() {
            crate::log(&format!("could not drag the snip: {e}"));
        }
    }
}

fn handle(e: Ev) {
    match e {
        Ev::Act(id, a) => act(id, a),
        Ev::Progress(id, k) => {
            if let Some((h, p)) = popup_of(id) {
                p.borrow_mut().progress(h, k);
            }
        }
        Ev::Fallback(id, s) => say(id, State::Uploading { to: s, k: 0.0 }),
        Ev::Uploaded(id, keep, r) => uploaded(id, keep, r),
        Ev::Reused(id, d, entry) => {
            let cancelled = APP.with_borrow_mut(|a| a.jobs.remove(&id)).is_some_and(|c| c.load(Ordering::Relaxed));
            if !cancelled {
                finish(id, d, entry);
            }
        }
        Ev::Edited(o) => edited(*o),
        Ev::Shot(o) => shot(*o),
        Ev::Times(entry) => choose_time(entry),
        Ev::Until(entry, e) => {
            history::set_until(entry, config::get().lifetime(e).map(|s| history::now() + s));
            alarm();
            refresh_panel();
            for (h, _) in APP.with_borrow(|a| a.popups.clone()) {
                win::redraw(h);
            }
        }
        Ev::Text(id, Ok(t)) => {
            if !clip::set_text(&t) {
                return say(id, State::Problem("Couldn't copy the text".into(), BUSY.into()));
            }
            let first: String = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(90).collect();
            say(id, State::Note("Text copied".into(), first));
        }
        Ev::Text(id, Err(e)) => say(id, State::Problem("Couldn't copy the text".into(), e)),
        Ev::Problem(id, title, e) => say(id, State::Problem(title.into(), e)),
        Ev::Deleted(entry, Ok(())) => {
            history::remove(entry);
            refresh_panel();
        }
        Ev::Deleted(entry, Err(e)) => {
            crate::log(&format!("could not delete an upload: {e}"));
            if let Some((h, p)) = APP.with_borrow(|a| a.panel.clone()) {
                p.borrow_mut().stuck = Some(entry);
                win::redraw(h);
            }
        }
        Ev::Snipped(png, seq, front, edited) => snipped(png, seq, front, edited),
        Ev::Retheme => retheme(),
        Ev::Helper(what) => sys::aside(move || {
            let failed = what.filter(|w| !helper::go(*w));
            post(Ev::HelperIs(helper::status(), failed));
        }),
        Ev::HelperIs(now, failed) => {
            if let Some((h, p)) = APP.with_borrow(|a| a.panel.clone()) {
                p.borrow_mut().helper_is(h, now, failed);
            }
        }
        Ev::Closed(h) => {
            let ids: Vec<u64> = APP.with_borrow_mut(|a| {
                a.popups.retain(|p| p.0.0 as isize != h);
                a.popups.iter().map(|p| p.1.borrow().snip.id).collect()
            });
            APP.with_borrow_mut(|a| a.links.retain(|id, _| ids.contains(id)));
            stack();
            unsafe { SetTimer(Some(main_hwnd()), T_TRIM, 2000, None) };
        }
        Ev::Config(c) => set_config(*c),
        Ev::Panel(p) => show_panel(p, false),
        Ev::PanelClosed => {
            APP.with_borrow_mut(|a| a.panel = None);
            unsafe { SetTimer(Some(main_hwnd()), T_TRIM, 1500, None) };
        }
        Ev::NewSnip => sys::new_snip(),
        Ev::UploadFile(p) => upload_file(&p),
        Ev::EditFile(p) => {
            if let Some(s) = open_file(&p) {
                open_editor(&s);
            }
        }
        Ev::EditClipboard => match clip::get_image().and_then(|png| make_snip(png, "png", "", "", None, false, true)) {
            Some(s) => open_editor(&s),
            None => show_panel(Page::Uploads, false),
        },
        Ev::PickFolder => {
            let c = config::get();
            if let Some(p) = sys::pick_folder(w!("Where should Hookshot keep pictures?"), &store::folder(&c)) {
                set_config(Config { folder: p.to_string_lossy().into(), ..(*config::get()).clone() });
                refresh_panel();
            }
        }
        Ev::OpenFolder => {
            let f = store::folder(&config::get());
            let _ = std::fs::create_dir_all(&f);
            sys::open(&f.to_string_lossy());
        }
        Ev::AddLanguage(tag) => {
            std::thread::spawn(move || post(Ev::Added(tag, sys::add_language(tag))));
        }
        Ev::Added(tag, ok) => {
            if let Some((h, p)) = APP.with_borrow(|a| a.panel.clone()) {
                p.borrow_mut().language_added(tag, ok);
                win::redraw(h);
            }
        }
        Ev::UploadClipboard => {
            let snip = clip::get_image().and_then(|png| make_snip(png, "png", "", "", None, false, true));
            match snip {
                Some(s) => {
                    show_popup(&s, State::Ask);
                    start_upload(&s, None, None);
                }
                None => show_panel(Page::Uploads, false),
            }
        }
        Ev::PickFile => {
            let kinds = [(w!("Pictures"), w!("*.png;*.jpg;*.jpeg;*.gif;*.webp;*.bmp"))];
            if let Some(p) = sys::pick_file(w!("Upload a picture"), None, &kinds) {
                upload_file(&p);
            }
        }
        Ev::Sample => sample(),
        Ev::Pause(minutes) => {
            unsafe {
                let _ = KillTimer(Some(main_hwnd()), T_PAUSE);
                if let Some(n) = minutes.filter(|n| *n > 0) {
                    SetTimer(Some(main_hwnd()), T_PAUSE, n as u32 * 60_000, None);
                }
            }
            APP.with_borrow_mut(|a| {
                a.paused = minutes.is_some();
                let c = config::get();
                a.keys.sync(&c, a.paused);
                a.tip();
            });
        }
        Ev::Forget(id) => forget(id),
        Ev::CheckUpdate => check_update(),
        Ev::Update(r) => {
            let panel = APP.with_borrow_mut(|a| {
                a.updating = false;
                if let Ok(v) = &r {
                    a.update = v.clone();
                }
                a.panel.clone()
            });
            if let Some((h, p)) = panel {
                let mut p = p.borrow_mut();
                p.notice = match &r {
                    Ok(Some(v)) => format!("{v} is available."),
                    Ok(None) => "You have the newest version.".into(),
                    Err(e) => format!("Couldn't check: {e}"),
                };
                p.update = r.ok().flatten();
                win::redraw(h);
            }
        }
        Ev::OpenReleases => sys::open(RELEASES),
        Ev::Export => {
            let kinds = [(w!("Hookshot settings"), w!("*.json"))];
            if let Some(p) = sys::pick_file(w!("Save settings"), Some("Hookshot settings.json"), &kinds) {
                let json = serde_json::to_string_pretty(&*config::get()).unwrap_or_default();
                if let Err(e) = std::fs::write(p, json) {
                    crate::log(&format!("export failed: {e}"));
                    tell("Hookshot couldn't save the settings there. Try another folder.");
                }
            }
        }
        Ev::Import => {
            let kinds = [(w!("Hookshot settings"), w!("*.json"))];
            if let Some(p) = sys::pick_file(w!("Load settings"), None, &kinds) {
                match std::fs::read_to_string(p).map_err(|e| e.to_string()).and_then(|t| config::parse(&t)) {
                    Ok(c) => set_config(Config { welcomed: true, was_muted: config::get().was_muted, ..c }),
                    Err(e) => {
                        crate::log(&format!("import failed: {e}"));
                        tell("That file doesn't hold Hookshot settings, so nothing was changed.");
                    }
                }
            }
        }
        Ev::Quit => unsafe { PostQuitMessage(0) },
    }
}

/// A drawn picture for trying out the popup, so no real screenshot is needed.
fn sample() {
    let (w, h) = (640u32, 400u32);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let hill = (y as f32) > 260.0 + 40.0 * (x as f32 / 90.0).sin() + 25.0 * (x as f32 / 37.0).cos();
            let sun = (x as f32 - 470.0).hypot(y as f32 - 120.0) < 46.0;
            let k = y as f32 / h as f32;
            let c = match (hill, sun) {
                (true, _) => (52.0, 78.0, 84.0),
                (_, true) => (250.0, 214.0, 140.0),
                _ => (58.0 + 170.0 * k, 110.0 + 60.0 * k, 160.0 - 40.0 * k),
            };
            data.extend_from_slice(&[c.2 as u8, c.1 as u8, c.0 as u8, 255]);
        }
    }
    if let Ok(png) = gfx::encode_png(&gfx::Pixels { w, h, data })
        && let Some(s) = make_snip(png, "png", "", "", None, false, false)
    {
        show_popup(&s, State::Ask);
    }
}

impl App {
    fn icon(&self) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: main_hwnd(),
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            ..Default::default()
        };
        unsafe {
            let size = GetSystemMetrics(SM_CXSMICON);
            d.hIcon = LoadImageW(Some(win::instance()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_SHARED)
                .map(|h| HICON(h.0))
                .unwrap_or_default();
        }
        let tip = if self.paused { "Hookshot (paused)" } else { "Hookshot" };
        for (a, b) in d.szTip.iter_mut().zip(tip.encode_utf16()) {
            *a = b;
        }
        d
    }
    fn tip(&self) {
        if self.tray {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &self.icon());
            }
        }
    }
    fn sync_tray(&mut self, c: &Config) {
        if c.tray == self.tray {
            return;
        }
        if !c.tray {
            return self.remove_tray();
        }
        let mut d = self.icon();
        unsafe {
            self.tray = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }
    fn remove_tray(&mut self) {
        if std::mem::take(&mut self.tray) {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.icon());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_snip_without_an_owner_still_counts() {
        let s = |n| Some(Duration::from_secs(n));
        assert!(from_snipping_tool("SnippingTool.exe", None));
        assert!(from_snipping_tool("", s(1)));
        assert!(!from_snipping_tool("", None) && !from_snipping_tool("", s(60)));
        assert!(!from_snipping_tool("mspaint.exe", s(1)));
    }
    #[test]
    fn versions() {
        assert!(newer("v1.10", "1.9.0") && newer("v2.0", "1.9.0"));
        assert!(!newer("v1.0", "1.0.0") && !newer("v0.9", "1.0.0") && !newer("nightly", "1.0.0") && !newer("", "1.0.0"));
    }
}
