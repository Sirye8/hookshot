//! The main window: past uploads and every setting.
use crate::{
    app::{Ev, post},
    config::{self, *},
    gfx::*,
    helper, history, motion, smooth, store,
    theme::{self, ACCENTS, Morph, Theme},
    ui::*,
    upload, win,
    win::{Next, View},
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::{Direct2D::ID2D1Bitmap1, Gdi::*},
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
        WindowsAndMessaging::*,
    },
};
use windows::core::w;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Uploads,
    Capture,
    Popup,
    Editor,
    Files,
    Text,
    Look,
    Service,
    Keys,
    Apps,
    General,
}
const PAGES: &[(Page, char, &str)] = &[
    (Page::Uploads, glyph::HISTORY, "Uploads"),
    (Page::Capture, glyph::CROP, "Capture"),
    (Page::Popup, glyph::CHAT, "Popup"),
    (Page::Editor, glyph::EDIT, "Editor"),
    (Page::Files, glyph::FOLDER, "Files"),
    (Page::Text, glyph::GLOBE, "Text and translation"),
    (Page::Look, glyph::BRUSH, "Appearance"),
    (Page::Service, glyph::CLOUD, "Uploading"),
    (Page::Keys, glyph::KEYS, "Shortcuts"),
    (Page::Apps, glyph::APPS, "App rules"),
    (Page::General, glyph::GEAR, "General"),
];

pub struct Panel {
    page: Page,
    surface: Option<Surface>,
    theme: Theme,
    morph: Option<Morph>,
    /// The page to show once the old one has faded, and since when either of them moves.
    next: Option<Page>,
    turned: Option<Instant>,
    /// When the options of the other look came in.
    unfold: Option<Instant>,
    mem: Mem,
    input: Input,
    thumbs: HashMap<u64, Option<ID2D1Bitmap1>>,
    /// Waiting for a second click before something that can't be undone.
    sure: Option<u64>,
    copied: Option<u64>,
    /// An upload that couldn't be deleted online.
    pub stuck: Option<u64>,
    running: Vec<String>,
    add: [usize; 2],
    pub notice: String,
    pub update: Option<String>,
    pub taken: Vec<crate::hotkeys::Key>,
    helper: Option<helper::Status>,
    /// Typefaces to pick from, listed once they are needed.
    fonts: Vec<String>,
    helper_failed: Option<helper::Do>,
    helper_busy: bool,
    new_user: bool,
    find: String,
    langs: Vec<(String, String)>,
    lang_pick: usize,
    lang_note: String,
    adding: Option<&'static str>,
}

const SIDE: f32 = 212.0;

