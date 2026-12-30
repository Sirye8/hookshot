//! The popup shown after a snip: ask, upload, then hand over the link.
use crate::{
    afloat::{Flight, Glow, Held},
    app::{Act, Ev, Snip, post},
    config::{self, AfterUpload, Choice, Click, Config, Corners, DragPicture, Edge, Layout, MonitorPick, Motion, Position, Service},
    gfx::*,
    history,
    motion::{self, BOUNCE, FEEDBACK, FOLLOW, Magnet, Moving, SINK, Side, VERSE, emerge},
    smooth::{self, Shadow, Smooth},
    theme::{Morph, Theme},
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
    /// Its time has been running since the last frame, however long ago that was.
    counting: bool,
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
    morph: Option<Morph>,
    stage: Stage,
    /// On its way out of the edge of the screen, with the magnetic animation.
    magnet: Magnet,
    /// Where it belongs, in pixels, however far it has come.
    home: (i32, i32, i32, i32),
    /// How large it was a moment ago.
    size: (f32, f32),
    flight: Option<Flight>,
    /// It has arrived, and stays until the popup shows the picture itself.
    landed: Option<Flight>,
    held: Option<Held>,
    glow: Option<Glow>,
    /// The words that are on their way out, those there now, and since when.
    was: Option<(String, String)>,
    said: (String, String),
    since: Instant,
}

