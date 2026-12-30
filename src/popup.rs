//! The popup shown after a snip: ask, upload, then hand over the link.
use crate::{
    app::{Act, Ev, Snip, post},
    config::{self, AfterUpload, Choice, Click, Config, DragPicture, Layout, MonitorPick, Motion, Position, Service},
    gfx::*,
    history,
    smooth::{self, Shadow},
    theme::Theme,
    ui::*,
    upload, win,
    win::{Next, View},
};
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::{Direct2D::ID2D1Bitmap1, Gdi::*},
    UI::WindowsAndMessaging::*,
};
use windows::core::w;

/// Progress past the end: everything is sent and the new link is being opened.
pub const CHECKING: f32 = 2.0;

#[derive(Clone, PartialEq)]
pub enum State {
    Ask,
    Uploading { to: Service, k: f32 },
    Done(upload::Done),
    Failed(String),
    /// A short confirmation, such as "Text copied".
    Note(String, String),
    /// Something other than an upload went wrong.
    Problem(String, String),
}

pub struct Popup {
    pub snip: Arc<Snip>,
    pub state: State,
    surface: Option<Surface>,
    bitmap: Option<ID2D1Bitmap1>,
    thumb: Pixels,
    theme: Theme,
    mem: Mem,
    input: Input,
    monitor: HMONITOR,
    anchor: POINT,
    /// Pixels already used by popups closer to the edge.
    pub stacked: i32,
    left: f32,
    /// Seconds before it shows up at all.
    wait: f32,
    last: Instant,
    show: f32,
    y: Option<f32>,
    closing: bool,
    press: Option<(f32, f32)>,
    /// Swiping it away: where the press started on screen, how far it has moved and how fast.
    swipe_from: Option<POINT>,
    swiping: bool,
    dx: f32,
    speed: f32,
    flung: bool,
    /// Last position, size and opacity given to Windows.
    placed: Option<(i32, i32, i32, i32, u8)>,
    shadow: Shadow,
    /// How fast it moves up or down, for the smooth look's springs.
    pace: f32,
    step: f32,
}

struct Geo {
    w: f32,
    h: f32,
    thumb: R,
    title: R,
    sub: R,
    row: R,
    close: R,
}