pub fn open(page: Page, new_user: bool) -> windows::core::Result<(HWND, Rc<RefCell<Panel>>)> {
    let c = config::get();
    let theme = Theme::resolve(&c, None);
    let p = Rc::new(RefCell::new(Panel {
        page,
        surface: None,
        theme,
        morph: None,
        next: None,
        turned: None,
        unfold: None,
        mem: Mem::default(),
        input: Input::default(),
        thumbs: HashMap::new(),
        sure: None,
        copied: None,
        stuck: None,
        running: crate::sys::running_apps(),
        add: [0, 0],
        notice: String::new(),
        update: None,
        taken: vec![],
        helper: None,
        fonts: vec![],
        helper_failed: None,
        helper_busy: false,
        new_user,
        find: String::new(),
        langs: crate::ocr::languages(),
        lang_pick: 0,
        lang_note: String::new(),
        adding: None,
    }));
    let (info, k) = win::monitor_info(unsafe { MonitorFromPoint(win::cursor(), MONITOR_DEFAULTTONEAREST) });
    let a = info.rcWork;
    let (w, h) = (((980.0 * k) as i32).min(a.right - a.left), ((700.0 * k) as i32).min(a.bottom - a.top));
    let (x, y) = ((a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2);
    let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
    let hwnd = win::create(p.clone(), w!("Hookshot"), WINDOW_EX_STYLE(0), WS_OVERLAPPEDWINDOW, rect)?;
    win::dress(hwnd, &theme, c.corners, false);
    unsafe {
        DragAcceptFiles(hwnd, true);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    win::redraw(hwnd);
    post(Ev::Helper(None));
    Ok((hwnd, p))
}

/// Lays settings out as groups of rows.
struct Form<'u, 'a> {
    ui: &'u mut Ui<'a>,
    x: f32,
    w: f32,
    y: f32,
    view: R,
    /// Drawn only once something in it shows up, because a search can leave it empty.
    title: String,
    page: &'static str,
    /// Words being searched for, in lower case. Empty on a normal page.
    find: Vec<String>,
    group: Option<(u64, f32)>,
    /// Explanation for the next row, shown when the mouse rests on it.
    help: Option<String>,
    rows: usize,
    found: usize,
    /// How far the page is scrolled. Rows remember their place on the page, not on the screen.
    down: f32,
    /// The row before is still coming in.
    sheet: bool,
}

/// Where controls go that a search filtered out. `Ui::act` ignores them there.
const AWAY: f32 = -9999.0;

impl<'u, 'a> Form<'u, 'a> {
    /// Where something that belongs at the current height is right now, and how visible.
    fn glide(&mut self, id: u64) -> (f32, f32) {
        let (y, seen) = self.ui.m.glide(id, self.y + self.down);
        (y - self.down, seen)
    }
    /// The row before is complete.
    fn lift(&mut self) {
        if std::mem::take(&mut self.sheet) {
            self.ui.s.unveil();
        }
    }
    fn end_group(&mut self) {
        self.lift();
        if let Some((id, y)) = self.group.take() {
            self.ui.set_height(id, self.y - y);
            self.y += 24.0;
        }
    }
    fn group(&mut self, title: &str) {
        self.end_group();
        self.title = title.into();
    }
    /// `cards`: every row brings a background of its own in the smooth look.
    fn open_group(&mut self, cards: bool) {
        if self.group.is_some() {
            return;
        }
        let title = match (self.find.is_empty(), self.title.is_empty()) {
            (true, _) => self.title.clone(),
            (_, true) => self.page.to_string(),
            _ => format!("{}  \u{203A}  {}", self.page, self.title),
        };
        let k = self.ui.t.k;
        if !title.is_empty() {
            let (y, seen) = self.glide(hash(&title) ^ (self.page.len() as u64) << 40);
            let at = r(self.x + 4.0 * k, y, self.w, 20.0);
            self.ui.s.text(&title, at, STRONG, self.ui.t.text.mix(self.ui.t.text2, k).fade(seen));
            self.y += 28.0;
        }
        let id = hash(&title) ^ (self.page.len() as u64) << 50 ^ self.x.to_bits() as u64;
        let (top, seen) = self.glide(id);
        let end = self.y + self.ui.height(id);
        let start = std::mem::replace(&mut self.y, end);
        let end = self.glide(id ^ 1).0;
        self.y = start;
        let a = r(self.x, top, self.w, (end - top).max(0.0));
        // One panel for all of them dissolves into a card for each.
        let whole = if cards { 1.0 - k } else { 1.0 } * seen;
        if whole > 0.0 {
            let rad = self.ui.t.rad(7.0, 16.0);
            self.ui.s.fill(a, rad, self.ui.t.panel.fade(whole));
            if k < 1.0 {
                self.ui.s.stroke(a, rad, self.ui.t.line.fade((1.0 - k) * seen), 1.0);
            }
        }
        (self.group, self.rows) = (Some((id, self.y)), 0);
    }
    /// Does the search want this row?
    fn wants(&mut self, text: &str) -> bool {
        let all = format!("{} {text}", self.title).to_lowercase();
        let yes = self.find.iter().all(|w| all.contains(w));
        self.found += yes as usize;
        yes
    }
    fn note(&mut self, text: &str) {
        if !self.find.is_empty() {
            return;
        }
        let h = self.ui.s.measure(text, BODY.wrap(), self.w).1;
        self.lift();
        let (y, seen) = self.glide(hash(text));
        self.ui.s.text(text, r(self.x, y, self.w, h), BODY.wrap(), self.ui.t.text2.fade(seen));
        self.y += h + 20.0;
    }
    /// Explains the next row in a tooltip.
    fn explain(&mut self, text: &str) -> &mut Self {
        self.help = Some(text.into());
        self
    }
    /// One setting. Returns the space for its control.
    fn row(&mut self, title: &str, about: &str, cw: f32) -> R {
        let help = self.help.take();
        if !self.wants(&format!("{title} {about} {}", help.as_deref().unwrap_or(""))) {
            return r(AWAY, AWAY, cw, 32.0);
        }
        self.lift();
        self.open_group(true);
        let id = hash(&self.key(title));
        let real = self.y;
        let (y, seen) = self.glide(id);
        self.y = y;
        if self.ui.t.k < 1.0 {
            let line = r(self.x + 16.0, self.y, self.w - 32.0, 1.0);
            if self.rows > 0 {
                self.ui.s.fill(line, 0.0, self.ui.t.line.fade(1.0 - self.ui.t.k));
            }
            self.rows += 1;
        }
        let tw = self.w - cw - 48.0;
        let tw = if help.is_some() { tw - 24.0 } else { tw };
        let (used, th) = self.ui.s.measure(title, BODY.wrap(), tw);
        let ah = if about.is_empty() { 0.0 } else { self.ui.s.measure(about, CAPTION.wrap(), tw).1 + 2.0 };
        let h = (th + ah + 24.0).max(52.0);
        let top = self.y + (h - th - ah) / 2.0;
        self.sheet = self.ui.sheet(r(self.x, self.y, self.w, h).inset(-4.0), seen);
        self.ui.m.leaves(id, title, about, r(self.x, self.y, self.w, h), 16.0);
        if self.ui.t.sm.is_some() {
            self.ui.s.fill(r(self.x, self.y, self.w, h), self.ui.t.rad(0.0, 14.0), self.ui.t.panel.fade(self.ui.t.k));
        }
        self.ui.s.text(title, r(self.x + 16.0, top, tw, th), BODY.wrap(), self.ui.t.text);
        if ah > 0.0 {
            self.ui.s.text(about, r(self.x + 16.0, top + th + 2.0, tw, ah), CAPTION.wrap(), self.ui.t.text2);
        }
        if let Some(help) = help {
            let key = self.key(title);
            let mark = r(self.x + 16.0 + used + 6.0, top + (th - 16.0) / 2.0, 16.0, 16.0);
            // With the keyboard, resting on the control does the same.
            let over = self.ui.over(r(self.x, self.y, tw + 40.0, h)) || self.ui.focused(hash(&key));
            self.ui.s.icon(glyph::HELP, mark, 13.0, if over { self.ui.t.text } else { self.ui.t.text2 });
            self.ui.tip(&format!("?{key}"), &help, mark, over);
        }
        let a = r(self.x + self.w - cw - 16.0, self.y + (h - 32.0) / 2.0, cw, 32.0);
        self.y = real + h + 6.0 * self.ui.t.k;
        a
    }
    /// After a control: keep it in view if the keyboard moved there.
    fn seen(&mut self, key: &str, a: R) {
        if a.x > AWAY && self.ui.focused(hash(key)) && !self.ui.m.busy {
            let v = self.view;
            self.ui.reveal(a, v);
        }
    }
    /// The same title can appear on two pages, and a search shows both.
    fn key(&self, title: &str) -> String {
        format!("{}/{}/{title}", self.page, self.title)
    }
    fn toggle(&mut self, title: &str, about: &str, v: &mut bool) -> bool {
        let (a, key) = (self.row(title, about, 44.0), self.key(title));
        let ch = self.ui.toggle(&key, v, a);
        self.seen(&key, a);
        ch
    }
    fn choice<T: Choice>(&mut self, title: &str, about: &str, v: &mut T) {
        let (labels, mut n) = (T::labels(), v.index());
        let wide = self.ui.segments_width(&labels);
        let (a, key) = (self.row(title, about, wide.map_or(210.0, |w| self.ui.t.between(210.0, w))), self.key(title));
        let new = match wide {
            Some(_) => self.ui.segments(&key, &labels, &mut n, a),
            None => self.ui.dropdown(&key, &labels, &mut n, a),
        };
        if new {
            *v = T::ITEMS[n].0;
        }
        self.seen(&key, a);
    }
    #[allow(clippy::too_many_arguments)]
    fn slider(&mut self, title: &str, about: &str, v: &mut f32, lo: f32, hi: f32, step: f32, label: String) {
        let (a, key) = (self.row(title, about, 260.0), self.key(title));
        self.ui.slider(&key, v, lo, hi, step, &label, a);
        self.seen(&key, a);
    }
    fn text(&mut self, title: &str, about: &str, hint: &str, secret: bool, v: &mut String) {
        let (a, key) = (self.row(title, about, 280.0), self.key(title));
        self.ui.field(&key, v, hint, secret, a);
        self.seen(&key, a);
    }
    /// A colour typed as six digits. Only a complete one counts.
    fn hex(&mut self, title: &str, about: &str, v: &mut u32) {
        let (a, key) = (self.row(title, about, 160.0), self.key(title));
        let rad = self.ui.t.rad(5.0, 14.0);
        self.ui.s.fill(r(a.x, a.y, 32.0, 32.0), rad, Rgba::hex(*v));
        self.ui.s.stroke(r(a.x, a.y, 32.0, 32.0), rad, self.ui.t.edge, 1.0);
        let mut text = self.ui.draft(&key, &format!("{v:06X}"));
        if self.ui.field(&key, &mut text, "3B82C4", false, r(a.x + 40.0, a.y, a.w - 40.0, a.h)) {
            let n = text.trim_start_matches('#');
            if n.len() == 6 && let Ok(n) = u32::from_str_radix(n, 16) {
                *v = n;
            }
            self.ui.keep_draft(text);
        }
        self.seen(&key, a);
    }
    fn button(&mut self, title: &str, about: &str, label: &str, kind: Kind) -> bool {
        let w = self.ui.s.measure(label, BODY, 400.0).0 + 32.0;
        let a = self.row(title, about, w);
        let hit = self.ui.button(&format!("{title}{label}"), label, a, kind);
        self.seen(&format!("{title}{label}"), a);
        hit
    }
}

impl Panel {
    fn capture(&mut self, f: &mut Form, c: &mut Config) {
        f.group("Snips");
        f.toggle("Catch Snipping Tool snips", "Win + Shift + S, PrtSc and the Snipping Tool app.", &mut c.snips);
        f.toggle("Catch full-screen screenshots", "Win + PrtSc.", &mut c.winprtsc);
        f.toggle("Offer edited snips again", "When you draw on a snip in Snipping Tool, the popup switches to the new version.", &mut c.edits);
        f.toggle(
            "Paste as a file too",
            "Snips paste as a picture in chats and as a file in folders. Works even when uploading is off.",
            &mut c.paste_file,
        );
        let v = if c.min_size < 1.0 { "Off".into() } else { format!("{:.0} px", c.min_size) };
        f.slider("Ignore tiny snips", "No popup when the shorter side is below this. They still get copied.", &mut c.min_size, 0.0, 200.0, 10.0, v);
        f.group("Snipping Tool's notification");
        f.toggle(
            "Use Hookshot instead",
            "Turns off Snipping Tool's own notification in Windows, so only Hookshot's popup shows. Turning this off, or uninstalling Hookshot, brings it back.",
            &mut c.mute_native,
        );
        f.group("PrtSc key");
        f.toggle(
            "Open the snipping overlay with PrtSc",
            "Does the same as Win + Shift + S, including in older programs.",
            &mut c.prtsc,
        );
        if c.prtsc {
            f.toggle("Leave it alone in fullscreen apps", "Games and fullscreen video get the key instead.", &mut c.prtsc_skip_fullscreen);
        }
        f.group("PrtSc over administrator programs");
        self.helper_rows(f);
    }
    /// Windows hides key presses there from normal programs, so a small helper can listen instead.
    fn helper_rows(&mut self, f: &mut Form) {
        use helper::{Do, Status::*};
        let about = match (self.helper, self.helper_failed) {
            (None, _) => "Looking\u{2026}",
            (_, Some(Do::Install)) => "It wasn't installed. Windows needs your permission for that.",
            (_, Some(Do::Remove)) => "It wasn't removed. Windows needs your permission for that.",
            (_, Some(Do::Restart)) => "It didn't start. Installing it again usually helps.",
            (Some(Missing), _) => "Not installed. Windows handles PrtSc in Task Manager and similar programs, and that doesn't work on every PC. Win + Shift + S always does.",
            (Some(NoAdmin), _) => "Needs a Windows account that is an administrator. Win + Shift + S works without it.",
            (Some(Running), _) => "Running. PrtSc works over administrator programs too.",
            (Some(Stopped), _) => "Installed, but not running.",
            (Some(Old), _) => "Works, but comes from another version of Hookshot.",
        };
        f.explain("A tiny copy of Hookshot in Program Files that runs as administrator. It only listens for PrtSc while such a program is in front, and only tells Hookshot that it was pressed. Windows asks for permission once.");
        let busy = self.helper_busy;
        let label = match self.helper {
            _ if busy => "Working\u{2026}",
            Some(Running) => "Restart",
            Some(Stopped) => "Start",
            Some(Old) => "Update",
            Some(Missing) => "Install",
            _ => "Check again",
        };
        let mut go = None;
        if f.button("PrtSc helper", about, label, Kind::Normal) && !busy {
            go = Some(match self.helper {
                Some(Running | Stopped) => Some(Do::Restart),
                Some(Old | Missing) => Some(Do::Install),
                _ => None,
            });
        }
        if matches!(self.helper, Some(Running | Stopped | Old)) && f.button("Remove the helper", "", "Remove", Kind::Danger) && !busy {
            go = Some(Some(Do::Remove));
        }
        if let Some(what) = go {
            self.helper_busy = true;
            post(Ev::Helper(what));
        }
    }
    pub fn helper_is(&mut self, h: HWND, now: helper::Status, failed: Option<helper::Do>) {
        (self.helper, self.helper_failed, self.helper_busy) = (Some(now), failed, false);
        win::redraw(h);
    }
    pub fn go(&mut self, h: HWND, p: Page) {
        if self.page != p && !self.theme.still && self.surface.is_some() {
            if self.next.is_none() {
                self.turned = Some(Instant::now());
            }
            self.next = Some(p);
        } else {
            self.next = None;
            self.turn(p);
        }
        win::redraw(h);
    }
    fn turn(&mut self, p: Page) {
        if self.page != p {
            self.page = p;
            self.find.clear();
            self.mem.forget();
            (self.sure, self.copied) = (None, None);
            self.running = crate::sys::running_apps();
        }
    }
    pub fn retheme(&mut self, h: HWND) {
        let c = config::get();
        let new = Theme::resolve(&c, None);
        if new.sm.is_some() != self.morph.as_ref().map_or(self.theme, |m| *m.goal()).sm.is_some() {
            self.unfold = Some(Instant::now());
        }
        self.morph = Morph::start(&self.theme, self.morph.take(), new);
        if self.morph.is_none() {
            self.theme = new;
            win::dress(h, &self.theme, c.corners, false);
        }
        win::redraw(h);
    }
    fn show(&mut self, p: Page, f: &mut Form, c: &mut Config) {
        match p {
            Page::Uploads => self.uploads(f, c),
            Page::Capture => self.capture(f, c),
            Page::Popup => popup(f, c),
            Page::Editor => editor(f, c),
            Page::Files => files(f, c),
            Page::Text => self.text(f, c),
            Page::Look => self.look(f, c),
            Page::Service => self.service(f, c),
            Page::Keys => self.keys(f, c),
            Page::Apps => self.apps(f, c),
            Page::General => self.general(f, c),
        }
    }
    /// The same two-click guard everywhere something is gone for good.
    fn confirm(&mut self, id: u64) -> bool {
        if self.sure == Some(id) || !config::get().confirm {
            self.sure = None;
            true
        } else {
            self.sure = Some(id);
            false
        }
    }
}

impl View for Panel {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
    fn recording(&self) -> bool {
        self.mem.recording()
    }
    fn message(&mut self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_GETMINMAXINFO => {
                let k = win::dpi(h);
                unsafe { (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (760.0 * k) as i32, y: (520.0 * k) as i32 } };
                Some(LRESULT(0))
            }
            WM_DROPFILES => {
                let d = HDROP(w.0 as _);
                unsafe {
                    for i in 0..DragQueryFileW(d, u32::MAX, None).min(10) {
                        let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                        let n = DragQueryFileW(d, i, Some(&mut b)) as usize;
                        post(Ev::UploadFile(String::from_utf16_lossy(&b[..n]).into()));
                    }
                    DragFinish(d);
                }
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                post(Ev::PanelClosed);
                None
            }
            _ => None,
        }
    }

    fn frame(&mut self, h: HWND) -> Next {
        if !self.mem.wants_escape() && self.input.take(VK_ESCAPE) {
            if self.find.is_empty() {
                return Next::Close;
            }
            self.find.clear();
            self.mem.scroll = 0.0;
        }
        if let Some(n) = self.input.keys.iter().position(|k| k.0 == VK_F.0 && k.1) {
            self.input.keys.remove(n);
            (self.mem.focus, self.mem.keyboard) = (hash("find"), true);
        }
        let (pw, ph) = win::client_px(h);
        let k = win::dpi(h);
        let ok = match &mut self.surface {
            Some(s) => s.resize(pw, ph, k),
            none => Surface::new(h, pw, ph, k).map(|s| *none = Some(s)),
        };
        if let Err(e) = ok {
            crate::log(&format!("settings window could not draw: {e}"));
            return Next::Close;
        }
        let morphing = theme::change(&mut self.theme, &mut self.morph, h);
        if !morphing {
            self.unfold = None;
        }
        // One page fades before the next one comes in.
        let pace = self.theme.sm.map_or(1.0, |x| x.speed);
        let mut shown = 1.0;
        if let Some(t) = self.turned {
            let t = t.elapsed().as_secs_f32() * pace;
            match self.next {
                Some(_) if t < motion::CONTENT_OUT => shown = 1.0 - t / motion::CONTENT_OUT,
                Some(p) => {
                    (self.next, self.turned, shown) = (None, Some(Instant::now()), 0.0);
                    self.turn(p);
                }
                None if t < motion::CONTENT_IN => shown = motion::ease(t / motion::CONTENT_IN),
                None => self.turned = None,
            }
        }
        // Moved out so the page code can borrow the rest of the panel.
        let s = self.surface.take().unwrap();
        let (mut mem, mut input) = (std::mem::take(&mut self.mem), std::mem::take(&mut self.input));
        let t = self.theme;
        let (w, ht) = s.size();
        s.begin();
        if t.sm.is_some() {
            t.cover(&s, r(0.0, 0.0, w, ht));
        }
        // What is left of the usual look.
        let usual = 1.0 - t.k;
        if usual > 0.0 {
            let clear = |c: Rgba| if t.material == Material::Solid { c } else { c.alpha(t.opacity) };
            s.fill(r(0.0, 0.0, SIDE, ht), 0.0, clear(t.side).fade(usual));
            // Text needs a calm background, so the page itself lets less through.
            let page = clear(t.bg);
            s.fill(r(SIDE, 0.0, w - SIDE, ht), 0.0, page.alpha(page.3.max(0.5 + page.3 / 2.0)).fade(usual));
            if t.material == Material::Solid {
                s.fill(r(SIDE, 0.0, 1.0, ht), 0.0, t.line.fade(usual));
            }
        }

        let mut c = (*config::get()).clone();
        let mut ui = Ui::new(&s, &t, &mut mem, &mut input);
        let mut to = None;
        if ui.field("find", &mut self.find, "Find a setting", false, r(12.0, 12.0, SIDE - 24.0, 32.0)) {
            ui.m.scroll = 0.0;
        }
        let searching = !self.find.trim().is_empty();
        for (n, (p, icon, label)) in PAGES.iter().enumerate() {
            let gap = if n > 0 { 8.0 } else { 0.0 };
            if ui.nav(label, *icon, label, self.next.unwrap_or(self.page) == *p && !searching, r(8.0, 54.0 + gap + n as f32 * 37.0, SIDE - 16.0, 35.0)) {
                to = Some(*p);
            }
        }
        let k = ui.m.ramp(hash("updateseen"), self.update.is_some() as u8 as f32, motion::CONTENT_IN);
        if let Some(v) = &self.update {
            let a = r(16.0, ht - 48.0 + 8.0 * (1.0 - k), SIDE - 32.0, 32.0);
            let sheet = ui.sheet(a, k);
            if ui.button("update", &format!("Get {v}"), a, Kind::Primary) {
                post(Ev::OpenReleases);
            }
            if sheet {
                s.unveil();
            }
        }

        let view = r(SIDE, 0.0, w - SIDE, ht);
        let total = hash("total") ^ if searching { 99 << 8 } else { (self.page as u64) << 8 };
        let old = ui.height(total);
        let y = ui.scroll(view, old);
        s.clip(view);
        // Rows fade out where the page goes on.
        let deep = |hidden: f32| if t.sm.is_some() { hidden.clamp(0.0, 26.0) * t.k } else { 0.0 };
        let soft = (deep(y), deep(old - ht - y));
        let sheet = shown < 1.0 || soft != (0.0, 0.0);
        if sheet {
            s.soft(view, shown, false, soft);
        }
        ui.live = r(view.x, view.y, view.w - 12.0, view.h);
        let cw = (view.w - 64.0).min(720.0);
        let x = view.x + ((view.w - cw) / 2.0).min(48.0).floor();
        let mut f = Form { ui: &mut ui, x, w: cw, y: 24.0 - y, view, title: String::new(), page: "", find: vec![], group: None, help: None, rows: 0, found: 0, down: y, sheet: false };
        let name = PAGES.iter().find(|p| p.0 == self.page).unwrap().2;
        ui_flow(f.ui, searching, self.page, cw, self.new_user);
        // Without glass a new page also rises a little.
        if self.next.is_none() {
            f.y += (1.0 - t.k) * (1.0 - shown) * 10.0;
            f.down -= (1.0 - t.k) * (1.0 - shown) * 10.0;
        }
        let title = match () {
            _ if searching => "Search results",
            _ if self.new_user && self.page == Page::General => "Welcome",
            _ => name,
        };
        s.text(title, r(x, f.y, cw, 34.0), TITLE, t.text);
        f.y += 50.0;
        if searching {
            f.find = self.find.to_lowercase().split_whitespace().map(String::from).collect();
            for (p, _, name) in &PAGES[1..] {
                f.end_group();
                (f.page, f.title) = (*name, String::new());
                self.show(*p, &mut f, &mut c);
            }
            if f.found == 0 {
                f.find.clear();
                f.note("No setting matches that. Try a shorter word, such as \u{201C}sound\u{201D} or \u{201C}link\u{201D}.");
            }
        } else {
            f.page = name;
            let id = hash("resetpage");
            let some = self.page != Page::Uploads && reset(&c, self.page) != c;
            let k = f.ui.m.ramp(id ^ (self.page as u64 + 1) << 48, some as u8 as f32, motion::POPOVER);
            if k > 0.0 {
                let label = if self.sure == Some(id) { "Really reset?" } else { "Reset this page" };
                let (a, blocked) = (r(x + cw - 132.0, f.y - 48.0, 132.0, 32.0), f.ui.blocked);
                f.ui.blocked |= !some;
                let sheet = f.ui.sheet(a, k);
                if f.ui.button("resetpage", label, a, Kind::Normal) && some && self.confirm(id) {
                    c = reset(&c, self.page);
                }
                if sheet {
                    s.unveil();
                }
                f.ui.blocked = blocked;
            }
            self.show(self.page, &mut f, &mut c);
        }
        f.end_group();
        // While one look turns into the other the old options fade as a whole.
        f.ui.leave_rows(y, !morphing || self.unfold.is_none());
        let bottom = f.y + y + 8.0;
        ui.set_height(total, bottom);
        if sheet {
            s.unveil();
        }
        s.unclip();
        ui.live = r(0.0, 0.0, w, ht);
        ui.finish();
        let drawn = s.end();
        let (busy, wake) = (mem.busy || morphing || self.turned.is_some() || self.unfold.is_some(), mem.wake);
        (self.mem, self.input, self.surface) = (mem, input, Some(s));
        if let Err(e) = drawn {
            crate::log(&format!("settings window lost its surface: {e}"));
            self.surface = None;
            self.thumbs.clear();
            return Next::Now;
        }
        if c != *config::get() {
            post(Ev::Config(Box::new(c)));
        }
        if let Some(p) = to {
            self.find.clear();
            self.go(h, p);
        }
        if busy { Next::Now } else { wake.map_or(Next::Idle, Next::After) }
    }
}

/// Rows move when others come or go, but not when it's another page or the window has another width.
fn ui_flow(ui: &mut Ui, searching: bool, page: Page, width: f32, new_user: bool) {
    let what = if searching { 99 } else { page as u64 };
    ui.m.flow(1 + what + ((new_user as u64) << 8) + ((width.to_bits() as u64) << 16));
}

/// Motion that smooth has no switch for.
fn only_here(f: &mut Form, c: &mut Config, springy: bool) {
    f.group("Popup");
    if springy {
        f.toggle("Fly the snip into the popup", "The picture travels from the pointer to its place.", &mut c.sm_flight);
    }
    f.toggle("Move under the pointer", "The popup rises a little when you point at it and gives way when you press it.", &mut c.sm_react);
}

/// Settings that belong to each page, for "Reset this page". A test makes sure none is forgotten.
fn keys_of(p: Page) -> &'static [&'static str] {
    match p {
        Page::Uploads => &[],
        Page::Capture => &["snips", "winprtsc", "edits", "paste_file", "min_size", "prtsc", "prtsc_skip_fullscreen", "mute_native"],
        Page::Popup => &[
            "popup", "layout", "position", "margin_x", "margin_y", "monitor", "scale", "delay", "seconds", "done_seconds", "fail_seconds",
            "hover_pause", "countdown", "show_info", "click", "drag", "btn_edit", "btn_text", "btn_translate", "btn_pin", "btn_folder",
            "btn_delete", "done_open", "done_image", "done_time", "done_delete", "motion", "magnet", "speed", "sound", "sound_snip", "sound_done",
            "volume", "max_stack", "hide_fullscreen", "hide_from_capture",
        ],
        Page::Editor => &[
            "editor", "ed_auto", "ed_offer", "ed_tool", "ed_remember", "ed_color", "ed_custom", "ed_size", "ed_smooth", "ed_marker",
            "ed_fill", "ed_label", "ed_step", "ed_blur", "ed_cell", "ed_zoom", "ed_wheel", "ed_max", "ed_keys",
        ],
        Page::Files => &[
            "after_edit", "backup", "folder_on", "folder", "save_snips", "save_edited", "save_uploaded", "save_translated", "sort",
            "file_name", "file_format", "jpeg_quality", "temp_days",
        ],
        Page::Text => &[
            "text_action", "text_breaks", "text_marks", "text_all", "text_on_select", "text_close", "ocr_lang", "translator",
            "translate_to", "translate_auto", "deepl_key", "cover", "cover_size",
        ],
        Page::Look => &[
            "smooth", "sm_follow", "sm_theme", "sm_glass", "sm_tint", "sm_shadows", "sm_corners", "sm_border", "sm_saving", "sm_accent",
            "sm_color", "sm_font", "sm_anim", "sm_style", "sm_speed", "sm_marquee", "sm_album", "sm_magnify", "sm_growth", "sm_hop",
            "sm_edge_glow", "sm_flight", "sm_react", "theme", "accent_mode", "accent", "material", "opacity", "corners",
        ],
        Page::Service => &[
            "uploads", "service", "fallback", "retries", "domain", "long_links", "add_ext", "litter_time", "litter_long", "tmp_time",
            "catbox_hash", "catbox_album", "imgbb_key", "imgbb_link", "custom_url", "custom_field", "custom_extra", "custom_header", "custom_link", "custom_delete",
            "after", "format", "check_link", "open_after", "expire", "expire_n", "expire_unit", "hide_name", "strip_exif", "shrink",
            "up_format", "up_quality", "reuse", "history", "history_max", "thumbs",
        ],
        Page::Keys => &[
            "key_snip", "key_edit", "key_text", "key_translate", "key_pin", "key_again", "key_upload", "key_dismiss", "key_pause",
            "key_settings",
        ],
        Page::Apps => &["default_action", "rules", "prtsc_exclude"],
        Page::General => &[
            "autostart", "tray", "tray_click", "explorer_menu", "confirm", "updates", "update_every",
        ],
    }
}
/// The settings with one page back at its defaults.
fn reset(c: &Config, p: Page) -> Config {
    let go = || -> serde_json::Result<Config> {
        let (mut now, def) = (serde_json::to_value(c)?, serde_json::to_value(Config::default())?);
        for k in keys_of(p) {
            now[*k] = def[*k].clone();
        }
        serde_json::from_value(now)
    };
    go().unwrap_or_else(|_| c.clone())
}

fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}
fn seconds(v: f32) -> String {
    format!("{v:.0} s")
}

fn popup(f: &mut Form, c: &mut Config) {
    f.group("");
    f.toggle("Show a popup for each snip", "When off, snips are still copied, saved and uploaded the way your settings say.", &mut c.popup);
    f.group("Layout");
    f.choice("Style", "", &mut c.layout);
    f.choice("Position", "", &mut c.position);
    if c.position != Position::Cursor {
        if !matches!(c.position, Position::BottomCenter | Position::TopCenter) {
            let v = format!("{:.0} px", c.margin_x);
            f.slider("Distance from the side", "", &mut c.margin_x, 0.0, 600.0, 4.0, v);
        }
        let v = format!("{:.0} px", c.margin_y);
        f.slider("Distance from the top or bottom", "", &mut c.margin_y, 0.0, 600.0, 4.0, v);
        f.explain("Which screen the popup appears on when you have more than one.").choice("Show on", "", &mut c.monitor);
    }
    let v = percent(c.scale);
    f.slider("Size", "", &mut c.scale, 0.7, 1.5, 0.05, v);
    f.toggle("Show size and file weight", "Such as 800 \u{D7} 600 and 120 KB.", &mut c.show_info);
    if f.button("Try it", "Shows the popup with a sample picture. Nothing is uploaded.", "Show popup", Kind::Normal) {
        post(Ev::Sample);
    }
    f.group("Timing");
    let v = format!("{:.1} s", c.delay);
    f.slider("Wait before showing up", "", &mut c.delay, 0.0, 3.0, 0.1, v);
    let v = seconds(c.seconds);
    f.slider("Wait for an answer", "Then it closes and your snip stays as it is.", &mut c.seconds, 2.0, 30.0, 1.0, v);
    let v = seconds(c.done_seconds);
    f.slider("Stay after uploading", "", &mut c.done_seconds, 2.0, 15.0, 1.0, v);
    let v = seconds(c.fail_seconds);
    f.slider("Stay after a problem", "", &mut c.fail_seconds, 3.0, 30.0, 1.0, v);
    f.toggle("Pause while the mouse is over it", "", &mut c.hover_pause);
    f.toggle("Show the time left", "A thin line along the bottom.", &mut c.countdown);
    f.group("Picture");
    f.choice("Clicking the picture", "", &mut c.click);
    f.choice("Dragging the picture", "Drag it out into a folder, a chat or another program, or swipe the popup away with it.", &mut c.drag);
    f.group("Buttons");
    f.toggle("Edit", "", &mut c.btn_edit);
    f.toggle("Copy text", "Reads the text in the picture, on this PC.", &mut c.btn_text);
    f.toggle("Translate", "Opens the text preview and translates right away.", &mut c.btn_translate);
    f.toggle("Pin on top", "Keeps the snip floating above other windows.", &mut c.btn_pin);
    f.toggle("Show in folder", "", &mut c.btn_folder);
    f.toggle("Delete screenshot", "Moves the file to the Recycle Bin.", &mut c.btn_delete);
    f.group("Buttons after uploading");
    f.toggle("Open the link", "", &mut c.done_open);
    f.toggle("Copy image again", "", &mut c.done_image);
    f.toggle("Choose when it's deleted", "", &mut c.done_time);
    f.toggle("Delete it online", "", &mut c.done_delete);
    f.group("Motion and sound");
    f.choice("Animation", "Magnetic pulls the popup out of the edge as a small drop that snaps to its full size.", &mut c.motion);
    if c.motion == Motion::Magnet {
        f.choice("Comes out of", "The edge of the screen it starts from. Nearest depends on where the popup is shown.", &mut c.magnet);
    }
    if c.motion != Motion::Off {
        let v = percent(c.speed);
        f.slider("Animation speed", "", &mut c.speed, 0.5, 2.0, 0.1, v);
    }
    f.toggle("Sound", "", &mut c.sound);
    if c.sound {
        f.toggle("When a snip arrives", "", &mut c.sound_snip);
        f.toggle("When the link is ready", "", &mut c.sound_done);
        let v = percent(c.volume);
        f.slider("Volume", "", &mut c.volume, 0.05, 1.0, 0.05, v);
        if f.button("Listen", "", "Play", Kind::Normal) {
            crate::sys::chime(true, c.volume);
        }
    }
    f.group("Behaviour");
    let mut n = c.max_stack as f32;
    f.slider("Popups at once", "", &mut n, 1.0, 5.0, 1.0, format!("{}", c.max_stack));
    c.max_stack = n as u32;
    f.toggle("Stay hidden over fullscreen apps", "", &mut c.hide_fullscreen);
    f.toggle("Keep the popup out of screenshots", "Also hides it from recordings and screen sharing.", &mut c.hide_from_capture);
}