/// How the popup comes, goes and answers the pointer in the smooth look.
#[derive(Default)]
struct Stage {
    /// Seconds since it started to come or go.
    t: f32,
    leaving: bool,
    /// How visible it was then.
    from: f32,
    /// How much of its way over the edge of the screen is left.
    off: Moving,
    near: f32,
    size: f32,
    /// How far it gives way under a press, and how far it rises to the pointer.
    press: Moving,
    lift: Moving,
    held: bool,
    /// The snip is still flying here.
    waits: bool,
    begun: bool,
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
            counting: false,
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
            morph: None,
            stage: Stage::default(),
            magnet: Magnet::new(c.motion != Motion::Magnet),
            home: (0, 0, 1, 1),
            size: (0.0, 0.0),
            flight: None,
            landed: None,
            held: None,
            glow: None,
            was: None,
            said: Default::default(),
            since: Instant::now(),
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
        // The check mark, or the warning, jumps in.
        if self.theme.sm.is_some_and(|x| x.hop) && !matches!(s, State::Ask | State::Uploading { .. }) {
            self.mem.leap(hash("mark"));
        }
        self.state = s;
        (self.was, self.since) = (Some(self.said.clone()), Instant::now());
        self.mem.start(hash("verse"), 0.0);
        (self.closing, self.wait, self.counting) = (false, 0.0, false);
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
        let new = Theme::resolve(&c, self.thumb.accent());
        self.morph = Morph::start(&self.theme, self.morph.take(), new);
        // While it changes it is glass already, or still.
        self.wear(h, if self.morph.is_some() { Theme { sm: new.sm.or(self.theme.sm), ..self.theme } } else { new });
        win::redraw(h);
    }
    fn wear(&mut self, h: HWND, new: Theme) {
        let old = std::mem::replace(&mut self.theme, new);
        let kind = |t: &Theme| t.sm.map(|x| x.glass);
        if kind(&old) != kind(&new) {
            // Another kind of glass needs another kind of surface.
            (self.surface, self.bitmap, self.placed, self.shadow) = (None, None, None, Shadow::default());
            unsafe {
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_LAYERED.0 as isize);
                SetWindowLongPtrW(h, GWL_EXSTYLE, if new.sm.is_some() { ex } else { ex | WS_EX_LAYERED.0 as isize });
            }
        }
        if old.sm.is_some() != new.sm.is_some() {
            // It is there already, whichever way it came.
            self.stage = Stage { begun: true, t: 1.0, from: 1.0, size: 1.0, leaving: self.closing, ..Default::default() };
        }
        win::dress(h, &self.theme, config::get().corners, true);
    }
    /// Another window that stays on top may have come forward. Taking the place back once is enough.
    pub fn raise(&self, h: HWND) {
        unsafe {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
        self.shadow.tuck(h);
    }
    /// The snip is being dragged by its picture. False if the usual way should be used.
    pub fn pick_up(&mut self, h: HWND) -> bool {
        let c = config::get();
        if self.theme.sm.is_none_or(|x| x.still) || c.motion == Motion::Off {
            return false;
        }
        self.held = Held::new(&self.thumb, self.factor(&c), c.hide_from_capture).map_err(|e| crate::log(&format!("could not show the dragged snip: {e}"))).ok();
        win::redraw(h);
        self.held.is_some()
    }
    pub fn let_go(&mut self, h: HWND) {
        if let Some(p) = &mut self.held {
            p.let_go();
        }
        // The button went up over another program, so nobody told us.
        self.stage.held = false;
        win::redraw(h);
    }

    /// Everything that moves in the smooth look, one step further. Returns true once the popup is gone.
    fn act_out(&mut self, h: HWND, c: &Config, x: &Smooth, dt: f32) -> bool {
        let still = x.still || c.motion == Motion::Off;
        let slides = c.motion == Motion::Slide && c.position != Position::Cursor;
        let g = &mut self.stage;
        if !std::mem::replace(&mut g.begun, true) {
            if slides && !still {
                g.off = Moving::at(1.0);
                // The closer the pointer, the livelier it comes.
                let (p, k) = (win::cursor(), win::monitor_info(self.monitor));
                let to = self.placed.unwrap_or_default();
                let far = ((p.x - to.0 - to.2 / 2) as f32).hypot((p.y - to.1 - to.3 / 2) as f32) / k.1;
                g.near = (1.0 - far / 900.0).clamp(0.0, 1.0);
            }
        }
        if g.leaving != self.closing {
            (g.leaving, g.t, g.from) = (self.closing, 0.0, self.show);
            if self.closing && slides {
                g.off.v = -motion::run_up(g.near) * 0.35;
            }
        }
        g.t += dt;
        if c.motion == Motion::Magnet {
            (self.show, g.off, g.size) = (self.magnet.go(self.closing, x.springy, if still { 1000.0 } else { dt }), Moving::default(), 1.0);
        } else if still {
            (self.show, g.off, g.size) = (if self.closing { 0.0 } else { 1.0 }, Moving::default(), 1.0);
        } else if self.closing {
            let k = (g.t / if slides { motion::SINKING } else { motion::LEAVE }).min(1.0);
            self.show = g.from * (1.0 - motion::leave(k));
            g.size = if slides { 1.0 } else { 0.96 + 0.04 * self.show };
            if slides {
                g.off.go(1.0, SINK, dt, 0.001);
            }
            if k >= 1.0 {
                self.show = 0.0;
            }
        } else {
            let k = motion::ease(g.t / if slides { 0.09 } else { motion::POPOVER });
            self.show = g.from + (1.0 - g.from) * k;
            g.size = if slides { 1.0 } else { 0.93 + 0.07 * self.show };
            g.off.go(0.0, x.on(emerge(g.near)), dt, 0.0005);
        }
        // The pointer.
        let k = win::monitor_info(self.monitor).1;
        let over = x.react && self.input.inside && !self.closing && !self.swiping && !still;
        g.lift.go(if over { 3.0 * k } else { 0.0 }, x.on(FOLLOW), dt, 0.02);
        g.held &= !self.swiping;
        g.press.go(if g.held { 1.0 } else { 0.0 }, x.on(if g.held { FEEDBACK } else { BOUNCE }), dt, 0.002);
        if self.closing && self.show == 0.0 {
            return true;
        }
        let quick = dt.max(0.001);
        if self.glow.as_mut().is_some_and(|g| g.step(quick)) {
            self.glow = None;
        }
        self.landed = None;
        if self.flight.is_some() {
            let to = self.thumb_px(c);
            if self.closing || self.flight.as_mut().is_some_and(|f| f.step(quick, (to.0, to.1))) {
                self.landed = self.flight.take();
                // It gives way for a moment as the snip lands.
                if std::mem::take(&mut self.stage.waits) && !self.closing {
                    self.stage.press = Moving::at(1.0);
                }
            }
        }
        if self.held.as_mut().is_some_and(|p| p.step(x)) {
            self.held = None;
        }
        let _ = h;
        false
    }
    /// The middle and the width of the picture on the screen, once the popup is where it belongs.
    fn thumb_px(&self, c: &Config) -> (f32, f32, f32) {
        let (k, g) = (self.factor(c), Self::geo(c));
        let a = g.thumb.inset(1.0).fit(self.thumb.w as f32, self.thumb.h as f32);
        let x = self.home.0 as f32;
        (x + a.mid().0 * k, self.y.unwrap_or_default() + a.mid().1 * k, a.w * k)
    }
    /// The light at the edge and the flying snip start together with the popup.
    fn send_off(&mut self, c: &Config, x: &Smooth) {
        if c.motion == Motion::Off || x.still {
            return;
        }
        let (info, one) = win::monitor_info(self.monitor);
        let (m, k) = (info.rcMonitor, self.factor(c));
        let failed = |e| crate::log(&format!("could not show an animation: {e}"));
        let side = (c.motion == Motion::Magnet).then(|| self.side(c, info.rcWork));
        // The light only knows the bottom and the top.
        if x.edge_glow && c.position != Position::Cursor && !matches!(side, Some(Side::Left | Side::Right)) {
            let (at, over) = (self.home.0 + self.home.2 / 2, self.home.2);
            let up = match side {
                Some(s) => s == Side::Bottom,
                None => !matches!(c.position, Position::TopLeft | Position::TopRight | Position::TopCenter),
            };
            self.glow = Glow::new(self.theme.accent, (at, if up { m.bottom } else { m.top }), up, over, one, c.hide_from_capture).map_err(failed).ok();
        }
        if x.flight && self.state == State::Ask && !self.snip.edited {
            let to = self.thumb_px(c);
            let (near, _) = win::monitor_info(unsafe { MonitorFromPoint(self.snip.at, MONITOR_DEFAULTTONEAREST) });
            self.flight = Flight::new(&self.thumb, self.snip.w, self.snip.at, near.rcMonitor, to, k, c.hide_from_capture).map_err(failed).ok();
            self.stage.waits = self.flight.is_some();
        }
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

    /// The edge a magnetic popup comes from.
    fn side(&self, c: &Config, a: RECT) -> Side {
        let (x, y, w, h) = self.home;
        match c.magnet {
            Edge::Right => Side::Right,
            Edge::Bottom => Side::Bottom,
            Edge::Left => Side::Left,
            Edge::Top => Side::Top,
            Edge::Near => [(a.right - x - w, Side::Right), (x - a.left, Side::Left), (a.bottom - y - h, Side::Bottom), (y - a.top, Side::Top)]
                .into_iter()
                .min_by_key(|s| s.0)
                .map_or(Side::Right, |s| s.1),
        }
    }
    /// It doesn't have its own shape yet.
    fn pulled(&self, c: &Config) -> bool {
        c.motion == Motion::Magnet && !self.magnet.there()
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
            let to = motion::spring(cur, self.pace, y, x.on(FOLLOW), self.step.min(0.05) * x.speed);
            self.pace = to.1;
            to.0
        } else {
            cur + (y - cur) * 0.22
        };
        self.y = Some(cur);
        let slide = if sm.is_some() {
            let way = if down { -1.0 } else { 1.0 };
            // All the way over the edge, unless another screen begins there.
            let edge = POINT { x: x + w / 2, y: if down { info.rcMonitor.top - 2 } else { info.rcMonitor.bottom + 2 } };
            let open = unsafe { MonitorFromPoint(edge, MONITOR_DEFAULTTONULL) }.is_invalid();
            let far = if down { y + ht as f32 - info.rcMonitor.top as f32 } else { info.rcMonitor.bottom as f32 - y };
            (self.stage.off.x * if open { far } else { 40.0 * k } - self.stage.lift.x) * way
        } else if c.motion == Motion::Slide { (1.0 - self.show) * 28.0 * k * if down { -1.0 } else { 1.0 } } else { 0.0 };
        // Swiped aside: move along and fade a little.
        let x = x + (self.dx * out).round() as i32;
        let left = 1.0 - (self.dx / w as f32).clamp(0.0, 1.0) * 0.6;
        let to = (x, (cur + slide).round() as i32, w, ht, (self.show * left * 255.0).round() as u8);
        self.home = (to.0, to.1, to.2, to.3);
        let mut to = to;
        if self.pulled(c) {
            let side = self.side(c, a);
            let edge = match side {
                Side::Left => a.left,
                Side::Right => a.right,
                Side::Top => a.top,
                Side::Bottom => a.bottom,
            };
            let home = [to.0, to.1, to.0 + w, to.1 + ht].map(|v| v as f32);
            let [l, t, r, b] = self.magnet.shape(home, side, edge as f32, 10.0 * k).map(|v| v.round() as i32);
            (to.0, to.1, to.2, to.3) = (l, t, (r - l).max(1), (b - t).max(1));
        }
        if sm.is_some() {
            let on = self.placed.replace(to) != Some(to);
            if on {
                unsafe {
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), to.0, to.1, to.2, to.3, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                }
            }
            // Nothing behind the glass until the glass is there.
            if self.surface.is_some() {
                // It shrinks and grows with the popup.
                let size = if self.pulled(c) { 1.0 } else { self.scale() };
                let rad = self.drop(c) / k;
                let less = |n: i32| (n as f32 * (1.0 - size) / 2.0).round() as i32;
                let (dx, dy) = (less(to.2), less(to.3));
                let mut at = (to.0 + dx, to.1 + dy, to.2 - 2 * dx, to.3 - 2 * dy);
                let mut dark = to.4 as f32 / 255.0 * self.theme.k;
                if self.pulled(c) {
                    // The glass has this size a frame later than the window. A shadow that is ahead looks like a second popup.
                    (at.2, at.3) = (at.2.min(self.size.0 as i32), at.3.min(self.size.1 as i32));
                    dark *= self.magnet.grown().powi(3);
                }
                self.shadow.follow(h, &self.theme, at, k, rad * size, dark, c.hide_from_capture);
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

    /// Its corners in pixels: a drop is as round as it can be.
    fn drop(&self, c: &Config) -> f32 {
        let (k, own) = (self.factor(c), self.round(c));
        if !self.pulled(c) {
            return own * k;
        }
        let most = self.placed.map_or(0.0, |p| p.2.min(p.3) as f32 / 2.0);
        let g = self.magnet.grown();
        (most + (own * k - most) * g * g).min(most)
    }
    fn scale(&self) -> f32 {
        self.stage.size * (1.0 - 0.045 * self.stage.press.x)
    }
    /// Its corners. Windows rounds the usual look, so only a change has to know about that.
    fn round(&self, c: &Config) -> f32 {
        let own = match c.corners {
            Corners::Round => 8.0,
            Corners::Small => 4.0,
            Corners::Square => 0.0,
        };
        self.theme.rad(if self.theme.sm.is_some() { own } else { 0.0 }, 24.0)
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
        let since = self.last.elapsed().as_secs_f32();
        let dt = since.min(0.1);
        (self.last, self.step) = (Instant::now(), dt);
        if self.wait > 0.0 && !self.closing {
            self.wait -= dt;
            return Next::After((self.wait * 1000.0).clamp(10.0, 90.0) as u32);
        }

        // One look turning into the other.
        if let Some(mut m) = self.morph.take() {
            let (mut t, _) = m.step();
            if m.done() {
                if t.sm.is_none() {
                    // Windows only gives its own glass to a popup that starts with it. This one keeps ours, which
                    // looks the same by now, until it closes.
                    t.sm = self.theme.sm.map(|x| Smooth { growth: 1.0, hop: false, react: false, marquee: false, ..x });
                    t.k = 0.0;
                }
                self.wear(h, t);
            } else {
                (self.theme, self.morph) = (t, Some(m));
            }
        }
        // Enter and leave.
        let sm = self.theme.sm;
        // The first picture takes a moment to prepare; that isn't part of the motion.
        let dt = if (sm.is_some() || c.motion == Motion::Magnet) && self.surface.is_none() { 0.0 } else { dt };
        let quick = c.motion == Motion::Off || sm.map_or(!win::animations_on(), |x| x.still);
        let pace = c.speed * sm.map_or(1.0, |x| x.speed);
        let to = if self.closing { 0.0 } else { 1.0 };
        if let Some(x) = &sm {
            if self.act_out(h, &c, x, dt.min(0.05) * pace) {
                return Next::Close;
            }
        } else {
            if c.motion == Motion::Magnet {
                self.show = self.magnet.go(self.closing, true, if quick { 1000.0 } else { dt.min(0.05) * pace });
            }
            self.show += (to - self.show) * if c.motion == Motion::Magnet { 0.0 } else if quick { 1.0 } else { 1.0 - (-dt * pace * if self.closing { 26.0 } else { 17.0 }).exp() };
            if (to - self.show).abs() < 0.01 && c.motion != Motion::Magnet {
                self.show = to;
            }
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
        let g = &self.stage;
        let pulled = self.pulled(&c);
        if pulled {
            // Nothing can be hit before it is there.
            (self.input.x, self.input.y, self.input.pressed, self.input.released) = (-1000.0, -1000.0, false, false);
        }
        let moving = self.morph.is_some()
            || pulled
            || self.flight.is_some()
            || self.landed.is_some()
            || self.held.is_some()
            || self.glow.is_some()
            || sm.is_some() && (g.off.x != 0.0 || g.lift.v != 0.0 || g.press.v != 0.0 || g.held);
        let settled = self.show == to && self.y.is_some_and(|y| y.fract() == 0.0) && !moving;

        // Time left. Uploading waits for the network instead.
        let waiting = matches!(self.state, State::Uploading { .. }) || self.held.is_some();
        let counts = !waiting && !(c.hover_pause && self.input.inside);
        if std::mem::replace(&mut self.counting, counts) && counts {
            self.left -= since;
            if self.left <= 0.0 && !self.closing {
                self.closing = true;
            }
        }

        // What is drawn has its full size all the time.
        let (pw, ph) = (self.home.2 as u32, self.home.3 as u32);
        let k = self.factor(&c);
        let first = self.surface.is_none();
        let ok = match &mut self.surface {
            Some(s) => s.resize(pw, ph, k),
            none => Surface::glass(h, pw, ph, k, &self.theme).map(|s| *none = Some(s)),
        };
        if let Err(e) = ok {
            crate::log(&format!("popup could not draw: {e}"));
            return Next::Close;
        }
        if let (true, Some(x), State::Ask, true) = (first, &sm, &self.state, self.stage.t == 0.0) {
            self.send_off(&c, x);
        }
        let s = self.surface.as_ref().unwrap();
        if self.bitmap.is_none() {
            self.bitmap = s.bitmap(&self.thumb).ok();
        }
        let t = self.theme;
        let g = Self::geo(&c);
        s.begin();
        let (whole, rad) = (r(0.0, 0.0, g.w, g.h), self.round(&c));
        smooth::glass(s, &t, h, whole, rad);
        let grown = if pulled { self.magnet.grown() } else { 1.0 };
        if pulled {
            s.fill(whole, 0.0, t.accent.alpha(0.3 * (1.0 - grown).powi(3)));
        }
        let gone = (self.dx / (g.w * k)).clamp(0.0, 1.0) * 0.6;
        if c.motion == Motion::Magnet && (pulled || sm.is_none()) {
            let to = self.placed.map_or((1.0, 1.0), |p| (p.2 as f32, p.3 as f32));
            // Windows can show the window's new size a frame before what is in it, so that is drawn a step ahead.
            let was = std::mem::replace(&mut self.size, to);
            let ahead = |now: f32, was: f32| if pulled && was > 1.0 { now + (now - was).abs() } else { now };
            s.pull(to, (ahead(to.0, was.0), ahead(to.1, was.1)), self.drop(&c), self.show * (1.0 - gone));
        } else if sm.is_some() {
            s.form(rad, self.scale(), self.show * (1.0 - gone));
        }

        // What is in it shows once there is room for it.
        let filled = motion::ease((grown - 0.05) / 0.5);
        if filled < 1.0 {
            s.veil(whole, filled);
        }

        // Picture.
        let soft = t.rad(5.0, 12.0);
        s.fill(g.thumb, soft, t.text.alpha(0.06));
        let over_thumb = self.input.inside && g.thumb.has(self.input.x, self.input.y);
        if let Some(b) = self.bitmap.as_ref().filter(|_| !self.stage.waits) {
            let a = g.thumb.inset(1.0).fit(self.thumb.w as f32, self.thumb.h as f32);
            if sm.is_some() {
                let rad = (soft - 1.0).clamp(0.0, a.w.min(a.h) / 4.0) * t.k;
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
        let bar = r(26.0 * t.k, g.h - t.between(3.0, 6.5), g.w - 52.0 * t.k, 3.0);
        let compact = c.layout == Layout::Compact;
        let mut ui = Ui::new(s, &t, &mut self.mem, &mut self.input);
        let fade = ui.m.ease(hash("state"), 1.0, 180.0);
        let hov = ui.m.ease(hash("thumb"), over_thumb as u8 as f32, 130.0);
        s.stroke(g.thumb, soft, t.text.alpha(0.10 + 0.3 * hov), 1.0);
        // New buttons come in softly.
        let fresh = sm.map_or(1.0, |x| if x.still { 1.0 } else { motion::ease(self.since.elapsed().as_secs_f32() * x.speed / motion::CONTENT_IN) });
        let fresh = if self.was.is_some() { fresh } else { 1.0 };
        if fresh < 1.0 {
            s.veil(whole, fresh);
            ui.m.busy = true;
        }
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
        if fresh < 1.0 {
            s.unveil();
        }
        let corner = if compact { 0.0 } else { 3.0 * t.k };
        if ui.icon_button("close", glyph::CLOSE, r(g.close.x - corner, g.close.y + corner, 30.0, 30.0), t.text2).clicked {
            acts.push(Act::Dismiss);
        }
        let mut a = g.title;
        if let Some((icon, col)) = mark {
            let at = r(a.x - 2.0, a.y, 20.0, a.h);
            ui.alive(hash("mark"), at, false, |s| s.icon(icon, at, 14.0, col.fade(fade)));
            a = r(a.x + 22.0, a.y, a.w - 22.0, a.h);
        }
        // The old words rise and fade as the new ones come up, unless only a number changed.
        let turn = match sm {
            Some(x) if self.was.is_some() && !x.still => {
                let (w, z) = x.on(VERSE);
                Some((ui.m.spring(hash("verse"), 1.0, w, z), (self.since.elapsed().as_secs_f32() * x.speed / motion::LINE_OUT).min(1.0)))
            }
            _ => None,
        };
        let turn = turn.filter(|(k, f)| *k != 1.0 || *f < 1.0);
        if turn.is_some() {
            ui.m.busy = true;
        } else {
            self.was = None;
        }
        let words = |ui: &mut Ui, key: u64, old: Option<&String>, new: &str, a: R, style: Ts, col: Rgba| match (turn, old) {
            (Some((k, f)), Some(old)) if old != new => {
                s.clip(a);
                let by = 0.7 * a.h;
                s.text(old, r(a.x, a.y - by * k, a.w, a.h), style, col.fade(1.0 - f));
                s.text(new, r(a.x, a.y + by * (1.0 - k), a.w, a.h), style, col.fade(f));
                s.unclip();
            }
            _ if sm.is_some() => ui.line(key, new, a, style, col),
            _ => s.text(new, a, style, col.fade(fade)),
        };
        words(&mut ui, 1, self.was.as_ref().map(|w| &w.0), &title, a, STRONG, t.text);
        let wordy = match &self.state {
            State::Failed(_) | State::Note(..) | State::Problem(..) => true,
            State::Done(d) => d.warn.is_some(),
            _ => false,
        };
        let two_lines = c.layout == Layout::Card && wordy;
        let style = if two_lines { CAPTION.wrap() } else { CAPTION };
        let sub_at = if two_lines { g.sub } else { r(g.sub.x, g.sub.y, g.sub.w, 18.0) };
        s.clip(r(sub_at.x - 8.0, sub_at.y, sub_at.w + 8.0, sub_at.h));
        if two_lines {
            s.text(&sub, sub_at, style, t.text2.fade(fade));
        } else {
            words(&mut ui, 2, self.was.as_ref().map(|w| &w.1), hint.unwrap_or(&sub), sub_at, style, t.text2);
        }
        s.unclip();
        self.said = (title, sub);

        // Time left, as a thin line along the bottom edge.
        if c.countdown && self.state == State::Ask {
            let part = (self.left / c.seconds).clamp(0.0, 1.0);
            let high = t.between(2.0, 3.0);
            let at = r(bar.x, bar.y + (3.0 - high) * (1.0 - t.k), bar.w * part, high);
            s.fill(at, t.rad(0.0, 1.5), t.accent.alpha(0.8));
        }
        if filled < 1.0 {
            s.unveil();
        }
        smooth::rim(s, &t, whole, rad);
        if sm.is_some() && t.k < 1.0 {
            // The line Windows draws around the usual popup.
            s.stroke(whole, rad, t.bg.mix(t.text, if t.oled { 0.2 } else { 0.16 }).fade(1.0 - t.k), 1.0);
        }
        // Pressing the popup itself, and none of its buttons, makes it give way.
        if ui.i.released || !ui.i.inside {
            self.stage.held = false;
        } else if ui.i.pressed && sm.is_some_and(|x| x.react) {
            self.stage.held = !ui.taken();
        }
        let wake = ui.m.wake;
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
            wake.map_or(Next::Idle, Next::After)
        } else if c.countdown && self.state == State::Ask {
            // Only as often as the line gets a pixel shorter.
            Next::After((c.seconds * 1000.0 / (bar.w * k)).max(33.0) as u32)
        } else {
            // Nothing moves until it's time to leave.
            Next::After((self.left * 1000.0).max(15.0).min(wake.unwrap_or(u32::MAX) as f32) as u32)
        }
    }
}