impl Popup {
    pub fn open(snip: Arc<Snip>, state: State) -> windows::core::Result<(HWND, Rc<RefCell<Popup>>)> {
        let c = config::get();
        let (thumb, _) = decode(&snip.data, 640)?;
        let anchor = win::cursor();
        let near = |p| unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) };
        let monitor = match c.monitor {
            _ if c.position == Position::Cursor => near(anchor),
            MonitorPick::Primary => unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) },
            MonitorPick::Snip => near(snip.at),
        };
        let theme = Theme::resolve(&c, thumb.accent());
        let p = Rc::new(RefCell::new(Popup {
            snip,
            surface: None,
            bitmap: None,
            thumb,
            theme,
            mem: Mem::default(),
            input: Input::default(),
            monitor,
            anchor,
            stacked: 0,
            left: c.seconds,
            wait: if state == State::Ask { c.delay } else { 0.0 },
            last: Instant::now(),
            show: 0.0,
            y: None,
            closing: false,
            press: None,
            swipe_from: None,
            swiping: false,
            dx: 0.0,
            speed: 0.0,
            flung: false,
            placed: None,
            shadow: Shadow::default(),
            pace: 0.0,
            step: 0.0,
            state,
        }));
        let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if theme.sm.is_none() {
            ex |= WS_EX_LAYERED;
        }
        let h = win::create(p.clone(), w!("Hookshot"), ex, WS_POPUP, RECT::default())?;
        win::dress(h, &theme, c.corners, true);
        if c.hide_from_capture {
            unsafe {
                let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            }
        }
        p.borrow_mut().place(h, &c);
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        win::redraw(h);
        Ok((h, p))
    }

    /// Show another state in the same window and restart its clock.
    pub fn set(&mut self, h: HWND, s: State) {
        let c = config::get();
        self.left = match &s {
            State::Ask => c.seconds,
            State::Failed(_) | State::Problem(..) => c.fail_seconds,
            State::Done(d) if d.warn.is_some() => c.fail_seconds,
            State::Note(..) => 2.5,
            _ => c.done_seconds,
        };
        self.state = s;
        (self.closing, self.wait) = (false, 0.0);
        self.mem.start(hash("state"), 0.0);
        win::redraw(h);
    }
    /// Same popup, new picture: the snip was edited.
    pub fn replace(&mut self, h: HWND, snip: Arc<Snip>) {
        if let Ok((t, _)) = decode(&snip.data, 640) {
            (self.snip, self.thumb, self.bitmap) = (snip, t, None);
            self.set(h, State::Ask);
        }
    }
    pub fn progress(&mut self, h: HWND, v: f32) {
        if let State::Uploading { k, .. } = &mut self.state {
            *k = v;
            win::redraw(h);
        }
    }
    pub fn close(&mut self, h: HWND) {
        self.closing = true;
        win::redraw(h);
    }
    pub fn retheme(&mut self, h: HWND) {
        let c = config::get();
        let old = std::mem::replace(&mut self.theme, Theme::resolve(&c, self.thumb.accent()));
        if old.sm != self.theme.sm {
            // Another kind of glass needs another kind of surface.
            (self.surface, self.bitmap, self.placed, self.shadow) = (None, None, None, Shadow::default());
            unsafe {
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_LAYERED.0 as isize);
                SetWindowLongPtrW(h, GWL_EXSTYLE, if self.theme.sm.is_some() { ex } else { ex | WS_EX_LAYERED.0 as isize });
            }
        }
        win::dress(h, &self.theme, c.corners, true);
        win::redraw(h);
    }

    fn extras(c: &Config) -> Vec<(&'static str, char, Act)> {
        [
            (c.btn_edit, "Edit", glyph::EDIT, Act::Edit),
            (c.btn_text, "Copy text", glyph::TEXT, Act::Text),
            (c.btn_translate, "Translate", glyph::GLOBE, Act::Translate),
            (c.btn_pin, "Pin on top", glyph::PIN, Act::Pin),
            (c.btn_folder, "Show in folder", glyph::FOLDER, Act::Folder),
            (c.btn_delete, "Delete screenshot", glyph::DELETE, Act::Recycle),
        ]
        .into_iter()
        .filter_map(|(on, l, g, a)| on.then_some((l, g, a)))
        .collect()
    }

    fn geo(c: &Config) -> Geo {
        let icons = Self::extras(c).len() as f32 * 34.0;
        let up = if c.uploads { 112.0 } else { 0.0 };
        match c.layout {
            Layout::Card => {
                let w = (150.0 + up + icons + 12.0).max(392.0);
                Geo {
                    w,
                    h: 120.0,
                    thumb: r(12.0, 12.0, 124.0, 96.0),
                    title: r(150.0, 11.0, w - 150.0 - 44.0, 20.0),
                    sub: r(150.0, 32.0, w - 150.0 - 14.0, 34.0),
                    row: r(150.0, 76.0, w - 162.0, 32.0),
                    close: r(w - 36.0, 6.0, 30.0, 30.0),
                }
            }
            Layout::Compact => {
                let row = (up + icons.min(68.0)).max(208.0);
                let w = 70.0 + 150.0 + 8.0 + row + 38.0;
                Geo {
                    w,
                    h: 56.0,
                    thumb: r(8.0, 8.0, 52.0, 40.0),
                    title: r(70.0, 9.0, 150.0, 19.0),
                    sub: r(70.0, 28.0, 150.0, 18.0),
                    row: r(228.0, 12.0, row, 32.0),
                    close: r(w - 36.0, 13.0, 30.0, 30.0),
                }
            }
            Layout::Large => {
                let w = (24.0 + up + icons).max(340.0);
                let t = ((w - 24.0) * 0.58).round();
                Geo {
                    w,
                    h: t + 120.0,
                    thumb: r(12.0, 12.0, w - 24.0, t),
                    title: r(12.0, t + 22.0, w - 56.0, 20.0),
                    sub: r(12.0, t + 43.0, w - 24.0, 18.0),
                    row: r(12.0, t + 76.0, w - 24.0, 32.0),
                    close: r(w - 36.0, t + 16.0, 30.0, 30.0),
                }
            }
        }
    }
    fn factor(&self, c: &Config) -> f32 {
        win::monitor_info(self.monitor).1 * c.scale
    }
    pub fn height_px(&self) -> i32 {
        let c = config::get();
        ((Self::geo(&c).h + 10.0) * self.factor(&c)).round() as i32
    }

    /// Move to the current spot in the enter, stack or leave animation.
    fn place(&mut self, h: HWND, c: &Config) {
        let (info, _) = win::monitor_info(self.monitor);
        let (k, g) = (self.factor(c), Self::geo(c));
        // Snipping Tool's notification covers this corner for as long as it's turned on.
        let main = info.dwFlags & MONITORINFOF_PRIMARY != 0;
        let toast = main && self.snip.captured && !self.snip.edited && !c.mute_native && crate::sys::snipping_tool_notifies();
        let clear = if toast { (354.0 * k / c.scale).round() as i32 } else { 0 };
        let px = |v: f32| (v * k).round() as i32;
        let (w, ht, mx, my) = (px(g.w), px(g.h), px(c.margin_x), px(c.margin_y));
        let a = info.rcWork;
        use Position::*;
        let out = if matches!(c.position, BottomLeft | TopLeft) { -1.0 } else { 1.0 };
        let x = match c.position {
            BottomRight | TopRight => (a.right - w - mx).max(a.left),
            BottomLeft | TopLeft => (a.left + mx).min(a.right - w),
            BottomCenter | TopCenter => (a.left + a.right - w) / 2,
            Cursor => (self.anchor.x + 16).min(a.right - w - 8).max(a.left + 8),
        };
        let down = matches!(c.position, TopLeft | TopRight | TopCenter);
        let y = match c.position {
            Cursor => (self.anchor.y + 16 + self.stacked).min(a.bottom - ht - 8).max(a.top + 8),
            _ if down => (a.top + my + self.stacked).min(a.bottom - ht),
            BottomRight => (a.bottom - ht - my.max(clear) - self.stacked).max(a.top),
            _ => (a.bottom - ht - my - self.stacked).max(a.top),
        } as f32;
        // Make room smoothly when a neighbour comes or goes.
        let cur = self.y.unwrap_or(y);
        let sm = self.theme.sm;
        let cur = if (y - cur).abs() < 1.0 && self.pace.abs() < 30.0 || c.motion == Motion::Off || sm.is_some_and(|x| x.still) {
            self.pace = 0.0;
            y
        } else if let Some(x) = sm {
            let z = if x.springy { 0.82 } else { 1.0 };
            let (mut at, dt) = (cur, self.step.min(0.05) * x.speed / 8.0);
            for _ in 0..8 {
                self.pace += (484.0 * (y - at) - 2.0 * z * 22.0 * self.pace) * dt;
                at += self.pace * dt;
            }
            at
        } else {
            cur + (y - cur) * 0.22
        };
        self.y = Some(cur);
        let slide = if c.motion == Motion::Slide { (1.0 - self.show) * 28.0 * k * if down { -1.0 } else { 1.0 } } else { 0.0 };
        // Swiped aside: move along and fade a little.
        let x = x + (self.dx * out).round() as i32;
        let left = 1.0 - (self.dx / w as f32).clamp(0.0, 1.0) * 0.6;
        let to = (x, (cur + slide).round() as i32, w, ht, (self.show * left * 255.0).round() as u8);
        if sm.is_some() {
            let on = self.placed.replace(to) != Some(to);
            if on {
                unsafe {
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), to.0, to.1, to.2, to.3, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                }
            }
            // Nothing behind the glass until the glass is there.
            if self.surface.is_some() {
                let rad = self.theme.rad(0.0, 24.0);
                self.shadow.follow(h, &self.theme, (to.0, to.1, to.2, to.3), k, rad, to.4 as f32 / 255.0, c.hide_from_capture);
            }
            return;
        }
        // Asking Windows for what it already has still makes it repaint us.
        if self.placed.replace(to) != Some(to) {
            unsafe {
                let f = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), to.0, to.1, to.2, to.3, f);
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), to.4, LWA_ALPHA);
            }
        }
    }

    /// Drag it sideways to dismiss it, like Windows' own notifications. True once it's gone.
    fn swipe(&mut self, c: &Config, dt: f32) -> bool {
        let out = if matches!(c.position, Position::BottomLeft | Position::TopLeft) { -1.0 } else { 1.0 };
        let k = self.factor(c);
        let width = Self::geo(c).w * k;
        // The picture can have a drag of its own.
        let free = c.drag == DragPicture::Swipe || !Self::geo(c).thumb.has(self.input.x, self.input.y);
        if self.input.pressed && !self.closing && free {
            self.swipe_from = Some(win::cursor());
        }
        if let Some(p0) = self.swipe_from {
            let p = win::cursor();
            let (d, across) = ((p.x - p0.x) as f32 * out, (p.y - p0.y).abs() as f32);
            if !self.swiping && d > 8.0 * k && d > across {
                self.swiping = true;
            }
            if self.swiping {
                // The other way only gives a little.
                let to = if d < 0.0 { d * 0.2 } else { d };
                self.speed = (to - self.dx) / dt.max(0.004);
                self.dx = to;
                // Nothing under the pointer counts as clicked after a swipe.
                (self.input.x, self.input.y) = (-1000.0, -1000.0);
            }
            if self.input.released {
                self.swipe_from = None;
                if self.swiping {
                    self.swiping = false;
                    self.flung = self.dx > width * 0.35 || (self.speed > 900.0 * k && self.dx > 12.0 * k);
                }
            }
        }
        if !self.swiping {
            let to = if self.flung { width + 48.0 * k } else { 0.0 };
            self.dx += (to - self.dx) * (1.0 - (-dt * 20.0).exp());
            if (to - self.dx).abs() < 1.0 {
                self.dx = to;
                return self.flung;
            }
        }
        false
    }

    fn act(&self, a: Act) {
        post(Ev::Act(self.snip.id, a));
    }
}