fn editor(f: &mut Form, c: &mut Config) {
    f.group("");
    f.choice("Edit with", "Hookshot's own editor opens right away and never touches your original.", &mut c.editor);
    if c.editor != config::Editor::Hookshot {
        return;
    }
    f.group("Copying");
    f.toggle("Copy changes as I go", "Every change updates the picture on your clipboard.", &mut c.ed_auto);
    f.toggle("Offer the edited picture when I'm done", "Shows the popup again so you can upload it.", &mut c.ed_offer);
    f.group("Opening");
    f.choice("Start with", "", &mut c.ed_tool);
    f.choice("Show the picture at", "Also used by the text preview.", &mut c.ed_zoom);
    f.toggle("Open maximised", "", &mut c.ed_max);
    f.choice("Mouse wheel", "Ctrl + wheel always zooms.", &mut c.ed_wheel);
    f.group("Drawing");
    f.toggle("Remember colour and size", "The next edit starts with what you used last.", &mut c.ed_remember);
    let a = f.row("Colour", "", 8.0 * 32.0);
    for (n, (hex, name)) in crate::editor::COLORS.iter().enumerate() {
        if f.ui.swatch(&format!("ed{name}"), Rgba::hex(*hex), c.ed_color == *hex, r(a.x + n as f32 * 32.0, a.y, 32.0, 32.0)) {
            c.ed_color = *hex;
        }
    }
    f.hex("Extra colour", "Added to the editor's colours. Six-digit hex, such as 8E4EC6.", &mut c.ed_custom);
    let v = format!("{:.0} px", c.ed_size);
    f.slider("Line width", "", &mut c.ed_size, 1.0, 40.0, 1.0, v);
    f.toggle("Smooth pen lines", "Evens out a shaky hand.", &mut c.ed_smooth);
    let v = percent(c.ed_marker);
    f.slider("Highlighter strength", "", &mut c.ed_marker, 0.1, 0.8, 0.05, v);
    f.toggle("Fill boxes and circles", "", &mut c.ed_fill);
    f.toggle("Background behind text", "", &mut c.ed_label);
    let mut n = c.ed_step as f32;
    f.slider("First step number", "", &mut n, 0.0, 20.0, 1.0, format!("{}", c.ed_step));
    if n as u32 != c.ed_step.min(20) {
        c.ed_step = n as u32;
    }
    f.group("Hiding things");
    f.choice("Blur tool", "\u{201C}Cover\u{201D} is the safest for passwords and names.", &mut c.ed_blur);
    if c.ed_blur != BlurStyle::Solid {
        let v = format!("{:.0} px", c.ed_cell);
        f.slider("Blur strength", "", &mut c.ed_cell, 8.0, 60.0, 2.0, v);
    }
    f.group("Tool letters");
    for (n, (_, name, _)) in crate::editor::TOOLS.iter().enumerate() {
        let a = f.row(name, if n == 0 { "One letter each. Using a taken letter swaps the two." } else { "" }, 52.0);
        let mut keys: Vec<char> = c.ed_keys.chars().collect();
        let old = keys[n];
        let mut text = old.to_string();
        if f.ui.field(&format!("letter{n}"), &mut text, "", false, a)
            && let Some(new) = text.chars().map(|x| x.to_ascii_uppercase()).find(|x| x.is_ascii_uppercase() && *x != old)
        {
            if let Some(m) = keys.iter().position(|x| *x == new) {
                keys[m] = old;
            }
            keys[n] = new;
            c.ed_keys = keys.into_iter().collect();
        }
    }
}

fn files(f: &mut Form, c: &mut Config) {
    f.group("Screenshots folder");
    f.choice("After editing", "Windows saves each snip there. This decides what happens to that file when you finish an edit.", &mut c.after_edit);
    if c.after_edit == AfterEdit::Replace {
        f.toggle("Keep the original in the Recycle Bin", "", &mut c.backup);
    }
    f.group("Hookshot folder");
    f.toggle("Save pictures in a separate folder", "Your own copies, sorted the way you like.", &mut c.folder_on);
    if c.folder_on {
        let at = store::folder(c).to_string_lossy().into_owned();
        if f.button("Folder", &at, "Change", Kind::Normal) {
            post(Ev::PickFolder);
        }
        if f.button("Show the folder", "", "Open", Kind::Normal) {
            post(Ev::OpenFolder);
        }
        f.toggle("Every snip", "", &mut c.save_snips);
        f.toggle("Edited pictures", "When you finish an edit.", &mut c.save_edited);
        f.toggle("Uploaded pictures", "", &mut c.save_uploaded);
        f.toggle("Translated pictures", "With the translation drawn on them, as you see it in the preview.", &mut c.save_translated);
        f.choice("Sort into folders", "", &mut c.sort);
    }
    f.group("File names and format");
    let example = store::name(&c.file_name, store::Kind::Edited, "chrome.exe", 800, 600);
    let about = format!("You can use {{kind}}, {{date}}, {{time}}, {{app}} and {{size}}. Example: {example}");
    f.text("Name", &about, "{kind} {date} {time}", false, &mut c.file_name);
    f.choice("Save as", "", &mut c.file_format);
    let v = percent(c.jpeg_quality);
    f.slider("JPEG quality", "Also used when you save a picture as JPEG yourself.", &mut c.jpeg_quality, 0.3, 1.0, 0.05, v);
    f.group("Temporary files");
    let v = if c.temp_days < 1.5 { "1 day".into() } else { format!("{:.0} days", c.temp_days) };
    f.slider("Keep temporary copies", "Needed to paste a snip as a file. Cleaned up when Hookshot starts.", &mut c.temp_days, 1.0, 30.0, 1.0, v);
}

impl Panel {
    pub fn language_added(&mut self, tag: &str, ok: bool) {
        self.adding = None;
        self.langs = crate::ocr::languages();
        let name = crate::ocr::ADDONS.iter().find(|a| a.0 == tag).map_or(tag, |a| a.1);
        self.lang_note = if ok { format!("{name} is ready.") } else { format!("{name} wasn't added. Windows needs your permission and an internet connection for this.") };
    }

    fn text(&mut self, f: &mut Form, c: &mut Config) {
        f.group("Reading text");
        f.choice("The Copy text button", "", &mut c.text_action);
        f.choice("Lines", "How text is put together when you copy it.", &mut c.text_breaks);
        let a = f.row("Language", "Automatic tries every language below and keeps the best result.", 210.0);
        let names: Vec<String> = std::iter::once("Automatic".to_string()).chain(self.langs.iter().map(|l| l.1.clone())).collect();
        let mut n = self.langs.iter().position(|l| l.0 == c.ocr_lang).map_or(0, |n| n + 1);
        if f.ui.dropdown("ocrlang", &names, &mut n, a) {
            c.ocr_lang = if n == 0 { String::new() } else { self.langs[n - 1].0.clone() };
        }
        let have = self.langs.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join(", ");
        f.row("Languages Windows can read now", if have.is_empty() { "None yet." } else { &have }, 0.0);
        let root = |t: &str| if t.starts_with("zh") { t.to_lowercase().replace("zh-hans-cn", "zh-cn").replace("zh-hant-tw", "zh-tw") } else { t.split('-').next().unwrap_or(t).to_lowercase() };
        let left: Vec<&(&str, &str)> = crate::ocr::ADDONS.iter().filter(|a| !self.langs.iter().any(|l| root(&l.0) == root(a.0))).collect();
        if let Some(tag) = self.adding {
            let name = crate::ocr::ADDONS.iter().find(|a| a.0 == tag).map_or("", |a| a.1);
            f.row("Add a language", &format!("Windows is adding {name}. This can take a few minutes."), 0.0);
        } else if !left.is_empty() {
            let about = if self.lang_note.is_empty() { "A small free add-on from Microsoft. Windows asks for your permission." } else { &self.lang_note };
            let a = f.row("Add a language", about, 290.0);
            let names: Vec<String> = left.iter().map(|l| l.1.to_string()).collect();
            self.lang_pick = self.lang_pick.min(names.len() - 1);
            f.ui.dropdown("addlang", &names, &mut self.lang_pick, r(a.x, a.y, 210.0, a.h));
            if f.ui.button("addlanggo", "Add", r(a.right() - 70.0, a.y, 70.0, a.h), Kind::Normal) {
                let tag = left[self.lang_pick].0;
                self.adding = Some(tag);
                post(Ev::AddLanguage(tag));
            }
        }
        f.group("Text preview");
        f.toggle("Tint the text that was found", "", &mut c.text_marks);
        f.toggle("Select everything when it opens", "", &mut c.text_all);
        f.toggle("Copy as soon as I select", "", &mut c.text_on_select);
        f.toggle("Close after copying", "", &mut c.text_close);
        f.group("Translation");
        let about = match c.translator {
            Translator::Google => "Good with most languages. Uses Google's free web address, which has no guarantee it stays available.",
            Translator::MyMemory => "Free, with a daily limit. Slower with a lot of text.",
            Translator::DeepL => "Very natural results. Needs a key from a free DeepL API account.",
        };
        f.choice("Translate with", about, &mut c.translator);
        if c.translator == Translator::DeepL {
            f.text("DeepL key", "Stored encrypted on this PC.", "Paste your key", true, &mut c.deepl_key.0);
        }
        f.choice("Translate to", "You can change it in the preview too.", &mut c.translate_to);
        f.toggle("Translate by itself", "Sends the text as soon as the preview opens, unless it's already in your language.", &mut c.translate_auto);
        f.choice("Colours behind translated text", "", &mut c.cover);
        let v = percent(c.cover_size);
        f.slider("Size of translated text", "It still shrinks when there's no room.", &mut c.cover_size, 0.6, 1.5, 0.05, v);
        f.row("What is sent", "Only the text, and only to the service above. The picture stays on this PC.", 0.0);
    }