impl View for Popup {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
    fn scale(&self, _h: HWND) -> f32 {
        self.factor(&config::get())
    }
    fn message(&mut self, h: HWND, m: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_RBUTTONUP if self.state == State::Ask && config::get().uploads => {
                self.act(Act::Choose);
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                post(Ev::Closed(h.0 as isize));
                None
            }
            // Size comes from our own layout, not from Windows' suggestion.
            WM_DPICHANGED => Some(LRESULT(0)),
            _ => None,
        }
    }

    fn frame(&mut self, h: HWND) -> Next {
        let c = config::get();
        let dt = self.last.elapsed().as_secs_f32().min(0.1);
        (self.last, self.step) = (Instant::now(), dt);
        if self.wait > 0.0 && !self.closing {
            self.wait -= dt;
            return Next::After((self.wait * 1000.0).clamp(10.0, 90.0) as u32);
        }

        // Enter and leave.
        let sm = self.theme.sm;
        let quick = c.motion == Motion::Off || sm.map_or(!win::animations_on(), |x| x.still);
        let pace = c.speed * sm.map_or(1.0, |x| x.speed);
        let to = if self.closing { 0.0 } else { 1.0 };
        self.show += (to - self.show) * if quick { 1.0 } else { 1.0 - (-dt * pace * if self.closing { 26.0 } else { 17.0 }).exp() };
        if (to - self.show).abs() < 0.01 {
            self.show = to;
        }
        if self.closing && self.show == 0.0 {
            return Next::Close;
        }
        if self.swipe(&c, dt) {
            if matches!(self.state, State::Uploading { .. }) {
                self.act(Act::Cancel);
            }
            return Next::Close;
        }
        self.place(h, &c);
        let settled = self.show == to && self.y.is_some_and(|y| y.fract() == 0.0);

        // Time left. Uploading waits for the network instead.
        let waiting = matches!(self.state, State::Uploading { .. });
        if !waiting && !(c.hover_pause && self.input.inside) {
            self.left -= dt;
            if self.left <= 0.0 && !self.closing {
                self.closing = true;
            }
        }

        let (pw, ph) = win::client_px(h);
        let k = self.factor(&c);
        let ok = match &mut self.surface {
            Some(s) => s.resize(pw, ph, k),
            none => Surface::glass(h, pw, ph, k, &self.theme).map(|s| *none = Some(s)),
        };
        if let Err(e) = ok {
            crate::log(&format!("popup could not draw: {e}"));
            return Next::Close;
        }
        let s = self.surface.as_ref().unwrap();
        if self.bitmap.is_none() {
            self.bitmap = s.bitmap(&self.thumb).ok();
        }
        let t = self.theme;
        let g = Self::geo(&c);
        s.begin();
        let (whole, rad) = (r(0.0, 0.0, g.w, g.h), t.rad(0.0, 24.0));
        smooth::glass(s, &t, h, whole, rad);
        if sm.is_some() {
            let gone = (self.dx / (g.w * k)).clamp(0.0, 1.0) * 0.6;
            s.form(rad, 0.93 + 0.07 * self.show, self.show * (1.0 - gone));
        }

        // Picture.
        let soft = t.rad(5.0, 12.0);
        s.fill(g.thumb, soft, t.text.alpha(0.06));
        let over_thumb = self.input.inside && g.thumb.has(self.input.x, self.input.y);
        if let Some(b) = &self.bitmap {
            let a = g.thumb.inset(1.0).fit(self.thumb.w as f32, self.thumb.h as f32);
            if sm.is_some() {
                let rad = (soft - 1.0).clamp(0.0, a.w.min(a.h) / 4.0);
                s.photo(b, a, a, rad);
                s.stroke(a, rad, t.text.alpha(0.14), 1.0);
            } else {
                s.image(b, a, 1.0);
                s.stroke(a, 0.0, t.text.alpha(0.14), 1.0);
            }
        }
        let mut acts = vec![];
        if over_thumb && self.input.pressed {
            self.press = Some((self.input.x, self.input.y));
        }
        if let Some((x, y)) = self.press {
            if (self.input.x - x).abs() + (self.input.y - y).abs() > 6.0 {
                self.press = None;
                if c.drag == DragPicture::Out {
                    acts.push(Act::Drag);
                }
            } else if self.input.released {
                self.press = None;
                acts.extend(match c.click {
                    Click::View => Some(Act::View),
                    Click::Edit => Some(Act::Edit),
                    Click::Text => Some(Act::Text),
                    Click::Pin => Some(Act::Pin),
                    Click::Nothing => None,
                });
            }
        }

        // Along the bottom edge, or a little inside it where that is round.
        let bar = if sm.is_some() { r(26.0, g.h - 6.5, g.w - 52.0, 3.0) } else { r(0.0, g.h - 3.0, g.w, 3.0) };
        let compact = c.layout == Layout::Compact;
        let mut ui = Ui::new(s, &t, &mut self.mem, &mut self.input);
        let fade = ui.m.ease(hash("state"), 1.0, 180.0);
        let hov = ui.m.ease(hash("thumb"), over_thumb as u8 as f32, 130.0);
        s.stroke(g.thumb, soft, t.text.alpha(0.10 + 0.3 * hov), 1.0);
        let mut x = g.row.x;
        let mut hint: Option<&str> = None;
        let btn = |x: &mut f32, w: f32| {
            let a = r(*x, g.row.y, w, g.row.h);
            *x += w + 6.0;
            a
        };
        let (title, sub, mark) = match &self.state {
            State::Ask => {
                if c.uploads {
                    let (go, choose) = ui.split("upload", "Upload", r(x, g.row.y, 106.0, g.row.h), 26.0);
                    if go {
                        acts.push(Act::Upload(None));
                    }
                    if choose {
                        acts.push(Act::Choose);
                    }
                    x += 112.0;
                } else {
                    // Icons line up with the text above them.
                    x -= 8.0;
                }
                for (label, icon, act) in Self::extras(&c).into_iter().take(if compact { 2 } else { 9 }) {
                    let p = ui.icon_button(label, icon, r(x, g.row.y, 32.0, g.row.h), t.text);
                    x += 34.0;
                    if p.hover {
                        hint = Some(label);
                    }
                    if p.clicked {
                        acts.push(act);
                    }
                }
                let size = self.snip.data.len() as u64;
                let title = match (c.uploads, self.snip.edited) {
                    (true, true) => "Upload the edited snip?",
                    (true, false) => "Upload this snip?",
                    (false, true) => "Edited snip copied",
                    (false, false) => "Snip copied",
                };
                let info = format!("{} \u{D7} {}  \u{B7}  {}", self.snip.w, self.snip.h, history::bytes(size));
                (title.to_string(), if c.show_info { info } else { "It's on your clipboard".into() }, None)
            }
            State::Uploading { to, k } => {
                let v = ui.m.ease(hash("bar"), k.min(1.0), 200.0);
                if compact {
                    s.fill(r(bar.x, bar.y, bar.w * v, 3.0), t.rad(0.0, 1.5), t.accent);
                } else {
                    let a = r(g.row.x, g.row.y + 14.0, g.row.w - 78.0, 4.0);
                    s.fill(a, 2.0, t.text.alpha(0.16));
                    s.fill(r(a.x, a.y, (a.w * v).max(4.0), 4.0), 2.0, t.accent);
                }
                if ui.button("cancel", "Cancel", r(g.row.right() - 70.0, g.row.y, 70.0, g.row.h), Kind::Normal) {
                    acts.push(Act::Cancel);
                }
                let name = Service::ITEMS[to.index()].1;
                let sub = if *k == CHECKING { "Checking the link".to_string() } else if *k >= 1.0 { "Waiting for the link".to_string() } else { format!("{:.0}%", k * 100.0) };
                (format!("Uploading to {name}"), sub, None)
            }
            State::Done(d) => {
                if c.done_open && ui.button("open", "Open", btn(&mut x, 56.0), Kind::Normal) {
                    acts.push(Act::Open);
                }
                let (label, w) = if compact { ("Undo", 56.0) } else { ("Copy image", 94.0) };
                if c.done_image && ui.button("undo", label, btn(&mut x, w), Kind::Normal) {
                    acts.push(Act::CopyImage);
                }
                let ours = upload::can_delete(d.service, &d.delete);
                let fits = |x: f32| x + 32.0 <= g.row.right() + 2.0;
                if ours && c.done_time && c.history && fits(x) {
                    let p = ui.icon_button("time", glyph::CLOCK, btn(&mut x, 32.0), t.text);
                    if p.hover {
                        hint = Some("Choose when it's deleted");
                    }
                    if p.clicked {
                        acts.push(Act::Time);
                    }
                }
                if ours && c.done_delete && fits(x) {
                    let p = ui.icon_button("unupload", glyph::DELETE, btn(&mut x, 32.0), t.danger);
                    if p.hover {
                        hint = Some("Delete the upload");
                    }
                    if p.clicked {
                        acts.push(Act::DeleteUpload);
                    }
                }
                let link = d.link.trim_start_matches("https://").to_string();
                let said = if c.after == AfterUpload::Nothing { "Uploaded" } else { "Link copied" };
                match &d.warn {
                    None => (said.to_string(), link, Some((glyph::CHECK, t.good))),
                    Some((title, why)) => (title.to_string(), format!("{said}. {why}"), Some((glyph::WARN, t.danger))),
                }
            }
            State::Failed(why) => {
                if ui.button("retry", "Try again", btn(&mut x, 86.0), Kind::Primary) {
                    acts.push(Act::Upload(None));
                }
                if !compact && ui.button("other", "Other service", btn(&mut x, 110.0), Kind::Normal) {
                    acts.push(Act::Choose);
                }
                ("Upload failed".to_string(), why.clone(), Some((glyph::WARN, t.danger)))
            }
            State::Note(a, b) => (a.clone(), b.clone(), Some((glyph::CHECK, t.good))),
            State::Problem(a, b) => (a.clone(), b.clone(), Some((glyph::WARN, t.danger))),
        };
        if ui.icon_button("close", glyph::CLOSE, if sm.is_some() && !compact { r(g.close.x - 3.0, g.close.y + 3.0, 30.0, 30.0) } else { g.close }, t.text2).clicked {
            acts.push(Act::Dismiss);
        }
        let mut a = g.title;
        if let Some((icon, col)) = mark {
            s.icon(icon, r(a.x - 2.0, a.y, 20.0, a.h), 14.0, col.fade(fade));
            a = r(a.x + 22.0, a.y, a.w - 22.0, a.h);
        }
        s.text(&title, a, STRONG, t.text.fade(fade));
        let wordy = match &self.state {
            State::Failed(_) | State::Note(..) | State::Problem(..) => true,
            State::Done(d) => d.warn.is_some(),
            _ => false,
        };
        let two_lines = c.layout == Layout::Card && wordy;
        let style = if two_lines { CAPTION.wrap() } else { CAPTION };
        let sub_at = if two_lines { g.sub } else { r(g.sub.x, g.sub.y, g.sub.w, 18.0) };
        s.clip(sub_at);
        s.text(hint.unwrap_or(&sub), sub_at, style, t.text2.fade(fade));
        s.unclip();

        // Time left, as a thin line along the bottom edge.
        if c.countdown && self.state == State::Ask {
            let part = (self.left / c.seconds).clamp(0.0, 1.0);
            let at = if sm.is_some() { r(bar.x, bar.y, bar.w * part, 3.0) } else { r(0.0, g.h - 2.0, g.w * part, 2.0) };
            s.fill(at, t.rad(0.0, 1.5), t.accent.alpha(0.8));
        }
        smooth::rim(s, &t, whole, rad);
        ui.finish();
        let drawn = s.end();
        for a in acts {
            if a == Act::Dismiss {
                if waiting {
                    self.act(Act::Cancel);
                }
                self.closing = true;
            } else {
                self.act(a);
            }
        }
        if let Err(e) = drawn {
            crate::log(&format!("popup lost its surface: {e}"));
            (self.surface, self.bitmap) = (None, None);
        }
        if !settled || self.mem.busy || self.closing || self.swipe_from.is_some() || self.dx != 0.0 {
            Next::Now
        } else if waiting || (c.hover_pause && self.input.inside) {
            Next::Idle
        } else if c.countdown && self.state == State::Ask {
            Next::After(33)
        } else {
            // Nothing moves until it's time to leave, so only look at the clock now and then.
            Next::After((self.left * 1000.0).clamp(15.0, 90.0) as u32)
        }
    }
}