    fn look(&mut self, f: &mut Form, c: &mut Config) {
        f.group("Smooth look");
        f.explain("Glass, round shapes and springy motion after smooth, the open-source taskbar for Windows 11. It covers the popup, menus and every window. Your usual theme comes back when you turn this off.")
            .toggle("Use the smooth look", "", &mut c.smooth);
        // After a change the old options fade before the new ones come in.
        let to = self.morph.as_ref().map_or(self.theme, |m| *m.goal());
        let pace = to.sm.or(self.theme.sm).map_or(1.0, |x| x.speed);
        let t = self.unfold.filter(|_| self.morph.is_some()).map(|t| t.elapsed().as_secs_f32() * pace);
        let (old, shown) = match t {
            Some(t) if t < 0.16 => (true, 1.0 - t / 0.16),
            Some(t) => (false, motion::ease((t - 0.16) / 0.4)),
            None => (false, 1.0),
        };
        if shown == 1.0 && !old {
            self.unfold = None;
        }
        f.end_group();
        // The heading is there already.
        f.title.clear();
        let below = r(f.view.x, f.y, f.view.w, f.view.bottom() - f.y);
        let sheet = shown < 1.0 && below.h > 0.0;
        if sheet {
            f.ui.s.veil(below, shown);
        }
        // Nothing on its way out can be clicked.
        let blocked = f.ui.blocked;
        f.ui.blocked |= old;
        if to.sm.is_some() != old { self.smooth_look(f, c) } else { self.usual_look(f, c) }
        f.end_group();
        f.ui.blocked = blocked;
        if sheet {
            f.ui.s.unveil();
        }
    }
    fn usual_look(&mut self, f: &mut Form, c: &mut Config) {
        f.group("Theme");
        // Small previews say more than names.
        let (s, t) = (f.ui.s, *f.ui.t);
        let tile = ((f.w - 32.0 - 36.0) / 4.0).floor();
        let rows = ThemeId::ITEMS.len().div_ceil(4) as f32;
        if f.wants("Theme light dark oled black colours") {
            f.open_group(false);
            for (n, (id, name)) in ThemeId::ITEMS.iter().enumerate() {
                let a = r(f.x + 16.0 + (n % 4) as f32 * (tile + 12.0), f.y + 16.0 + (n / 4) as f32 * 98.0, tile, 66.0);
                let p = Theme::resolve(&Config { theme: *id, smooth: false, ..c.clone() }, None);
                let wid = hash(name);
                let hit = f.ui.act(wid, r(a.x, a.y, a.w, 88.0));
                s.fill(a, 6.0, p.bg);
                s.fill(r(a.x + 10.0, a.y + 12.0, a.w * 0.5, 6.0), 3.0, p.text.alpha(0.85));
                s.fill(r(a.x + 10.0, a.y + 24.0, a.w * 0.34, 5.0), 2.5, p.text2.alpha(0.7));
                s.fill(r(a.x + 10.0, a.y + 42.0, 34.0, 13.0), 3.5, p.accent);
                let on = c.theme == *id;
                let k = f.ui.m.ease(wid ^ 7, (on || hit.hover) as u8 as f32, 130.0);
                let chosen = f.ui.m.ease(wid ^ 8, on as u8 as f32, 130.0);
                s.stroke(a, 6.0, t.edge.mix(t.text2.mix(t.accent, chosen), k), 1.0 + chosen);
                f.ui.ring(wid, a, 6.0);
                s.text(name, r(a.x, a.bottom() + 3.0, a.w, 20.0), CAPTION.center(), t.text2.mix(t.text, chosen));
                if hit.clicked {
                    c.theme = *id;
                }
            }
            f.y += 16.0 + rows * 98.0;
        }
        f.group("Accent");
        f.choice("Accent colour", "\u{201C}Match the snip\u{201D} takes its colour from each picture.", &mut c.accent_mode);
        if c.accent_mode == AccentMode::Custom {
            let a = f.row("Colour", "", 9.0 * 32.0);
            for (n, (hex, name)) in ACCENTS.iter().enumerate() {
                if f.ui.swatch(name, Rgba::hex(*hex), c.accent == *hex, r(a.x + n as f32 * 32.0, a.y, 32.0, 32.0)) {
                    c.accent = *hex;
                }
            }
            f.hex("Your own colour", "Six-digit hex, such as 3B82C4.", &mut c.accent);
        }
        f.group("Window");
        if c.theme == ThemeId::Oled {
            f.row("Background", "OLED black is always solid, so the pixels stay off.", 0.0);
        } else {
            f.choice("Background", "Blur needs transparency effects turned on in Windows.", &mut c.material);
            if c.material != Material::Solid {
                let mut see = 1.0 - c.opacity;
                let v = percent(see);
                f.slider("Transparency", "", &mut see, 0.0, 0.8, 0.02, v);
                c.opacity = 1.0 - see;
            }
        }
        f.choice("Corners", "", &mut c.corners);
    }

    fn smooth_look(&mut self, f: &mut Form, c: &mut Config) {
        if smooth::found() {
            f.toggle("Match my smooth settings", "Uses what you set in smooth itself, and changes along with it. Hookshot only reads that file.", &mut c.sm_follow);
            if c.sm_follow {
                f.row("Everything else comes from smooth", "Turn this off to set colours, glass, corners and motion here.", 0.0);
                return only_here(f, c, true);
            }
        }
        f.group("Colours");
        f.choice("Theme", "", &mut c.sm_theme);
        f.choice("Accent", "Automatic takes it from your wallpaper.", &mut c.sm_accent);
        f.toggle("Colour from the picture", "The popup takes its accent from the snip it shows.", &mut c.sm_album);
        if c.sm_accent == SmAccent::Custom {
            let a = f.row("Colour", "", 9.0 * 32.0);
            for (n, (hex, name)) in smooth::ACCENTS.iter().enumerate() {
                if f.ui.swatch(name, Rgba::hex(*hex), c.sm_color == *hex, r(a.x + n as f32 * 32.0, a.y, 32.0, 32.0)) {
                    c.sm_color = *hex;
                }
            }
            f.hex("Your own colour", "Six-digit hex, such as 7AA2F7.", &mut c.sm_color);
        }
        f.group("Glass");
        f.explain("Live blurs whatever is behind. Wallpaper only shows your wallpaper and is easier on the battery. Solid has no glass at all.")
            .choice("Background", "", &mut c.sm_glass);
        if c.sm_glass != SmGlass::Solid {
            let v = percent(c.sm_tint);
            f.slider("Tint", "Higher is darker and easier to read.", &mut c.sm_tint, 0.3, 0.95, 0.01, v);
        }
        f.choice("Save power", "Uses the wallpaper instead of live glass, and calmer motion.", &mut c.sm_saving);
        f.group("Shape");
        let v = percent(c.sm_corners);
        f.slider("Round corners", "", &mut c.sm_corners, 0.0, 1.0, 0.05, v);
        let v = percent(c.sm_shadows);
        f.slider("Shadows", "", &mut c.sm_shadows, 0.0, 1.0, 0.05, v);
        f.choice("Border", "", &mut c.sm_border);
        f.group("Text");
        let (a, key) = (f.row("Typeface", "", 210.0), f.key("Typeface"));
        if self.fonts.is_empty() {
            self.fonts = std::iter::once("Like Windows".into()).chain(fonts()).collect();
        }
        let mut n = self.fonts.iter().position(|x| *x == c.sm_font).unwrap_or(0);
        if f.ui.dropdown(&key, &self.fonts, &mut n, a) {
            c.sm_font = if n == 0 { String::new() } else { self.fonts[n].clone() };
        }
        f.seen(&key, a);
        f.group("Motion");
        f.choice("Animations", "", &mut c.sm_anim);
        if c.sm_anim != SmAnim::Off {
            f.choice("Character", "", &mut c.sm_style);
            f.choice("Speed", "", &mut c.sm_speed);
            f.toggle("Scroll long titles", "Text that doesn't fit passes by instead of being cut off.", &mut c.sm_marquee);
            f.toggle("Glow at the screen edge", "A short light where the popup comes in.", &mut c.sm_edge_glow);
            f.group("Icons");
            f.toggle("Magnify icons", "They grow as the pointer comes near.", &mut c.sm_magnify);
            if c.sm_magnify {
                let v = percent(c.sm_growth);
                f.slider("How much they grow", "", &mut c.sm_growth, 1.1, 1.8, 0.05, v);
            }
            if c.sm_style == SmStyle::Springy {
                f.toggle("Let icons hop", "On a click, and when an upload is done.", &mut c.sm_hop);
            }
            only_here(f, c, c.sm_style == SmStyle::Springy);
        }
    }

    fn service(&mut self, f: &mut Form, c: &mut Config) {
        f.group("");
        f.toggle("Offer to upload", "When off, nothing can be uploaded from the popup. Copying, editing and reading text still work.", &mut c.uploads);
        f.group("Service");
        f.choice("Upload to", upload::info(c.service).about, &mut c.service);
        match c.service {
            Service::Kappalol => {
                f.explain("The web address your links start with. They all open the same picture, so pick the one you like.");
                let (a, key) = (f.row("Link domain", "", 210.0), f.key("Link domain"));
                let names: Vec<String> = DOMAINS.iter().map(|d| d.to_string()).collect();
                let mut n = DOMAINS.iter().position(|d| *d == c.domain).unwrap_or(0);
                if f.ui.dropdown(&key, &names, &mut n, a) {
                    c.domain = DOMAINS[n].into();
                }
                f.seen(&key, a);
                f.explain("Adds .png or .jpg to the end of the link. Some chats and forums only show the picture itself when the link ends that way.")
                    .toggle("Add the file type to the link", "", &mut c.add_ext);
                f.explain("Makes the link longer, with more random letters, so strangers can't find your picture by guessing.")
                    .toggle("Long links", "", &mut c.long_links);
            }
            Service::Litterbox => {
                f.explain("Litterbox deletes the picture by itself after this long. You can't delete it sooner.").choice("Keep for", "", &mut c.litter_time);
                f.explain("Uses 16 random letters in the link instead of 6, so strangers can't find your picture by guessing.")
                    .toggle("Long links", "", &mut c.litter_long);
            }
            Service::Tmpfiles => f
                .explain("tmpfiles.org deletes the picture by itself after this long. The link opens a page that shows the picture.")
                .choice("Keep for", "", &mut c.tmp_time),
            Service::Catbox => {
                f.explain("A code that connects uploads to your Catbox account, so you can delete them later. Find it on catbox.moe under Manage Account. Stored encrypted on this PC.")
                    .text("User hash", "Optional", "Not set", true, &mut c.catbox_hash.0);
                let about = "Uploads without an account can't be removed. Catbox charges for doing it by hand.";
                if c.catbox_hash.0.is_empty() {
                    f.row("These uploads are permanent", about, 0.0);
                } else {
                    f.explain("Puts every upload into one of your Catbox albums. Paste the album's link, or the code at the end of it. The album has to belong to your account.")
                        .text("Add to album", "Optional", "https://catbox.moe/c/...", false, &mut c.catbox_album);
                }
            }
            Service::Imgbb => {
                f.explain("A personal code that lets Hookshot upload to your ImgBB account. It's stored encrypted on this PC and only sent to ImgBB.")
                    .text("API key", "", "Paste your key", true, &mut c.imgbb_key.0);
                if f.button("Need a key?", "It's free with an ImgBB account.", "Open api.imgbb.com", Kind::Normal) {
                    crate::sys::open("https://api.imgbb.com/");
                }
                f.explain("What opens from the link: the full picture, a smaller version that loads faster, or ImgBB's page with the picture and its own buttons.")
                    .choice("The link opens", "", &mut c.imgbb_link);
            }
            Service::Custom => {
                f.explain("The web address of your server that takes uploads. Its instructions usually call it the request URL or endpoint.")
                    .text("Address", "", "https://example.com/upload", false, &mut c.custom_url);
                f.explain("The name your server expects the picture under. Often \u{201C}file\u{201D} or \u{201C}image\u{201D}.")
                    .text("File field", "", "file", false, &mut c.custom_field);
                f.explain("Anything else your server wants with each upload, written like album=snips&private=1.")
                    .text("Extra fields", "Optional", "key=value&key=value", false, &mut c.custom_extra);
                f.explain("For servers that need a login. Sent with each upload, and stored encrypted on this PC.")
                    .text("Header", "Optional", "Authorization: Bearer ...", true, &mut c.custom_header.0);
                f.explain("Where to find the link in the server's JSON answer, such as data.url. Leave it empty if the answer is only the link.")
                    .text("Where the link is", "", "link", false, &mut c.custom_link);
                f.explain("Where to find the link that deletes the picture, if your server sends one.")
                    .text("Where the delete link is", "Optional", "delete", false, &mut c.custom_delete);
            }
        }
        f.group("Your uploads");
        let name = match c.service {
            Service::Litterbox | Service::Catbox => "Sends the real file name with the picture. This service shows a random name instead, so others won't see it. Off sends \u{201C}image.png\u{201D}.",
            _ => "Others see the real file name, for example when they save the picture. It often holds the date and time of the snip. Off uploads it as \u{201C}image.png\u{201D}.",
        };
        let mut share = !c.hide_name;
        f.explain(name).toggle("Share the file's original name", "", &mut share);
        c.hide_name = !share;
        f.explain("Photos can hold details you don't see, like where they were taken, the camera and the editing program. This removes them from the upload. Your own file stays the same.")
            .toggle("Remove hidden photo data (Exif)", "", &mut c.strip_exif);
        f.explain("Uploading the same picture again gives you the link you already have instead of a second copy.").toggle("Reuse links", "", &mut c.reuse);
        f.explain("Keeps a list of your links so you can copy or delete them later. The list stays on this PC. Without it, Hookshot can't delete an upload later.")
            .toggle("Remember upload history", "", &mut c.history);
        if c.history {
            let mut n = c.history_max as f32;
            f.explain("When the list is full, the oldest link drops off it. The picture itself stays online.")
                .slider("Remember the last", "", &mut n, 10.0, 1000.0, 10.0, format!("{}", c.history_max));
            c.history_max = n as u32;
            f.explain("Shows a small picture next to each link in the list. The small pictures are stored on this PC.")
                .toggle("Show thumbnails in the list", "", &mut c.thumbs);
        }
        f.group("If something goes wrong");
        let v = match c.retries as u32 {
            0 => "Off".into(),
            1 => "Once".into(),
            n => format!("{n} times"),
        };
        f.slider("Try again", "When the connection drops or the service has a hiccup.", &mut c.retries, 0.0, 5.0, 1.0, v);
        f.choice("If it still fails", "Another service can step in. Your snip would then go there instead.", &mut c.fallback);
        f.toggle("Check each new link", "Opens it in the background and tells you if the picture doesn't show.", &mut c.check_link);
        f.group("After uploading");
        f.choice("Copy", "\u{201C}Link and image\u{201D} pastes whichever the other program prefers.", &mut c.after);
        f.choice("Link style", "", &mut c.format);
        f.toggle("Open the link in your browser", "", &mut c.open_after);
        f.group("Deleting by itself");
        let about = match c.service {
            Service::Imgbb => "ImgBB deletes it by itself.",
            Service::Litterbox | Service::Tmpfiles => "This service has its own time, under \u{201C}Keep for\u{201D}.",
            Service::Catbox if c.catbox_hash.0.is_empty() => "Catbox can only delete uploads made with your user hash.",
            Service::Custom => "Hookshot can't delete from a custom server. Use the server's own delete link instead.",
            _ => "Hookshot deletes it when the time is up, or at the next start if your PC was off.",
        };
        f.choice("Delete uploads", about, &mut c.expire);
        if c.expire == Expire::Custom {
            let v = format!("{:.0}", c.expire_n);
            f.slider("How many", "", &mut c.expire_n, 1.0, 90.0, 1.0, v);
            f.choice("Counted in", "", &mut c.expire_unit);
        }
        f.row("For one upload only", "Use the arrow next to Upload, or the clock on the finished popup and in your uploads.", 0.0);
        f.group("Size and format");
        f.choice("Shrink large pictures", "Only the upload. Your own file stays full size.", &mut c.shrink);
        f.choice("Upload format", "Applies to PNG pictures.", &mut c.up_format);
        if c.up_format != UpFormat::Original {
            let v = percent(c.up_quality);
            f.slider("Upload quality", "", &mut c.up_quality, 0.3, 1.0, 0.05, v);
        }
    }

    fn keys(&mut self, f: &mut Form, c: &mut Config) {
        use crate::hotkeys::Key;
        f.note("These work everywhere, whatever program is in front. Use Ctrl, Alt or Win with another key.");
        let last = "Uses the last snip, or the picture on your clipboard.";
        let list = |f: &mut Form, all: Vec<(Key, &str, &str, &mut Hotkey)>| {
            for (key, title, about, v) in all {
                let taken = self.taken.contains(&key);
                let a = f.row(title, if taken { "Another program already uses this shortcut." } else { about }, 250.0);
                f.ui.hotkey(title, v, a);
                f.seen(title, a);
            }
        };
        f.group("Snips");
        list(f, vec![
            (Key::Snip, "Take a snip", "", &mut c.key_snip),
            (Key::Upload, "Upload the snip", "Answers the popup, or uploads the last snip if it's gone.", &mut c.key_upload),
            (Key::Edit, "Edit the snip", last, &mut c.key_edit),
            (Key::Text, "Copy text from the snip", last, &mut c.key_text),
            (Key::Translate, "Translate the snip", last, &mut c.key_translate),
            (Key::Pin, "Pin the snip on top", last, &mut c.key_pin),
        ]);
        f.group("Hookshot");
        list(f, vec![
            (Key::Dismiss, "Close the popup", "", &mut c.key_dismiss),
            (Key::Again, "Show the last popup again", "", &mut c.key_again),
            (Key::Pause, "Pause or resume Hookshot", "", &mut c.key_pause),
            (Key::Settings, "Open this window", "", &mut c.key_settings),
        ]);
    }

    fn apps(&mut self, f: &mut Form, c: &mut Config) {
        f.group("When I take a snip");
        f.choice("Usually", "What happens unless the program in front has its own rule.", &mut c.default_action);
        f.group("Rules for single programs");
        let mut drop = None;
        for (n, rule) in c.rules.iter_mut().enumerate() {
            let a = f.row(&rule.app, "", 252.0);
            let mut i = rule.action.index();
            let key = format!("rule{}", rule.app);
            if f.ui.dropdown(&key, &Action::labels(), &mut i, r(a.x, a.y, 210.0, a.h)) {
                rule.action = Action::ITEMS[i].0;
            }
            if f.ui.icon_button(&format!("{key}x"), glyph::DELETE, r(a.right() - 34.0, a.y, 34.0, a.h), f.ui.t.text2).clicked {
                drop = Some(n);
            }
        }
        if let Some(n) = drop {
            c.rules.remove(n);
        }
        let rules = &mut c.rules;
        if let Some(app) = self.pick_app(f, 0, "Add a program", "Open programs are listed here.", |a| rules.iter().any(|r| r.app.eq_ignore_ascii_case(a))) {
            c.rules.push(Rule { app, action: Action::Ignore });
        }
        f.group("Programs that keep their own PrtSc key");
        let mut drop = None;
        for (n, app) in c.prtsc_exclude.iter().enumerate() {
            let a = f.row(app, "", 34.0);
            if f.ui.icon_button(&format!("keep{app}"), glyph::DELETE, a, f.ui.t.text2).clicked {
                drop = Some(n);
            }
        }
        if let Some(n) = drop {
            c.prtsc_exclude.remove(n);
        }
        let list = &c.prtsc_exclude;
        if let Some(app) = self.pick_app(f, 1, "Add a program ", "Useful for remote desktops and virtual machines.", |a| list.iter().any(|x| x.eq_ignore_ascii_case(a))) {
            c.prtsc_exclude.push(app);
        }
    }
    fn pick_app(&mut self, f: &mut Form, n: usize, title: &str, about: &str, used: impl Fn(&str) -> bool) -> Option<String> {
        let names: Vec<String> = self.running.iter().filter(|a| !used(a)).cloned().collect();
        if names.is_empty() {
            f.row(title, "Open the program first, then come back here.", 0.0);
            return None;
        }
        self.add[n] = self.add[n].min(names.len() - 1);
        let a = f.row(title, about, 290.0);
        f.ui.dropdown(&format!("{title}list"), &names, &mut self.add[n], r(a.x, a.y, 210.0, a.h));
        let hit = f.ui.button(&format!("{title}add"), "Add", r(a.right() - 70.0, a.y, 70.0, a.h), Kind::Normal);
        hit.then(|| names[self.add[n]].clone())
    }

    fn general(&mut self, f: &mut Form, c: &mut Config) {
        if self.new_user {
            f.note("Hookshot is running. Take a snip with PrtSc or Win + Shift + S and it asks whether to upload it, edit it or copy its text.");
            f.group("One thing to decide");
            f.toggle(
                "Use Hookshot instead of Snipping Tool's notification",
                "Windows shows its own notification after each snip, so you'd get two. This turns that one off. You can change it any time under Capture, and uninstalling Hookshot brings it back.",
                &mut c.mute_native,
            );
            if f.button("Ready", "Everything else has a sensible default.", "Take a snip", Kind::Primary) {
                post(Ev::NewSnip);
            }
        }
        f.group("Windows");
        f.toggle("Start with Windows", "Runs quietly in the background.", &mut c.autostart);
        f.toggle("Show the tray icon", "When it's hidden, open Hookshot again to get back here.", &mut c.tray);
        if c.tray {
            f.choice("Clicking the tray icon", "Right-click always shows the menu.", &mut c.tray_click);
        }
        f.toggle("Add to Explorer's right-click menu", "\u{201C}Upload with Hookshot\u{201D} and \u{201C}Edit with Hookshot\u{201D} on picture files.", &mut c.explorer_menu);
        f.toggle("Ask twice before deleting", "Needs a second click before an upload or the list is gone.", &mut c.confirm);
        f.group("Updates");
        f.toggle("Check for updates", "Asks GitHub. Nothing is installed by itself.", &mut c.updates);
        if c.updates {
            f.choice("How often", "", &mut c.update_every);
        }
        let about = if self.notice.is_empty() { concat!("You have version ", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"), ".") } else { &self.notice };
        if f.button("Hookshot", about, "Check now", Kind::Normal) {
            post(Ev::CheckUpdate);
        }
        f.group("Your settings");
        if f.button("Save settings to a file", "Keys and tokens stay encrypted and only work on this PC.", "Export", Kind::Normal) {
            post(Ev::Export);
        }
        if f.button("Load settings from a file", "", "Import", Kind::Normal) {
            post(Ev::Import);
        }
        if f.button("Data folder", "Settings, history and the log.", "Open", Kind::Normal) {
            crate::sys::open(&config::dir().to_string_lossy());
        }
        let id = hash("reset");
        let label = if self.sure == Some(id) { "Really reset?" } else { "Reset" };
        if f.button("Reset all settings", "Every page goes back to how it was at first. Upload history stays.", label, Kind::Danger) && self.confirm(id) {
            *c = Config { welcomed: true, was_muted: c.was_muted, ..Config::default() };
        }
    }
}

impl Panel {
    fn uploads(&mut self, f: &mut Form, c: &Config) {
        let list = history::list();
        let (s, t) = (f.ui.s, *f.ui.t);
        if list.is_empty() {
            let text = if c.history {
                "Uploads show up here so you can copy a link again or delete the picture. Take a snip with PrtSc or Win + Shift + S, or drop a picture on this window."
            } else {
                "Upload history is off. Turn it on under Uploading to copy links again or delete uploads later."
            };
            f.note(text);
            f.y -= 4.0;
            if f.ui.button("first", "Take a snip", r(f.x, f.y, 120.0, 32.0), Kind::Primary) {
                post(Ev::NewSnip);
            }
            f.y += 40.0;
            return;
        }
        let clear = hash("clear");
        let label = if self.sure == Some(clear) { "Really clear?" } else { "Clear list" };
        if f.ui.button("clear", label, r(f.x + f.w - 112.0, f.y - 48.0, 112.0, 32.0), Kind::Normal) && self.confirm(clear) {
            history::clear();
            self.thumbs.clear();
            return;
        }
        f.group("");
        f.open_group(false);
        for e in &list {
            const H: f32 = 72.0;
            f.lift();
            let (y, seen) = f.glide(e.id);
            if f.rows > 0 {
                s.fill(r(f.x + 16.0, y, f.w - 32.0, 1.0), 0.0, t.line);
            }
            f.rows += 1;
            let a = r(f.x, y, f.w, H);
            f.y += H;
            // Only draw what can be seen; the list can be long.
            if a.bottom() < f.view.y || a.y > f.view.bottom() {
                self.thumbs.remove(&e.id);
                continue;
            }
            let b = self.thumbs.entry(e.id).or_insert_with(|| {
                if !c.thumbs {
                    return None;
                }
                let png = std::fs::read(history::thumb_path(e.id)).ok()?;
                s.bitmap(&decode(&png, 256).ok()?.0).ok()
            });
            f.sheet = f.ui.sheet(a, seen);
            let pic = r(a.x + 12.0, a.y + 10.0, 76.0, 52.0);
            s.fill(pic, t.rad(4.0, 10.0), t.text.alpha(0.06));
            if let Some(b) = b {
                s.image(b, pic.inset(1.0).fit(e.w as f32, e.h as f32), 1.0);
            }
            s.stroke(pic, t.rad(4.0, 10.0), t.text.alpha(0.12), 1.0);
            let timed = upload::can_delete(e.service, &e.delete);
            let tw = a.w - 104.0 - if timed { 174.0 } else { 136.0 };
            let (link, at) = (e.link.trim_start_matches("https://"), r(a.x + 104.0, a.y + 15.0, tw, 20.0));
            // Only the one under the pointer passes by; a whole list on the move would be tiring.
            if f.ui.over(a) { f.ui.line(e.id, link, at, BODY, t.text) } else { s.text(link, at, BODY, t.text) }
            let mut about = format!("{}  \u{B7}  {}  \u{B7}  {}", Service::ITEMS[e.service.index()].1, history::ago(e.when), history::bytes(e.size));
            if let Some(u) = e.until {
                about += &format!("  \u{B7}  {}", history::left(u));
            }
            let sure = self.sure == Some(e.id);
            if sure {
                about = if upload::can_delete(e.service, &e.delete) { "Click again to delete it online" } else { "Click again to remove it from this list" }.into();
            }
            let stuck = self.stuck == Some(e.id) && !sure;
            if stuck {
                about = "It couldn't be deleted online. Check your connection and try again.".into();
            }
            f.ui.m.leaves(e.id, link, &about, a, 104.0);
            let red = f.ui.m.ease(e.id ^ 5, (sure || stuck) as u8 as f32, 120.0);
            f.ui.label(e.id ^ 6, &about, r(a.x + 104.0, a.y + 37.0, tw, 18.0), CAPTION, t.text2.mix(t.danger, red));
            let at = |n: f32| r(a.right() - 12.0 - 38.0 * n, a.y + 19.0, 34.0, 34.0);
            let copied = self.copied == Some(e.id);
            if f.ui.icon_button(&format!("copy{}", e.id), if copied { glyph::CHECK } else { glyph::COPY }, at(3.0), if copied { t.good } else { t.text }).clicked {
                self.copied = crate::clip::set_text(&upload::format_link(&e.link, c.format)).then_some(e.id);
            }
            if f.ui.icon_button(&format!("open{}", e.id), glyph::OPEN, at(2.0), t.text).clicked {
                crate::sys::open(&e.link);
            }
            if timed {
                let p = f.ui.icon_button(&format!("time{}", e.id), glyph::CLOCK, at(4.0), if e.until.is_some() { t.accent_text } else { t.text });
                f.ui.tip(&format!("time{}", e.id), "Choose when it's deleted", at(4.0), p.hover);
                if p.clicked {
                    post(Ev::Times(e.id));
                }
            }
            let bin = if sure { glyph::WARN } else { glyph::DELETE };
            let p = f.ui.icon_button(&format!("del{}", e.id), bin, at(1.0), if sure { t.danger } else { t.text });
            if p.clicked && self.confirm(e.id) {
                post(Ev::Forget(e.id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_setting_belongs_to_one_page() {
        let all = serde_json::to_value(Config::default()).unwrap();
        // Kept by Hookshot itself.
        let own = ["welcomed", "was_muted", "ed_last"];
        let listed: Vec<&str> = PAGES.iter().flat_map(|p| keys_of(p.0)).copied().chain(own).collect();
        for k in all.as_object().unwrap().keys() {
            assert_eq!(listed.iter().filter(|l| *l == k).count(), 1, "{k}");
        }
        assert_eq!(listed.len(), all.as_object().unwrap().len());
    }
    #[test]
    fn resetting_a_page_leaves_the_others() {
        let c = Config { theme: ThemeId::Oled, sound: true, imgbb_key: Secret("k".into()), ..Config::default() };
        let d = reset(&c, Page::Look);
        assert!(d.theme == ThemeId::System && d.sound && d.imgbb_key.0 == "k");
    }
}
